use std::{
    env, fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use crate::error::Result;
use serde::Deserialize;
use tempfile::NamedTempFile;

use crate::{
    i18n::{text, Language, LocalizedContext},
    platform_paths,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Paths {
    pub home: PathBuf,
    pub claude_home: PathBuf,
    pub codex_home: PathBuf,
    pub data_dir: PathBuf,
    pub config_file: PathBuf,
}

impl Paths {
    pub fn from_env() -> Result<Self> {
        let home = platform_paths::home_dir()
            .filter(|path| path.is_absolute())
            .localized_context(|| text::INVALID_HOME)?;
        let (config, data) = platform_paths::base_dirs(&home);
        let config_dir = config.localized_context(|| text::MISSING_CONFIG_DIR)?;
        let data_dir = data.localized_context(|| text::MISSING_DATA_DIR)?;
        let mut paths = Self::new(home, &config_dir, &data_dir);
        for (name, path) in [
            ("CLAUDE_CONFIG_DIR", &mut paths.claude_home),
            ("CODEX_HOME", &mut paths.codex_home),
        ] {
            if let Some(value) = env::var_os(name).filter(|value| !value.is_empty()) {
                *path = value.into();
            }
        }
        Ok(paths)
    }

    /// Build sheepdg's paths from the user's home and platform base directories.
    pub fn new(home: PathBuf, config_dir: &Path, data_dir: &Path) -> Self {
        Self {
            claude_home: home.join(".claude"),
            codex_home: home.join(".codex"),
            home,
            data_dir: data_dir.join("sheepdg"),
            config_file: config_dir.join("sheepdg").join("config.toml"),
        }
    }

    pub fn chat_folder(&self) -> PathBuf {
        self.home.join("Projects").join("chat")
    }

    pub fn incognito_folder(&self) -> PathBuf {
        self.chat_folder().join("incognito")
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(default)]
pub struct Config {
    pub language: Language,
    pub interactive_only: bool,
    pub cleanup: CleanupConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: Language::default(),
            interactive_only: true,
            cleanup: CleanupConfig::default(),
        }
    }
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
        let path = match platform_paths::canonicalize(&paths.config_file) {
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
        config.insert("language".into(), toml::Value::try_from(language)?);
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
        save().localized_context(|| text::save_language(path.display()))
    }
}
