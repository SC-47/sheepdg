use std::{
    cmp::Reverse,
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::Result;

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
    search_text: Option<BTreeMap<SessionKey, String>>,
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
            .max()
    }

    fn has_running(&self) -> bool {
        self.conversations
            .first()
            .is_some_and(ListedConversation::running)
    }
}

impl Catalog {
    pub fn load(paths: &Paths, hc: &impl Herdr) -> Result<Self> {
        Self::load_with_text(paths, hc, false)
    }

    pub fn load_with_text(paths: &Paths, hc: &impl Herdr, index_text: bool) -> Result<Self> {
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
                    if !conversation.folder.starts_with(&incognito) {
                        index.insert(conversation.key(), text);
                    }
                }
                conversation
            })
            .collect();
        let mut terminals = hc.live_terminals()?;
        crate::codex::link_live_threads(&paths.codex_home, hc, &mut terminals)?;
        let mut catalog = Self::new(paths, config, state, conversations, terminals);
        catalog.search_text = search_text;
        Ok(catalog)
    }

    pub(crate) fn indexed(&self) -> bool {
        self.search_text.is_some()
    }

    pub(crate) fn contains_text(&self, conversation: &Conversation, query: &str) -> bool {
        self.search_text
            .as_ref()
            .and_then(|text| text.get(&conversation.key()))
            .is_some_and(|text| text.contains(query))
    }

    pub fn new(
        paths: &Paths,
        config: Config,
        state: State,
        conversations: Vec<Conversation>,
        terminals: Vec<HcTerminal>,
    ) -> Self {
        let mut live = BTreeMap::<SessionKey, HcTerminal>::new();
        for terminal in terminals {
            if let Some(key) = terminal.session_key() {
                if live.get(&key).is_none_or(|existing| {
                    (terminal.created_ms, &terminal.address)
                        > (existing.created_ms, &existing.address)
                }) {
                    live.insert(key, terminal);
                }
            }
        }
        Self {
            incognito: paths.incognito_folder(),
            interactive_only: config.interactive_only,
            state,
            conversations,
            live,
            search_text: None,
        }
    }

    pub fn interactive_only(&self) -> bool {
        self.interactive_only
    }

    pub fn toggle_interactive_only(&mut self) {
        self.interactive_only = !self.interactive_only;
    }

    pub(crate) fn detach_hint_hidden(&self) -> bool {
        self.state.hide_detach_hint
    }

    pub(crate) fn hide_detach_hint(&mut self) {
        self.state.hide_detach_hint = true;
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
        self.groups_matching(|_, _| true)
    }

    pub(crate) fn groups_matching(
        &self,
        include: impl Fn(&Path, Option<&ListedConversation<'_>>) -> bool,
    ) -> Vec<FolderGroup<'_>> {
        let mut groups = BTreeMap::<&Path, Vec<ListedConversation<'_>>>::new();
        let visible = |folder: &Path| {
            !folder.starts_with(&self.incognito) && !self.state.hidden_folders.contains(folder)
        };
        for folder in self
            .state
            .pinned_folders
            .iter()
            .chain(&self.state.recent_folders)
        {
            if visible(folder) && include(folder, None) {
                groups.entry(folder).or_default();
            }
        }
        for conversation in &self.conversations {
            if (self.interactive_only && !conversation.interactive)
                || !visible(&conversation.folder)
            {
                continue;
            }
            let key = conversation.key();
            if self.state.deleted_at(&key).is_none() {
                let entry = ListedConversation {
                    conversation,
                    title: conversation.title(self.state.rename_for(&key)),
                    terminal: self.live.get(&key),
                };
                if include(&conversation.folder, Some(&entry)) {
                    groups.entry(&conversation.folder).or_default().push(entry);
                }
            }
        }

        let mut folders: Vec<_> = groups
            .into_iter()
            .map(|(folder, mut conversations)| {
                conversations.sort_by_key(|row| {
                    (
                        Reverse(row.running()),
                        Reverse(row.conversation.updated_at_ms),
                        row.conversation.agent,
                        &row.conversation.id,
                    )
                });
                FolderGroup {
                    folder,
                    pinned: self.pinned(folder),
                    recent_rank: self
                        .state
                        .recent_folders
                        .iter()
                        .position(|recent| recent == folder),
                    conversations,
                }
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
