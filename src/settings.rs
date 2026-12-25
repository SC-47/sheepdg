use std::{
    collections::BTreeMap,
    env, fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use crate::error::Result;
use serde::Deserialize;
use tempfile::NamedTempFile;

use crate::{
    i18n::{text, Language, LocalizedContext},
    tui::KeyChanges,
    Agent,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Paths {
    pub home: PathBuf,
    agent_homes: BTreeMap<Agent, PathBuf>,
    pub data_dir: PathBuf,
    pub config_file: PathBuf,
}

impl Paths {
    pub fn from_env() -> Result<Self> {
        let home = env::home_dir()
            .filter(|path| path.is_absolute())
            .localized_context(|| text::INVALID_HOME)?;
        let (config_dir, data_dir) = base_dirs(&home);
        let mut paths = Self::new(home, &config_dir, &data_dir);
        for &agent in Agent::ALL {
            let (_, variable) = agent.spec().home;
            if let Some(value) = env::var_os(variable).filter(|value| !value.is_empty()) {
                paths.set_agent_home(agent, value.into());
            }
        }
        Ok(paths)
    }

    /// Build sheepdg's paths from the user's home and platform base directories.
    pub fn new(home: PathBuf, config_dir: &Path, data_dir: &Path) -> Self {
        Self {
            agent_homes: Agent::ALL
                .iter()
                .map(|&agent| (agent, home.join(agent.spec().home.0)))
                .collect(),
            home,
            data_dir: data_dir.join("sheepdg"),
            config_file: config_dir.join("sheepdg").join("config.toml"),
        }
    }

    /// Where an agent keeps its files.
    pub fn agent_home(&self, agent: Agent) -> &Path {
        &self.agent_homes[&agent]
    }

    pub fn set_agent_home(&mut self, agent: Agent, home: PathBuf) {
        self.agent_homes.insert(agent, home);
    }

    /// Incognito agents start here, and its conversations stay out of the list.
    pub fn incognito_folder(&self) -> PathBuf {
        self.data_dir.join("incognito")
    }
}

/// Where the platform keeps settings and data.
#[cfg(target_os = "macos")]
fn base_dirs(home: &Path) -> (PathBuf, PathBuf) {
    let support = home.join("Library/Application Support");
    (support.clone(), support)
}

#[cfg(not(target_os = "macos"))]
fn base_dirs(home: &Path) -> (PathBuf, PathBuf) {
    let dir = |name, default| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(default))
    };
    (
        dir("XDG_CONFIG_HOME", ".config"),
        dir("XDG_DATA_HOME", ".local/share"),
    )
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(default)]
pub struct Config {
    pub language: Language,
    /// Keep the computer awake while an agent works.
    pub keep_awake: bool,
    pub cleanup: CleanupConfig,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(default)]
pub struct CleanupConfig {
    pub idle_hours: u32,
    pub trash_days: u32,
    pub codex_days: u32,
}

impl Default for CleanupConfig {
    fn default() -> Self {
        Self {
            idle_hours: 24,
            trash_days: 30,
            codex_days: 30,
        }
    }
}

impl Config {
    pub fn load(paths: &Paths) -> Result<Self> {
        let path = &paths.config_file;
        let contents = match fs::read_to_string(path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error).localized_context(|| text::read_path(path.display())),
        };
        toml::from_str(&contents).localized_context(|| text::parse_path(path.display()))
    }

    pub fn save_language(paths: &Paths, language: Language) -> Result<()> {
        Self::save(paths, "language", Some(toml::Value::try_from(language)?))
    }

    pub fn save_keep_awake(paths: &Paths, on: bool) -> Result<()> {
        Self::save(paths, "keep_awake", Some(on.into()))
    }

    /// The changed shortcuts under `[keys]`. One that is not a list of keys
    /// stays as an unusable key, so that only it is rejected.
    pub fn load_keys(paths: &Paths) -> Result<KeyChanges> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Saved {
            keys: toml::Table,
        }
        let path = &paths.config_file;
        match fs::read_to_string(path) {
            Ok(contents) => toml::from_str::<Saved>(&contents)
                .map(|saved| {
                    let keys = saved.keys.into_iter();
                    keys.map(|(name, keys)| {
                        (
                            name,
                            keys.try_into().unwrap_or_else(|_| vec![String::new()]),
                        )
                    })
                    .collect()
                })
                .localized_context(|| text::parse_path(path.display())),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(KeyChanges::new()),
            Err(error) => Err(error).localized_context(|| text::read_path(path.display())),
        }
    }

    pub fn save_keys(paths: &Paths, keys: &KeyChanges) -> Result<()> {
        let value = (!keys.is_empty())
            .then(|| toml::Value::try_from(keys))
            .transpose()?;
        Self::save(paths, "keys", value)
    }

    fn save(paths: &Paths, name: &str, value: Option<toml::Value>) -> Result<()> {
        let path = match fs::canonicalize(&paths.config_file) {
            Ok(path) => path,
            Err(error) if error.kind() == ErrorKind::NotFound => paths.config_file.clone(),
            Err(error) => {
                return Err(error)
                    .localized_context(|| text::read_path(paths.config_file.display()))
            }
        };
        let mut config: toml::Table = match fs::read_to_string(&path) {
            Ok(contents) => {
                toml::from_str(&contents).localized_context(|| text::parse_path(path.display()))?
            }
            Err(error) if error.kind() == ErrorKind::NotFound => toml::Table::new(),
            Err(error) => return Err(error).localized_context(|| text::read_path(path.display())),
        };
        match value {
            Some(value) => config.insert(name.into(), value),
            None => config.remove(name),
        };
        let contents = toml::to_string_pretty(&config)?;

        let dir = path.parent().expect("config path includes a directory");
        fs::create_dir_all(dir).localized_context(|| text::create_path(dir.display()))?;
        let save = || -> std::io::Result<()> {
            let mut file = NamedTempFile::new_in(dir)?;
            file.write_all(contents.as_bytes())?;
            match fs::metadata(&path) {
                Ok(metadata) => file.as_file().set_permissions(metadata.permissions())?,
                Err(error) if error.kind() == ErrorKind::NotFound => (),
                Err(error) => return Err(error),
            }
            file.as_file().sync_all()?;
            file.persist(&path)?;
            Ok(())
        };
        save().localized_context(|| text::save_config(path.display()))
    }
}
