use std::{
    collections::BTreeMap,
    env, fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use crate::error::Result;
use serde::{Deserialize, Deserializer};
use toml_edit::{value, DocumentMut, Item, Table, TableLike};

use crate::{
    i18n::{text, Language, LocalizedContext},
    store::replace_file,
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
            let variable = agent.history().and_then(|history| history.home.1);
            let value = variable.and_then(env::var_os);
            if let Some(value) = value.filter(|value| !value.is_empty()) {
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
                .filter_map(|&agent| Some((agent, home.join(agent.history()?.home.0))))
                .collect(),
            home,
            data_dir: data_dir.join("sheepdg"),
            config_file: config_dir.join("sheepdg").join("config.toml"),
        }
    }

    /// Where an agent that has a history keeps it.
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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(default)]
pub struct Config {
    pub language: Language,
    /// Keep the computer awake while an agent works.
    pub keep_awake: bool,
    pub usage_corner: bool,
    /// Missing or unknown choices follow the usage page's order.
    #[serde(deserialize_with = "usage_corner_agent")]
    pub usage_corner_first: Option<UsageCornerAgent>,
    #[serde(deserialize_with = "usage_corner_agent")]
    pub usage_corner_second: Option<UsageCornerAgent>,
    #[serde(deserialize_with = "usage_percent")]
    pub usage_yellow_percent: u8,
    #[serde(deserialize_with = "usage_percent")]
    pub usage_red_percent: u8,
    pub cleanup: CleanupConfig,
    /// The changed shortcuts.
    #[serde(deserialize_with = "keys")]
    pub keys: KeyChanges,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: Language::default(),
            keep_awake: false,
            usage_corner: true,
            usage_corner_first: None,
            usage_corner_second: None,
            usage_yellow_percent: 75,
            usage_red_percent: 90,
            cleanup: CleanupConfig::default(),
            keys: KeyChanges::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Setting {
    Language(Language),
    KeepAwake(bool),
    UsageCorner(bool),
    UsageCornerFirst(UsageCornerAgent),
    UsageCornerSecond(UsageCornerAgent),
    UsageYellowPercent(u8),
    UsageRedPercent(u8),
    IdleHours(u32),
    LowMemoryMb(Option<u64>),
    TrashDays(u32),
    CodexDays(u32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UsageCornerAgent {
    Agent(Agent),
    None,
}

impl UsageCornerAgent {
    fn id(self) -> &'static str {
        match self {
            Self::Agent(agent) => agent.spec().id,
            Self::None => "none",
        }
    }
}

fn usage_corner_agent<'de, D: Deserializer<'de>>(
    config: D,
) -> std::result::Result<Option<UsageCornerAgent>, D::Error> {
    let name = String::deserialize(config)?;
    Ok(if name == "none" {
        Some(UsageCornerAgent::None)
    } else {
        crate::usage::agents()
            .find(|agent| agent.spec().id == name)
            .map(UsageCornerAgent::Agent)
    })
}

pub(crate) fn valid_usage_percent(percent: &u8) -> bool {
    (1..=100).contains(percent)
}

fn usage_percent<'de, D: Deserializer<'de>>(config: D) -> std::result::Result<u8, D::Error> {
    let percent = u8::deserialize(config)?;
    Some(percent)
        .filter(valid_usage_percent)
        .ok_or_else(|| serde::de::Error::custom("usage threshold must be between 1 and 100"))
}

/// A shortcut that is not a list of keys stays as an unusable key, so that
/// only it is rejected.
fn keys<'de, D: Deserializer<'de>>(config: D) -> std::result::Result<KeyChanges, D::Error> {
    let keys = toml::Table::deserialize(config)?.into_iter();
    Ok(keys
        .map(|(name, keys)| {
            let keys = keys.try_into().unwrap_or_else(|_| vec![String::new()]);
            (name, keys)
        })
        .collect())
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(default)]
pub struct CleanupConfig {
    pub idle_hours: u32,
    /// Close idle conversations only while less memory than this is available,
    /// instead of after `idle_hours`.
    pub low_memory_mb: Option<u64>,
    pub trash_days: u32,
    pub codex_days: u32,
}

impl Default for CleanupConfig {
    fn default() -> Self {
        Self {
            idle_hours: 24,
            low_memory_mb: None,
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
        Self::save_setting(paths, Setting::Language(language))
    }

    pub fn save_keep_awake(paths: &Paths, on: bool) -> Result<()> {
        Self::save_setting(paths, Setting::KeepAwake(on))
    }

    pub fn save_setting(paths: &Paths, setting: Setting) -> Result<()> {
        Self::save(paths, |config| {
            let percent_value = |percent| {
                Some(percent)
                    .filter(valid_usage_percent)
                    .map(|percent| value(i64::from(percent)))
                    .localized_context(|| text::INVALID_SETTING_NUMBER)
            };
            let (cleanup, key, item) = match setting {
                Setting::Language(language) => (false, "language", value(language.code())),
                Setting::KeepAwake(on) => (false, "keep_awake", value(on)),
                Setting::UsageCorner(on) => (false, "usage_corner", value(on)),
                Setting::UsageCornerFirst(choice) => {
                    (false, "usage_corner_first", value(choice.id()))
                }
                Setting::UsageCornerSecond(choice) => {
                    (false, "usage_corner_second", value(choice.id()))
                }
                Setting::UsageYellowPercent(percent) => {
                    (false, "usage_yellow_percent", percent_value(percent)?)
                }
                Setting::UsageRedPercent(percent) => {
                    (false, "usage_red_percent", percent_value(percent)?)
                }
                Setting::IdleHours(hours) => (true, "idle_hours", value(i64::from(hours))),
                Setting::LowMemoryMb(mb) => (
                    true,
                    "low_memory_mb",
                    mb.map(|mb| i64::try_from(mb).map(value))
                        .transpose()
                        .localized_context(|| text::INVALID_SETTING_NUMBER)?
                        .unwrap_or_default(),
                ),
                Setting::TrashDays(days) => (true, "trash_days", value(i64::from(days))),
                Setting::CodexDays(days) => (true, "codex_days", value(i64::from(days))),
            };
            let table: &mut dyn TableLike = if cleanup {
                config
                    .as_table_mut()
                    .entry("cleanup")
                    .or_insert(Item::Table(Table::new()))
                    .as_table_like_mut()
                    .localized_context(|| text::INVALID_CLEANUP_TABLE)?
            } else {
                config.as_table_mut()
            };
            if let Item::Value(mut new) = item {
                if let Some(old) = table.get_mut(key).and_then(Item::as_value_mut) {
                    *new.decor_mut() = old.decor().clone();
                    *old = new;
                } else {
                    table.insert(key, Item::Value(new));
                }
            } else if let Some((name, Item::Value(old))) = table.get_key_value(key) {
                // Keep comments attached to an optional value when clearing it.
                let mut comments = String::new();
                for decor in [name.dotted_decor(), name.leaf_decor(), old.decor()] {
                    for raw in [decor.prefix(), decor.suffix()].into_iter().flatten() {
                        if let Some(raw) = raw.as_str() {
                            for line in raw
                                .lines()
                                .map(str::trim_start)
                                .filter(|line| line.starts_with('#'))
                            {
                                comments.push_str(line);
                                comments.push('\n');
                            }
                        }
                    }
                }
                table.remove(key);
                if !comments.is_empty() {
                    comments.push_str(config.trailing().as_str().unwrap_or_default());
                    config.set_trailing(comments);
                }
            }
            Ok(())
        })
    }

    pub fn save_keys(paths: &Paths, keys: &KeyChanges) -> Result<()> {
        Self::save(paths, |config| {
            if keys.is_empty() {
                config.remove("keys");
            } else {
                let table = keys.iter().map(|(name, keys)| {
                    let array: toml_edit::Array = keys.iter().map(String::as_str).collect();
                    (name, value(array))
                });
                config.insert("keys", Item::Table(table.collect()));
            }
            Ok(())
        })
    }

    fn save(paths: &Paths, edit: impl FnOnce(&mut DocumentMut) -> Result<()>) -> Result<()> {
        let path = match fs::canonicalize(&paths.config_file) {
            Ok(path) => path,
            Err(error) if error.kind() == ErrorKind::NotFound => paths.config_file.clone(),
            Err(error) => {
                return Err(error)
                    .localized_context(|| text::read_path(paths.config_file.display()))
            }
        };
        let mut config: DocumentMut = match fs::read_to_string(&path) {
            Ok(contents) => contents
                .parse()
                .localized_context(|| text::parse_path(path.display()))?,
            Err(error) if error.kind() == ErrorKind::NotFound => DocumentMut::new(),
            Err(error) => return Err(error).localized_context(|| text::read_path(path.display())),
        };
        edit(&mut config)?;
        let contents = config.to_string();

        let dir = path.parent().expect("config path includes a directory");
        fs::create_dir_all(dir).localized_context(|| text::create_path(dir.display()))?;
        replace_file(&path, |file| Ok(file.write_all(contents.as_bytes())?))
            .localized_context(|| text::save_config(path.display()))
    }
}
