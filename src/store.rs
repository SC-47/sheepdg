use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{BufReader, ErrorKind, Write},
    path::{Path, PathBuf},
};

use crate::error::Result;
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::i18n::{text, LocalizedContext};
use crate::tui::Group;
use crate::{Agent, Paths, SessionKey};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct State {
    renames: BTreeMap<Agent, BTreeMap<String, String>>,
    pub pinned_folders: Vec<PathBuf>,
    pub hidden_folders: BTreeSet<PathBuf>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) groups: Vec<Group>,
    pub list_width_percent: Option<u16>,
    /// Whether the usage page shows what is used instead of what is left.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub usage_shows_used: bool,
    trash: BTreeMap<Agent, BTreeMap<String, i64>>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    restore_only: BTreeSet<SessionKey>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    incognito_codex: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    incognito_claude: BTreeSet<String>,
}

impl State {
    pub(crate) fn incognito(&self, key: &SessionKey) -> bool {
        let ids = match key.agent {
            Agent::Claude => &self.incognito_claude,
            Agent::Codex => &self.incognito_codex,
            _ => return false,
        };
        ids.contains(&key.id)
    }

    pub(crate) fn remember_incognito(&mut self, key: &SessionKey) {
        let ids = match key.agent {
            Agent::Claude => &mut self.incognito_claude,
            Agent::Codex => &mut self.incognito_codex,
            _ => return,
        };
        ids.insert(key.id.clone());
    }

    pub fn rename_for(&self, key: &SessionKey) -> Option<&str> {
        self.renames
            .get(&key.agent)?
            .get(&key.id)
            .map(String::as_str)
    }

    pub fn rename(&mut self, key: &SessionKey, title: Option<&str>) {
        if let Some(title) = title.filter(|title| !title.trim().is_empty()) {
            self.renames
                .entry(key.agent)
                .or_default()
                .insert(key.id.clone(), title.to_owned());
        } else if let Some(renames) = self.renames.get_mut(&key.agent) {
            renames.remove(&key.id);
        }
    }

    pub fn toggle_pin(&mut self, folder: PathBuf) -> bool {
        if self.pinned_folders.contains(&folder) {
            self.pinned_folders.retain(|pinned| pinned != &folder);
            false
        } else {
            self.pinned_folders.push(folder);
            true
        }
    }

    /// A Unix timestamp in milliseconds.
    pub fn deleted_at(&self, key: &SessionKey) -> Option<i64> {
        self.trash.get(&key.agent)?.get(&key.id).copied()
    }

    pub fn trashed_sessions(&self) -> impl Iterator<Item = (SessionKey, i64)> + '_ {
        self.trash.iter().flat_map(|(&agent, rows)| {
            rows.iter().map(move |(id, &deleted_at)| {
                (
                    SessionKey {
                        agent,
                        id: id.clone(),
                    },
                    deleted_at,
                )
            })
        })
    }

    pub fn trash(&mut self, key: &SessionKey, deleted_at_ms: i64) {
        self.trash_with_policy(key, deleted_at_ms, false);
    }

    pub fn trash_with_policy(&mut self, key: &SessionKey, deleted_at_ms: i64, restore_only: bool) {
        if restore_only {
            self.restore_only.insert(key.clone());
        }
        self.trash
            .entry(key.agent)
            .or_default()
            .entry(key.id.clone())
            .or_insert(deleted_at_ms);
    }

    pub(crate) fn restore_only(&self, key: &SessionKey) -> bool {
        self.restore_only.contains(key)
    }

    pub fn restore(&mut self, key: &SessionKey) {
        self.restore_only.remove(key);
        if let Some(trash) = self.trash.get_mut(&key.agent) {
            trash.remove(&key.id);
        }
    }
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(paths: &Paths) -> Self {
        Self {
            dir: paths.data_dir.clone(),
        }
    }

    pub fn load(&self) -> Result<State> {
        let path = self.dir.join("state.json");
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(State::default()),
            Err(error) => return Err(error).localized_context(|| text::read_path(path.display())),
        };
        serde_json::from_reader(BufReader::new(file))
            .localized_context(|| text::parse_path(path.display()))
    }

    /// Serialize read-modify-write operations across processes.
    pub fn update<T>(&self, change: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
        fs::create_dir_all(&self.dir)
            .localized_context(|| text::create_path(self.dir.display()))?;
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join("state.lock"))
            .localized_context(|| text::OPEN_STATE_LOCK)?;
        lock.lock().localized_context(|| text::LOCK_STATE)?;
        let mut state = self.load()?;
        let result = change(&mut state)?;
        let contents = serde_json::to_string_pretty(&state)?;
        replace_file(&self.dir.join("state.json"), |file| {
            Ok(writeln!(file, "{contents}")?)
        })
        .localized_context(|| text::SAVE_STATE)?;
        Ok(result)
    }
}

/// Writes a file so that a reader, or a crash, never sees half of it.
pub(crate) fn replace_file(path: &Path, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    let permissions = match fs::metadata(path) {
        Ok(metadata) => Some(metadata.permissions()),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    replace_file_with_permissions(path, permissions, write)
}

pub(crate) fn replace_file_with_permissions(
    path: &Path,
    permissions: Option<fs::Permissions>,
    write: impl FnOnce(&mut File) -> Result<()>,
) -> Result<()> {
    let dir = path.parent().expect("the path includes a folder");
    let mut file = NamedTempFile::new_in(dir)?;
    if let Some(permissions) = permissions {
        file.as_file().set_permissions(permissions)?;
    }
    write(file.as_file_mut())?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(File::open(dir)?.sync_all()?)
}
