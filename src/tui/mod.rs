use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{layout::Rect, widgets::ListState, Frame};

use crate::i18n::{text, Language};
use crate::schedules::{Schedule, ScheduleChange, ScheduleKey};
use crate::search::Matcher;
use crate::{Agent, Catalog, HcTerminal, ListedConversation, OpenedTerminal, SessionKey};
use browser::FolderBrowser;
use description::Description;
pub use keys::KeyChanges;
use keys::{Keymap, Shortcut};

mod browser;
mod description;
mod input;
mod key_editor;
mod keys;
pub mod launch;
mod links;
mod live;
mod screen;
mod usage;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Program {
    Claude,
    ClaudeReset,
    Codex,
    IncognitoClaude,
    IncognitoCodex,
    Bash,
}

impl Program {
    const ALL: [Self; 5] = [
        Self::Claude,
        Self::Codex,
        Self::IncognitoClaude,
        Self::IncognitoCodex,
        Self::Bash,
    ];

    pub fn incognito(self) -> bool {
        matches!(self, Self::IncognitoClaude | Self::IncognitoCodex)
    }

    fn label(self, language: Language) -> &'static str {
        match self {
            Self::Claude => text::CLAUDE.get(language),
            Self::ClaudeReset => text::CLAUDE_RESET_TITLE.get(language).trim(),
            Self::Codex => text::CODEX.get(language),
            Self::IncognitoClaude => text::INCOGNITO_CLAUDE.get(language),
            Self::IncognitoCodex => text::INCOGNITO_CODEX.get(language),
            Self::Bash => text::BASH.get(language),
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum Action {
    Launch(LaunchTarget),
    CloseShell(String),
    Rename(SessionKey, String),
    AddFolder(PathBuf),
    Folder(PathBuf, FolderAction),
    Trash(SessionKey, bool),
    Restore(SessionKey),
    Purge(SessionKey, bool),
    SaveWidth(u16),
    SaveLanguage(Language),
    Index,
    Describe(String),
    OpenLink(String),
    Refresh,
    RefreshSchedules,
    RefreshUsage,
    ResetUsage,
    /// Whether to show what is used instead of what is left.
    SaveUsageMode(bool),
    SaveKeys(KeyChanges),
    SaveKeepAwake(bool),
    /// Closes these idle terminals. Their conversations can be resumed.
    CloseIdle(Vec<String>),
    ChangeSchedule(ScheduleKey, ScheduleChange),
    SetScheduleTime(ScheduleKey, String),
    ScheduleLog(ScheduleKey),
    Quit,
}

#[derive(Debug, Eq, PartialEq)]
pub enum LaunchTarget {
    Open(SessionKey),
    New(PathBuf, Program),
}

#[derive(Debug, Eq, PartialEq)]
pub enum FolderAction {
    TogglePin,
    Hide,
    Unhide,
}

#[derive(Clone, Copy)]
enum View {
    Conversations,
    HiddenFolders,
    Trash,
    Schedules,
    Usage,
    Keys,
}

pub enum Row<'a> {
    Folder(&'a Path),
    Conversation {
        entry: ListedConversation<'a>,
    },
    Shell {
        folder: &'a Path,
        terminal: &'a HcTerminal,
    },
    More {
        folder: &'a Path,
        count: usize,
        expanded: bool,
    },
}

impl Row<'_> {
    fn id(&self) -> RowId {
        match self {
            Self::Folder(folder) => RowId::Folder(folder.to_path_buf()),
            Self::Conversation { entry } => RowId::Conversation(entry.conversation.key()),
            Self::Shell { terminal, .. } => RowId::Shell(terminal.address.clone()),
            Self::More { folder, .. } => RowId::More(folder.to_path_buf()),
        }
    }

    fn folder(&self) -> &Path {
        match self {
            Self::Folder(folder) | Self::Shell { folder, .. } | Self::More { folder, .. } => folder,
            Self::Conversation { entry } => &entry.conversation.folder,
        }
    }

    fn address(&self) -> Option<&str> {
        match self {
            Self::Conversation { entry } => {
                entry.terminal.map(|terminal| terminal.address.as_str())
            }
            Self::Shell { terminal, .. } => Some(&terminal.address),
            _ => None,
        }
    }
}

enum RowId {
    Folder(PathBuf),
    Conversation(SessionKey),
    Shell(String),
    More(PathBuf),
}

impl RowId {
    fn matches(&self, row: &Row<'_>) -> bool {
        match (self, row) {
            (Self::Folder(a), Row::Folder(b)) | (Self::More(a), Row::More { folder: b, .. }) => {
                a == b
            }
            (Self::Conversation(key), Row::Conversation { entry }) => {
                key.agent == entry.conversation.agent && key.id == entry.conversation.id
            }
            (Self::Shell(address), Row::Shell { terminal, .. }) => *address == terminal.address,
            _ => false,
        }
    }
}

enum Menu {
    Conversation(SessionKey, String, bool),
    Shell(OpenedTerminal),
    ConfirmCloseShell(OpenedTerminal),
    Folder(PathBuf),
    New(PathBuf),
    Input(InputKind, TextInput),
    BrowseFolders(FolderBrowser),
    ConfirmCloseIdle(Vec<String>),
    Key(Shortcut),
    KeyConflict(key_editor::Conflict),
    ResetKeys,
    ConfirmUsageReset(Agent),
    Manage,
    Trashed(SessionKey, String, bool),
    Schedule(ScheduleKey, String, Option<bool>),
    ConfirmScheduleDelete(ScheduleKey, String),
    ConfirmDelete(SessionKey, String, bool, DeleteKind),
}

#[derive(Clone, Copy)]
enum DeleteKind {
    Trash,
    Permanent,
}

enum InputKind {
    ScheduleTime(ScheduleKey),
    Rename(SessionKey),
    AddFolder,
}

struct TextInput {
    value: String,
    cursor: usize,
}

impl TextInput {
    fn new(value: String) -> Self {
        let cursor = value.len();
        Self { value, cursor }
    }

    fn insert(&mut self, text: &str) {
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        self.value.insert_str(self.cursor, &text);
        self.cursor += text.len();
    }

    fn key(&mut self, key: KeyCode, shortcut: Option<Shortcut>) {
        let previous = self.value[..self.cursor]
            .char_indices()
            .next_back()
            .map(|(at, _)| at);
        let next = self.value[self.cursor..]
            .chars()
            .next()
            .map(|c| self.cursor + c.len_utf8());
        match (shortcut, previous, next) {
            (Some(Shortcut::CursorLeft), Some(at), _) => self.cursor = at,
            (Some(Shortcut::CursorRight), _, Some(at)) => self.cursor = at,
            (Some(Shortcut::CursorStart), _, _) => self.cursor = 0,
            (Some(Shortcut::CursorEnd), _, _) => self.cursor = self.value.len(),
            (Some(Shortcut::DeleteBefore), Some(at), _) => {
                self.value.drain(at..self.cursor);
                self.cursor = at;
            }
            (Some(Shortcut::DeleteAfter), _, Some(at)) => {
                self.value.drain(self.cursor..at);
            }
            _ => {
                if let KeyCode::Char(c) = key {
                    if !c.is_control() {
                        self.value.insert(self.cursor, c);
                        self.cursor += c.len_utf8();
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    List,
    Terminal,
    Preview,
}

pub struct App {
    catalog: Catalog,
    home: PathBuf,
    language: Language,
    expanded: BTreeSet<PathBuf>,
    opened_trees: BTreeSet<SessionKey>,
    query: String,
    editing: bool,
    full_text: bool,
    matches: BTreeMap<SessionKey, String>,
    regex: bool,
    matcher: Option<Matcher>,
    description: Option<Description>,
    menu: Option<Menu>,
    selected: usize,
    view: View,
    view_selected: usize,
    schedules: Vec<Schedule>,
    usage: usage::UsagePage,
    usage_remaining: bool,
    keep_awake: bool,
    keys: Keymap,
    capture: Option<key_editor::Capture>,
    schedule_list: ListState,
    schedule_log: Option<(ScheduleKey, Vec<String>)>,
    list: ListState,
    preview_back: usize,
    page_height: usize,
    pending_sequence: Option<char>,
    help_scroll: Option<usize>,
    focus: Focus,
    live: Option<live::LivePane>,
    opened: Option<crate::OpenedTerminal>,
    list_percent: u16,
    dragging: bool,
    captured_left_click: bool,
    status: Option<String>,
}

impl App {
    pub fn new(catalog: Catalog, home: PathBuf) -> Self {
        Self {
            list_percent: catalog.list_width_percent(),
            usage_remaining: !catalog.usage_shows_used(),
            dragging: false,
            captured_left_click: false,
            catalog,
            home,
            language: Language::default(),
            expanded: BTreeSet::new(),
            opened_trees: BTreeSet::new(),
            query: String::new(),
            editing: false,
            full_text: false,
            matches: BTreeMap::new(),
            regex: false,
            matcher: None,
            description: None,
            menu: None,
            selected: 0,
            view: View::Conversations,
            view_selected: 0,
            schedules: Vec::new(),
            usage: usage::UsagePage::default(),
            keep_awake: false,
            keys: Keymap::default(),
            capture: None,
            schedule_list: ListState::default(),
            schedule_log: None,
            list: ListState::default(),
            preview_back: 0,
            page_height: 1,
            pending_sequence: None,
            help_scroll: None,
            focus: Focus::List,
            live: None,
            opened: None,
            status: None,
        }
    }

    pub fn with_language(mut self, language: Language) -> Self {
        self.language = language;
        self
    }

    pub fn with_keep_awake(mut self, on: bool) -> Self {
        self.keep_awake = on;
        self
    }

    /// Whether the computer should stay awake now.
    pub fn wants_awake(&self) -> bool {
        self.keep_awake && self.catalog.working()
    }

    pub fn language(&self) -> Language {
        self.language
    }

    pub fn rows(&self) -> Vec<Row<'_>> {
        if let Some(Description::Results { hits, .. }) = &self.description {
            return hits
                .iter()
                .filter_map(|hit| self.catalog.conversation(&hit.key))
                .map(|entry| Row::Conversation { entry })
                .collect();
        }
        let mut rows = Vec::new();
        let query_empty = self.query.trim().is_empty();
        let groups = self.catalog.groups_matching(
            |folder, entry| {
                query_empty
                    || self.matcher.as_ref().is_some_and(|matcher| {
                        matcher.is_match(&folder.to_string_lossy())
                            || entry.is_some_and(|row| self.matches_content(row, matcher))
                    })
            },
            |folder, terminal| {
                query_empty
                    || (!self.full_text
                        && self.matcher.as_ref().is_some_and(|matcher| {
                            matcher.is_match(&folder.to_string_lossy())
                                || match terminal.live_incognito_agent() {
                                    Some(agent) => matcher.is_match(agent),
                                    None => [
                                        terminal.title.as_deref(),
                                        terminal.name.as_deref(),
                                        terminal.agent.as_deref(),
                                    ]
                                    .into_iter()
                                    .flatten()
                                    .any(|label| matcher.is_match(label)),
                                }
                        }))
            },
        );
        for group in groups {
            rows.push(Row::Folder(group.folder));
            rows.extend(group.shells.iter().map(|terminal| Row::Shell {
                folder: group.folder,
                terminal,
            }));
            for entry in group.visible() {
                self.push_tree(&mut rows, entry.clone(), 0);
            }
            if group.more_count() > 0 {
                let expanded = self.expanded.contains(group.folder);
                rows.push(Row::More {
                    folder: group.folder,
                    count: group.more_count(),
                    expanded,
                });
                if expanded {
                    for entry in group.more() {
                        self.push_tree(&mut rows, entry.clone(), 0);
                    }
                }
            }
        }
        rows
    }

    fn push_tree<'a>(
        &self,
        rows: &mut Vec<Row<'a>>,
        mut entry: ListedConversation<'a>,
        depth: usize,
    ) {
        entry.depth = depth;
        entry.expanded = !entry.children.is_empty()
            && (self.opened_trees.contains(&entry.conversation.key())
                || self.matcher.as_ref().is_some_and(|matcher| {
                    entry
                        .children
                        .iter()
                        .any(|child| self.tree_matches(child, matcher))
                }));
        // A collapsed row keeps its children to show whether one is running.
        let children = if entry.expanded {
            std::mem::take(&mut entry.children)
        } else {
            Vec::new()
        };
        rows.push(Row::Conversation { entry });
        for child in children {
            self.push_tree(rows, child, depth + 1);
        }
    }

    fn matches_content(&self, row: &ListedConversation<'_>, matcher: &Matcher) -> bool {
        row.title.is_some_and(|title| matcher.is_match(title))
            || (self.full_text && self.contains_text(row, matcher))
    }

    fn tree_matches(&self, row: &ListedConversation<'_>, matcher: &Matcher) -> bool {
        self.matches_content(row, matcher)
            || row
                .children
                .iter()
                .any(|child| self.tree_matches(child, matcher))
    }

    fn collapse_tree(&mut self) {
        let Some(Row::Conversation { entry }) = self.selected() else {
            return;
        };
        let (key, depth) = (entry.conversation.key(), entry.depth);
        if self.opened_trees.remove(&key) || depth == 0 {
            return;
        }
        let parent = self.rows()[..self.selected].iter().rposition(
            |row| matches!(row, Row::Conversation { entry } if entry.depth + 1 == depth),
        );
        if let Some(parent) = parent {
            self.selected = parent;
            self.preview_back = 0;
        }
    }

    fn expand_tree(&mut self) {
        let Some(Row::Conversation { entry }) = self.selected() else {
            return;
        };
        if entry.expanded {
            self.selected += 1;
            self.preview_back = 0;
        } else if entry.child_count > 0 {
            let key = entry.conversation.key();
            self.opened_trees.insert(key);
        }
    }

    /// Opens whatever hides a conversation, or nothing if it is not in the list.
    fn reveal(&mut self, key: &SessionKey, folder: &Path) -> Option<usize> {
        let (expanded, opened) = (self.expanded.clone(), self.opened_trees.clone());
        let ancestors = self.catalog.ancestors(key);
        let folder = ancestors.last().map_or(folder, |root| &root.folder);
        self.expanded.insert(folder.to_owned());
        self.opened_trees
            .extend(ancestors.into_iter().map(|row| row.key()));
        let id = RowId::Conversation(key.clone());
        let position = self.rows().iter().position(|row| id.matches(row));
        if position.is_none() {
            (self.expanded, self.opened_trees) = (expanded, opened);
        }
        position
    }

    fn contains_text(&self, row: &ListedConversation<'_>, matcher: &Matcher) -> bool {
        self.matches.contains_key(&row.conversation.key())
            || Self::message_lines(row).any(|line| matcher.is_match(line))
    }

    fn message_lines<'a>(row: &ListedConversation<'a>) -> impl Iterator<Item = &'a str> {
        row.conversation
            .first_message
            .iter()
            .map(String::as_str)
            .chain(
                row.conversation
                    .preview
                    .iter()
                    .map(|message| message.text.as_str()),
            )
            .flat_map(str::lines)
    }

    fn matched_snippet(&self, row: &ListedConversation<'_>) -> Option<String> {
        if !self.full_text {
            return None;
        }
        let matcher = self.matcher.as_ref()?;
        self.matches
            .get(&row.conversation.key())
            .cloned()
            .or_else(|| Self::message_lines(row).find_map(|line| matcher.match_snippet(line)))
    }

    fn update_matches(&mut self) {
        self.matcher = (!self.query.trim().is_empty())
            .then(|| {
                crate::search::matcher(
                    if self.regex {
                        &self.query
                    } else {
                        self.query.trim()
                    },
                    self.regex,
                )
                .ok()
            })
            .flatten();
        self.matches = self
            .matcher
            .as_ref()
            .filter(|_| self.full_text)
            .map_or_else(
                || Ok(BTreeMap::new()),
                |matcher| self.catalog.search(matcher),
            )
            .unwrap_or_else(|error| {
                self.status = Some(text::action_failed(error).get(self.language));
                BTreeMap::new()
            });
    }

    pub fn selected(&self) -> Option<Row<'_>> {
        self.rows().into_iter().nth(self.selected)
    }

    pub fn select_folder(&mut self, folder: &Path) {
        let position = self
            .rows()
            .iter()
            .position(|row| matches!(row, Row::Folder(path) if *path == folder));
        if let Some(position) = position {
            self.selected = position;
            self.preview_back = 0;
        }
    }

    fn preserve_selection(&mut self, update: impl FnOnce(&mut Self)) {
        let previous = self
            .selected()
            .map(|row| (row.id(), row.folder().to_owned()));
        update(self);
        let position = previous.and_then(|(id, folder)| {
            let position = self.rows().iter().position(|row| id.matches(row));
            match &id {
                RowId::Conversation(key)
                    if position.is_none() && !self.catalog.ancestors(key).is_empty() =>
                {
                    self.reveal(key, &folder)
                }
                _ => position,
            }
        });
        self.selected = position.unwrap_or(0);
        if position.is_none() {
            self.preview_back = 0;
        }
    }

    fn update_search(&mut self, update: impl FnOnce(&mut Self)) {
        self.preserve_selection(|app| {
            update(app);
            app.update_matches();
        });
    }

    pub fn replace_catalog(&mut self, catalog: Catalog) {
        if self.live.as_ref().is_some_and(|p| p.failed()) {
            self.live = None;
        }
        self.update_catalog(catalog);
    }

    pub fn update_catalog(&mut self, catalog: Catalog) {
        let active = (self.focus == Focus::Terminal)
            .then(|| self.selected_terminal())
            .flatten();
        let previous = self
            .selected()
            .map(|row| (row.id(), row.folder().to_owned()));
        let old_index = self.selected;
        let offset = self.list.offset();
        self.catalog = catalog;
        self.update_matches();
        let position = previous.and_then(|(id, folder)| {
            let position = self.rows().iter().position(|row| id.matches(row));
            match &id {
                // A new conversation can push the selected one under "More",
                // or a newly read parent can take it in.
                RowId::Conversation(key) if position.is_none() => self.reveal(key, &folder),
                _ => position,
            }
        });
        self.selected = position.unwrap_or(0);
        if position.is_none() {
            self.preview_back = 0;
        } else if matches!(self.view, View::Conversations) && offset != 0 {
            *self.list.offset_mut() = self
                .selected
                .saturating_sub(old_index.saturating_sub(offset));
        }
        if let Some(active) = active {
            if self
                .selected_terminal()
                .is_none_or(|target| target.address != active.address)
            {
                self.opened = Some(active);
            }
        }
        self.view_selected = self.view_selected.min(self.view_len().saturating_sub(1));
        crate::catalog::release_scan_pages();
    }

    pub fn full_text(&self) -> bool {
        self.full_text
    }

    pub fn needs_index(&self) -> bool {
        self.full_text && !self.catalog.indexed()
    }

    pub fn disable_full_text(&mut self) {
        self.update_search(|app| app.full_text = false);
    }

    pub fn conversation(&self, key: &SessionKey) -> Option<ListedConversation<'_>> {
        self.catalog.conversation(key)
    }

    pub fn remember_folder(&mut self, folder: PathBuf) {
        self.catalog.remember_folder(folder);
    }

    pub fn status(&mut self, message: String) {
        self.status = Some(message);
    }

    pub fn clear_status(&mut self) {
        self.status = None;
    }

    pub fn append_status(&mut self, message: String) {
        match &mut self.status {
            Some(status) => {
                status.push('\n');
                status.push_str(&message);
            }
            None => self.status(message),
        }
    }

    pub fn key(&mut self, code: KeyCode) -> Option<Action> {
        self.key_event(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn language_shortcut_available(&self) -> bool {
        self.focus == Focus::List
            && matches!(self.view, View::Conversations)
            && self.menu.is_none()
            && !self.editing
            && !matches!(self.description, Some(Description::Input(_)))
            && !self.description_working()
    }

    pub fn key_event(&mut self, event: KeyEvent) -> Option<Action> {
        if self.capture.is_some() {
            return self.captured_key(event);
        }
        let shortcut = self.keys.for_event(event);
        let pending_sequence = self.pending_sequence.take();
        if self.help_scroll.is_some() {
            self.help_key(shortcut);
            return None;
        }
        if matches!(self.menu, Some(Menu::BrowseFolders(_))) {
            return self.browser_key(event, shortcut, pending_sequence);
        }
        if shortcut == Some(Shortcut::Focus) {
            self.focus = Focus::List;
            return None;
        }
        if self.focus == Focus::Terminal {
            if let Some(live) = &mut self.live {
                live.key(event);
            }
            return None;
        }
        // Works whatever the shortcuts are, so it can always repair them.
        if matches!(self.view, View::Keys)
            && self.focus == Focus::List
            && self.menu.is_none()
            && event.code == KeyCode::Char('R')
        {
            self.menu = Some(Menu::ResetKeys);
            return None;
        }
        if shortcut == Some(Shortcut::Language) && self.language_shortcut_available() {
            self.language = match self.language {
                Language::English => Language::TraditionalChinese,
                Language::TraditionalChinese => Language::English,
            };
            self.status(text::LANGUAGE_SWITCHED.get(self.language).into());
            return Some(Action::SaveLanguage(self.language));
        }
        if self.focus == Focus::List
            && self.menu.is_none()
            && matches!(self.view, View::Conversations)
            && shortcut == Some(Shortcut::Describe)
        {
            self.edit_description();
            return None;
        }
        if matches!(self.description, Some(Description::Input(_))) {
            return self.description_key(event, shortcut);
        }
        if self.focus == Focus::List
            && self.menu.is_none()
            && matches!(self.view, View::Conversations)
            && self.description.is_none()
            && shortcut == Some(Shortcut::Regex)
        {
            self.update_search(|app| app.regex = !app.regex);
            return None;
        }
        let key = event.code;
        if self.editing || matches!(self.menu, Some(Menu::Input(..))) {
            if event
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            {
                return None;
            }
            if self.editing {
                self.search_key(key, shortcut);
            } else {
                return self.input_key(key, shortcut);
            }
            return None;
        }
        let sequence = if self.menu.is_none() {
            let disabled: &[Shortcut] = match (self.focus, &self.view) {
                (Focus::List, View::Conversations) => &[Shortcut::DeleteSchedule],
                (Focus::List, View::Schedules) => Shortcut::PAGES,
                _ => Shortcut::LIST_ONLY,
            };
            self.pending_sequence = pending_sequence;
            self.keys
                .for_sequence(event, &mut self.pending_sequence, disabled)
        } else {
            None
        };
        if self.pending_sequence.is_some() {
            return None;
        }
        let shortcut = sequence.or(shortcut)?;
        if shortcut == Shortcut::Help {
            self.help_scroll = Some(0);
            return None;
        }
        if self.focus == Focus::List
            && !matches!(
                shortcut,
                Shortcut::Narrow | Shortcut::Widen | Shortcut::Next | Shortcut::Previous
            )
        {
            self.opened = None;
        }
        if shortcut == Shortcut::Quit {
            return Some(Action::Quit);
        }
        if self.menu.is_some() {
            return if matches!(
                shortcut,
                Shortcut::Number | Shortcut::Cancel | Shortcut::Escape
            ) {
                self.menu_key(key)
            } else {
                None
            };
        }
        self.status = None;
        let half_page = (self.page_height / 2).max(1);
        if self.focus == Focus::Preview {
            self.preview_key(shortcut, half_page);
            return None;
        }
        if matches!(shortcut, Shortcut::Narrow | Shortcut::Widen)
            && !matches!(self.view, View::Schedules)
        {
            self.list_percent = if shortcut == Shortcut::Narrow {
                self.list_percent.saturating_sub(5).max(15)
            } else {
                (self.list_percent + 5).min(85)
            };
            return Some(Action::SaveWidth(self.list_percent));
        }
        if let Some(index) = self.list_destination(shortcut, half_page) {
            if matches!(self.view, View::Conversations) {
                // Moving away cancels selecting a shell once its launch refresh lands.
                if self.selected != index {
                    self.opened = None;
                }
                self.selected = index;
                self.preview_back = 0;
            } else {
                self.view_selected = index;
            }
            return None;
        }
        if !matches!(self.view, View::Conversations) {
            return self.view_key(shortcut, key);
        }
        match shortcut {
            Shortcut::Manage => self.menu = Some(Menu::Manage),
            Shortcut::Schedules => {
                self.open_view(View::Schedules);
                self.schedule_list = ListState::default();
                self.schedules.clear();
                return Some(Action::RefreshSchedules);
            }
            Shortcut::Usage => {
                self.open_view(View::Usage);
                return Some(Action::RefreshUsage);
            }
            Shortcut::Preview if matches!(self.selected(), Some(Row::Conversation { .. })) => {
                self.focus = Focus::Preview
            }
            Shortcut::Reload => return Some(Action::Refresh),
            Shortcut::ScrollUp => self.preview_back = self.preview_back.saturating_add(1),
            Shortcut::ScrollDown => self.preview_back = self.preview_back.saturating_sub(1),
            Shortcut::Next | Shortcut::Previous => self.jump_to_match(shortcut == Shortcut::Next),
            Shortcut::Search => {
                self.dismiss_description();
                self.editing = true;
            }
            Shortcut::Escape => {
                if !self.dismiss_description() {
                    self.update_search(|app| app.query.clear());
                }
            }
            Shortcut::FullText => {
                self.update_search(|app| app.full_text = !app.full_text);
                if self.needs_index() {
                    return Some(Action::Index);
                }
            }
            Shortcut::CursorLeft | Shortcut::Collapse => self.collapse_tree(),
            Shortcut::CursorRight | Shortcut::Expand => self.expand_tree(),
            Shortcut::Keys => self.open_view(View::Keys),
            Shortcut::Menu => self.activate(),
            Shortcut::Enter | Shortcut::Open => match self.selected() {
                Some(Row::Conversation { entry }) if !entry.conversation.subagent => {
                    return self.request_launch(LaunchTarget::Open(entry.conversation.key()));
                }
                Some(Row::Shell { terminal, .. })
                    if shortcut == Shortcut::Open || terminal.live_incognito_agent().is_some() =>
                {
                    self.focus_terminal(shell_target(terminal));
                }
                Some(Row::Conversation { .. }) => self.activate(),
                _ if shortcut == Shortcut::Enter => self.activate(),
                _ => {}
            },
            Shortcut::New => {
                self.menu = self.new_folder().map(Menu::New);
            }
            _ => {}
        }
        None
    }

    fn input_key(&mut self, key: KeyCode, shortcut: Option<Shortcut>) -> Option<Action> {
        let Some(Menu::Input(_, input)) = &mut self.menu else {
            return None;
        };
        match shortcut {
            Some(Shortcut::Enter) => {
                if let Some(Menu::Input(kind, input)) = self.menu.take() {
                    return Some(match kind {
                        InputKind::Rename(session) => Action::Rename(session, input.value),
                        InputKind::ScheduleTime(key) => Action::SetScheduleTime(key, input.value),
                        InputKind::AddFolder => Action::AddFolder(input.value.trim().into()),
                    });
                }
            }
            Some(Shortcut::Escape) => self.menu = None,
            _ => input.key(key, shortcut),
        }
        None
    }

    fn help_key(&mut self, shortcut: Option<Shortcut>) {
        let Some(scroll) = &mut self.help_scroll else {
            return;
        };
        let half_page = (self.page_height / 2).max(1);
        match shortcut {
            Some(Shortcut::Escape | Shortcut::Quit | Shortcut::Help) => self.help_scroll = None,
            Some(Shortcut::Up | Shortcut::ScrollUp) => *scroll = scroll.saturating_sub(1),
            Some(Shortcut::Down | Shortcut::ScrollDown) => *scroll = scroll.saturating_add(1),
            Some(Shortcut::HalfUp) => *scroll = scroll.saturating_sub(half_page),
            Some(Shortcut::HalfDown) => *scroll = scroll.saturating_add(half_page),
            _ => {}
        }
    }

    fn preview_key(&mut self, shortcut: Shortcut, half_page: usize) {
        match shortcut {
            Shortcut::Escape | Shortcut::Enter | Shortcut::Preview | Shortcut::Cancel => {
                self.focus = Focus::List;
            }
            Shortcut::First => self.preview_back = usize::MAX,
            Shortcut::Last => self.preview_back = 0,
            Shortcut::Up => self.preview_back = self.preview_back.saturating_add(3),
            Shortcut::Down => self.preview_back = self.preview_back.saturating_sub(3),
            Shortcut::HalfUp => self.preview_back = self.preview_back.saturating_add(half_page),
            Shortcut::HalfDown => self.preview_back = self.preview_back.saturating_sub(half_page),
            Shortcut::ScrollUp => self.preview_back = self.preview_back.saturating_add(1),
            Shortcut::ScrollDown => self.preview_back = self.preview_back.saturating_sub(1),
            _ => {}
        }
    }

    fn list_destination(&self, shortcut: Shortcut, half_page: usize) -> Option<usize> {
        let conversations = matches!(self.view, View::Conversations);
        let current = if conversations {
            self.selected
        } else {
            self.view_selected
        };
        let destination = match shortcut {
            Shortcut::First => 0,
            Shortcut::Last => usize::MAX,
            Shortcut::Up => current.saturating_sub(1),
            Shortcut::Down => current.saturating_add(1),
            Shortcut::HalfUp => current.saturating_sub(half_page),
            Shortcut::HalfDown => current.saturating_add(half_page),
            _ => return None,
        };
        let length = if conversations {
            self.rows().len()
        } else {
            self.view_len()
        };
        Some(destination.min(length.saturating_sub(1)))
    }

    fn jump_to_match(&mut self, forward: bool) {
        if self.query.trim().is_empty()
            && !matches!(self.description, Some(Description::Results { .. }))
        {
            self.status(
                text::no_active_search(self.keys.label(Shortcut::Search, self.language))
                    .get(self.language),
            );
            return;
        }
        let rows = self.rows();
        if rows.is_empty() {
            return;
        }
        let matches = |index: usize| match &rows[index] {
            // A parent can be listed only to show where a match belongs.
            Row::Conversation { entry } => {
                entry.child_count == 0
                    || self.matcher.as_ref().is_some_and(|matcher| {
                        matcher.is_match(&entry.conversation.folder.to_string_lossy())
                            || self.matches_content(entry, matcher)
                    })
            }
            Row::Shell { .. } => true,
            Row::Folder(path) => self
                .matcher
                .as_ref()
                .is_some_and(|matcher| matcher.is_match(&path.to_string_lossy())),
            Row::More { .. } => false,
        };
        let current = self.selected.min(rows.len() - 1);
        let destination = if forward {
            (current.saturating_add(1)..rows.len())
                .chain(0..=current)
                .find(|&index| matches(index))
        } else {
            (0..current)
                .rev()
                .chain((current..rows.len()).rev())
                .find(|&index| matches(index))
        };
        if let Some(index) = destination.filter(|&index| index != current) {
            self.opened = None;
            self.selected = index;
            self.preview_back = 0;
        }
    }

    pub fn mouse(&mut self, mouse: MouseEvent, area: Rect) -> Option<Action> {
        if matches!(mouse.kind, MouseEventKind::Down(_)) {
            self.pending_sequence = None;
        }
        if self.help_scroll.is_some()
            || self.capture.is_some()
            || self.focus == Focus::Preview
            || matches!(self.description, Some(Description::Input(_)))
            || matches!(self.menu, Some(Menu::BrowseFolders(_)))
        {
            return None;
        }
        if matches!(self.view, View::Usage) {
            if self.menu.is_none() && mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                self.usage_reset_click((mouse.column, mouse.row).into());
            }
            return None;
        }
        if matches!(self.view, View::Schedules) {
            if self.menu.is_none() && mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                let (list, _) = self.schedule_panes(self.regions(area)[1]);
                let inner = ratatui::widgets::Block::bordered().inner(list);
                if inner.contains((mouse.column, mouse.row).into()) {
                    let row = self.schedule_list.offset() + usize::from(mouse.row - inner.y);
                    if row < self.schedules.len() {
                        self.view_selected = row;
                    }
                }
            }
            return None;
        }
        let (list, right) = self.panes(area);
        let point = (mouse.column, mouse.row).into();
        let inner = ratatui::widgets::Block::bordered().inner(right);
        if self.captured_left_click {
            match mouse.kind {
                MouseEventKind::Up(MouseButton::Left) => {
                    self.captured_left_click = false;
                    return None;
                }
                MouseEventKind::Drag(MouseButton::Left) => return None,
                MouseEventKind::Down(_) => self.captured_left_click = false,
                _ => {}
            }
        }
        if !self.dragging {
            if let Some(live) = &mut self.live {
                match live.link_mouse(mouse, inner) {
                    live::LinkMouse::Open(target) => return Some(Action::OpenLink(target)),
                    live::LinkMouse::Pending => return None,
                    live::LinkMouse::PassThrough => {}
                }
            }
        }
        if self.focus == Focus::Terminal && inner.contains(point) && !self.dragging {
            if let Some(live) = &mut self.live {
                live.mouse(mouse, inner);
            }
            return None;
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left)
                if list.y <= mouse.row
                    && mouse.row < list.bottom()
                    && (mouse.column == right.x || mouse.column.saturating_add(1) == right.x) =>
            {
                self.dragging = true;
            }
            MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left)
                if self.dragging =>
            {
                self.list_percent = ((u32::from(mouse.column.saturating_sub(area.x)) * 100
                    + u32::from(area.width) / 2)
                    / u32::from(area.width.max(1)))
                .clamp(15, 85) as u16;
                if matches!(mouse.kind, MouseEventKind::Up(_)) {
                    self.dragging = false;
                    return Some(Action::SaveWidth(self.list_percent));
                }
            }
            MouseEventKind::Down(MouseButton::Left) if list.contains(point) => {
                self.focus = Focus::List;
                if self.menu.is_none()
                    && mouse.row > list.y
                    && mouse.row.saturating_add(1) < list.bottom()
                {
                    let index = self.list.offset() + usize::from(mouse.row - list.y - 1);
                    if matches!(self.view, View::Conversations) && index < self.rows().len() {
                        if self.selected != index {
                            self.opened = None;
                        }
                        self.selected = index;
                        self.preview_back = 0;
                    } else if index < self.view_len() {
                        self.view_selected = index;
                    }
                }
            }
            MouseEventKind::Down(MouseButton::Left) if right.contains(point) => {
                if let Some(target) = self.selected_terminal() {
                    self.captured_left_click = true;
                    self.focus_terminal(target);
                } else if matches!(self.view, View::Conversations)
                    && matches!(self.selected(), Some(Row::Conversation { .. }))
                {
                    self.focus = Focus::Preview;
                }
                self.menu = None;
                self.editing = false;
            }
            _ => {}
        }
        None
    }

    fn search_key(&mut self, key: KeyCode, shortcut: Option<Shortcut>) {
        match shortcut {
            Some(Shortcut::Enter) => self.editing = false,
            Some(Shortcut::Escape) => self.update_search(|app| {
                app.editing = false;
                app.query.clear();
            }),
            Some(Shortcut::DeleteBefore) => self.update_search(|app| {
                app.query.pop();
            }),
            _ => {
                if let KeyCode::Char(letter) = key {
                    self.update_search(|app| app.query.push(letter));
                }
            }
        }
    }

    pub fn paste(&mut self, text: &str) {
        self.pending_sequence = None;
        if self.help_scroll.is_some() {
            return;
        }
        if self.focus == Focus::Terminal {
            if let Some(live) = &mut self.live {
                live.paste(text);
            }
            return;
        }
        if let Some(Description::Input(input)) = &mut self.description {
            input.insert(text);
        } else if let Some(Menu::Input(_, input)) = &mut self.menu {
            input.insert(text);
        } else if let Some(Menu::BrowseFolders(browser)) = &mut self.menu {
            browser.paste(text);
        } else if self.editing {
            self.update_search(|app| app.query.extend(text.chars().filter(|c| !c.is_control())));
        }
    }

    fn activate(&mut self) {
        match self.selected() {
            Some(Row::Folder(folder)) => self.menu = Some(Menu::Folder(folder.to_path_buf())),
            // Claude Code cannot resume a subagent, and its file belongs to its parent.
            Some(Row::Conversation { entry }) if entry.conversation.subagent => {
                self.status(text::SUBAGENT_READ_ONLY.get(self.language).into());
            }
            Some(Row::Conversation { entry }) => {
                self.menu = Some(Menu::Conversation(
                    entry.conversation.key(),
                    row_title(&entry, self.language).to_owned(),
                    entry.running(),
                ));
            }
            Some(Row::Shell { terminal, .. }) => {
                self.menu = Some(Menu::Shell(shell_target(terminal)))
            }
            Some(Row::More {
                folder, expanded, ..
            }) => {
                let folder = folder.to_path_buf();
                if expanded {
                    self.expanded.remove(&folder);
                } else {
                    self.expanded.insert(folder);
                }
            }
            None => self.menu = Some(Menu::Manage),
        }
    }

    fn menu_key(&mut self, key: KeyCode) -> Option<Action> {
        match (self.menu.as_ref()?, key) {
            (_, KeyCode::Esc | KeyCode::Char('0')) => self.menu = None,
            (Menu::ConfirmUsageReset(agent), KeyCode::Char('1')) => {
                let agent = *agent;
                self.menu = None;
                return self.confirm_usage_reset(agent);
            }
            (Menu::Conversation(session, ..), KeyCode::Char('1')) => {
                return self.request_launch(LaunchTarget::Open(session.clone()));
            }
            (Menu::Shell(terminal), KeyCode::Char('1')) => {
                let terminal = terminal.clone();
                self.menu = None;
                self.focus_terminal(terminal);
            }
            (Menu::Shell(terminal), KeyCode::Char('2')) => {
                self.menu = Some(Menu::ConfirmCloseShell(terminal.clone()));
            }
            (Menu::ConfirmCloseShell(terminal), KeyCode::Char('1')) => {
                let action = Action::CloseShell(terminal.address.clone());
                self.menu = None;
                return Some(action);
            }
            (Menu::Conversation(session, title, _), KeyCode::Char('2')) => {
                self.menu = Some(Menu::Input(
                    InputKind::Rename(session.clone()),
                    TextInput::new(title.lines().next().unwrap_or_default().to_owned()),
                ));
            }
            (Menu::Conversation(session, title, running), KeyCode::Char('3')) => {
                self.menu = Some(Menu::ConfirmDelete(
                    session.clone(),
                    title.clone(),
                    *running,
                    DeleteKind::Trash,
                ));
            }
            (Menu::Schedule(key, _, Some(_)), KeyCode::Char('1')) => {
                let action = Action::ChangeSchedule(key.clone(), ScheduleChange::Toggle);
                self.menu = None;
                return Some(action);
            }
            (Menu::Schedule(key, ..), KeyCode::Char('2')) if key.agent().is_none() => {
                let action = Action::ChangeSchedule(key.clone(), ScheduleChange::Run);
                self.menu = None;
                return Some(action);
            }
            (Menu::Schedule(key, ..), KeyCode::Char('3')) if key.agent().is_none() => {
                let rule = self
                    .schedules
                    .iter()
                    .find(|row| row.key == *key)
                    .and_then(|row| row.rule.clone())
                    .unwrap_or_default();
                self.menu = Some(Menu::Input(
                    InputKind::ScheduleTime(key.clone()),
                    TextInput::new(rule),
                ));
            }
            (Menu::Schedule(key, ..), KeyCode::Char('4')) if key.agent().is_none() => {
                let action = Action::ScheduleLog(key.clone());
                self.menu = None;
                return Some(action);
            }
            (Menu::Schedule(key, name, _), KeyCode::Char('2')) => {
                self.menu = Some(Menu::ConfirmScheduleDelete(key.clone(), name.clone()));
            }
            (Menu::ConfirmScheduleDelete(key, _), KeyCode::Char('1')) => {
                let action = Action::ChangeSchedule(key.clone(), ScheduleChange::Delete);
                self.menu = None;
                return Some(action);
            }
            (Menu::Trashed(session, ..), KeyCode::Char('1')) => {
                let action = Action::Restore(session.clone());
                self.menu = None;
                return Some(action);
            }
            (Menu::Trashed(session, title, running), KeyCode::Char('2')) => {
                self.menu = Some(Menu::ConfirmDelete(
                    session.clone(),
                    title.clone(),
                    *running,
                    DeleteKind::Permanent,
                ));
            }
            (Menu::ConfirmDelete(session, _, close, kind), KeyCode::Char('1')) => {
                let action = match kind {
                    DeleteKind::Trash => Action::Trash(session.clone(), *close),
                    DeleteKind::Permanent => Action::Purge(session.clone(), *close),
                };
                self.menu = None;
                return Some(action);
            }
            (Menu::Conversation(..), KeyCode::Char('4')) => {
                self.menu = None;
                self.focus = Focus::Preview;
            }
            (Menu::Conversation(..), KeyCode::Char('5'))
            | (Menu::Folder(_), KeyCode::Char('4')) => self.menu = Some(Menu::Manage),
            (Menu::Manage, KeyCode::Char('1')) => {
                let row = self.selected();
                let directory = row
                    .as_ref()
                    .map(Row::folder)
                    .filter(|path| path.is_dir())
                    .unwrap_or(&self.home);
                self.menu = Some(Menu::BrowseFolders(FolderBrowser::new(directory)));
            }
            (Menu::Manage, KeyCode::Char('2')) => self.open_view(View::HiddenFolders),
            (Menu::Manage, KeyCode::Char('3')) => self.open_view(View::Trash),
            (Menu::Manage, KeyCode::Char('6')) => {
                self.keep_awake = !self.keep_awake;
                return Some(Action::SaveKeepAwake(self.keep_awake));
            }
            (Menu::Manage, KeyCode::Char('4')) => self.open_view(View::Keys),
            (Menu::Manage, KeyCode::Char('5')) => {
                let keep = self.live.as_ref().map(|live| live.address.as_str());
                let idle: Vec<_> = self
                    .catalog
                    .idle_terminals()
                    .filter(|address| Some(*address) != keep)
                    .map(str::to_owned)
                    .collect();
                self.menu = None;
                if idle.is_empty() {
                    self.status(text::NO_IDLE.get(self.language).into());
                } else {
                    self.menu = Some(Menu::ConfirmCloseIdle(idle));
                }
            }
            (Menu::ConfirmCloseIdle(idle), KeyCode::Char('1')) => {
                let action = Action::CloseIdle(idle.clone());
                self.menu = None;
                return Some(action);
            }
            (Menu::Key(shortcut), KeyCode::Char(choice)) => {
                return self.key_menu(*shortcut, choice);
            }
            (Menu::KeyConflict(conflict), KeyCode::Char(choice)) => {
                return self.conflict_menu(*conflict, choice);
            }
            (Menu::ResetKeys, KeyCode::Char('1')) => return self.reset_keys(),
            (Menu::Folder(folder), KeyCode::Char('2' | '3')) => {
                let action = if key == KeyCode::Char('2') {
                    FolderAction::TogglePin
                } else {
                    FolderAction::Hide
                };
                let folder = folder.clone();
                self.menu = None;
                return Some(Action::Folder(folder, action));
            }
            (Menu::Folder(folder), KeyCode::Char('1')) => {
                self.menu = Some(Menu::New(folder.clone()));
            }
            (Menu::New(folder), KeyCode::Char('1'..='5')) => {
                let KeyCode::Char(digit) = key else {
                    unreachable!()
                };
                let program = Program::ALL[usize::from(digit as u8 - b'1')];
                return self.request_launch(LaunchTarget::New(folder.clone(), program));
            }
            _ => {}
        }
        None
    }

    fn request_launch(&mut self, target: LaunchTarget) -> Option<Action> {
        self.menu = None;
        Some(Action::Launch(target))
    }

    fn new_folder(&self) -> Option<PathBuf> {
        self.selected()
            .filter(|row| !matches!(row, Row::Shell { .. }))
            .map(|row| row.folder().to_owned())
    }

    fn open_view(&mut self, view: View) {
        self.menu = None;
        self.view = view;
        self.schedule_log = None;
        self.view_selected = 0;
    }

    fn view_len(&self) -> usize {
        match self.view {
            View::Conversations => 0,
            View::HiddenFolders => self.catalog.hidden_folders().count(),
            View::Trash => self.catalog.trash().len(),
            View::Schedules => self.schedules.len(),
            View::Usage => 0,
            View::Keys => Shortcut::editable().count(),
        }
    }

    fn view_key(&mut self, shortcut: Shortcut, key: KeyCode) -> Option<Action> {
        match shortcut {
            Shortcut::Escape | Shortcut::Cancel if self.schedule_log.is_some() => {
                self.schedule_log = None;
            }
            Shortcut::Escape | Shortcut::Cancel => self.open_view(View::Conversations),
            Shortcut::Reload => {
                return Some(match self.view {
                    View::Schedules => Action::RefreshSchedules,
                    View::Usage => Action::RefreshUsage,
                    _ => Action::Refresh,
                });
            }
            Shortcut::Enter | Shortcut::Menu if matches!(self.view, View::Usage) => {
                self.usage_remaining = !self.usage_remaining;
                return Some(Action::SaveUsageMode(!self.usage_remaining));
            }
            Shortcut::Number if matches!(self.view, View::Usage) => match key {
                KeyCode::Char('1') => self.usage_reset_menu(Agent::Codex),
                KeyCode::Char('2') => self.usage_reset_menu(Agent::Claude),
                _ => {}
            },
            Shortcut::Enter | Shortcut::Menu if matches!(self.view, View::Schedules) => {
                let row = self.schedules.get(self.view_selected)?;
                self.menu = Some(Menu::Schedule(
                    row.key.clone(),
                    row.name.clone(),
                    row.enabled,
                ));
            }
            Shortcut::Enter | Shortcut::Menu if matches!(self.view, View::Keys) => {
                self.open_key_menu();
            }
            Shortcut::DeleteSchedule => {
                let row = self.schedules.get(self.view_selected)?;
                if row.key.agent().is_none() {
                    self.status(text::SYSTEM_SCHEDULE_DELETE.get(self.language).into());
                    return None;
                }
                self.menu = Some(Menu::ConfirmScheduleDelete(
                    row.key.clone(),
                    row.name.clone(),
                ));
            }
            Shortcut::Enter => match self.view {
                View::HiddenFolders => {
                    let folder = self.catalog.hidden_folders().nth(self.view_selected)?;
                    return Some(Action::Folder(folder.to_path_buf(), FolderAction::Unhide));
                }
                View::Trash => {
                    let row = self.catalog.trash().into_iter().nth(self.view_selected)?;
                    let title = row.title.unwrap_or(&row.key.id).to_owned();
                    self.menu = Some(Menu::Trashed(row.key, title, row.running));
                }
                View::Conversations | View::Schedules | View::Usage | View::Keys => {}
            },
            _ => {}
        }
        None
    }

    pub fn update_schedules(&mut self, schedules: Vec<Schedule>) {
        let previous = self.schedules.get(self.view_selected).map(|row| &row.key);
        self.view_selected = previous
            .and_then(|key| schedules.iter().position(|row| &row.key == key))
            .unwrap_or_else(|| self.view_selected.min(schedules.len().saturating_sub(1)));
        self.schedules = schedules;
    }

    pub fn show_schedule_log(&mut self, key: ScheduleKey, lines: Vec<String>) {
        self.schedule_log = Some((key, lines));
    }

    pub fn draw(&mut self, frame: &mut Frame<'_>) {
        if matches!(self.view, View::Schedules) {
            let mut list = std::mem::take(&mut self.schedule_list);
            self.render_schedules(frame, &mut list);
            self.schedule_list = list;
            return;
        }
        let mut list = std::mem::take(&mut self.list);
        self.render(frame, &mut list);
        self.list = list;
    }
}

fn shell_target(terminal: &HcTerminal) -> OpenedTerminal {
    OpenedTerminal {
        name: terminal.shell_label(),
        address: terminal.address.clone(),
        cwd: terminal.current_dir().map(Path::to_owned),
    }
}

fn row_title<'a>(row: &ListedConversation<'a>, language: Language) -> &'a str {
    row.title.unwrap_or(text::UNTITLED.get(language))
}

fn agent_name(agent: Agent, language: Language) -> &'static str {
    match agent {
        Agent::Claude => text::CLAUDE.get(language),
        Agent::Codex => text::CODEX.get(language),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Conversation, Paths, State};

    #[test]
    fn catalog_update_keeps_the_selected_conversation_visible_at_its_screen_row() {
        let home = PathBuf::from("/fixture");
        let paths = Paths::new(home.clone(), &home, &home);
        let catalog = |count| {
            let conversations = (1..=count)
                .map(|n: i64| Conversation {
                    agent: Agent::Claude,
                    id: n.to_string(),
                    folder: home.join("work"),
                    native_title: None,
                    agent_title: None,
                    first_message: None,
                    created_at_ms: n,
                    updated_at_ms: n,
                    preview: Vec::new(),
                    parent: None,
                    subagent: false,
                })
                .collect();
            Catalog::new(&paths, State::default(), conversations, vec![])
        };
        let mut app = App::new(catalog(5), home.clone());
        app.selected = 5;
        *app.list.offset_mut() = 3;

        app.update_catalog(catalog(6));

        assert!(
            matches!(app.selected(), Some(Row::Conversation { entry }) if entry.conversation.id == "1")
        );
        assert_eq!(app.selected - app.list.offset(), 2);
    }

    #[test]
    fn shortcuts_work_with_single_keys_and_search_treats_them_as_text() {
        let home = PathBuf::from("/fixture");
        let paths = Paths::new(home.clone(), &home, &home);
        let mut state = State::default();
        state.toggle_pin(home.join("work"));
        let catalog = Catalog::new(&paths, state, vec![], vec![]);
        let mut app = App::new(catalog, home.clone());

        assert_eq!(app.key(KeyCode::Enter), None);
        assert_eq!(app.key(KeyCode::Char('1')), None);
        assert_eq!(app.key(KeyCode::Char('0')), None);
        assert_eq!(app.key(KeyCode::Char('c')), None);
        assert_eq!(
            app.key(KeyCode::Char('5')),
            Some(Action::Launch(LaunchTarget::New(
                home.join("work"),
                Program::Bash
            )))
        );
        app.key(KeyCode::Char('/'));
        for letter in "qoa".chars() {
            assert_eq!(app.key(KeyCode::Char(letter)), None);
        }
        assert_eq!(app.query, "qoa");
        app.key(KeyCode::Esc);
        app.key(KeyCode::Enter);
        assert_eq!(app.key(KeyCode::Char('q')), Some(Action::Quit));
    }
}
