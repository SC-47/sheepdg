use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::ListState;

use crate::{
    error::Result,
    i18n::{explain, text, LocalizedContext},
};

use super::{
    keys::Shortcut,
    menu::{Menu, TextInput},
    Action, App,
};

pub(super) struct FolderBrowser {
    pub(super) directory: PathBuf,
    pub(super) unreadable: bool,
    pub(super) search_prompt: Option<TextInput>,
    pub(super) list: ListState,
    pub(super) page_height: usize,
    directories: Vec<OsString>,
    visible: Vec<usize>,
    show_hidden: bool,
    search_pattern: String,
}

impl FolderBrowser {
    pub(super) fn new(directory: &Path) -> Self {
        let mut browser = Self {
            directory: PathBuf::new(),
            unreadable: false,
            search_prompt: None,
            list: ListState::default(),
            page_height: 1,
            directories: Vec::new(),
            visible: Vec::new(),
            show_hidden: false,
            search_pattern: String::new(),
        };
        browser.open(directory);
        browser
    }

    fn open(&mut self, directory: &Path) {
        self.directory = std::path::absolute(directory).unwrap_or_else(|_| directory.into());
        let entries = fs::read_dir(&self.directory);
        self.unreadable = entries.is_err();
        self.directories = entries
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| {
                entry
                    .file_type()
                    .is_ok_and(|kind| kind.is_dir() || (kind.is_symlink() && entry.path().is_dir()))
            })
            .map(|entry| entry.file_name())
            .collect();
        self.directories.sort_unstable();
        self.update_visible();
    }

    fn update_visible(&mut self) {
        self.visible = self
            .directories
            .iter()
            .enumerate()
            .filter(|(_, name)| self.show_hidden || !name.as_encoded_bytes().starts_with(b"."))
            .map(|(index, _)| index)
            .collect();
        self.list = ListState::default().with_selected((!self.visible.is_empty()).then_some(0));
    }

    pub(super) fn entries(&self) -> impl ExactSizeIterator<Item = &OsString> {
        self.visible.iter().map(|&index| &self.directories[index])
    }

    fn selected_path(&self) -> Option<PathBuf> {
        let index = self.list.selected()?;
        Some(
            self.directory
                .join(&self.directories[*self.visible.get(index)?]),
        )
    }

    fn navigate(&mut self, shortcut: Option<Shortcut>) {
        let Some(current) = self.list.selected() else {
            return;
        };
        let last = self.visible.len().saturating_sub(1);
        let half_page = (self.page_height / 2).max(1);
        let next = match shortcut {
            Some(Shortcut::Up) => current.saturating_sub(1),
            Some(Shortcut::Down) => (current + 1).min(last),
            Some(Shortcut::First) => 0,
            Some(Shortcut::Last) => last,
            Some(Shortcut::HalfUp) => current.saturating_sub(half_page),
            Some(Shortcut::HalfDown) => (current + half_page).min(last),
            _ => return,
        };
        self.list.select(Some(next));
    }

    pub(super) fn paste(&mut self, text: &str) {
        if let Some(prompt) = &mut self.search_prompt {
            prompt.insert(text);
        }
    }

    fn jump_to_match(&mut self) {
        let Some(current) = self.list.selected() else {
            return;
        };
        if self.search_pattern.is_empty() {
            return;
        }
        let count = self.visible.len();
        for step in 1..=count {
            let index = (current + step) % count;
            let name = &self.directories[self.visible[index]];
            if name
                .to_string_lossy()
                .to_lowercase()
                .contains(&self.search_pattern)
            {
                self.list.select(Some(index));
                break;
            }
        }
    }

    fn search_key(&mut self, event: KeyEvent, shortcut: Option<Shortcut>) {
        match shortcut {
            Some(Shortcut::Enter) => {
                if let Some(prompt) = self.search_prompt.take() {
                    if !prompt.value.is_empty() {
                        self.search_pattern = prompt.value.to_lowercase();
                    }
                    self.jump_to_match();
                }
            }
            Some(Shortcut::Escape) => self.search_prompt = None,
            _ if !event
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                if let Some(prompt) = &mut self.search_prompt {
                    prompt.key(event.code, shortcut);
                }
            }
            _ => {}
        }
    }
}

impl App {
    pub(super) fn browser_key(
        &mut self,
        event: KeyEvent,
        shortcut: Option<Shortcut>,
        pending_sequence: Option<char>,
    ) -> Option<Action> {
        let browser = self.browser.as_mut()?;
        if browser.search_prompt.is_some() {
            browser.search_key(event, shortcut);
            return None;
        }
        self.pending_sequence = pending_sequence;
        let sequence = self
            .keys
            .for_sequence(event, &mut self.pending_sequence, Shortcut::PAGES);
        if self.pending_sequence.is_some() {
            return None;
        }
        let shortcut = sequence.or(shortcut);
        let plain = !event
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match (shortcut, event.code, plain) {
            (Some(Shortcut::Escape), _, _) => self.browser = None,
            (Some(Shortcut::Search), _, _) => {
                browser.search_prompt = Some(TextInput::new(String::new()));
            }
            (Some(Shortcut::Enter | Shortcut::CursorRight | Shortcut::Expand), _, _) => {
                if let Some(path) = browser.selected_path() {
                    browser.open(&path);
                }
            }
            (Some(Shortcut::CursorLeft | Shortcut::DeleteBefore | Shortcut::Collapse), _, _) => {
                if let Some(parent) = browser.directory.parent().map(Path::to_path_buf) {
                    browser.open(&parent);
                }
            }
            (_, KeyCode::Char('.'), true) => {
                browser.show_hidden = !browser.show_hidden;
                browser.update_visible();
            }
            (_, KeyCode::Char('~'), true) => browser.open(&self.home),
            (_, KeyCode::Char(':'), true) => {
                let path = browser.directory.join("");
                let path = path.to_string_lossy().into_owned();
                let menu = Menu::new(text::OPEN_FOLDER)
                    .note(text::OPEN_FOLDER_HINT)
                    .input(path, |app, path| app.open_typed_folder(path.trim()));
                (self.browser, self.menu) = (None, Some(menu));
            }
            (Some(Shortcut::Menu), _, _) | (_, KeyCode::Char('a' | 'A'), true) => {
                let folder = if event.code == KeyCode::Char('A') {
                    browser.directory.clone()
                } else {
                    browser.selected_path()?
                };
                if folder.is_absolute() {
                    (self.browser, self.menu) = (None, Some(self.folder_menu(folder, None)));
                }
            }
            _ => browser.navigate(shortcut),
        }
        None
    }

    /// Opens the menu of a folder whose path was typed.
    pub(super) fn open_typed_folder(&mut self, input: &str) -> Option<Action> {
        let find = || -> Result<PathBuf> {
            crate::ensure!(!input.is_empty(), text::PATH_REQUIRED.diagnostic());
            let folder = match input.strip_prefix('~') {
                Some(rest) if rest.is_empty() || rest.starts_with('/') => {
                    self.home.join(rest.trim_start_matches('/'))
                }
                _ => input.into(),
            };
            let folder = fs::canonicalize(&folder)
                .localized_context(|| text::folder_unavailable(folder.display()))?;
            crate::ensure!(folder.is_dir(), text::NOT_A_FOLDER.diagnostic());
            Ok(folder)
        };
        match find() {
            Ok(folder) => self.menu = Some(self.folder_menu(folder, None)),
            Err(error) => self.status(explain(&error)),
        }
        None
    }
}
