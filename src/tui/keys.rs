use std::collections::BTreeMap;

use crossterm::event::{KeyCode, KeyCode::*, KeyEvent, KeyModifiers};

use crate::i18n::{text, Language, Translation};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Binding {
    Plain(KeyCode),
    Ctrl(char),
    Sequence(char, char),
    Number,
}

use Binding::{Ctrl, Number, Plain, Sequence};

impl Binding {
    fn matches(&self, event: KeyEvent) -> bool {
        match self {
            Plain(F(12)) => event.code == F(12) && event.modifiers.is_empty(),
            Plain(code) => {
                event.code == *code
                    && !event
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            }
            Ctrl(key) => event.modifiers == KeyModifiers::CONTROL && event.code == Char(*key),
            Sequence(..) => false,
            Number => {
                !event
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && matches!(event.code, Char('1'..='6'))
            }
        }
    }

    pub(super) fn label(&self, language: Language) -> String {
        match self {
            Plain(Char(' ')) => text::SPACE_KEY.get(language).into(),
            Plain(Up) => "↑".into(),
            Plain(Down) => "↓".into(),
            Plain(Left) => "←".into(),
            Plain(Right) => "→".into(),
            Plain(code) => code.to_string(),
            Ctrl(key) => format!("Ctrl+{}", key.to_ascii_uppercase()),
            Sequence(first, second) => format!("{first}{second}"),
            Number => "1–6".into(),
        }
    }
}

macro_rules! shortcuts {
    ($($name:ident => [$($binding:expr),+] $description:expr;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(super) enum Shortcut {
            $($name,)*
        }

        const SHORTCUTS: &[(Shortcut, &[Binding], Translation<&str>)] = &[
            $((Shortcut::$name, &[$($binding),+], $description),)*
        ];
    };
}

shortcuts! {
    Up => [Plain(Up), Plain(Char('k'))] text::KEY_UP;
    Down => [Plain(Down), Plain(Char('j'))] text::KEY_DOWN;
    First => [Sequence('g', 'g')] text::KEY_FIRST;
    Last => [Plain(Char('G'))] text::KEY_LAST;
    HalfDown => [Ctrl('d')] text::KEY_HALF_DOWN;
    HalfUp => [Ctrl('u')] text::KEY_HALF_UP;
    ScrollDown => [Ctrl('e'), Plain(Char(']'))] text::KEY_SCROLL_DOWN;
    ScrollUp => [Ctrl('y'), Plain(Char('['))] text::KEY_SCROLL_UP;
    Next => [Plain(Char('n'))] text::KEY_NEXT;
    Previous => [Plain(Char('N'))] text::KEY_PREVIOUS;
    Enter => [Plain(Enter)] text::KEY_ENTER;
    Menu => [Plain(Char(' '))] text::KEY_MENU;
    Open => [Plain(Char('o'))] text::KEY_OPEN;
    New => [Plain(Char('c'))] text::KEY_NEW;
    Preview => [Plain(Char('p'))] text::KEY_PREVIEW;
    Search => [Plain(Char('/'))] text::KEY_SEARCH;
    FullText => [Plain(Char('f'))] text::KEY_FULL_TEXT;
    Regex => [Ctrl('r')] text::KEY_REGEX;
    Describe => [Ctrl('g')] text::KEY_DESCRIBE;
    Language => [Ctrl('l')] text::KEY_LANGUAGE;
    Reload => [Plain(Char('r'))] text::KEY_RELOAD;
    Schedules => [Sequence('g', 's')] text::KEY_SCHEDULES;
    Usage => [Sequence('g', 'u')] text::KEY_USAGE;
    Keys => [Sequence('g', ',')] text::KEY_KEYS;
    DeleteSchedule => [Sequence('d', 'd')] text::KEY_DELETE_SCHEDULE;
    Manage => [Plain(Char('m'))] text::KEY_MANAGE;
    Number => [Number] text::KEY_NUMBER;
    Cancel => [Plain(Char('0'))] text::KEY_CANCEL;
    Escape => [Plain(Esc)] text::KEY_ESCAPE;
    Focus => [Plain(F(12))] text::KEY_FOCUS;
    Narrow => [Plain(Char('<'))] text::KEY_NARROW;
    Widen => [Plain(Char('>'))] text::KEY_WIDEN;
    DeleteBefore => [Plain(Backspace)] text::KEY_BACKSPACE;
    DeleteAfter => [Plain(Delete)] text::KEY_DELETE;
    Collapse => [Plain(Char('h'))] text::KEY_COLLAPSE;
    Expand => [Plain(Char('l'))] text::KEY_EXPAND;
    CursorLeft => [Plain(Left)] text::KEY_LEFT;
    CursorRight => [Plain(Right)] text::KEY_RIGHT;
    CursorStart => [Plain(Home)] text::KEY_HOME;
    CursorEnd => [Plain(End)] text::KEY_END;
    Help => [Plain(Char('?'))] text::KEY_HELP;
    Quit => [Plain(Char('q'))] text::KEY_QUIT;
}

/// Keys that menus, text prompts, or the way out depend on.
const FIXED: &[Shortcut] = &[
    Shortcut::Enter,
    Shortcut::Number,
    Shortcut::Cancel,
    Shortcut::Escape,
    Shortcut::DeleteBefore,
    Shortcut::DeleteAfter,
    Shortcut::CursorLeft,
    Shortcut::CursorRight,
    Shortcut::CursorStart,
    Shortcut::CursorEnd,
];

/// Shortcuts that also work while text is typed, so a letter cannot be used.
const WHILE_TYPING: &[Shortcut] = &[Shortcut::Focus, Shortcut::Regex, Shortcut::Describe];

/// The shortcuts a user changed, by name, as stored under `[keys]`.
pub type KeyChanges = BTreeMap<String, Vec<String>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Problem {
    /// The key already belongs to this shortcut.
    Taken(Shortcut),
    /// The terminal reports this key as another one.
    Ambiguous,
    NeedsModifier,
}

/// The keys in effect: the defaults with the user's changes.
#[derive(Clone)]
pub(super) struct Keymap(Vec<(Shortcut, Vec<Binding>)>);

impl Default for Keymap {
    fn default() -> Self {
        Self(
            SHORTCUTS
                .iter()
                .map(|(shortcut, keys, _)| (*shortcut, keys.to_vec()))
                .collect(),
        )
    }
}

impl Keymap {
    /// Applies saved changes. Returns the names that could not be used; if
    /// there are any, every key keeps its default so none is unreachable.
    pub(super) fn load(changes: &KeyChanges) -> (Self, Vec<String>) {
        let mut map = Self::default();
        let mut rejected = Vec::new();
        for (name, keys) in changes {
            let shortcut = Shortcut::editable().find(|shortcut| shortcut.name() == *name);
            let keys: Option<Vec<_>> = keys.iter().map(|key| Binding::parse(key)).collect();
            match (shortcut, keys) {
                (Some(shortcut), Some(keys)) => map.set(shortcut, keys),
                _ => rejected.push(name.clone()),
            }
        }
        for name in changes.keys() {
            let shortcut = Shortcut::editable().find(|shortcut| shortcut.name() == *name);
            if let Some(shortcut) = shortcut {
                if map
                    .keys(shortcut)
                    .iter()
                    .any(|key| map.problem(shortcut, *key).is_some())
                    || (shortcut == Shortcut::Quit && map.keys(shortcut).is_empty())
                {
                    rejected.push(name.clone());
                }
            }
        }
        if rejected.is_empty() {
            (map, rejected)
        } else {
            (Self::default(), rejected)
        }
    }

    pub(super) fn changes(&self) -> KeyChanges {
        Shortcut::editable()
            .filter(|shortcut| self.changed(*shortcut))
            .map(|shortcut| {
                let keys = self
                    .keys(shortcut)
                    .iter()
                    .map(|key| key.to_config())
                    .collect();
                (shortcut.name(), keys)
            })
            .collect()
    }

    pub(super) fn keys(&self, shortcut: Shortcut) -> &[Binding] {
        self.0
            .iter()
            .find(|(other, _)| *other == shortcut)
            .map_or(&[], |(_, keys)| keys)
    }

    pub(super) fn changed(&self, shortcut: Shortcut) -> bool {
        self.keys(shortcut) != shortcut.defaults()
    }

    pub(super) fn set(&mut self, shortcut: Shortcut, keys: Vec<Binding>) {
        if let Some((_, old)) = self.0.iter_mut().find(|(other, _)| *other == shortcut) {
            *old = keys;
        }
    }

    pub(super) fn problem(&self, shortcut: Shortcut, key: Binding) -> Option<Problem> {
        if matches!(key, Ctrl('h' | 'i' | 'j' | 'm' | '[')) {
            return Some(Problem::Ambiguous);
        }
        if WHILE_TYPING.contains(&shortcut) && !matches!(key, Ctrl(_) | Plain(F(_))) {
            return Some(Problem::NeedsModifier);
        }
        self.0
            .iter()
            .filter(|(other, _)| *other != shortcut)
            .find(|(_, keys)| keys.iter().any(|other| other.overlaps(key)))
            .map(|(other, _)| Problem::Taken(*other))
    }

    /// Gives a key to `shortcut`, taking it from any other that has it.
    pub(super) fn assign(&mut self, shortcut: Shortcut, key: Binding, add: bool) {
        for (other, keys) in &mut self.0 {
            if *other != shortcut {
                keys.retain(|other| !other.overlaps(key));
            }
        }
        let mut keys = if add {
            self.keys(shortcut).to_vec()
        } else {
            Vec::new()
        };
        keys.retain(|other| !other.overlaps(key));
        keys.push(key);
        self.set(shortcut, keys);
    }

    /// Whether `shortcut` can lose this key to another one.
    pub(super) fn can_release(&self, shortcut: Shortcut, key: Binding) -> bool {
        !FIXED.contains(&shortcut)
            && (shortcut != Shortcut::Quit
                || self.keys(shortcut).iter().any(|other| !other.overlaps(key)))
    }

    pub(super) fn for_event(&self, event: KeyEvent) -> Option<Shortcut> {
        self.0.iter().find_map(|(shortcut, keys)| {
            keys.iter()
                .any(|key| key.matches(event))
                .then_some(*shortcut)
        })
    }

    pub(super) fn for_sequence(
        &self,
        event: KeyEvent,
        pending: &mut Option<char>,
        disabled: &[Shortcut],
    ) -> Option<Shortcut> {
        let previous = pending.take();
        let Char(key) = event.code else { return None };
        if event
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return None;
        }
        let mut starts_sequence = false;
        for (shortcut, bindings) in &self.0 {
            if disabled.contains(shortcut) {
                continue;
            }
            for binding in bindings {
                if let &Sequence(first, second) = binding {
                    if previous == Some(first) && key == second {
                        return Some(*shortcut);
                    }
                    starts_sequence |= key == first;
                }
            }
        }
        *pending = starts_sequence.then_some(key);
        None
    }

    pub(super) fn label(&self, shortcut: Shortcut, language: Language) -> String {
        labels(self.keys(shortcut), language)
    }

    /// Replaces a default key named in a hint with the one in effect.
    pub(super) fn hint(&self, key: &str, language: Language) -> String {
        let current = |key: &str| {
            let (shortcut, position) = SHORTCUTS.iter().find_map(|(shortcut, keys, _)| {
                let position = keys.iter().position(|default| {
                    let label = default.label(language);
                    label.eq_ignore_ascii_case(key) && (key.len() > 1 || label == key)
                })?;
                Some((*shortcut, position))
            })?;
            if !self.changed(shortcut) {
                return None;
            }
            let keys = self.keys(shortcut);
            Some(
                keys.get(position)
                    .or(keys.first())
                    .map_or_else(|| "—".into(), |key| key.label(language)),
            )
        };
        match key {
            "< >" | "↑↓" => {
                let mut ends = key.chars().filter(|c| *c != ' ').map(String::from);
                let (first, second) = (ends.next().unwrap_or_default(), ends.next());
                let second = second.unwrap_or_default();
                if current(&first).is_none() && current(&second).is_none() {
                    return key.into();
                }
                format!(
                    "{}/{}",
                    current(&first).unwrap_or(first),
                    current(&second).unwrap_or(second)
                )
            }
            _ if key.chars().count() == 1 => current(key).unwrap_or_else(|| key.into()),
            _ => key
                .split_inclusive(['/', '／'])
                .map(|part| {
                    let name = part.trim_end_matches(['/', '／']);
                    let separator = &part[name.len()..];
                    current(name).unwrap_or_else(|| name.into()) + separator
                })
                .collect(),
        }
    }

    pub(super) fn help_lines(
        &self,
        language: Language,
    ) -> impl Iterator<Item = (String, &'static str)> + '_ {
        self.0
            .iter()
            .map(move |(shortcut, keys)| (labels(keys, language), shortcut.description(language)))
    }
}

impl Shortcut {
    /// Shortcuts that open a page from the main list.
    pub(super) const PAGES: &'static [Self] = &[Self::Schedules, Self::Usage, Self::Keys];
    /// Shortcuts whose sequences do nothing outside the list they belong to.
    pub(super) const LIST_ONLY: &'static [Self] = &[
        Self::Schedules,
        Self::Usage,
        Self::Keys,
        Self::DeleteSchedule,
    ];

    /// Every shortcut that can be changed, in the order of the help page.
    pub(super) fn editable() -> impl Iterator<Item = Self> {
        SHORTCUTS
            .iter()
            .map(|(shortcut, ..)| *shortcut)
            .filter(|shortcut| !FIXED.contains(shortcut))
    }

    fn defaults(self) -> &'static [Binding] {
        SHORTCUTS
            .iter()
            .find(|(shortcut, ..)| *shortcut == self)
            .map_or(&[], |(_, keys, _)| keys)
    }

    pub(super) fn default_keys(self) -> Vec<Binding> {
        self.defaults().to_vec()
    }

    /// The name in `config.toml`, such as `full_text`.
    pub(super) fn name(self) -> String {
        let mut name = String::new();
        for letter in format!("{self:?}").chars() {
            if letter.is_ascii_uppercase() && !name.is_empty() {
                name.push('_');
            }
            name.push(letter.to_ascii_lowercase());
        }
        name
    }

    pub(super) fn description(self, language: Language) -> &'static str {
        SHORTCUTS
            .iter()
            .find(|(shortcut, ..)| *shortcut == self)
            .map_or("", |(_, _, description)| description.get(language))
    }
}

fn labels(keys: &[Binding], language: Language) -> String {
    if keys.is_empty() {
        return "—".into();
    }
    keys.iter()
        .map(|key| key.label(language))
        .collect::<Vec<_>>()
        .join(" / ")
}

const NAMED: &[(&str, KeyCode)] = &[
    ("space", Char(' ')),
    ("tab", Tab),
    ("shift+tab", BackTab),
    ("up", Up),
    ("down", Down),
    ("pageup", PageUp),
    ("pagedown", PageDown),
    ("insert", Insert),
];

impl Binding {
    /// The key as pressed, or `None` for one that cannot be a shortcut.
    pub(super) fn from_event(event: KeyEvent) -> Option<Self> {
        if event.modifiers.contains(KeyModifiers::ALT) {
            return None;
        }
        let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
        match event.code {
            Char(key) if ctrl => Some(Ctrl(key.to_ascii_lowercase())),
            _ if ctrl => None,
            code @ (Char(_) | F(_)) => Some(Plain(code)),
            code => NAMED
                .iter()
                .any(|(_, named)| *named == code)
                .then_some(Plain(code)),
        }
    }

    /// Reads `/`, `space`, `f5`, `ctrl+r`, or a sequence such as `gs`.
    fn parse(text: &str) -> Option<Self> {
        let lower = text.to_ascii_lowercase();
        if let Some((_, code)) = NAMED.iter().find(|(name, _)| *name == lower) {
            return Some(Plain(*code));
        }
        if let Some(key) = lower.strip_prefix("ctrl+") {
            let mut letters = key.chars();
            return letters
                .next()
                .filter(|_| letters.next().is_none())
                .map(Ctrl);
        }
        if let Some(number) = lower.strip_prefix('f').and_then(|n| n.parse().ok()) {
            return (1..=12).contains(&number).then_some(Plain(F(number)));
        }
        let mut letters = text.chars();
        match (letters.next()?, letters.next(), letters.next()) {
            (key, None, _) => Some(Plain(Char(key))),
            (first, Some(second), None) => Some(Sequence(first, second)),
            _ => None,
        }
    }

    fn to_config(self) -> String {
        match self {
            Plain(code) => NAMED
                .iter()
                .find(|(_, named)| *named == code)
                .map_or_else(|| code.to_string(), |(name, _)| (*name).into()),
            Ctrl(key) => format!("ctrl+{key}"),
            Sequence(first, second) => format!("{first}{second}"),
            Number => String::new(),
        }
    }

    /// Whether both keys cannot be told apart. A letter that starts a sequence
    /// waits for the second one, so it cannot also work alone.
    pub(super) fn overlaps(self, other: Self) -> bool {
        match (self, other) {
            (Plain(Char(key)), Sequence(first, _)) | (Sequence(first, _), Plain(Char(key))) => {
                key == first
            }
            (Number, Plain(Char('1'..='6')) | Sequence('1'..='6', _))
            | (Plain(Char('1'..='6')) | Sequence('1'..='6', _), Number) => true,
            _ => self == other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_have_no_conflicts_and_survive_the_config_format() {
        let map = Keymap::default();
        for shortcut in Shortcut::editable() {
            for key in map.keys(shortcut) {
                assert_eq!(map.problem(shortcut, *key), None, "{shortcut:?} {key:?}");
                assert_eq!(Binding::parse(&key.to_config()), Some(*key));
            }
        }
        assert!(map.changes().is_empty());
    }

    #[test]
    fn conflicting_or_unknown_saved_keys_fall_back_to_the_defaults() {
        let changes = |rows: &[(&str, &str)]| -> KeyChanges {
            rows.iter()
                .map(|(name, key)| ((*name).into(), vec![(*key).into()]))
                .collect()
        };
        for bad in [
            ("search", "f"),
            ("search", "g"),
            ("search", "ctrl+m"),
            ("search", "3"),
            ("focus", "x"),
            ("search", "abc"),
            ("nothing", "x"),
            ("escape", "x"),
        ] {
            let (map, rejected) = Keymap::load(&changes(&[bad]));
            assert_eq!(rejected, [bad.0], "{bad:?}");
            assert!(map.changes().is_empty());
        }
        // Swapping two keys is not a conflict.
        let swap = changes(&[("search", "f"), ("full_text", "/")]);
        let (map, rejected) = Keymap::load(&swap);
        assert!(rejected.is_empty());
        assert_eq!(map.changes(), swap);
        assert_eq!(map.hint("/", Language::English), "f");
        assert_eq!(map.hint("gg/G", Language::English), "gg/G");
    }
}
