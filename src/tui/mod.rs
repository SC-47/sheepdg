use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{layout::Rect, widgets::ListState};

use crate::i18n::text;
use crate::schedules::{ScheduleChange, ScheduleKey};
use crate::transcript::{PreviewFrom, PreviewPage};
use crate::{
    Agent, Catalog, CleanupConfig, Config, HcTerminal, ListedConversation, OpenedTerminal,
    SessionKey, Setting,
};
use browser::FolderBrowser;
pub(crate) use groups::Group;
pub use groups::GroupAction;
pub use keys::KeyChanges;
use keys::{Keymap, Shortcut};
pub use launch::Program;
use menu::Menu;

mod browser;
mod groups;
mod input;
mod key_editor;
mod keys;
pub mod launch;
pub mod links;
mod live;
mod menu;
mod page;
mod schedules;
mod screen;
mod settings;
mod usage;

#[derive(Debug, Eq, PartialEq)]
pub enum Action {
    Launch(LaunchTarget),
    CloseShell(String),
    Rename(SessionKey, String),
    Folder(PathBuf, FolderAction),
    Group(GroupAction),
    Trash(SessionKey, bool, bool),
    Restore(SessionKey),
    Purge(SessionKey, bool),
    SaveWidth(u16),
    SaveSetting(Setting),
    OpenLink(String),
    Refresh,
    RefreshSchedules,
    RefreshUsage,
    ResetUsage,
    /// Whether to show what is used instead of what is left.
    SaveUsageMode(bool),
    SaveKeys(KeyChanges),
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

pub enum Row<'a> {
    Group {
        name: &'a str,
        expanded: bool,
    },
    Folder(&'a Path, Option<&'a str>),
    Conversation {
        entry: ListedConversation<'a>,
        group: Option<&'a str>,
    },
    Shell {
        folder: &'a Path,
        terminal: &'a HcTerminal,
        group: Option<&'a str>,
    },
    More {
        folder: &'a Path,
        count: usize,
        expanded: bool,
        group: Option<&'a str>,
    },
}

impl Row<'_> {
    fn id(&self) -> RowId {
        match self {
            Self::Group { name, .. } => RowId::Group((*name).into()),
            Self::Folder(folder, _) => RowId::Folder(folder.to_path_buf()),
            Self::Conversation { entry, .. } => RowId::Conversation(entry.conversation.key()),
            Self::Shell { terminal, .. } => RowId::Shell(terminal.address.clone()),
            Self::More { folder, .. } => RowId::More(folder.to_path_buf()),
        }
    }

    fn group(&self) -> Option<&str> {
        match self {
            Self::Group { name, .. } => Some(name),
            Self::Folder(_, group)
            | Self::Conversation { group, .. }
            | Self::Shell { group, .. }
            | Self::More { group, .. } => *group,
        }
    }

    fn folder(&self) -> Option<&Path> {
        match self {
            Self::Group { .. } => None,
            Self::Folder(folder, _) | Self::Shell { folder, .. } | Self::More { folder, .. } => {
                Some(folder)
            }
            Self::Conversation { entry, .. } => Some(&entry.conversation.folder),
        }
    }

    fn address(&self) -> Option<&str> {
        match self {
            Self::Conversation { entry, .. } => {
                entry.terminal.map(|terminal| terminal.address.as_str())
            }
            Self::Shell { terminal, .. } => Some(&terminal.address),
            _ => None,
        }
    }
}

enum RowId {
    Group(String),
    Folder(PathBuf),
    Conversation(SessionKey),
    Shell(String),
    More(PathBuf),
}

impl RowId {
    fn matches(&self, row: &Row<'_>) -> bool {
        match (self, row) {
            (Self::Group(a), Row::Group { name: b, .. }) => a == b,
            (Self::Folder(a), Row::Folder(b, _)) | (Self::More(a), Row::More { folder: b, .. }) => {
                a == b
            }
            (Self::Conversation(key), Row::Conversation { entry, .. }) => {
                key.agent == entry.conversation.agent && key.id == entry.conversation.id
            }
            // Its conversation takes the place of a new terminal once it is known.
            (Self::Shell(address), row) => row.address() == Some(address),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    List,
    Terminal,
}

pub struct App {
    catalog: Catalog,
    home: PathBuf,
    expanded: BTreeSet<PathBuf>,
    opened_trees: BTreeSet<SessionKey>,
    /// Parents manually collapsed for the current search.
    collapsed_trees: BTreeSet<SessionKey>,
    collapsed_groups: BTreeSet<String>,
    query: String,
    editing: bool,
    matcher: Option<regex::Regex>,
    menu: Option<Menu>,
    selected: usize,
    browser: Option<FolderBrowser>,
    /// The agents that a new conversation can use besides the main ones.
    pub agents: Vec<Agent>,
    /// What is shown instead of the conversations.
    page: Option<&'static dyn page::Page>,
    page_list: ListState,
    /// Where the rows of the page were drawn.
    page_area: Rect,
    schedules: schedules::ScheduleRows,
    usage: usage::Limits,
    keep_awake: bool,
    usage_corner: bool,
    usage_yellow_percent: u8,
    usage_red_percent: u8,
    cleanup: CleanupConfig,
    keys: Keymap,
    capture: Option<key_editor::Capture>,
    list: ListState,
    /// The messages of the conversation that was shown last, and its age.
    preview: Option<(SessionKey, i64, PreviewPage)>,
    preview_limit: usize,
    preview_back: usize,
    page_height: usize,
    pending_sequence: Option<char>,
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
        let config = Config::default();
        Self {
            list_percent: catalog.list_width_percent(),
            usage: usage::Limits::new(catalog.usage_shows_used()),
            dragging: false,
            captured_left_click: false,
            catalog,
            home,
            expanded: BTreeSet::new(),
            opened_trees: BTreeSet::new(),
            collapsed_trees: BTreeSet::new(),
            collapsed_groups: BTreeSet::new(),
            query: String::new(),
            editing: false,
            matcher: None,
            menu: None,
            selected: 0,
            browser: None,
            agents: Vec::new(),
            page: None,
            page_list: ListState::default(),
            page_area: Rect::default(),
            schedules: Default::default(),
            keep_awake: config.keep_awake,
            usage_corner: config.usage_corner,
            usage_yellow_percent: config.usage_yellow_percent,
            usage_red_percent: config.usage_red_percent,
            cleanup: config.cleanup,
            keys: Keymap::default(),
            capture: None,
            list: ListState::default(),
            preview: None,
            preview_limit: 0,
            preview_back: 0,
            page_height: 1,
            pending_sequence: None,
            focus: Focus::List,
            live: None,
            opened: None,
            status: None,
        }
    }

    /// Names the Enter key as the system does, such as "Return" on macOS.
    pub fn with_enter_name(mut self, name: &str) -> Self {
        self.keys.set_enter_name(name);
        self
    }

    /// Uses the saved settings, with a warning for shortcuts that are invalid
    /// or conflict with another.
    pub fn with_config(mut self, config: &Config) -> Self {
        self.keep_awake = config.keep_awake;
        self.usage_corner = config.usage_corner;
        self.usage.corner_choices = [config.usage_corner_first, config.usage_corner_second];
        self.usage_yellow_percent = config.usage_yellow_percent;
        self.usage_red_percent = config.usage_red_percent;
        self.cleanup = config.cleanup;
        let (keys, rejected) = Keymap::load(&config.keys);
        self.keys = keys;
        if !rejected.is_empty() {
            self.status(text::keys_rejected(rejected.join(", ")).get());
        }
        self
    }

    /// Whether the computer should stay awake now.
    pub fn wants_awake(&self) -> bool {
        self.keep_awake && self.catalog.working()
    }

    pub fn rows(&self) -> Vec<Row<'_>> {
        let folders = if let Some(matcher) = &self.matcher {
            self.catalog.groups_matching(
                |folder, entry| {
                    matcher.is_match(&folder.to_string_lossy())
                        || entry.is_some_and(|row| tree_matches(row, matcher))
                },
                |folder, terminal| {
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
                },
            )
        } else {
            self.catalog.groups()
        };
        let mut rows = Vec::new();
        self.push_user_groups(&mut rows, &folders);
        let groups = self.catalog.user_groups();
        for folder in folders {
            if !groups
                .iter()
                .any(|group| group.folders.iter().any(|path| path == folder.folder))
            {
                self.push_folder(&mut rows, &folder, None);
            }
        }
        rows
    }

    fn push_folder<'a>(
        &self,
        rows: &mut Vec<Row<'a>>,
        folder: &crate::FolderGroup<'a>,
        group: Option<&'a str>,
    ) {
        rows.push(Row::Folder(folder.folder, group));
        rows.extend(folder.shells.iter().map(|terminal| Row::Shell {
            folder: folder.folder,
            terminal,
            group,
        }));
        for entry in folder.visible() {
            self.push_tree(rows, entry.clone(), 0, group);
        }
        if folder.more_count() > 0 {
            let expanded = self.expanded.contains(folder.folder);
            rows.push(Row::More {
                folder: folder.folder,
                count: folder.more_count(),
                expanded,
                group,
            });
            if expanded {
                for entry in folder.more() {
                    self.push_tree(rows, entry.clone(), 0, group);
                }
            }
        }
    }

    fn push_tree<'a>(
        &self,
        rows: &mut Vec<Row<'a>>,
        mut entry: ListedConversation<'a>,
        depth: usize,
        group: Option<&'a str>,
    ) {
        entry.depth = depth;
        entry.expanded = !entry.children.is_empty() && {
            let key = entry.conversation.key();
            self.opened_trees.contains(&key)
                || (!self.collapsed_trees.contains(&key)
                    && self.matcher.as_ref().is_some_and(|matcher| {
                        entry
                            .children
                            .iter()
                            .any(|child| tree_matches(child, matcher))
                    }))
        };
        // A collapsed row keeps its children to show whether one is running.
        let children = if entry.expanded {
            std::mem::take(&mut entry.children)
        } else {
            Vec::new()
        };
        rows.push(Row::Conversation { entry, group });
        for child in children {
            self.push_tree(rows, child, depth + 1, group);
        }
    }

    fn collapse_tree(&mut self) {
        let Some(Row::Conversation { entry, .. }) = self.selected() else {
            return;
        };
        let depth = entry.depth;
        if entry.expanded {
            let key = entry.conversation.key();
            self.opened_trees.remove(&key);
            if self.matcher.is_some() {
                self.collapsed_trees.insert(key);
            }
            return;
        }
        if depth == 0 {
            return;
        }
        let parent = self.rows()[..self.selected].iter().rposition(
            |row| matches!(row, Row::Conversation { entry, .. } if entry.depth + 1 == depth),
        );
        if let Some(parent) = parent {
            self.selected = parent;
            self.clear_preview();
        }
    }

    fn expand_tree(&mut self) {
        let Some(Row::Conversation { entry, .. }) = self.selected() else {
            return;
        };
        if entry.expanded {
            self.selected += 1;
            self.clear_preview();
        } else if entry.child_count > 0 {
            let key = entry.conversation.key();
            self.collapsed_trees.remove(&key);
            self.opened_trees.insert(key);
        }
    }

    /// Opens whatever hides a conversation, or nothing if it is not in the list.
    fn reveal(&mut self, key: &SessionKey, folder: &Path, group: Option<&str>) -> Option<usize> {
        let (expanded, opened) = (self.expanded.clone(), self.opened_trees.clone());
        let ancestors = self.catalog.ancestors(key);
        let folder = ancestors.last().map_or(folder, |root| &root.folder);
        self.expanded.insert(folder.to_owned());
        self.opened_trees
            .extend(ancestors.into_iter().map(|row| row.key()));
        let id = RowId::Conversation(key.clone());
        let rows = self.rows();
        let position = rows
            .iter()
            .position(|row| row.group() == group && id.matches(row))
            .or_else(|| rows.iter().position(|row| id.matches(row)));
        if position.is_none() {
            (self.expanded, self.opened_trees) = (expanded, opened);
        }
        position
    }

    pub fn selected(&self) -> Option<Row<'_>> {
        self.rows().into_iter().nth(self.selected)
    }

    /// Keeps the cursor on its row, even if a change hides it: a new
    /// conversation can push it under "More", or a parent can take it in.
    fn preserve_selection(&mut self, update: impl FnOnce(&mut Self)) {
        let previous = self.selected().map(|row| {
            (
                row.id(),
                row.folder().map(Path::to_owned),
                row.group().map(str::to_owned),
            )
        });
        update(self);
        let position = previous.and_then(|(id, folder, group)| {
            let rows = self.rows();
            let position = rows
                .iter()
                .position(|row| row.group() == group.as_deref() && id.matches(row));
            match &id {
                RowId::Conversation(key) => {
                    drop(rows);
                    position.or_else(|| self.reveal(key, folder.as_deref()?, group.as_deref()))
                }
                _ => position.or_else(|| rows.iter().position(|row| id.matches(row))),
            }
        });
        self.selected = position.unwrap_or(0);
        if position.is_none() {
            self.clear_preview();
        }
    }

    fn update_search(&mut self, update: impl FnOnce(&mut Self)) {
        self.preserve_selection(|app| {
            update(app);
            app.collapsed_trees.clear();
            app.collapsed_groups.clear();
            let query = app.query.trim();
            app.matcher = (!query.is_empty()).then(|| {
                regex::RegexBuilder::new(&regex::escape(query))
                    .case_insensitive(true)
                    .build()
                    .expect("escaped text is a valid expression")
            });
        });
    }

    pub fn replace_catalog(&mut self, catalog: Catalog) {
        if self.live.as_ref().is_some_and(|p| p.failed()) {
            self.live = None;
        }
        if let Some(problem) = &catalog.problem {
            self.status = Some(problem.clone());
        }
        self.update_catalog(catalog);
    }

    pub fn update_catalog(&mut self, catalog: Catalog) {
        let active = (self.focus == Focus::Terminal)
            .then(|| self.selected_terminal())
            .flatten();
        let above = self.selected.saturating_sub(self.list.offset());
        self.preserve_selection(|app| app.catalog = catalog);
        if self.list.offset() != 0 {
            *self.list.offset_mut() = self.selected.saturating_sub(above);
        }
        if let Some(active) = active {
            if self
                .selected_terminal()
                .is_none_or(|target| target.address != active.address)
            {
                self.opened = Some(active);
            }
        }
        crate::catalog::release_scan_pages();
    }

    pub fn conversation(&self, key: &SessionKey) -> Option<ListedConversation<'_>> {
        self.catalog.conversation(key)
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

    pub fn key_event(&mut self, event: KeyEvent) -> Option<Action> {
        if let Some(done) = self.page.and_then(|page| page.raw_key(self, event)) {
            return done;
        }
        let shortcut = self.keys.for_event(event);
        let pending_sequence = self.pending_sequence.take();
        if self.browser.is_some() {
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
        let key = event.code;
        if self.typing() {
            let command = KeyModifiers::CONTROL | KeyModifiers::ALT;
            if event.modifiers.intersects(command) {
                return None;
            }
            if self.editing {
                self.search_key(key, shortcut);
                return None;
            }
            return self.menu_key(key, shortcut);
        }
        let sequence = if self.menu.is_none() {
            let disabled = self.page.map_or(&[][..], |_| Shortcut::PAGES);
            self.pending_sequence = pending_sequence;
            self.keys
                .for_sequence(event, &mut self.pending_sequence, disabled)
        } else {
            None
        };
        if self.pending_sequence.is_some() {
            return None;
        }
        // Menus with many options continue after the numbers with letters.
        let shortcut = match (&self.menu, key) {
            (Some(menu), KeyCode::Char(key)) if menu.offers(key) => Shortcut::Number,
            _ => sequence.or(shortcut)?,
        };
        if self.focus == Focus::List && !matches!(shortcut, Shortcut::Narrow | Shortcut::Widen) {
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
                self.menu_key(key, Some(shortcut))
            } else {
                None
            };
        }
        self.status = None;
        if let Some(page) = self.page {
            let length = page.len(self);
            return match self.moved(shortcut, self.page_row(), length) {
                Some(row) if length > 0 => {
                    self.page_list.select(Some(row));
                    None
                }
                _ => page.key(self, shortcut, key),
            };
        }
        if let Some(row) = self.moved(shortcut, self.selected, self.rows().len()) {
            self.select(row);
            return None;
        }
        match shortcut {
            Shortcut::Narrow | Shortcut::Widen => {
                self.list_percent = if shortcut == Shortcut::Narrow {
                    self.list_percent.saturating_sub(5).max(15)
                } else {
                    (self.list_percent + 5).min(85)
                };
                return Some(Action::SaveWidth(self.list_percent));
            }
            Shortcut::Manage => self.menu = Some(self.manage_menu()),
            Shortcut::Schedules => {
                self.schedules = Default::default();
                self.open_page(&schedules::Schedules);
                return Some(Action::RefreshSchedules);
            }
            Shortcut::Usage => {
                self.open_page(&usage::Usage);
                return Some(Action::RefreshUsage);
            }
            Shortcut::Reload => return Some(Action::Refresh),
            Shortcut::ScrollUp => self.scroll_preview(true),
            Shortcut::ScrollDown => self.scroll_preview(false),
            Shortcut::Search => self.editing = true,
            Shortcut::Escape => self.update_search(|app| app.query.clear()),
            Shortcut::CursorLeft
            | Shortcut::Collapse
            | Shortcut::CursorRight
            | Shortcut::Expand => {
                let open = matches!(shortcut, Shortcut::CursorRight | Shortcut::Expand);
                if matches!(self.selected(), Some(Row::Group { .. })) {
                    return self.set_group_expanded(open);
                }
                if open {
                    self.expand_tree();
                } else {
                    self.collapse_tree();
                }
            }
            Shortcut::Keys => self.open_page(&key_editor::Keys),
            Shortcut::Menu => self.activate(),
            Shortcut::Enter => match self.selected() {
                Some(Row::Conversation { entry, .. }) if !entry.conversation.subagent => {
                    return self.open_conversation(entry.conversation.key());
                }
                Some(Row::Shell { terminal, .. }) => self.focus_terminal(shell_target(terminal)),
                Some(Row::Conversation { entry, .. }) => {
                    let message = if entry.conversation.is_run() {
                        text::RUN_READ_ONLY
                    } else {
                        text::SUBAGENT_READ_ONLY
                    };
                    self.status(message.get().into());
                }
                _ => self.activate(),
            },
            Shortcut::New => {
                self.menu = self.new_folder().map(|folder| self.new_menu(folder));
            }
            _ => {}
        }
        None
    }

    /// Where a shortcut moves the cursor of a list.
    fn moved(&self, shortcut: Shortcut, from: usize, length: usize) -> Option<usize> {
        let half_page = (self.page_height / 2).max(1);
        let to = match shortcut {
            Shortcut::First => 0,
            Shortcut::Last => usize::MAX,
            Shortcut::Up => from.saturating_sub(1),
            Shortcut::Down => from + 1,
            Shortcut::HalfUp => from.saturating_sub(half_page),
            Shortcut::HalfDown => from + half_page,
            _ => return None,
        };
        Some(to.min(length.saturating_sub(1)))
    }

    /// Moves the cursor to another conversation, folder or terminal.
    fn select(&mut self, row: usize) {
        // Moving away cancels selecting a shell once its launch refresh lands.
        if self.selected != row {
            self.opened = None;
            self.clear_preview();
        }
        self.selected = row;
    }

    pub fn mouse(&mut self, mouse: MouseEvent, area: Rect) -> Option<Action> {
        if matches!(mouse.kind, MouseEventKind::Down(_)) {
            self.pending_sequence = None;
        }
        if self.browser.is_some() {
            return None;
        }
        if let Some(page) = self.page {
            if self.menu.is_none() && mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                page.click(self, (mouse.column, mouse.row).into());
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
                match live.link_mouse(mouse, inner, self.focus == Focus::Terminal) {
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
                    if index < self.rows().len() {
                        self.select(index);
                    }
                }
            }
            MouseEventKind::Down(MouseButton::Left) if right.contains(point) => {
                if let Some(target) = self.selected_terminal() {
                    self.captured_left_click = true;
                    self.focus_terminal(target);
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
            Some(Shortcut::Enter) => {
                self.editing = false;
            }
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
        if self.focus == Focus::Terminal {
            if let Some(live) = &mut self.live {
                live.paste(text);
            }
            return;
        }
        if let Some(menu) = &mut self.menu {
            menu.paste(text);
        } else if let Some(browser) = &mut self.browser {
            browser.paste(text);
        } else if self.editing {
            self.update_search(|app| app.query.extend(text.chars().filter(|c| !c.is_control())));
        }
    }

    fn new_folder(&self) -> Option<PathBuf> {
        self.selected()
            .filter(|row| !matches!(row, Row::Shell { .. }))
            .and_then(|row| row.folder().map(Path::to_owned))
    }

    fn clear_preview(&mut self) {
        self.preview = None;
        self.preview_back = 0;
        self.preview_limit = 0;
    }

    /// Reads only when the selected transcript changes or a page is requested.
    fn load_preview(&mut self) {
        let Some(Row::Conversation { entry, .. }) = self.selected().filter(|_| self.live.is_none())
        else {
            self.clear_preview();
            return;
        };
        let row = entry.conversation;
        let known = self.preview.as_ref().is_some_and(|(key, at, _)| {
            key.agent == row.agent && key.id == row.id && *at == row.updated_at_ms
        });
        if !known {
            let page = row
                .agent
                .preview_page(row, PreviewFrom::Latest)
                .unwrap_or_default();
            let preview = (row.key(), row.updated_at_ms, page);
            self.clear_preview();
            self.preview = Some(preview);
        }
    }

    fn scroll_preview(&mut self, up: bool) {
        self.load_preview();
        let Some((_, _, page)) = &self.preview else {
            return;
        };
        let from = if up && self.preview_back >= self.preview_limit {
            page.older.map(PreviewFrom::Before)
        } else if !up && self.preview_back == 0 {
            page.newer.map(PreviewFrom::After)
        } else {
            self.preview_back = if up {
                self.preview_back + 1
            } else {
                self.preview_back - 1
            };
            return;
        };
        if let (Some(from), Some(Row::Conversation { entry, .. })) = (from, self.selected()) {
            let row = entry.conversation;
            if let Some(page) = row.agent.preview_page(row, from) {
                self.preview = Some((row.key(), row.updated_at_ms, page));
                self.preview_back = if up { 0 } else { usize::MAX };
            }
        }
    }
}

fn shell_target(terminal: &HcTerminal) -> OpenedTerminal {
    OpenedTerminal {
        name: terminal.shell_label(),
        address: terminal.address.clone(),
        cwd: terminal.current_dir().map(Path::to_owned),
    }
}

fn tree_matches(row: &ListedConversation<'_>, matcher: &regex::Regex) -> bool {
    row.title.is_some_and(|title| matcher.is_match(title))
        || row
            .children
            .iter()
            .any(|child| tree_matches(child, matcher))
}

fn row_title<'a>(row: &ListedConversation<'a>) -> &'a str {
    row.title.unwrap_or(text::UNTITLED.get())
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
                    transcript: None,
                    parent: None,
                    subagent: false,
                    run_active: false,
                })
                .collect();
            Catalog::new(&paths, State::default(), conversations, vec![])
        };
        let mut app = App::new(catalog(5), home.clone());
        app.selected = 5;
        *app.list.offset_mut() = 3;

        app.update_catalog(catalog(6));

        assert!(
            matches!(app.selected(), Some(Row::Conversation { entry, .. }) if entry.conversation.id == "1")
        );
        assert_eq!(app.selected - app.list.offset(), 2);
    }
}
