use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::ListState;

use super::{keys::Shortcut, Action, App, InputKind, Menu, TextInput};

pub(super) struct FolderBrowser {
    pub(super) directory: PathBuf,
    pub(super) unreadable: bool,
    pub(super) filtering: bool,
    pub(super) query: TextInput,
    pub(super) list: ListState,
    pub(super) page_height: usize,
    directories: Vec<OsString>,
    visible: Vec<usize>,
    show_hidden: bool,
}

impl FolderBrowser {
    pub(super) fn new(directory: &Path) -> Self {
        let mut browser = Self {
            directory: PathBuf::new(),
            unreadable: false,
            filtering: false,
            query: TextInput::new(String::new()),
            list: ListState::default(),
            page_height: 1,
            directories: Vec::new(),
            visible: Vec::new(),
            show_hidden: false,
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
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_type()
                    .is_ok_and(|kind| kind.is_dir() || (kind.is_symlink() && entry.path().is_dir()))
            })
            .map(|entry| entry.file_name())
            .collect();
        self.directories.sort_unstable();
        self.clear_filter();
    }

    fn clear_filter(&mut self) {
        self.filtering = false;
        self.query = TextInput::new(String::new());
        self.update_visible();
    }

    fn update_visible(&mut self) {
        let query = self.query.value.to_lowercase();
        self.visible = self
            .directories
            .iter()
            .enumerate()
            .filter(|(_, name)| {
                (self.show_hidden || !name.as_encoded_bytes().starts_with(b"."))
                    && (query.is_empty() || name.to_string_lossy().to_lowercase().contains(&query))
            })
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
        if self.filtering {
            self.query.insert(text);
            self.update_visible();
        }
    }

    fn filter_key(&mut self, event: KeyEvent, shortcut: Option<Shortcut>) {
        match shortcut {
            Some(Shortcut::Enter) => self.filtering = false,
            Some(Shortcut::Escape) => self.clear_filter(),
            _ if !event
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                let previous = self.query.value.clone();
                self.query.key(event.code, shortcut);
                if self.query.value != previous {
                    self.update_visible();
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
    ) -> Option<Action> {
        let Some(Menu::BrowseFolders(browser)) = &mut self.menu else {
            return None;
        };
        if browser.filtering {
            browser.filter_key(event, shortcut);
            return None;
        }
        let plain = !event
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match (shortcut, event.code, plain) {
            (Some(Shortcut::Escape), _, _) if !browser.query.value.is_empty() => {
                browser.clear_filter()
            }
            (Some(Shortcut::Escape), _, _) => self.menu = None,
            (Some(Shortcut::Search), _, _) => browser.filtering = true,
            (Some(Shortcut::Enter | Shortcut::CursorRight), _, _)
            | (_, KeyCode::Char('l'), true) => {
                if let Some(path) = browser.selected_path() {
                    browser.open(&path);
                }
            }
            (Some(Shortcut::CursorLeft | Shortcut::DeleteBefore), _, _)
            | (_, KeyCode::Char('h'), true) => {
                if let Some(parent) = browser.directory.parent().map(Path::to_path_buf) {
                    browser.open(&parent);
                }
            }
            (_, KeyCode::Char('.'), true) => {
                browser.show_hidden = !browser.show_hidden;
                browser.update_visible();
            }
            (_, KeyCode::Char('~'), true) => browser.open(&self.home),
            (Some(Shortcut::Preview), _, _) | (_, KeyCode::Char(':'), true) => {
                let path = browser.directory.join("");
                self.menu = Some(Menu::Input(
                    InputKind::AddFolder,
                    TextInput::new(path.to_string_lossy().into_owned()),
                ));
            }
            (Some(Shortcut::Menu | Shortcut::Filter), _, _) | (_, KeyCode::Char('A'), true) => {
                let folder = if event.code == KeyCode::Char('A') {
                    browser.directory.clone()
                } else {
                    browser.selected_path()?
                };
                if folder.is_absolute() {
                    self.menu = None;
                    return Some(Action::AddFolder(folder));
                }
            }
            _ => browser.navigate(shortcut),
        }
        None
    }
}
