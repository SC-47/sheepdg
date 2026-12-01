use std::{
    cmp::Reverse,
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use crate::error::Result;

use crate::{
    claude::read_claude_with_text, codex::read_codex_with_text, Config, Conversation, HcTerminal,
    Herdr, Paths, SessionKey, State, Store,
};

const FOLDER_LIMIT: usize = 5;

pub struct Catalog {
    incognito: PathBuf,
    interactive_only: bool,
    state: State,
    conversations: Vec<Conversation>,
    live: BTreeMap<SessionKey, HcTerminal>,
    shells: Vec<HcTerminal>,
    search_text: Option<crate::search::Index>,
}

#[derive(Clone)]
pub struct ListedConversation<'a> {
    pub conversation: &'a Conversation,
    pub title: Option<&'a str>,
    pub terminal: Option<&'a HcTerminal>,
}

impl ListedConversation<'_> {
    pub fn running(&self) -> bool {
        self.terminal.is_some()
    }
}

pub(crate) struct TrashedConversation<'a> {
    pub key: SessionKey,
    pub title: Option<&'a str>,
    pub deleted_at: i64,
    pub running: bool,
}

pub struct FolderGroup<'a> {
    pub folder: &'a Path,
    pub pinned: bool,
    pub recent_rank: Option<usize>,
    conversations: Vec<ListedConversation<'a>>,
    pub shells: Vec<&'a HcTerminal>,
}

impl<'a> FolderGroup<'a> {
    pub fn visible(&self) -> &[ListedConversation<'a>] {
        &self.conversations[..self.conversations.len().min(FOLDER_LIMIT)]
    }

    pub fn more(&self) -> &[ListedConversation<'a>] {
        &self.conversations[self.conversations.len().min(FOLDER_LIMIT)..]
    }

    pub fn more_count(&self) -> usize {
        self.more().len()
    }

    fn newest(&self) -> Option<i64> {
        self.conversations
            .iter()
            .map(|row| row.conversation.updated_at_ms)
            .chain(
                self.shells
                    .iter()
                    .filter_map(|terminal| terminal.created_ms),
            )
            .max()
    }

    fn has_running(&self) -> bool {
        !self.shells.is_empty()
            || self
                .conversations
                .first()
                .is_some_and(ListedConversation::running)
    }
}

pub(crate) fn release_scan_pages() {
    // Transcript scans leave free pages between long-lived titles and
    // previews. Return them when the scan or catalog replacement finishes.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: malloc_trim takes no pointers and glibc synchronizes arenas.
    unsafe {
        libc::malloc_trim(0);
    }
}

impl Catalog {
    pub(crate) fn remember_folder(&mut self, folder: PathBuf) {
        self.state.remember_folder(folder);
    }

    pub fn load(paths: &Paths, hc: &impl Herdr) -> Result<Self> {
        Self::load_with_text(paths, hc, false)
    }

    pub fn load_with_text(paths: &Paths, hc: &impl Herdr, index_text: bool) -> Result<Self> {
        let catalog = Self::load_history(paths, index_text)?;
        catalog.with_live_terminals(paths, hc, hc.live_terminals()?)
    }

    pub(crate) fn with_live_terminals(
        mut self,
        paths: &Paths,
        hc: &impl Herdr,
        mut terminals: Vec<HcTerminal>,
    ) -> Result<Self> {
        crate::codex::link_live_threads(&paths.codex_home, hc, &mut terminals)?;
        self.set_terminals(terminals);
        Ok(self)
    }

    pub(crate) fn load_history(paths: &Paths, index_text: bool) -> Result<Self> {
        let config = Config::load(paths)?;
        let state = Store::new(paths).load()?;
        let mut rows = read_claude_with_text(&paths.claude_home, index_text)?;
        rows.extend(read_codex_with_text(&paths.codex_home, index_text)?);
        let mut search_text = index_text.then(BTreeMap::new);
        let incognito = paths.incognito_folder();
        let conversations = rows
            .into_iter()
            .map(|(conversation, text)| {
                if let Some(index) = &mut search_text {
                    let key = conversation.key();
                    if !conversation.folder.starts_with(&incognito)
                        && !state.hidden_folders.contains(&conversation.folder)
                        && state.deleted_at(&key).is_none()
                    {
                        index.insert(key, text);
                    }
                }
                conversation
            })
            .collect();
        let mut catalog = Self::new(paths, config, state, conversations, Vec::new());
        catalog.search_text = search_text.map(crate::search::Index::new).transpose()?;
        release_scan_pages();
        Ok(catalog)
    }

    pub(crate) fn indexed(&self) -> bool {
        self.search_text.is_some()
    }

    pub(crate) fn search(
        &self,
        matcher: &crate::search::Matcher,
    ) -> std::io::Result<BTreeMap<SessionKey, String>> {
        self.search_text
            .as_ref()
            .map_or_else(|| Ok(BTreeMap::new()), |index| index.find(matcher))
    }

    pub fn new(
        paths: &Paths,
        config: Config,
        state: State,
        conversations: Vec<Conversation>,
        terminals: Vec<HcTerminal>,
    ) -> Self {
        let mut catalog = Self {
            incognito: paths.incognito_folder(),
            interactive_only: config.interactive_only,
            state,
            conversations,
            live: BTreeMap::new(),
            shells: Vec::new(),
            search_text: None,
        };
        catalog.set_terminals(terminals);
        catalog
    }

    fn set_terminals(&mut self, terminals: Vec<HcTerminal>) {
        self.live.clear();
        self.shells.clear();
        for terminal in terminals {
            let key = terminal.session_key();
            if terminal
                .shell_folder()
                .is_some_and(|folder| self.visible_folder(folder))
            {
                if key.is_none() {
                    self.shells.push(terminal);
                    continue;
                }
                self.shells.push(terminal.clone());
            }
            if let Some(key) = key {
                if self.live.get(&key).is_none_or(|existing| {
                    (terminal.created_ms, &terminal.address)
                        > (existing.created_ms, &existing.address)
                }) {
                    self.live.insert(key, terminal);
                }
            }
        }
    }

    fn visible_folder(&self, folder: &Path) -> bool {
        !folder.starts_with(&self.incognito) && !self.state.hidden_folders.contains(folder)
    }

    fn listed<'a>(&'a self, conversation: &'a Conversation) -> Option<ListedConversation<'a>> {
        let key = conversation.key();
        if !self.visible_folder(&conversation.folder) || self.state.deleted_at(&key).is_some() {
            return None;
        }
        Some(ListedConversation {
            conversation,
            title: conversation.title(self.state.rename_for(&key)),
            terminal: self.live.get(&key),
        })
    }

    pub(crate) fn history(&self) -> impl Iterator<Item = ListedConversation<'_>> {
        self.conversations.iter().filter_map(|row| self.listed(row))
    }

    pub(crate) fn conversation(&self, key: &SessionKey) -> Option<ListedConversation<'_>> {
        self.conversations
            .iter()
            .find(|row| row.agent == key.agent && row.id == key.id)
            .and_then(|row| self.listed(row))
    }

    pub(crate) fn list_width_percent(&self) -> u16 {
        self.state.list_width_percent.unwrap_or(42).clamp(15, 85)
    }

    pub fn interactive_only(&self) -> bool {
        self.interactive_only
    }

    pub fn toggle_interactive_only(&mut self) {
        self.interactive_only = !self.interactive_only;
    }

    pub(crate) fn trash(&self) -> Vec<TrashedConversation<'_>> {
        let mut rows: Vec<_> = self
            .state
            .trashed_sessions()
            .map(|(key, deleted_at)| {
                let conversation = self
                    .conversations
                    .iter()
                    .find(|row| row.agent == key.agent && row.id == key.id);
                let rename = self.state.rename_for(&key);
                let title = conversation.and_then(|row| row.title(rename)).or(rename);
                let running = self.live.contains_key(&key);
                TrashedConversation {
                    key,
                    title,
                    deleted_at,
                    running,
                }
            })
            .collect();
        rows.sort_by(|a, b| (Reverse(a.deleted_at), &a.key).cmp(&(Reverse(b.deleted_at), &b.key)));
        rows
    }

    pub(crate) fn pinned(&self, folder: &Path) -> bool {
        self.pin_rank(folder).is_some()
    }

    fn pin_rank(&self, folder: &Path) -> Option<usize> {
        self.state
            .pinned_folders
            .iter()
            .position(|pin| pin == folder)
    }

    pub(crate) fn hidden_folders(&self) -> impl Iterator<Item = &Path> {
        self.state
            .hidden_folders
            .iter()
            .map(PathBuf::as_path)
            .filter(|folder| !folder.starts_with(&self.incognito))
    }

    pub fn groups(&self) -> Vec<FolderGroup<'_>> {
        self.groups_matching(|_, _| true, |_, _| true)
    }

    pub(crate) fn groups_matching(
        &self,
        include: impl Fn(&Path, Option<&ListedConversation<'_>>) -> bool,
        include_shell: impl Fn(&Path, &HcTerminal) -> bool,
    ) -> Vec<FolderGroup<'_>> {
        let mut groups = BTreeMap::<&Path, FolderGroup<'_>>::new();
        let group = |folder| FolderGroup {
            folder,
            pinned: self.pinned(folder),
            recent_rank: self
                .state
                .recent_folders
                .iter()
                .position(|recent| recent == folder),
            conversations: Vec::new(),
            shells: Vec::new(),
        };
        for folder in self
            .state
            .pinned_folders
            .iter()
            .chain(&self.state.recent_folders)
        {
            if self.visible_folder(folder) && include(folder, None) {
                groups.entry(folder).or_insert_with(|| group(folder));
            }
        }
        for entry in self.history() {
            let conversation = entry.conversation;
            if (!self.interactive_only || conversation.interactive)
                && include(&conversation.folder, Some(&entry))
            {
                groups
                    .entry(&conversation.folder)
                    .or_insert_with(|| group(&conversation.folder))
                    .conversations
                    .push(entry);
            }
        }
        for terminal in &self.shells {
            if let Some(folder) = terminal
                .shell_folder()
                .filter(|folder| include_shell(folder, terminal))
            {
                groups
                    .entry(folder)
                    .or_insert_with(|| group(folder))
                    .shells
                    .push(terminal);
            }
        }

        let mut folders: Vec<_> = groups
            .into_values()
            .map(|mut group| {
                group.conversations.sort_by_key(|row| {
                    (
                        Reverse(row.running()),
                        Reverse(row.conversation.updated_at_ms),
                        row.conversation.agent,
                        &row.conversation.id,
                    )
                });
                group
                    .shells
                    .sort_by_key(|terminal| (Reverse(terminal.created_ms), &terminal.address));
                group
            })
            .collect();
        folders.sort_by_key(|group| {
            (
                self.pin_rank(group.folder).unwrap_or(usize::MAX),
                Reverse(group.has_running()),
                Reverse(group.newest()),
                group.folder,
            )
        });
        folders
    }
}
