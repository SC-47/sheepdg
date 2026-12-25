mod decode;
mod index;

use decode::{nonblank, Content, Row};
pub(crate) use index::FileStamp;
use index::{ListRows, StartupIndex};
use std::{
    borrow::Borrow,
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs::{DirEntry, File},
    io::{self, BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use crate::error::Result;

use crate::{
    i18n::{text::read_path, LocalizedContext},
    source::{add_search_text, entries, jsonl, push_recent, render_value, text, Times},
    Agent, Conversation, Message, Role, SessionKey,
};

/// Directory levels below `projects` that can hold transcripts, including
/// `<project>/<id>/subagents/workflows/<run>`.
pub(crate) const DEPTH: usize = 8;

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
/// transcript reuses the conversation `reuse` returns for its session ID.
pub(crate) fn read_claude_with_text<T: Borrow<Conversation>>(
    home: &Path,
    mut index: Option<&mut crate::search::IndexBuilder<'_>>,
    retain: impl Fn(Conversation) -> T,
    cache: Option<(&mut ClaudeCache, Reuse<'_, T>)>,
) -> Result<Vec<T>> {
    let mut cache = cache.filter(|_| index.is_none());
    let mut startup = cache.as_mut().and_then(|(cache, _)| cache.startup.take());
    let mut previous = cache
        .as_mut()
        .map(|(cache, _)| std::mem::take(&mut cache.files))
        .unwrap_or_default();
    let history_path = home.join("history.jsonl");
    let history_stamp = std::fs::metadata(&history_path)
        .ok()
        .as_ref()
        .and_then(FileStamp::read);
    let old_history = cache.as_mut().and_then(|(cache, _)| cache.history.take());
    let history = match &old_history {
        Some(old) if history_stamp.is_some() && old.stamp == history_stamp => old.rows.clone(),
        _ => std::sync::Arc::new(read_history(&history_path)?),
    };
    if let Some((cache, _)) = &mut cache {
        cache.history = Some(CachedHistory {
            stamp: history_stamp,
            rows: history.clone(),
        });
    }

    let mut sessions = BTreeMap::<String, T>::new();
    let mut duplicates = HashSet::new();
    for project in entries(&home.join("projects"))? {
        if !project.file_type()?.is_dir() {
            continue;
        }
        for (file, parent) in transcripts(&project.path())? {
            let path = file.path();
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let mut search_text = String::new();
            let mut stamp = None;
            let reused = if let Some((_, reuse)) = &cache {
                stamp = FileStamp::read(&file.metadata()?);
                previous
                    .remove(&path)
                    .filter(|old| {
                        stamp.is_some()
                            && old.stamp == stamp
                            && old_history.as_ref().and_then(|old| old.rows.get(stem))
                                == history.get(stem)
                    })
                    .and_then(|old| {
                        if old.listed {
                            reuse(stem).map(Some)
                        } else {
                            Some(None)
                        }
                    })
            } else {
                None
            };
            let session = match reused {
                Some(session) => session,
                None => {
                    let (scan, checked) = read_transcript(
                        &path,
                        stem,
                        parent.as_deref(),
                        index.is_some().then_some(&mut search_text),
                        startup.as_mut(),
                        stamp,
                    )
                    .localized_context(|| read_path(path.display()))?;
                    stamp = checked;
                    scan.finish(stem, history.get(stem))
                        .map(|mut row| {
                            if let Some(id) = &parent {
                                row.agent_title = subagent_description(&path).or(row.agent_title);
                                row.parent = Some(SessionKey {
                                    agent: Agent::Claude,
                                    id: id.clone(),
                                });
                                row.subagent = true;
                            }
                            row
                        })
                        .map(&retain)
                }
            };
            if let Some((cache, _)) = &mut cache {
                cache.files.insert(
                    path.clone(),
                    CachedFile {
                        stamp,
                        listed: session.is_some(),
                    },
                );
            }
            let Some(session) = session else { continue };
            if let Some(old) = sessions.get(stem) {
                duplicates.insert(stem.to_owned());
                if session.borrow().updated_at_ms <= old.borrow().updated_at_ms {
                    continue;
                }
            }
            if let Some(builder) = &mut index {
                builder.record(
                    session.borrow().key(),
                    session
                        .borrow()
                        .parent
                        .as_ref()
                        .filter(|_| session.borrow().subagent),
                    Some(&session.borrow().folder),
                    &[&search_text],
                )?;
            }
            sessions.insert(stem.to_owned(), session);
        }
    }
    if let Some((cache, _)) = &mut cache {
        // The prior catalog holds only the winning row for a duplicate ID.
        cache.files.retain(|path, _| {
            !path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| duplicates.contains(stem))
        });
    }
    if let Some(index) = startup {
        // The catalog is also usable with a read-only data directory.
        let _ = index.save();
    }
    Ok(sessions.into_values().collect())
}

/// The transcripts of one project. A subagent's file comes with the ID of the
/// conversation that started it: `<id>/subagents/**/agent-*.jsonl`.
fn transcripts(project: &Path) -> io::Result<Vec<(DirEntry, Option<String>)>> {
    let mut files = Vec::new();
    for entry in entries(project)? {
        let kind = entry.file_type()?;
        if kind.is_file() && is_jsonl(&entry.path()) {
            files.push((entry, None));
        } else if kind.is_dir() {
            let Ok(parent) = entry.file_name().into_string() else {
                continue;
            };
            let mut pending = vec![entry.path().join("subagents")];
            while let Some(directory) = pending.pop() {
                for entry in entries(&directory)? {
                    let kind = entry.file_type()?;
                    if kind.is_dir() {
                        pending.push(entry.path());
                    } else if kind.is_file()
                        && is_jsonl(&entry.path())
                        && entry.file_name().to_string_lossy().starts_with("agent-")
                    {
                        files.push((entry, Some(parent.clone())));
                    }
                }
            }
        }
    }
    Ok(files)
}

fn is_jsonl(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "jsonl")
}

fn subagent_description(transcript: &Path) -> Option<String> {
    let meta = std::fs::read(transcript.with_extension("meta.json")).ok()?;
    let meta: serde_json::Value = serde_json::from_slice(&meta).ok()?;
    text(&meta["description"]).map(str::to_owned)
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

fn read_transcript(
    path: &Path,
    stem: &str,
    parent: Option<&str>,
    search_text: Option<&mut String>,
    mut index: Option<&mut StartupIndex>,
    stamp: Option<FileStamp>,
) -> io::Result<(SessionScan, Option<FileStamp>)> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok((SessionScan::default(), None))
        }
        Err(error) => return Err(error),
    };
    // Check the opened file too, in case the directory entry was replaced.
    let stamp = if stamp.is_some() {
        FileStamp::read(&file.metadata()?)
    } else {
        None
    };
    let mut cached = index.as_mut().and_then(|index| index.take(path, stamp));
    let mut scan = SessionScan::read(&file, stem, parent, search_text, cached.as_deref())?;
    let stable = stamp.is_some() && FileStamp::read(&file.metadata()?) == stamp;
    if !stable && cached.take().is_some() {
        scan = SessionScan::read(&file, stem, parent, None, None)?;
    }
    let stamp = stamp.filter(|_| stable);
    if let Some(index) = index {
        index.record(path, stamp, &scan.rows, cached);
    }
    Ok((scan, stamp))
}

#[derive(Default)]
struct SessionScan {
    rows: ListRows,
    folder: Option<PathBuf>,
    relocated: Option<PathBuf>,
    native_title: Option<String>,
    agent_title: Option<String>,
    first_message: Option<String>,
    preview: VecDeque<Message>,
    times: Times,
    forked_from: Option<String>,
    subagent: bool,
}

impl SessionScan {
    fn read(
        file: &File,
        stem: &str,
        parent: Option<&str>,
        mut search_text: Option<&mut String>,
        offsets: Option<&[u64]>,
    ) -> io::Result<Self> {
        let mut scan = Self {
            subagent: parent.is_some(),
            ..Self::default()
        };
        // Subagent rows carry the ID of the conversation that started them.
        let stem = parent.unwrap_or(stem);
        let mut reader = BufReader::new(file);
        reader.seek(SeekFrom::Start(0))?;
        let mut offset = 0;
        let mut line = Vec::new();
        let mut offsets = offsets.map(|rows| rows.iter());
        loop {
            if let Some(rows) = &mut offsets {
                let Some(&next) = rows.next() else { break };
                if next != offset {
                    reader.seek(SeekFrom::Start(next))?;
                    offset = next;
                }
            }
            line.clear();
            let read = reader.read_until(b'\n', &mut line)?;
            if read == 0 {
                break;
            }
            if let Some(search_text) = search_text.as_deref_mut() {
                if let Ok(value) = serde_json::from_slice(&line) {
                    let search = line.ends_with(b"\n").then_some((search_text, &value));
                    scan.row(Row::from_value(&value), stem, offset, search);
                }
            } else if let Some(row) = Row::decode(&line) {
                scan.row(row, stem, offset, None);
            }
            offset += read as u64;
        }
        Ok(scan)
    }

    fn row(
        &mut self,
        row: Row,
        stem: &str,
        offset: u64,
        mut search: Option<(&mut String, &serde_json::Value)>,
    ) {
        if (row.is_sidechain == Some(true) && !self.subagent)
            || nonblank(row.session_id.as_deref()).is_some_and(|id| id != stem)
        {
            return;
        }
        self.rows.first.get_or_insert(offset);
        if self.forked_from.is_none() {
            self.forked_from = row
                .forked_from
                .and_then(|fork| fork.session_id)
                .or_else(|| {
                    // Moved to the background, or started by an agent's command.
                    let mut origins = row.sessions.into_iter().flatten();
                    origins
                        .find(|origin| matches!(origin.via.as_deref(), Some("fork" | "subprocess")))
                        .and_then(|origin| origin.id)
                })
                .filter(|id| !id.trim().is_empty() && id != stem);
            if self.forked_from.is_some() {
                self.rows.forked = Some(offset);
            }
        }
        if let Some(cwd) = nonblank(row.cwd.as_deref()).filter(|cwd| {
            self.folder
                .as_ref()
                .is_none_or(|path| path.as_os_str() != *cwd)
        }) {
            self.rows.cwd = Some(offset);
            self.folder = Some(PathBuf::from(cwd));
        }
        if let Some(at) = row
            .timestamp
            .as_deref()
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp_millis())
        {
            if self.times.first.is_none_or(|first| at < first) {
                self.rows.earliest = Some(offset);
            }
            if self.times.last.is_none_or(|last| at > last) {
                self.rows.latest = Some(offset);
            }
            self.times.record(at);
        }
        match row.kind.as_deref() {
            Some("relocated") => {
                self.rows.relocated = Some(offset);
                self.relocated = row
                    .relocated_cwd
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from);
            }
            Some("custom-title") => {
                self.rows.title = Some(offset);
                self.native_title = row.custom_title.filter(|s| !s.trim().is_empty());
            }
            Some("ai-title") => {
                self.rows.ai_title = Some(offset);
                self.agent_title = row.ai_title.filter(|s| !s.trim().is_empty());
            }
            Some(kind @ ("user" | "assistant")) => {
                if row.is_meta == Some(true)
                    || row.is_compact_summary == Some(true)
                    || row.prompt_source.as_deref() == Some("system")
                    || row.is_api_error_message == Some(true)
                {
                    return;
                }
                if let Some((search_text, value)) = search.as_mut() {
                    add_tool_text(search_text, &value["message"]["content"]);
                }
                let Some(content) = row
                    .message
                    .and_then(|message| message.content)
                    .and_then(Content::text)
                else {
                    return;
                };
                let (role, text) = if kind == "user" {
                    let Some(cleaned) = user_text(&content) else {
                        return;
                    };
                    let text = if cleaned.len() == content.len() {
                        content
                    } else {
                        cleaned.to_owned()
                    };
                    self.rows.first_prompt.get_or_insert(offset);
                    self.first_message.get_or_insert_with(|| text.clone());
                    (Role::User, text)
                } else {
                    (Role::Assistant, content)
                };
                if let Some((search_text, _)) = search {
                    add_search_text(search_text, &text);
                }
                push_recent(&mut self.rows.preview, offset);
                push_recent(&mut self.preview, Message { role, text });
            }
            _ => {}
        }
    }

    fn finish(self, stem: &str, history: Option<&History>) -> Option<Conversation> {
        self.rows.first?;
        // Escaped project directory names cannot be reversed unambiguously.
        let folder = self
            .relocated
            .or(self.folder)
            .or_else(|| history.map(|row| row.folder.clone()))?;
        let history_first = history.and_then(|row| row.times.first);
        let history_last = history.and_then(|row| row.times.last);
        let created_at_ms = self.times.first.or(history_first).unwrap_or_default();
        Some(Conversation {
            agent: Agent::Claude,
            id: stem.to_owned(),
            folder,
            native_title: self.native_title,
            agent_title: self.agent_title,
            first_message: self.first_message.or_else(|| {
                history?
                    .first_prompt
                    .as_ref()
                    .map(|(_, prompt)| prompt.clone())
            }),
            created_at_ms,
            updated_at_ms: self
                .times
                .last
                .into_iter()
                .chain(history_last)
                .max()
                .unwrap_or(created_at_ms),
            preview: self.preview.into(),
            parent: self.forked_from.map(|id| SessionKey {
                agent: Agent::Claude,
                id,
            }),
            subagent: false,
        })
    }
}

fn add_tool_text(search_text: &mut String, content: &serde_json::Value) {
    if let Some(blocks) = content.as_array() {
        for block in blocks {
            let extra = match block["type"].as_str().unwrap_or_default() {
                "thinking" => render_value(&block["thinking"]),
                kind if kind.ends_with("tool_use") => format!(
                    "{} {}",
                    render_value(&block["name"]),
                    render_value(&block["input"])
                ),
                kind if kind.ends_with("tool_result") => render_value(&block["content"]),
                _ => continue,
            };
            add_search_text(search_text, &extra);
        }
    }
}

/// What the previous reload learned about each transcript file.
#[derive(Default)]
pub(crate) struct ClaudeCache {
    startup: Option<StartupIndex>,
    files: HashMap<PathBuf, CachedFile>,
    history: Option<CachedHistory>,
}

impl ClaudeCache {
    pub(crate) fn with_startup_index(path: PathBuf) -> Self {
        Self {
            startup: Some(StartupIndex::open(path)),
            ..Self::default()
        }
    }
}

struct CachedHistory {
    stamp: Option<FileStamp>,
    rows: std::sync::Arc<BTreeMap<String, History>>,
}

struct CachedFile {
    stamp: Option<FileStamp>,
    listed: bool,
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

#[cfg(test)]
mod decoding_tests {
    use std::fs;

    #[test]
    fn list_reads_text_and_metadata_from_mixed_transcript_rows() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let project = dir.path().join("projects/demo");
        fs::create_dir_all(&project).unwrap();
        let mut body = br#"{"cwd":"/demo","timestamp":"2026-01-01T00:00:00Z"}
{"type":"user","entrypoint":"cli","message":{"content":"<system-reminder>x</system-reminder> first"}}
{"type":"assistant","isMeta":true,"message":{"content":"hidden"}}
{"type":"assistant","isMeta":1,"message":{"content":[null,{"type":"tool_use","input":{"private":"ignored"}},{"type":"text","text":"escaped\nline"},{"type":"text","text":false},{"type":"text","text":"end"}]}}
{"type":"custom-title","customTitle":"first title","customTitle":"last title"}
{"type":"ai-title","aiTitle":"bad \xff"}
"#.to_vec();
        let invalid = body.windows(4).position(|bytes| bytes == br"\xff").unwrap();
        body.splice(invalid..invalid + 4, [0xff]);
        body.extend_from_slice(br#"{"type":"assistant","message":{"content":"tail"}}"#);
        fs::write(project.join("session.jsonl"), body).unwrap();

        let rows = super::read_claude(dir.path()).unwrap();
        let row = &rows[0];
        assert_eq!(row.first_message.as_deref(), Some("first"));
        assert_eq!(row.native_title.as_deref(), Some("last title"));
        assert_eq!(row.agent_title, None);
        let preview: Vec<_> = row
            .preview
            .iter()
            .map(|message| message.text.as_str())
            .collect();
        assert_eq!(preview, ["first", "escaped\nline\nend", "tail"]);
    }
}
