//! The page where every shortcut can be changed.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::{Position, Rect},
    style::Stylize,
    text::Line,
    widgets::ListItem,
    Frame,
};

use super::{
    keys::{Binding, Keymap, Problem, Shortcut},
    menu::Menu,
    page::Page,
    Action, App,
};
use crate::i18n::text;

/// Waits for the new key of one shortcut.
pub(super) struct Capture {
    shortcut: Shortcut,
    add: bool,
    /// The first letter, until Enter or the second letter of a sequence.
    first: Option<char>,
}

/// The page itself.
pub(super) struct Keys;

impl Page for Keys {
    fn len(&self, _: &App) -> usize {
        Shortcut::all().count()
    }

    fn raw_key(&self, app: &mut App, event: KeyEvent) -> Option<Option<Action>> {
        if app.capture.is_some() {
            return Some(app.captured_key(event));
        }
        // Works whatever the shortcuts are, so it can always repair them.
        if app.menu.is_none() && event.code == KeyCode::Char('R') {
            return Some(app.open_menu(reset_menu()));
        }
        None
    }

    fn key(&self, app: &mut App, shortcut: Shortcut, _: KeyCode) -> Option<Action> {
        if !matches!(shortcut, Shortcut::Enter | Shortcut::Menu) {
            return app.page_key(shortcut);
        }
        let selected = Shortcut::all().nth(app.page_row())?;
        if selected.fixed() {
            app.status(text::KEY_FIXED.get().into());
            return None;
        }
        app.open_menu(key_menu(selected))
    }

    fn click(&self, app: &mut App, point: Position) {
        if app.capture.is_none() {
            app.click_row(point, self.len(app));
        }
    }

    fn hint(&self, app: &App) -> &'static str {
        match &app.capture {
            Some(capture) if capture.first.is_some() => text::KEY_SECOND_HINT,
            Some(_) => text::KEY_CAPTURE_HINT,
            None => text::KEY_PAGE_HINT,
        }
        .get()
    }

    fn draw(&self, app: &mut App, frame: &mut Frame<'_>, area: Rect) {
        let items = app.key_items();
        app.draw_page_list(frame, area, text::KEYS_TITLE, items, "");
    }
}

fn key_menu(shortcut: Shortcut) -> Menu {
    Menu::new(text::KEY_MENU_TITLE)
        .about(shortcut.description())
        .option(text::KEY_REPLACE.get(), move |app| {
            app.capture_key(shortcut, false)
        })
        .option(text::KEY_ADD.get(), move |app| {
            app.capture_key(shortcut, true)
        })
        .option(text::KEY_RESTORE.get(), move |app| {
            app.use_keys(shortcut, shortcut.default_keys(), false)
        })
        .option(text::RESET_KEYS.get().trim(), |app| {
            app.open_menu(reset_menu())
        })
}

fn reset_menu() -> Menu {
    Menu::new(text::RESET_KEYS)
        .about(text::RESET_KEYS_NOTE.get())
        .option(text::RESET_KEYS_CONFIRM.get(), |app| {
            app.keys = Keymap::default();
            app.save_keys()
        })
}

impl App {
    fn capture_key(&mut self, shortcut: Shortcut, add: bool) -> Option<Action> {
        self.status = None;
        self.capture = Some(Capture {
            shortcut,
            add,
            first: None,
        });
        None
    }

    fn captured_key(&mut self, event: KeyEvent) -> Option<Action> {
        let mut capture = self.capture.take()?;
        self.status = None;
        let key = match (capture.first, event.code, Binding::from_event(event)) {
            (_, KeyCode::Esc, _) => return None,
            (Some(first), KeyCode::Enter, _) => Binding::Plain(KeyCode::Char(first)),
            (Some(first), _, Some(Binding::Plain(KeyCode::Char(second)))) => {
                Binding::Sequence(first, second)
            }
            (None, _, Some(Binding::Plain(KeyCode::Char(first)))) if first != ' ' => {
                capture.first = Some(first);
                self.capture = Some(capture);
                return None;
            }
            (None, _, Some(key)) => key,
            _ => Binding::Number,
        };
        // Such as Ctrl with an arrow, or `F` and `1`, which would be saved as F1.
        if !key.can_be_saved() {
            capture.first = None;
            self.status(text::KEY_UNSUPPORTED.get().into());
            self.capture = Some(capture);
            return None;
        }
        let Capture { shortcut, add, .. } = capture;
        if let Some(problem) = shortcut.problem(key) {
            let message = match problem {
                Problem::Ambiguous => text::KEY_AMBIGUOUS,
                Problem::NeedsModifier => text::KEY_NEEDS_MODIFIER,
            };
            self.capture_key(shortcut, add);
            self.status(message.get().into());
            return None;
        }
        let mut keys = if add {
            self.keys.keys(shortcut).to_vec()
        } else {
            Vec::new()
        };
        if !keys.contains(&key) {
            keys.push(key);
        }
        self.use_keys(shortcut, keys, add)
    }

    /// Saves the keys, or asks first if other shortcuts would lose theirs.
    fn use_keys(&mut self, shortcut: Shortcut, keys: Vec<Binding>, add: bool) -> Option<Action> {
        let others = self.keys.users(shortcut, &keys);
        if others.is_empty() {
            self.keys.assign(shortcut, keys);
            return self.save_keys();
        }
        let enter = self.keys.enter_name();
        let names: Vec<_> = keys.iter().map(|key| key.label(enter)).collect();
        let mut menu =
            Menu::new(text::KEY_CONFLICT).about(&text::key_taken(names.join(" / ")).get());
        for other in &others {
            menu = menu.line(Line::from(other.description()).yellow());
        }
        menu = menu
            .line("")
            .option(text::KEY_CHOOSE_ANOTHER.get(), move |app| {
                app.capture_key(shortcut, add)
            });
        if others
            .iter()
            .all(|other| self.keys.can_release(*other, &keys))
        {
            let keep = others
                .iter()
                .all(|other| self.keys.keeps_a_key(*other, &keys));
            let label = if keep {
                text::KEY_TAKE_OVER
            } else {
                text::KEY_TAKE_LAST
            };
            menu = menu.option(label.get(), move |app| {
                app.keys.assign(shortcut, keys);
                app.save_keys()
            });
        }
        self.open_menu(menu)
    }

    fn save_keys(&mut self) -> Option<Action> {
        self.status(text::KEYS_SAVED.get().into());
        Some(Action::SaveKeys(self.keys.changes()))
    }

    fn key_items(&self) -> Vec<ListItem<'static>> {
        let selected = self.page_row();
        Shortcut::all()
            .enumerate()
            .map(|(row, shortcut)| {
                let keys = match &self.capture {
                    Some(capture) if row == selected => match capture.first {
                        Some(first) => format!("{first}…"),
                        None => "…".into(),
                    },
                    _ => self.keys.label(shortcut),
                };
                let changed = if self.keys.changed(shortcut) {
                    "* "
                } else {
                    "  "
                };
                let width = Line::from(keys.as_str()).width();
                let line = Line::from(format!(
                    "{changed}{keys}{}  {}",
                    " ".repeat(14_usize.saturating_sub(width)),
                    shortcut.description()
                ));
                ListItem::new(if shortcut.fixed() {
                    line.dark_gray()
                } else if self.keys.keys(shortcut).is_empty() {
                    line.red()
                } else {
                    line
                })
            })
            .collect()
    }
}
