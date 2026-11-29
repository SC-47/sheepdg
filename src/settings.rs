use std::{env, ffi::OsString, fs, io::ErrorKind, path::PathBuf};

use anyhow::Result;
use serde::Deserialize;

use crate::i18n::{text, Language, LocalizedContext};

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
        Self::from_lookup(|name| env::var_os(name))
    }

    /// Resolve paths using a supplied environment lookup.
    pub fn from_lookup(mut lookup: impl FnMut(&str) -> Option<OsString>) -> Result<Self> {
        let mut path = |name| {
            lookup(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let home = path("HOME")
            .filter(|path| path.is_absolute())
            .localized_context(|| text::INVALID_HOME)?;
        let claude_home = path("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude"));
        let codex_home = path("CODEX_HOME").unwrap_or_else(|| home.join(".codex"));
        let mut xdg = |name, default| {
            path(name)
                .filter(|path| path.is_absolute())
                .unwrap_or_else(|| home.join(default))
        };
        let data_dir = xdg("XDG_DATA_HOME", ".local/share").join("sheepdg");
        let config_file = xdg("XDG_CONFIG_HOME", ".config").join("sheepdg/config.toml");
        Ok(Self {
            home,
            claude_home,
            codex_home,
            data_dir,
            config_file,
        })
    }

    pub fn chat_folder(&self) -> PathBuf {
        self.home.join("Projects/chat")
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
}
