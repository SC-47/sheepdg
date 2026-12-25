use std::{
    cmp::Reverse,
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::error::Result;

use crate::{
    hc::{link_live_threads, match_pending_threads},
    transcript::Transcripts,
    Agent, Conversation, HcTerminal, Herdr, Paths, SessionKey, State, Store,
};

const FOLDER_LIMIT: usize = 5;

pub struct Catalog {
    incognito: PathBuf,
    state: State,
    conversations: Vec<Arc<Conversation>>,
    live: BTreeMap<SessionKey, HcTerminal>,
    shells: Vec<HcTerminal>,
    idle: Vec<String>,
    working: bool,
}

#[derive(Clone)]
pub struct ListedConversation<'a> {
    pub conversation: &'a Conversation,
    pub title: Option<&'a str>,
    pub terminal: Option<&'a HcTerminal>,
    /// Conversations derived from this one that are not rows of their own yet.
    pub(crate) children: Vec<ListedConversation<'a>>,
    /// Levels below a conversation without a listed parent.
    pub depth: usize,
    pub child_count: usize,
    /// Whether the rows of the children follow this one.
    pub expanded: bool,
}

impl<'a> ListedConversation<'a> {
    pub(crate) fn new(
        conversation: &'a Conversation,
        title: Option<&'a str>,
        terminal: Option<&'a HcTerminal>,
    ) -> Self {
        Self {
            conversation,
            title,
            terminal,
            children: Vec::new(),
            depth: 0,
            child_count: 0,
            expanded: false,
        }
    }

    pub fn running(&self) -> bool {
        self.terminal.is_some()
    }

    /// Whether this conversation or a collapsed one below it is running.
    pub(crate) fn any_running(&self) -> bool {
        self.running() || self.children.iter().any(Self::any_running)
    }

    fn newest(&self) -> i64 {
        self.children
            .iter()
            .map(Self::newest)
            .fold(self.conversation.updated_at_ms, i64::max)
    }
}

/// Running conversations first, then the latest activity in each tree.
fn sort_conversations(rows: &mut [ListedConversation<'_>]) {
    rows.sort_by_cached_key(|row| {
        (
            Reverse(row.any_running()),
            Reverse(row.newest()),
            row.conversation.key(),
        )
    });
}

/// Links each row to its listed parent. A row whose parent is not listed, or
/// that is its own ancestor, has none.
fn parents(rows: &[ListedConversation<'_>]) -> Vec<Option<usize>> {
    let index: BTreeMap<_, _> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| ((row.conversation.agent, row.conversation.id.as_str()), i))
        .collect();
    let mut parents: Vec<_> = rows
        .iter()
        .map(|row| {
            let parent = row.conversation.parent.as_ref()?;
            index.get(&(parent.agent, parent.id.as_str())).copied()
        })
        .collect();
    for row in 0..parents.len() {
        let mut ancestor = parents[row];
        // Another row's cycle cannot be longer than the list.
        for _ in 0..parents.len() {
            match ancestor {
                Some(at) if at != row => ancestor = parents[at],
                _ => break,
            }
        }
        if ancestor == Some(row) {
            parents[row] = None;
        }
    }
    parents
}

pub(crate) struct TrashedConversation<'a> {
    pub key: SessionKey,
    pub title: Option<&'a str>,
    pub deleted_at: i64,
    pub running: bool,
}

pub struct FolderGroup<'a> {
    pub folder: &'a Path,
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
            .map(ListedConversation::newest)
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
                .is_some_and(ListedConversation::any_running)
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
    pub fn load(paths: &Paths, hc: &impl Herdr) -> Result<Self> {
        let conversations = read_conversations(paths, &mut BTreeMap::new())?;
        let state = Store::new(paths).load()?;
        Self::from_rows(paths, state, conversations, Vec::new()).with_live_terminals(
            paths,
            hc,
            hc.live_terminals()?,
        )
    }

    pub(crate) fn with_live_terminals(
        mut self,
        paths: &Paths,
        hc: &impl Herdr,
        mut terminals: Vec<HcTerminal>,
    ) -> Result<Self> {
        let links: Vec<_> = [Agent::Claude, Agent::Codex]
            .into_iter()
            .flat_map(|agent| {
                match_pending_threads(
                    &terminals,
                    agent,
                    self.conversations
                        .iter()
                        .filter(move |row| row.agent == agent && row.parent.is_none())
                        .map(|row| (row.id.as_str(), row.folder.as_path(), row.created_at_ms)),
                )
            })
            .collect();
        let newly_linked_private = links.iter().filter_map(|(index, id)| {
            let terminal = &terminals[*index];
            terminal.live_incognito_agent()?;
            let (agent, _) = terminal.pending_launch()?;
            Some(SessionKey {
                agent,
                id: id.clone(),
            })
        });
        let private: Vec<_> = terminals
            .iter()
            .filter(|terminal| terminal.live_incognito_agent().is_some())
            .filter_map(HcTerminal::session_key)
            .chain(newly_linked_private)
            .filter(|key| !self.state.incognito(key))
            .collect();
        if !private.is_empty() {
            Store::new(paths).update(|state| {
                for key in &private {
                    state.remember_incognito(key);
                }
                Ok(())
            })?;
        }
        link_live_threads(hc, &mut terminals, links)?;
        self.set_terminals(terminals);
        Ok(self)
    }

    /// The listed conversations, most recent first.
    pub(crate) fn searchable(&self) -> Vec<Arc<Conversation>> {
        let listed = self.conversations.iter();
        let mut rows: Vec<_> = listed
            .filter(|row| self.listed(row).is_some())
            .cloned()
            .collect();
        rows.sort_by_key(|row| Reverse(row.updated_at_ms));
        rows
    }

    pub fn new(
        paths: &Paths,
        state: State,
        conversations: Vec<Conversation>,
        terminals: Vec<HcTerminal>,
    ) -> Self {
        Self::from_rows(
            paths,
            state,
            conversations.into_iter().map(Arc::new).collect(),
            terminals,
        )
    }

    pub(crate) fn from_rows(
        paths: &Paths,
        state: State,
        conversations: Vec<Arc<Conversation>>,
        terminals: Vec<HcTerminal>,
    ) -> Self {
        let mut catalog = Self {
            incognito: paths.incognito_folder(),
            state,
            conversations,
            live: BTreeMap::new(),
            shells: Vec::new(),
            idle: Vec::new(),
            working: false,
        };
        catalog.set_terminals(terminals);
        catalog
    }

    fn set_terminals(&mut self, terminals: Vec<HcTerminal>) {
        self.working = terminals.iter().any(|terminal| {
            terminal
                .status
                .as_ref()
                .is_some_and(|status| status.state == "working")
        });
        self.idle = terminals
            .iter()
            .filter(|terminal| {
                // Closing an incognito conversation deletes its records.
                terminal.idle(&terminals) && terminal.live_incognito_agent().is_none()
            })
            .map(|terminal| terminal.address.clone())
            .collect();
        self.live.clear();
        self.shells.clear();
        for terminal in terminals {
            let key = terminal.session_key();
            if let Some(key) = &key {
                if terminal.live_incognito_agent().is_some() {
                    self.state.remember_incognito(key);
                }
            }
            if self.terminal_row_folder(&terminal).is_some() {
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

    fn terminal_row_folder<'a>(&'a self, terminal: &'a HcTerminal) -> Option<&'a Path> {
        if terminal.live_incognito_agent().is_some() {
            return Some(&self.incognito);
        }
        terminal
            .shell_folder()
            .filter(|folder| self.visible_folder(folder))
    }

    fn visible_folder(&self, folder: &Path) -> bool {
        !folder.starts_with(&self.incognito) && !self.state.hidden_folders.contains(folder)
    }

    fn listed<'a>(&'a self, conversation: &'a Conversation) -> Option<ListedConversation<'a>> {
        let key = conversation.key();
        let visible = if conversation.subagent {
            // A subagent belongs to its conversation, wherever it worked.
            !conversation.folder.starts_with(&self.incognito)
                && conversation.parent.as_ref().is_some_and(|parent| {
                    self.conversation(parent)
                        .is_some_and(|parent| !parent.conversation.subagent)
                })
        } else {
            self.visible_folder(&conversation.folder)
        };
        if !visible || self.state.deleted_at(&key).is_some() || self.state.incognito(&key) {
            return None;
        }
        Some(ListedConversation::new(
            conversation,
            conversation.title(self.state.rename_for(&key)),
            self.live.get(&key),
        ))
    }

    pub(crate) fn history(&self) -> impl Iterator<Item = ListedConversation<'_>> {
        self.conversations.iter().filter_map(|row| self.listed(row))
    }

    /// The listed conversations above this one, nearest first.
    pub(crate) fn ancestors(&self, key: &SessionKey) -> Vec<&Conversation> {
        let rows: Vec<_> = self.history().collect();
        let parents = parents(&rows);
        let mut ancestors = Vec::new();
        let mut at = rows
            .iter()
            .position(|row| row.conversation.key() == *key)
            .and_then(|row| parents[row]);
        while let Some(row) = at {
            ancestors.push(rows[row].conversation);
            at = parents[row];
        }
        ancestors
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

    /// Whether an agent in any terminal is working on its turn.
    pub(crate) fn working(&self) -> bool {
        self.working
    }

    /// Terminals of conversations that can be closed and resumed later.
    pub(crate) fn idle_terminals(&self) -> impl Iterator<Item = &str> {
        self.idle.iter().map(String::as_str)
    }

    pub(crate) fn usage_shows_used(&self) -> bool {
        self.state.usage_shows_used
    }

    pub(crate) fn trash(&self) -> Vec<TrashedConversation<'_>> {
        let mut rows: Vec<_> = self
            .state
            .trashed_sessions()
            .filter(|(key, _)| !self.state.incognito(key))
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
            conversations: Vec::new(),
            shells: Vec::new(),
        };
        for folder in &self.state.pinned_folders {
            if self.visible_folder(folder) && include(folder, None) {
                groups.entry(folder).or_insert_with(|| group(folder));
            }
        }
        for entry in self.trees(&include) {
            let folder = &entry.conversation.folder;
            groups
                .entry(folder)
                .or_insert_with(|| group(folder))
                .conversations
                .push(entry);
        }
        for terminal in &self.shells {
            if let Some(folder) = self
                .terminal_row_folder(terminal)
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
                sort_conversations(&mut group.conversations);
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

    /// Nests every included conversation under its parent, whatever folder it
    /// worked in. A parent stays when only a conversation below it is included.
    fn trees(
        &self,
        include: impl Fn(&Path, Option<&ListedConversation<'_>>) -> bool,
    ) -> Vec<ListedConversation<'_>> {
        let rows: Vec<_> = self.history().collect();
        let parents = parents(&rows);
        let mut kept = vec![false; rows.len()];
        for (i, row) in rows.iter().enumerate() {
            let mut root = i;
            while let Some(parent) = parents[root] {
                root = parent;
            }
            let own = &row.conversation.folder;
            let shown = &rows[root].conversation.folder;
            if include(shown, Some(row)) || (own != shown && include(own, Some(row))) {
                let mut at = Some(i);
                while let Some(row) = at.filter(|&row| !kept[row]) {
                    kept[row] = true;
                    at = parents[row];
                }
            }
        }
        let mut below = vec![Vec::new(); rows.len()];
        let mut order = Vec::new();
        for i in (0..rows.len()).filter(|&i| kept[i]) {
            match parents[i] {
                Some(parent) => below[parent].push(i),
                None => order.push(i),
            }
        }
        let roots = order.clone();
        let mut next = 0;
        while let Some(&row) = order.get(next) {
            order.extend(&below[row]);
            next += 1;
        }
        // Finish the deepest rows first, so each parent takes complete children.
        let mut rows: Vec<_> = rows.into_iter().map(Some).collect();
        for &row in order.iter().rev() {
            let mut children: Vec<_> = below[row].iter().filter_map(|&i| rows[i].take()).collect();
            sort_conversations(&mut children);
            if let Some(row) = &mut rows[row] {
                row.child_count = children.len();
                row.children = children;
            }
        }
        roots.into_iter().filter_map(|i| rows[i].take()).collect()
    }
}

/// Reads the conversations of all agents, ordered by agent and ID.
pub fn read_conversations(
    paths: &Paths,
    transcripts: &mut BTreeMap<Agent, Transcripts>,
) -> Result<Vec<Arc<Conversation>>> {
    let claude = transcripts.entry(Agent::Claude).or_default();
    let mut rows = crate::claude::list(&paths.claude_home, claude)?;
    let codex = transcripts.entry(Agent::Codex).or_default();
    rows.extend(crate::codex::list(&paths.codex_home, codex)?);
    release_scan_pages();
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapper_cwd_links_private_codex_threads_without_hiding_the_folder() {
        use std::{cell::RefCell, fs};

        struct FakeHerdr {
            terminals: Vec<HcTerminal>,
            labels: RefCell<Vec<(String, String)>>,
        }

        impl Herdr for FakeHerdr {
            fn live_terminals(&self) -> Result<Vec<HcTerminal>> {
                Ok(self.terminals.clone())
            }

            fn start(&self, _: crate::StartTerminal<'_>) -> Result<crate::OpenedTerminal> {
                panic!("unexpected launch")
            }

            fn label_session(&self, address: &str, id: &str) -> Result<()> {
                self.labels.borrow_mut().push((address.into(), id.into()));
                Ok(())
            }
        }

        let root = tempfile::tempdir_in(".").unwrap();
        let home = root.path().canonicalize().unwrap();
        let paths = Paths::new(home.clone(), &home, &home);
        let rollouts = paths.codex_home.join("sessions");
        fs::create_dir_all(&rollouts).unwrap();
        let work = home.join("wrapper-work");
        for (id, started, prompt) in [
            ("public", "2026-01-01T00:00:00Z", "public needle"),
            ("private", "2026-01-01T00:00:02Z", "private needle"),
        ] {
            let meta = serde_json::json!({"type":"session_meta","payload":{
                "id":id,"cwd":work,"source":"cli","timestamp":started
            }});
            let message = serde_json::json!({"type":"event_msg","payload":{
                "type":"user_message","message":prompt
            }});
            fs::write(
                rollouts.join(format!("{id}.jsonl")),
                format!("{meta}\n{message}\n"),
            )
            .unwrap();
        }
        let hc = FakeHerdr {
            terminals: vec![serde_json::from_value(serde_json::json!({
                "address":"t1","state":"live","created_ms":1_767_225_601_000_i64,
                "cwd":paths.incognito_folder(), "foreground":{"cwd":work},
                "labels":{"sheepdg":"1","agent":"codex-incognito"}
            }))
            .unwrap()],
            labels: RefCell::default(),
        };
        let live = Catalog::load(&paths, &hc).unwrap();
        assert_eq!(*hc.labels.borrow(), [("t1".into(), "private".into())]);
        // The conversation stays private after its terminal has gone.
        let nothing = FakeHerdr {
            terminals: Vec::new(),
            labels: RefCell::default(),
        };
        let closed = Catalog::load(&paths, &nothing).unwrap();
        for catalog in [live, closed] {
            let ids: Vec<_> = catalog.history().map(|row| &row.conversation.id).collect();
            assert_eq!(ids, ["public"]);
            assert_eq!(catalog.searchable().len(), 1);
        }
    }

    #[test]
    fn closing_idle_conversations_leaves_incognito_ones_and_those_with_a_helper_open() {
        let home = PathBuf::from("/fixture");
        let paths = Paths::new(home.clone(), &home, &home);
        let mut terminals: Vec<HcTerminal> = ["claude", "helped", "claude-incognito"]
            .map(|agent| {
                serde_json::from_value(serde_json::json!({
                    "address": agent, "state": "live", "status": {"state": "done"},
                    "labels": {"sheepdg": "1", "agent": agent, "session_id": agent}
                }))
                .unwrap()
            })
            .into();
        let helper =
            r#"{"address":"t9","state":"live","parent":"helped","status":{"state":"working"}}"#;
        terminals.push(serde_json::from_str(helper).unwrap());
        let catalog = Catalog::new(&paths, State::default(), vec![], terminals);
        assert_eq!(catalog.idle_terminals().collect::<Vec<_>>(), ["claude"]);
    }
}
