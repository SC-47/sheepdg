use std::{
    collections::BTreeMap,
    env, fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use crate::error::Result;
use serde::{Deserialize, Deserializer};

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

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(default)]
pub struct Config {
    pub language: Language,
    /// Keep the computer awake while an agent works.
    pub keep_awake: bool,
    pub cleanup: CleanupConfig,
    /// The changed shortcuts.
    #[serde(deserialize_with = "keys")]
    pub keys: KeyChanges,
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
        Self::save(paths, "language", Some(toml::Value::try_from(language)?))
    }

    pub fn save_keep_awake(paths: &Paths, on: bool) -> Result<()> {
        Self::save(paths, "keep_awake", Some(on.into()))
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
        replace_file(&path, |file| Ok(file.write_all(contents.as_bytes())?))
            .localized_context(|| text::save_config(path.display()))
    }
}
