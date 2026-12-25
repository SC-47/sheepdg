//! The page where every shortcut can be changed.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    style::Stylize,
    text::Line,
    widgets::{ListItem, ListState},
};

use super::{
    keys::{Binding, KeyChanges, Keymap, Problem, Shortcut},
    Action, App, Menu,
};
use crate::i18n::text;

/// Waits for the new key of one shortcut.
pub(super) struct Capture {
    shortcut: Shortcut,
    add: bool,
    /// The first letter, until Enter or the second letter of a sequence.
    first: Option<char>,
}

/// A key that another shortcut already has.
#[derive(Clone, Copy)]
pub(super) struct Conflict {
    shortcut: Shortcut,
    key: Binding,
    other: Shortcut,
    add: bool,
}

impl App {
    /// Uses the saved shortcuts, or the defaults with a warning if any of the
    /// saved ones is invalid or conflicts with another.
    pub fn with_keys(mut self, changes: &KeyChanges) -> Self {
        let (keys, rejected) = Keymap::load(changes);
        self.keys = keys;
        if !rejected.is_empty() {
            self.status(text::keys_rejected(rejected.join(", ")).get(self.language));
        }
        self
    }

    fn selected_shortcut(&self) -> Option<Shortcut> {
        Shortcut::editable().nth(self.view_selected)
    }

    pub(super) fn open_key_menu(&mut self) {
        self.menu = self.selected_shortcut().map(Menu::Key);
    }

    pub(super) fn capture_key(&mut self, shortcut: Shortcut, add: bool) {
        self.menu = None;
        self.status = None;
        self.capture = Some(Capture {
            shortcut,
            add,
            first: None,
        });
    }

    pub(super) fn captured_key(&mut self, event: KeyEvent) -> Option<Action> {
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
            _ => {
                self.status(text::KEY_UNSUPPORTED.get(self.language).into());
                self.capture = Some(capture);
                return None;
            }
        };
        let Capture { shortcut, add, .. } = capture;
        match self.keys.problem(shortcut, key) {
            None => return self.assign_key(shortcut, key, add),
            Some(Problem::Taken(other)) => {
                self.menu = Some(Menu::KeyConflict(Conflict {
                    shortcut,
                    key,
                    other,
                    add,
                }));
            }
            Some(problem) => {
                let message = if problem == Problem::Ambiguous {
                    text::KEY_AMBIGUOUS
                } else {
                    text::KEY_NEEDS_MODIFIER
                };
                self.capture_key(shortcut, add);
                self.status(message.get(self.language).into());
            }
        }
        None
    }

    fn assign_key(&mut self, shortcut: Shortcut, key: Binding, add: bool) -> Option<Action> {
        self.keys.assign(shortcut, key, add);
        self.save_keys()
    }

    fn save_keys(&mut self) -> Option<Action> {
        self.menu = None;
        self.status(text::KEYS_SAVED.get(self.language).into());
        Some(Action::SaveKeys(self.keys.changes()))
    }

    pub(super) fn key_menu(&mut self, shortcut: Shortcut, choice: char) -> Option<Action> {
        match choice {
            '1' => self.capture_key(shortcut, false),
            '2' => self.capture_key(shortcut, true),
            '3' => {
                // Another shortcut may use one of the default keys by now.
                let mut keys = self.keys.clone();
                keys.set(shortcut, Vec::new());
                let taken = shortcut.default_keys().into_iter().find_map(|key| {
                    match keys.problem(shortcut, key) {
                        Some(Problem::Taken(other)) => Some((key, other)),
                        _ => None,
                    }
                });
                if let Some((key, other)) = taken {
                    self.menu = Some(Menu::KeyConflict(Conflict {
                        shortcut,
                        key,
                        other,
                        add: false,
                    }));
                    return None;
                }
                self.keys.set(shortcut, shortcut.default_keys());
                return self.save_keys();
            }
            '4' => self.menu = Some(Menu::ResetKeys),
            _ => {}
        }
        None
    }

    pub(super) fn conflict_menu(&mut self, conflict: Conflict, choice: char) -> Option<Action> {
        match choice {
            '1' => self.capture_key(conflict.shortcut, conflict.add),
            '2' if self.keys.can_release(conflict.other, conflict.key) => {
                return self.assign_key(conflict.shortcut, conflict.key, conflict.add);
            }
            _ => {}
        }
        None
    }

    pub(super) fn reset_keys(&mut self) -> Option<Action> {
        self.keys = Keymap::default();
        self.save_keys()
    }

    pub(super) fn conflict_lines(&self, conflict: &Conflict) -> (String, Vec<Line<'static>>) {
        let language = self.language;
        let mut lines = vec![
            Line::from(conflict.other.description(language)).yellow(),
            Line::default(),
            Line::from(text::KEY_CHOOSE_ANOTHER.get(language)),
        ];
        if self.keys.can_release(conflict.other, conflict.key) {
            let left = self
                .keys
                .keys(conflict.other)
                .iter()
                .any(|key| !key.overlaps(conflict.key));
            lines.push(Line::from(
                if left {
                    text::KEY_TAKE_OVER
                } else {
                    text::KEY_TAKE_LAST
                }
                .get(language),
            ));
        }
        let key = conflict.key.label(language);
        (text::key_taken(key).get(language), lines)
    }

    pub(super) fn key_items(&self, state: &mut ListState) -> Vec<ListItem<'static>> {
        state.select(Some(self.view_selected));
        Shortcut::editable()
            .enumerate()
            .map(|(row, shortcut)| {
                let keys = match &self.capture {
                    Some(capture) if row == self.view_selected => match capture.first {
                        Some(first) => format!("{first}…"),
                        None => "…".into(),
                    },
                    _ => self.keys.label(shortcut, self.language),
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
                    shortcut.description(self.language)
                ));
                ListItem::new(if self.keys.keys(shortcut).is_empty() {
                    line.red()
                } else {
                    line
                })
            })
            .collect()
    }

    pub(super) fn key_page_hint(&self) -> &'static str {
        match &self.capture {
            Some(capture) if capture.first.is_some() => text::KEY_SECOND_HINT,
            Some(_) => text::KEY_CAPTURE_HINT,
            None => text::KEY_PAGE_HINT,
        }
        .get(self.language)
    }
}
