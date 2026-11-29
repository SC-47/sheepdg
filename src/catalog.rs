use std::{
    cmp::Reverse,
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::Result;

use crate::{
    read_claude, read_codex, Config, Conversation, HcClient, HcTerminal, Paths, SessionKey, State,
    Store,
};

const FOLDER_LIMIT: usize = 5;

pub struct Catalog {
    incognito: PathBuf,
    interactive_only: bool,
    state: State,
    conversations: Vec<Conversation>,
    live: BTreeMap<SessionKey, HcTerminal>,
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
    pub fn load(paths: &Paths, hc: &HcClient) -> Result<Self> {
        let config = Config::load(paths)?;
        let state = Store::new(paths).load()?;
        let mut conversations = read_claude(&paths.claude_home)?;
        conversations.extend(read_codex(&paths.codex_home)?);
        let terminals = hc.live_terminals()?;
        Ok(Self::new(paths, config, state, conversations, terminals))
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
        }
    }

    pub fn interactive_only(&self) -> bool {
        self.interactive_only
    }

    pub fn toggle_interactive_only(&mut self) {
        self.interactive_only = !self.interactive_only;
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
                    pinned: self.state.pinned_folders.contains(folder),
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
                Reverse(group.has_running()),
                Reverse(group.newest()),
                group.folder,
            )
        });
        folders
    }
}
