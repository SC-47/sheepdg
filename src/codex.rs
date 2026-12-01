use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
};

use crate::error::Result;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use crate::{
    i18n::{text::read_path, LocalizedContext},
    source::{
        add_search_text, content_text, entries, jsonl, push_recent, render_value, text, timestamp,
        Times, PREVIEW_LIMIT,
    },
    Agent, Conversation, HcTerminal, Herdr, Message, Role, SessionKey,
};

#[derive(Clone, Default)]
struct Thread {
    folder: Option<PathBuf>,
    source: Option<String>,
    originator: Option<String>,
    title: Option<String>,
    name: Option<String>,
    first_message: Option<String>,
    created_at_ms: Option<i64>,
    updated_at_ms: Option<i64>,
    rollout_path: Option<PathBuf>,
}

#[derive(Clone, Default)]
struct IndexEntry {
    title: Option<String>,
    updated_at_ms: Option<i64>,
}

pub fn read_codex(home: &Path) -> Result<Vec<Conversation>> {
    read_codex_with_text(home, None, std::convert::identity)
}

pub(crate) fn read_codex_with_text<T>(
    home: &Path,
    mut search: Option<&mut crate::search::IndexBuilder<'_>>,
    retain: impl Fn(Conversation) -> T,
) -> Result<Vec<T>> {
    let threads = match newest_db(home)? {
        Some(path) => read_threads(&path).localized_context(|| read_path(path.display()))?,
        None => BTreeMap::new(),
    };
    let mut index = BTreeMap::new();
    let index_path = home.join("session_index.jsonl");
    jsonl(&index_path, |row| {
        if let Some(id) = text(&row["id"]) {
            index.insert(
                id.to_owned(),
                IndexEntry {
                    title: text(&row["thread_name"]).map(str::to_owned),
                    updated_at_ms: timestamp(&row["updated_at"]),
                },
            );
        }
    })
    .localized_context(|| read_path(index_path.display()))?;

    let mut files = BTreeSet::new();
    rollout_files(&home.join("sessions"), &mut files)?;
    rollout_files(&home.join("archived_sessions"), &mut files)?;
    for thread in threads.values() {
        if let Some(path) = &thread.rollout_path {
            files.insert(home.join(path));
        }
    }

    let mut sessions = BTreeMap::<String, (Option<i64>, Option<T>)>::new();
    for path in files {
        let (mut rollout, search_text) = read_rollout(&path, search.is_some())
            .localized_context(|| read_path(path.display()))?;
        let Some(id) = rollout.id.take() else {
            continue;
        };
        let last = rollout.times.last;
        if sessions.get(&id).is_some_and(|(old, _)| last <= *old) {
            continue;
        }
        // A newer duplicate rollout can still need the same database metadata.
        let thread = threads.get(&id).cloned().unwrap_or_default();
        let indexed = index.get(&id).cloned().unwrap_or_default();
        let row = conversation(id.clone(), thread, indexed, rollout);
        if let Some(builder) = &mut search {
            let key = SessionKey {
                agent: Agent::Codex,
                id: id.clone(),
            };
            builder.record(
                key,
                row.as_ref().map(|row| row.folder.as_path()),
                &search_text.each_ref().map(String::as_str),
            )?;
        }
        sessions.insert(id, (last, row.map(&retain)));
    }
    for (id, thread) in threads {
        sessions.entry(id).or_insert_with_key(|id| {
            let indexed = index.remove(id).unwrap_or_default();
            let row = conversation(id.clone(), thread, indexed, Rollout::default());
            (None, row.map(&retain))
        });
    }
    Ok(sessions.into_values().filter_map(|(_, row)| row).collect())
}

fn conversation(
    id: String,
    thread: Thread,
    indexed: IndexEntry,
    rollout: Rollout,
) -> Option<Conversation> {
    let IndexEntry {
        title: indexed_title,
        updated_at_ms: indexed_updated_at_ms,
    } = indexed;
    let folder = thread.folder.or(rollout.folder)?;
    let first_message = thread.first_message.or(rollout.first_message);
    let agent_title = thread.name.or(indexed_title).or_else(|| {
        thread
            .title
            .filter(|title| Some(title) != first_message.as_ref())
    });
    let created_at_ms = thread
        .created_at_ms
        .or(rollout.times.first)
        .unwrap_or_default();
    let updated_at_ms = [
        thread.updated_at_ms,
        rollout.times.last,
        indexed_updated_at_ms,
    ]
    .into_iter()
    .flatten()
    .max()
    .unwrap_or(created_at_ms);
    let source = thread.source.or(rollout.source);
    let originator = thread.originator.or(rollout.originator);
    let interactive = match source.as_deref() {
        Some("cli") => originator.as_deref() != Some("codex_exec"),
        None => originator.as_deref() == Some("codex_cli_rs"),
        _ => false,
    };
    Some(Conversation {
        agent: Agent::Codex,
        id,
        folder,
        native_title: None,
        agent_title,
        first_message,
        created_at_ms,
        updated_at_ms,
        interactive,
        preview: rollout.preview,
    })
}

pub(crate) fn link_live_threads(
    home: &Path,
    hc: &impl Herdr,
    terminals: &mut [HcTerminal],
) -> Result<()> {
    for (index, id) in pending_thread_links(home, terminals)? {
        let terminal = &mut terminals[index];
        hc.label_session(&terminal.address, &id)?;
        terminal.labels.insert("session_id".into(), id);
    }
    Ok(())
}

pub(crate) fn pending_thread_links(
    home: &Path,
    terminals: &[HcTerminal],
) -> Result<Vec<(usize, String)>> {
    let mut claimed: BTreeSet<_> = terminals
        .iter()
        .filter_map(HcTerminal::session_key)
        .filter(|key| key.agent == Agent::Codex)
        .map(|SessionKey { id, .. }| id)
        .collect();
    let mut pending: Vec<_> = terminals
        .iter()
        .enumerate()
        .filter_map(|(index, terminal)| {
            let launched = terminal.labels.get("launch_ms")?.parse::<i64>().ok()?;
            (terminal.state == "live"
                && terminal
                    .labels
                    .get("sheepdg")
                    .is_some_and(|label| label == "1")
                && terminal
                    .labels
                    .get("agent")
                    .is_some_and(|label| label == "codex")
                && terminal.session_key().is_none()
                && terminal.cwd.is_some())
            .then_some((launched, &terminal.address, index))
        })
        .collect();
    if pending.is_empty() {
        return Ok(Vec::new());
    }
    let Some(path) = newest_db(home)? else {
        return Ok(Vec::new());
    };
    let threads = read_threads(&path).localized_context(|| read_path(path.display()))?;
    // Assign the newest launch first so it cannot lose its thread to an older launch.
    pending.sort_unstable_by(|a, b| b.cmp(a));
    let mut links = Vec::new();
    for (launched, _, index) in pending {
        let terminal = &terminals[index];
        let candidate = threads
            .iter()
            .filter(|(id, row)| !claimed.contains(*id) && row.folder == terminal.cwd)
            .filter_map(|(id, row)| Some((row.created_at_ms?, id)))
            .filter(|(created, _)| *created > launched)
            .max();
        if let Some((_, id)) = candidate {
            links.push((index, id.clone()));
            claimed.insert(id.clone());
        }
    }
    Ok(links)
}

fn newest_db(home: &Path) -> Result<Option<PathBuf>> {
    let mut newest = None;
    for file in entries(home)? {
        let path = file.path();
        let Some(version) = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix("state_"))
            .and_then(|name| name.strip_suffix(".sqlite"))
            .and_then(|version| version.parse::<u64>().ok())
        else {
            continue;
        };
        let metadata = file.metadata()?;
        if metadata.is_file() {
            let candidate = (metadata.modified()?, version, path);
            if newest.as_ref().is_none_or(|old| candidate > *old) {
                newest = Some(candidate);
            }
        }
    }
    Ok(newest.map(|(_, _, path)| path))
}

fn read_threads(path: &Path) -> Result<BTreeMap<String, Thread>> {
    let database = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let columns: BTreeSet<String> = database
        .prepare("PRAGMA table_info(threads)")?
        .query_map([], |row| row.get(1))?
        .collect::<rusqlite::Result<_>>()?;
    let column = |name: &'static str| if columns.contains(name) { name } else { "NULL" };
    let mut query = database.prepare(&format!(
        "SELECT id, cwd, {}, {}, {}, {}, {}, {}, {}, {}, {}, {} FROM threads",
        column("source"),
        column("originator"),
        column("title"),
        column("name"),
        column("first_user_message"),
        column("created_at_ms"),
        column("created_at"),
        column("updated_at_ms"),
        column("updated_at"),
        column("rollout_path"),
    ))?;
    let rows = query.query_map([], |row| {
        let nonempty = |index| -> rusqlite::Result<Option<String>> {
            Ok(row
                .get::<_, Option<String>>(index)?
                .filter(|value| !value.trim().is_empty()))
        };
        let millis = |ms_index, seconds_index| -> rusqlite::Result<Option<i64>> {
            let ms = row.get::<_, Option<i64>>(ms_index)?;
            let seconds = row.get::<_, Option<i64>>(seconds_index)?;
            Ok(ms.or_else(|| seconds.and_then(|value| value.checked_mul(1000))))
        };
        let source = nonempty(2)?.map(|value| value.trim_matches('"').to_owned());
        Ok((
            row.get(0)?,
            Thread {
                folder: nonempty(1)?.map(PathBuf::from),
                source,
                originator: nonempty(3)?,
                title: nonempty(4)?,
                name: nonempty(5)?,
                first_message: nonempty(6)?,
                created_at_ms: millis(7, 8)?,
                updated_at_ms: millis(9, 10)?,
                rollout_path: nonempty(11)?.map(PathBuf::from),
            },
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn rollout_files(directory: &Path, files: &mut BTreeSet<PathBuf>) -> Result<()> {
    let mut pending = vec![directory.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in entries(&directory)? {
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file()
                && path
                    .extension()
                    .is_some_and(|extension| extension == "jsonl")
            {
                files.insert(path);
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct Rollout {
    id: Option<String>,
    folder: Option<PathBuf>,
    source: Option<String>,
    originator: Option<String>,
    times: Times,
    first_message: Option<String>,
    preview: Vec<Message>,
}

#[derive(Default)]
struct RoleMessages {
    priority: u8,
    first: Option<String>,
    recent: VecDeque<(usize, Message)>,
    search_priority: u8,
    search_text: String,
}

impl RoleMessages {
    fn record(
        &mut self,
        priority: u8,
        sequence: usize,
        role: Role,
        text: String,
        index_text: bool,
    ) {
        if index_text {
            // Both event formats can contain distinct messages. Keep response items
            // only as a fallback because they can include injected model context.
            let search_priority = priority.min(2);
            if search_priority > self.search_priority {
                self.search_text.clear();
                self.search_priority = search_priority;
            }
            if search_priority == self.search_priority {
                add_search_text(&mut self.search_text, &text);
            }
        }
        if priority < self.priority {
            return;
        }
        if priority > self.priority {
            self.priority = priority;
            self.first = None;
            self.recent.clear();
        }
        if role == Role::User {
            self.first.get_or_insert_with(|| text.clone());
        }
        push_recent(&mut self.recent, (sequence, Message { role, text }));
    }
}

fn read_rollout(path: &Path, index_text: bool) -> Result<(Rollout, [String; 3])> {
    let mut user = RoleMessages::default();
    let mut assistant = RoleMessages::default();
    let mut tool_and_reasoning = String::new();
    let mut rollout = Rollout::default();
    let mut sequence = 0;
    jsonl(path, |row| {
        sequence += 1;
        if let Some(at) = timestamp(&row["timestamp"]) {
            rollout.times.record(at);
        }
        let payload = &row["payload"];
        if row["type"] == "session_meta" {
            rollout.id = text(&payload["id"]).map(str::to_owned);
            rollout.folder = text(&payload["cwd"]).map(PathBuf::from);
            rollout.source = text(&payload["source"]).map(str::to_owned);
            rollout.originator = text(&payload["originator"]).map(str::to_owned);
            if let Some(at) = timestamp(&payload["timestamp"]) {
                rollout.times.record(at);
            }
        }
        if index_text {
            index_tool_and_reasoning(&row, payload, &mut tool_and_reasoning);
        }
        if let Some((role, priority, text)) = rollout_message(&row, payload) {
            let messages = match role {
                Role::User => &mut user,
                Role::Assistant => &mut assistant,
            };
            messages.record(priority, sequence, role, text, index_text);
        }
    })?;
    rollout.first_message = user.first;
    let mut recent: Vec<_> = user.recent.into_iter().chain(assistant.recent).collect();
    recent.sort_by_key(|(sequence, _)| *sequence);
    let start = recent.len().saturating_sub(PREVIEW_LIMIT);
    rollout.preview = recent
        .into_iter()
        .skip(start)
        .map(|(_, message)| message)
        .collect();
    Ok((
        rollout,
        [user.search_text, assistant.search_text, tool_and_reasoning],
    ))
}

fn index_tool_and_reasoning(row: &Value, payload: &Value, search: &mut String) {
    let fields: &[&str] = match (row["type"].as_str(), payload["type"].as_str()) {
        (
            Some("response_item"),
            Some("function_call" | "custom_tool_call" | "local_shell_call" | "web_search_call"),
        ) => &["name", "arguments", "input", "action"],
        (Some("response_item"), Some("function_call_output" | "custom_tool_call_output")) => {
            &["output"]
        }
        (Some("response_item"), Some("reasoning")) => &["summary", "content"],
        (Some("event_msg"), Some("agent_reasoning" | "agent_reasoning_raw_content")) => &["text"],
        (Some("event_msg"), Some("exec_command_end" | "mcp_tool_call_end")) => {
            &["command", "aggregated_output", "stdout", "stderr", "result"]
        }
        _ => return,
    };
    for field in fields {
        let value = &payload[field];
        let decoded = if *field == "arguments" {
            value
                .as_str()
                .and_then(|raw| serde_json::from_str(raw).ok())
        } else {
            None
        };
        add_search_text(search, &render_value(decoded.as_ref().unwrap_or(value)));
    }
}

fn rollout_message(row: &Value, payload: &Value) -> Option<(Role, u8, String)> {
    // Prefer user-facing events over model input, which can contain injected context
    // with the user role. Pick one representation per role to avoid duplicates.
    match (row["type"].as_str()?, payload["type"].as_str()?) {
        ("event_msg", "item_completed") => {
            let item = &payload["item"];
            let role = match item["type"].as_str()? {
                "UserMessage" => Role::User,
                "AgentMessage" => Role::Assistant,
                _ => return None,
            };
            Some((
                role,
                3,
                content_text(
                    &item["content"],
                    &["text", "Text", "input_text", "output_text"],
                )?
                .into_owned(),
            ))
        }
        ("event_msg", "user_message") => {
            Some((Role::User, 2, text(&payload["message"])?.to_owned()))
        }
        ("event_msg", "agent_message") => {
            Some((Role::Assistant, 2, text(&payload["message"])?.to_owned()))
        }
        ("response_item", "message") => {
            let role = match payload["role"].as_str()? {
                "user" => Role::User,
                "assistant" => Role::Assistant,
                _ => return None,
            };
            Some((
                role,
                1,
                content_text(&payload["content"], &["input_text", "output_text"])?.into_owned(),
            ))
        }
        _ => None,
    }
}
