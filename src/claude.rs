use std::{
    borrow::{Borrow, Cow},
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
};

use crate::error::Result;

use crate::{
    i18n::{text::read_path, LocalizedContext},
    source::{
        add_search_text, content_text, entries, jsonl, push_recent, render_value, text, timestamp,
        Times,
    },
    Agent, Conversation, Message, Role,
};

#[derive(Clone, Default, PartialEq)]
struct History {
    folder: PathBuf,
    first_prompt: Option<(i64, String)>,
    times: Times,
}

pub fn read_claude(home: &Path) -> Result<Vec<Conversation>> {
    read_claude_with_text(home, None, std::convert::identity, None)
}

/// Looks up the conversation an earlier reload built for a session ID.
pub(crate) type Reuse<'a, T> = &'a dyn Fn(&str) -> Option<T>;

/// Reads every transcript. With a cache and no search index, an unchanged
/// transcript reuses the conversation `reuse` returns for its session ID,
/// and an appended one parses only its new rows.
pub(crate) fn read_claude_with_text<T: Borrow<Conversation>>(
    home: &Path,
    mut index: Option<&mut crate::search::IndexBuilder<'_>>,
    retain: impl Fn(Conversation) -> T,
    cache: Option<(&mut ClaudeCache, Reuse<'_, T>)>,
) -> Result<Vec<T>> {
    let mut cache = cache.filter(|_| index.is_none());
    let mut previous = cache
        .as_mut()
        .map(|(cache, _)| std::mem::take(&mut cache.files))
        .unwrap_or_default();
    let history_path = home.join("history.jsonl");
    let history_stamp = std::fs::metadata(&history_path)
        .ok()
        .map(|metadata| (metadata.len(), metadata.modified().ok()));
    let cached_history = cache
        .as_mut()
        .and_then(|(cache, _)| cache.history.take())
        .filter(|(stamp, _)| history_stamp.is_some() && *stamp == history_stamp);
    let history = match cached_history {
        Some((_, history)) => history,
        None => std::sync::Arc::new(read_history(&history_path)?),
    };
    if let Some((cache, _)) = &mut cache {
        cache.history = Some((history_stamp, history.clone()));
    }

    let mut sessions = BTreeMap::<String, T>::new();
    for project in entries(&home.join("projects"))? {
        if !project.file_type()?.is_dir() {
            continue;
        }
        for file in entries(&project.path())? {
            let path = file.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "jsonl")
                && file.file_type()?.is_file()
            {
                if let Some((cache, reuse)) = &mut cache {
                    let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                        continue;
                    };
                    let metadata = file.metadata()?;
                    let (len, modified) = (metadata.len(), metadata.modified().ok());
                    let history = history.get(stem);
                    let old = previous.remove(&path);
                    let unchanged = old.as_ref().is_some_and(|old| {
                        old.len == len
                            && old.modified == modified
                            && old.history.as_ref() == history
                    });
                    let reused = match old.as_ref().filter(|_| unchanged) {
                        Some(CachedFile { id: None, .. }) => Some(None),
                        Some(CachedFile { id: Some(id), .. }) => reuse(id).map(Some),
                        None => None,
                    };
                    let (session, scan) = match reused {
                        Some(session) => (session, old.and_then(|old| old.scan)),
                        None => {
                            // A transcript that changes while sheepdg runs keeps its
                            // parse state, so the next append parses only new rows.
                            let changed = old.is_some();
                            let mut scan = old
                                .and_then(|old| old.scan)
                                .filter(|scan| scan.offset <= len)
                                .unwrap_or_default();
                            let tail = scan
                                .scan(&path, stem, None)
                                .localized_context(|| read_path(path.display()))?;
                            let session = scan.finish(tail, stem, history).map(&retain);
                            (session, changed.then_some(scan))
                        }
                    };
                    let id = session.as_ref().map(|session| session.borrow().id.clone());
                    cache.files.insert(
                        path.clone(),
                        CachedFile {
                            len,
                            modified,
                            history: history.cloned(),
                            id: id.clone(),
                            scan,
                        },
                    );
                    if let (Some(session), Some(id)) = (session, id) {
                        if sessions.get(&id).is_none_or(|old| {
                            session.borrow().updated_at_ms > old.borrow().updated_at_ms
                        }) {
                            sessions.insert(id, session);
                        }
                    }
                    continue;
                }
                if let Some((session, search_text)) = read_session(&path, &history, index.is_some())
                    .localized_context(|| read_path(path.display()))?
                {
                    let id = session.id.clone();
                    if sessions
                        .get(&id)
                        .is_none_or(|old| session.updated_at_ms > old.borrow().updated_at_ms)
                    {
                        if let Some(builder) = &mut index {
                            builder.record(
                                session.key(),
                                Some(&session.folder),
                                &[&search_text],
                            )?;
                        }
                        sessions.insert(id, retain(session));
                    }
                }
            }
        }
    }
    Ok(sessions.into_values().collect())
}

fn read_history(history_path: &Path) -> Result<BTreeMap<String, History>> {
    let mut history = BTreeMap::<String, History>::new();
    jsonl(history_path, |row| {
        let (Some(id), Some(folder), Some(at)) = (
            text(&row["sessionId"]),
            text(&row["project"]),
            row["timestamp"].as_i64(),
        ) else {
            return;
        };
        let session = history.entry(id.to_owned()).or_default();
        if session.times.last.is_none_or(|last| at >= last) {
            session.folder = folder.into();
        }
        session.times.record(at);
        if let Some(prompt) = text(&row["display"]) {
            if session
                .first_prompt
                .as_ref()
                .is_none_or(|(first, _)| at < *first)
            {
                session.first_prompt = Some((at, prompt.to_owned()));
            }
        }
    })
    .localized_context(|| read_path(history_path.display()))?;
    Ok(history)
}

fn read_session(
    path: &Path,
    history: &BTreeMap<String, History>,
    index_text: bool,
) -> Result<Option<(Conversation, String)>> {
    let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
        return Ok(None);
    };
    let mut scan = SessionScan::default();
    let mut search_text = String::new();
    let tail = scan.scan(path, stem, index_text.then_some(&mut search_text))?;
    Ok(scan
        .finish(tail, stem, history.get(stem))
        .map(|session| (session, search_text)))
}

/// Parsed state of one transcript up to `offset`, so an appended transcript
/// only needs its new rows parsed.
#[derive(Clone, Default)]
struct SessionScan {
    offset: u64,
    /// The bytes just before `offset`, to notice a rewritten transcript.
    fence: Vec<u8>,
    folder: Option<PathBuf>,
    relocated: Option<PathBuf>,
    native_title: Option<String>,
    agent_title: Option<String>,
    first_message: Option<String>,
    preview: VecDeque<Message>,
    times: Times,
    known_entrypoint: bool,
    interactive: bool,
    has_rows: bool,
}

const FENCE: usize = 64;

impl SessionScan {
    /// Parses complete rows after `offset` and returns a trailing row that has
    /// no newline yet. It is applied only to the finished copy, because a live
    /// writer may still be appending to it.
    fn scan(
        &mut self,
        path: &Path,
        stem: &str,
        mut search_text: Option<&mut String>,
    ) -> std::io::Result<Option<serde_json::Value>> {
        use std::io::{BufRead, Seek};
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut reader = std::io::BufReader::new(file);
        if self.offset > 0 {
            let mut fence = vec![0; self.fence.len()];
            reader.seek(std::io::SeekFrom::Start(self.offset - fence.len() as u64))?;
            if std::io::Read::read_exact(&mut reader, &mut fence).is_err() || fence != self.fence {
                *self = Self::default();
            }
        }
        reader.seek(std::io::SeekFrom::Start(self.offset))?;
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = reader.read_until(b'\n', &mut line)?;
            if read == 0 {
                return Ok(None);
            }
            if line.last() != Some(&b'\n') {
                return Ok(serde_json::from_slice(&line).ok());
            }
            self.offset += read as u64;
            let keep = line.len().min(FENCE);
            self.fence.clear();
            self.fence.extend_from_slice(&line[line.len() - keep..]);
            if let Ok(row) = serde_json::from_slice(&line) {
                self.row(&row, stem, search_text.as_deref_mut());
            }
        }
    }

    fn row(&mut self, row: &serde_json::Value, stem: &str, search_text: Option<&mut String>) {
        if row["isSidechain"] == true || text(&row["sessionId"]).is_some_and(|id| id != stem) {
            return;
        }
        self.has_rows = true;
        if let Some(cwd) = text(&row["cwd"]).filter(|cwd| {
            self.folder
                .as_ref()
                .is_none_or(|path| path.as_os_str() != *cwd)
        }) {
            self.folder = Some(PathBuf::from(cwd));
        }
        if let Some(at) = timestamp(&row["timestamp"]) {
            self.times.record(at);
        }
        match row["type"].as_str() {
            Some("relocated") => self.relocated = text(&row["relocatedCwd"]).map(PathBuf::from),
            Some("custom-title") => {
                self.native_title = text(&row["customTitle"]).map(str::to_owned);
            }
            Some("ai-title") => self.agent_title = text(&row["aiTitle"]).map(str::to_owned),
            Some("user" | "assistant") => {
                if let Some(entrypoint) = text(&row["entrypoint"]) {
                    self.known_entrypoint = true;
                    self.interactive |= matches!(entrypoint, "cli" | "claude-desktop");
                }
                if row["isMeta"] == true
                    || row["isCompactSummary"] == true
                    || row["promptSource"] == "system"
                    || row["isApiErrorMessage"] == true
                {
                    return;
                }
                let role = if row["type"] == "user" {
                    Role::User
                } else {
                    Role::Assistant
                };
                let mut search_text = search_text;
                if let Some(search_text) = search_text.as_deref_mut() {
                    if let Some(blocks) = row["message"]["content"].as_array() {
                        for block in blocks {
                            let extra = match block["type"].as_str().unwrap_or_default() {
                                "thinking" => render_value(&block["thinking"]),
                                kind if kind.ends_with("tool_use") => format!(
                                    "{} {}",
                                    render_value(&block["name"]),
                                    render_value(&block["input"])
                                ),
                                kind if kind.ends_with("tool_result") => {
                                    render_value(&block["content"])
                                }
                                _ => continue,
                            };
                            add_search_text(search_text, &extra);
                        }
                    }
                }
                let content = content_text(&row["message"]["content"], &["text"]);
                let content = match role {
                    Role::User => content.as_deref().and_then(user_text).map(str::to_owned),
                    Role::Assistant => content.map(Cow::into_owned),
                };
                if let Some(text) = content {
                    if role == Role::User {
                        self.first_message.get_or_insert_with(|| text.clone());
                    }
                    if let Some(search_text) = search_text {
                        add_search_text(search_text, &text);
                    }
                    push_recent(&mut self.preview, Message { role, text });
                }
            }
            _ => {}
        }
    }

    fn finish(
        &self,
        tail: Option<serde_json::Value>,
        stem: &str,
        history: Option<&History>,
    ) -> Option<Conversation> {
        let tailed;
        let scan = match tail {
            Some(row) => {
                let mut copy = self.clone();
                copy.row(&row, stem, None);
                tailed = copy;
                &tailed
            }
            None => self,
        };
        if !scan.has_rows {
            return None;
        }
        // Escaped project directory names cannot be reversed unambiguously.
        let folder = scan
            .relocated
            .clone()
            .or_else(|| scan.folder.clone())
            .or_else(|| history.map(|row| row.folder.clone()))?;
        let history_first = history.and_then(|row| row.times.first);
        let history_last = history.and_then(|row| row.times.last);
        let created_at_ms = scan.times.first.or(history_first).unwrap_or_default();
        Some(Conversation {
            agent: Agent::Claude,
            id: stem.to_owned(),
            folder,
            native_title: scan.native_title.clone(),
            agent_title: scan.agent_title.clone(),
            first_message: scan.first_message.clone().or_else(|| {
                history?
                    .first_prompt
                    .as_ref()
                    .map(|(_, prompt)| prompt.clone())
            }),
            created_at_ms,
            updated_at_ms: scan
                .times
                .last
                .into_iter()
                .chain(history_last)
                .max()
                .unwrap_or(created_at_ms),
            interactive: scan.interactive || (!scan.known_entrypoint && history.is_some()),
            preview: scan.preview.iter().cloned().collect(),
        })
    }
}

/// What the previous reload learned about each transcript file.
#[derive(Default)]
pub(crate) struct ClaudeCache {
    files: std::collections::HashMap<PathBuf, CachedFile>,
    history: Option<(HistoryStamp, std::sync::Arc<BTreeMap<String, History>>)>,
}

type HistoryStamp = Option<(u64, Option<std::time::SystemTime>)>;

struct CachedFile {
    len: u64,
    modified: Option<std::time::SystemTime>,
    history: Option<History>,
    id: Option<String>,
    /// Kept only for transcripts that changed while sheepdg was running.
    scan: Option<SessionScan>,
}

fn user_text(mut content: &str) -> Option<&str> {
    const REMINDER_START: &str = "<system-reminder>";
    const REMINDER_END: &str = "</system-reminder>";
    content = content.trim();
    while let Some((_, rest)) = content
        .strip_prefix(REMINDER_START)
        .and_then(|reminder| reminder.split_once(REMINDER_END))
    {
        content = rest.trim_start();
    }
    while let Some((rest, _)) = content
        .strip_suffix(REMINDER_END)
        .and_then(|reminder| reminder.rsplit_once(REMINDER_START))
    {
        content = rest.trim_end();
    }
    let local_output = [
        "<local-command-caveat>",
        "<local-command-stdout>",
        "<local-command-stderr>",
        "<command-name>",
        "<command-message>",
        "<command-args>",
    ];
    (!content.is_empty() && !local_output.iter().any(|tag| content.starts_with(tag)))
        .then_some(content)
}
