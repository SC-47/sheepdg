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

/// New keys that other shortcuts already have.
#[derive(Clone)]
pub(super) struct Conflict {
    shortcut: Shortcut,
    keys: Vec<Binding>,
    others: Vec<Shortcut>,
    add: bool,
}

impl App {
    /// Uses the saved shortcuts, with a warning for those that are invalid or
    /// conflict with another.
    pub fn with_keys(mut self, changes: &KeyChanges) -> Self {
        let (keys, rejected) = Keymap::load(changes);
        self.keys = keys;
        if !rejected.is_empty() {
            self.status(text::keys_rejected(rejected.join(", ")).get(self.language));
        }
        self
    }

    fn selected_shortcut(&self) -> Option<Shortcut> {
        Shortcut::all().nth(self.view_selected)
    }

    pub(super) fn open_key_menu(&mut self) {
        match self.selected_shortcut() {
            Some(shortcut) if shortcut.fixed() => {
                self.status(text::KEY_FIXED.get(self.language).into());
            }
            shortcut => self.menu = shortcut.map(Menu::Key),
        }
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
            _ => Binding::Number,
        };
        // Such as Ctrl with an arrow, or `F` and `1`, which would be saved as F1.
        if !key.can_be_saved() {
            capture.first = None;
            self.status(text::KEY_UNSUPPORTED.get(self.language).into());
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
            self.status(message.get(self.language).into());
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
        self.menu = Some(Menu::KeyConflict(Conflict {
            shortcut,
            keys,
            others,
            add,
        }));
        None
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
            '3' => return self.use_keys(shortcut, shortcut.default_keys(), false),
            '4' => self.menu = Some(Menu::ResetKeys),
            _ => {}
        }
        None
    }

    fn can_take_over(&self, conflict: &Conflict) -> bool {
        let mut others = conflict.others.iter();
        others.all(|other| self.keys.can_release(*other, &conflict.keys))
    }

    pub(super) fn conflict_menu(&mut self, conflict: Conflict, choice: char) -> Option<Action> {
        match choice {
            '1' => self.capture_key(conflict.shortcut, conflict.add),
            '2' if self.can_take_over(&conflict) => {
                self.keys.assign(conflict.shortcut, conflict.keys);
                return self.save_keys();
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
        let mut lines: Vec<_> = conflict
            .others
            .iter()
            .map(|other| Line::from(other.description(language)).yellow())
            .collect();
        lines.push(Line::default());
        lines.push(Line::from(text::KEY_CHOOSE_ANOTHER.get(language)));
        if self.can_take_over(conflict) {
            let mut others = conflict.others.iter();
            let keep = others.all(|other| self.keys.keeps_a_key(*other, &conflict.keys));
            lines.push(Line::from(
                if keep {
                    text::KEY_TAKE_OVER
                } else {
                    text::KEY_TAKE_LAST
                }
                .get(language),
            ));
        }
        let keys: Vec<_> = conflict
            .keys
            .iter()
            .map(|key| key.label(language))
            .collect();
        (text::key_taken(keys.join(" / ")).get(language), lines)
    }

    pub(super) fn key_items(&self, state: &mut ListState) -> Vec<ListItem<'static>> {
        state.select(Some(self.view_selected));
        Shortcut::all()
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

    pub(super) fn key_page_hint(&self) -> &'static str {
        match &self.capture {
            Some(capture) if capture.first.is_some() => text::KEY_SECOND_HINT,
            Some(_) => text::KEY_CAPTURE_HINT,
            None => text::KEY_PAGE_HINT,
        }
        .get(self.language)
    }
}
