use crossterm::event::{KeyCode, KeyCode::*, KeyEvent, KeyModifiers};

use crate::i18n::{text, Language, Translation};

enum Binding {
    Plain(KeyCode),
    Ctrl(char),
    Double(char),
    Number,
}

use Binding::{Ctrl, Double, Number, Plain};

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
            Double(key) => event.modifiers.is_empty() && event.code == Char(*key),
            Number => {
                !event
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && matches!(event.code, Char('1'..='5'))
            }
        }
    }

    fn label(&self, language: Language) -> String {
        match self {
            Plain(Char(' ')) => text::SPACE_KEY.get(language).into(),
            Plain(Up) => "↑".into(),
            Plain(Down) => "↓".into(),
            Plain(Left) => "←".into(),
            Plain(Right) => "→".into(),
            Plain(code) => code.to_string(),
            Ctrl(key) => format!("Ctrl+{}", key.to_ascii_uppercase()),
            Double(key) => format!("{key}{key}"),
            Number => "1–5".into(),
        }
    }
}

macro_rules! shortcuts {
    ($($name:ident => [$($binding:expr),+] $description:expr;)*) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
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
    First => [Double('g')] text::KEY_FIRST;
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
    Filter => [Plain(Char('a'))] text::KEY_FILTER;
    Reload => [Plain(Char('r'))] text::KEY_RELOAD;
    Manage => [Plain(Char('m'))] text::KEY_MANAGE;
    Number => [Number] text::KEY_NUMBER;
    Cancel => [Plain(Char('0'))] text::KEY_CANCEL;
    Escape => [Plain(Esc)] text::KEY_ESCAPE;
    Focus => [Plain(F(12))] text::KEY_FOCUS;
    Narrow => [Plain(Char('<'))] text::KEY_NARROW;
    Widen => [Plain(Char('>'))] text::KEY_WIDEN;
    DeleteBefore => [Plain(Backspace)] text::KEY_BACKSPACE;
    DeleteAfter => [Plain(Delete)] text::KEY_DELETE;
    CursorLeft => [Plain(Left)] text::KEY_LEFT;
    CursorRight => [Plain(Right)] text::KEY_RIGHT;
    CursorStart => [Plain(Home)] text::KEY_HOME;
    CursorEnd => [Plain(End)] text::KEY_END;
    Help => [Plain(Char('?'))] text::KEY_HELP;
    Quit => [Plain(Char('q'))] text::KEY_QUIT;
}

impl Shortcut {
    pub(super) fn for_event(event: KeyEvent) -> Option<Self> {
        SHORTCUTS.iter().find_map(|(shortcut, keys, _)| {
            keys.iter()
                .any(|key| key.matches(event))
                .then_some(*shortcut)
        })
    }

    pub(super) fn label(self, language: Language) -> String {
        SHORTCUTS
            .iter()
            .find(|(shortcut, _, _)| *shortcut == self)
            .map(|(_, keys, _)| labels(keys, language))
            .unwrap_or_default()
    }

    pub(super) fn help_lines(language: Language) -> impl Iterator<Item = (String, &'static str)> {
        SHORTCUTS
            .iter()
            .map(move |(_, keys, description)| (labels(keys, language), description.get(language)))
    }
}

fn labels(keys: &[Binding], language: Language) -> String {
    keys.iter()
        .map(|key| key.label(language))
        .collect::<Vec<_>>()
        .join(" / ")
}
