//! The pages that take the place of the conversations, and what they share.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::{Position, Rect},
    widgets::{Block, ListItem, ListState},
    Frame,
};

use super::{key_editor::Keys, keys::Shortcut, screen, Action, App, FolderAction};
use crate::i18n::{text, Translation};

/// A page has a file, and a line that opens it. What it remembers is in `App`.
pub(super) trait Page {
    /// The rows that the cursor can be on.
    fn len(&self, _: &App) -> usize {
        0
    }

    /// Handles a key before any shortcut. `None` leaves it to the shortcuts.
    fn raw_key(&self, _: &mut App, _: KeyEvent) -> Option<Option<Action>> {
        None
    }

    /// Handles a key that did not move the cursor.
    fn key(&self, app: &mut App, shortcut: Shortcut, key: KeyCode) -> Option<Action>;

    fn click(&self, app: &mut App, point: Position) {
        app.click_row(point, self.len(app));
    }

    fn hint(&self, _: &App) -> &'static str {
        text::VIEW_HINT.get()
    }

    fn draw(&self, app: &mut App, frame: &mut Frame<'_>, area: Rect);
}

impl App {
    pub(super) fn open_page(&mut self, page: &'static dyn Page) {
        self.page = Some(page);
        self.page_list = ListState::default();
    }

    /// The row of the page that the cursor is on.
    pub(super) fn page_row(&self) -> usize {
        self.page_list.selected().unwrap_or(0)
    }

    pub(super) fn click_row(&mut self, point: Position, length: usize) {
        if self.page_area.contains(point) {
            let row = self.page_list.offset() + usize::from(point.y - self.page_area.y);
            if row < length {
                self.page_list.select(Some(row));
            }
        }
    }

    /// What the keys do on every page that does not use them itself.
    pub(super) fn page_key(&mut self, shortcut: Shortcut) -> Option<Action> {
        match shortcut {
            Shortcut::Escape | Shortcut::Cancel => self.page = None,
            Shortcut::Keys => self.open_page(&Keys),
            Shortcut::Reload => return Some(Action::Refresh),
            _ => {}
        }
        None
    }

    pub(super) fn draw_page_list(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        title: Translation<&'static str>,
        items: Vec<ListItem<'_>>,
        empty: &str,
    ) {
        self.page_area = Block::bordered().inner(area);
        self.page_height = usize::from(self.page_area.height);
        let last = items.len().checked_sub(1);
        let selected = last.map(|last| self.page_row().min(last));
        self.page_list.select(selected);
        let block = self.pane_block(title.get(), false);
        screen::draw_list(frame, area, block, &mut self.page_list, items, empty);
    }
}

pub(super) struct HiddenFolders;

impl Page for HiddenFolders {
    fn len(&self, app: &App) -> usize {
        app.catalog.hidden_folders().count()
    }

    fn key(&self, app: &mut App, shortcut: Shortcut, _: KeyCode) -> Option<Action> {
        if shortcut != Shortcut::Enter {
            return app.page_key(shortcut);
        }
        let folder = app.catalog.hidden_folders().nth(app.page_row())?;
        Some(Action::Folder(folder.to_owned(), FolderAction::Unhide))
    }

    fn draw(&self, app: &mut App, frame: &mut Frame<'_>, area: Rect) {
        let folders = app.catalog.hidden_folders();
        let items = folders
            .map(|folder| ListItem::new(app.folder_name(folder)))
            .collect();
        let empty = text::NO_HIDDEN_FOLDERS.get();
        app.draw_page_list(frame, area, text::HIDDEN_FOLDERS, items, empty);
    }
}

pub(super) struct Trash;

impl Page for Trash {
    fn len(&self, app: &App) -> usize {
        app.catalog.trash().len()
    }

    fn key(&self, app: &mut App, shortcut: Shortcut, _: KeyCode) -> Option<Action> {
        if shortcut != Shortcut::Enter {
            return app.page_key(shortcut);
        }
        let row = app.catalog.trash().into_iter().nth(app.page_row())?;
        let title = row.title.unwrap_or(&row.key.id).to_owned();
        let menu = App::trashed_menu(row.key, &title, row.running, row.restore_only);
        app.open_menu(menu)
    }

    fn draw(&self, app: &mut App, frame: &mut Frame<'_>, area: Rect) {
        let rows = app.catalog.trash().into_iter();
        let items = rows
            .map(|row| {
                let date = screen::local_date(row.deleted_at, "%Y-%m-%d");
                let date = date.unwrap_or_else(|| text::UNKNOWN_DATE.get().into());
                let title = row.title.unwrap_or(&row.key.id);
                let title = title.lines().next().unwrap_or_default();
                ListItem::new(format!("{date} [{}] {title}", row.key.agent.name()))
            })
            .collect();
        app.draw_page_list(frame, area, text::TRASH, items, text::EMPTY_TRASH.get());
    }
}
