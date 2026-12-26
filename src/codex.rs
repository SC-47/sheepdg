//! Codex's conversations: the newest `state_*.sqlite`, `session_index.jsonl`,
//! and the rollouts under `sessions` and `archived_sessions`.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use crate::{
    agent::{History, Source, Spec},
    ensure,
    error::Result,
    i18n::{
        text::{self as texts, read_path},
        LocalizedContext,
    },
    transcript::{
        content_text, entries, jsonl_files, newest, text, timestamp, values, Draft, Format,
        Transcripts,
    },
    Agent, Conversation, Message, Role, SessionKey,
};

pub(crate) const SPEC: Spec = Spec {
    id: "codex",
    name: "Codex",
    start: &["codex"],
    history: Some(History {
        id_option: None,
        resume: &["codex", "resume"],
        resumes_file: false,
        home: (".codex", Some("CODEX_HOME")),
        source: Source::Files {
            folders: FOLDERS,
            list,
            format: Format { fold, message },
        },
        delete: Some(delete),
    }),
    usage: Some(crate::usage::codex),
};

const FOLDERS: &[&str] = &["sessions", "archived_sessions"];

/// What Codex's database says about a conversation.
#[derive(Default)]
struct Thread {
    folder: Option<PathBuf>,
    title: Option<String>,
    name: Option<String>,
    first_message: Option<String>,
    created_at_ms: Option<i64>,
    updated_at_ms: Option<i64>,
    rollout_path: Option<PathBuf>,
    parent: Option<String>,
    /// Started by Codex itself, such as its guardian.
    internal: bool,
}

fn list(
    _: Agent,
    format: &Format,
    home: &Path,
    transcripts: &mut Transcripts,
) -> Result<Vec<Arc<Conversation>>> {
    let mut threads = match newest_db(home)? {
        Some(path) => read_threads(&path).localized_context(|| read_path(path.display()))?,
        None => BTreeMap::new(),
    };
    let index_path = home.join("session_index.jsonl");
    values(&index_path, |row| {
        if let Some(thread) = text(&row["id"]).map(|id| threads.entry(id.to_owned()).or_default()) {
            if thread.name.is_none() {
                thread.name = text(&row["thread_name"]).map(str::to_owned);
            }
            thread.updated_at_ms = thread.updated_at_ms.max(timestamp(&row["updated_at"]));
        }
    })
    .localized_context(|| read_path(index_path.display()))?;

    let mut files = BTreeSet::new();
    for folder in FOLDERS {
        files.extend(jsonl_files(&home.join(folder))?);
    }
    files.extend(
        threads
            .values()
            .filter_map(|thread| Some(home.join(thread.rollout_path.as_ref()?))),
    );
    let rollouts = transcripts.read(files.into_iter().collect(), format, |_| {
        Conversation::new(Agent::Codex, "")
    })?;
    let mut rows = newest(rollouts);
    for row in &mut rows {
        if let Some(thread) = threads.remove(&row.id) {
            *row = Arc::new(joined(thread, Conversation::clone(row)));
        }
    }
    rows.extend(
        threads
            .into_iter()
            .map(|(id, thread)| Arc::new(joined(thread, Conversation::new(Agent::Codex, &id)))),
    );
    rows.retain(|row| !row.folder.as_os_str().is_empty());
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(rows)
}

/// Adds what the database knows, which is newer than the rollout.
fn joined(thread: Thread, mut row: Conversation) -> Conversation {
    row.folder = thread.folder.unwrap_or(row.folder);
    row.first_message = thread.first_message.or(row.first_message);
    row.agent_title = thread.name.or_else(|| {
        // Codex uses the first message until it has found a title.
        let title = thread.title?;
        (Some(&title) != row.first_message.as_ref()).then_some(title)
    });
    row.created_at_ms = thread.created_at_ms.unwrap_or(row.created_at_ms);
    row.updated_at_ms = thread
        .updated_at_ms
        .max(Some(row.updated_at_ms.max(row.created_at_ms)))
        .unwrap_or_default();
    if let Some(id) = thread.parent.filter(|parent| *parent != row.id) {
        row.parent = Some(key(id));
    }
    row.subagent = thread.internal && row.parent.is_none();
    row
}

fn key(id: String) -> SessionKey {
    SessionKey {
        agent: Agent::Codex,
        id,
    }
}

fn delete(home: &Path, id: &str) -> Result<()> {
    let output = Command::new("codex")
        .env("CODEX_HOME", home)
        .args(["delete", "--force", id])
        .output()
        .localized_context(|| texts::RUN_CODEX_DELETE)?;
    ensure!(
        output.status.success(),
        texts::codex_delete_failed(
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .diagnostic()
    );
    Ok(())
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
        column("title"),
        column("name"),
        column("first_user_message"),
        column("created_at_ms"),
        column("created_at"),
        column("updated_at_ms"),
        column("updated_at"),
        column("rollout_path"),
        column("attached_thread_parent_id"),
        column("source"),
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
        Ok((
            row.get(0)?,
            Thread {
                folder: nonempty(1)?.map(PathBuf::from),
                title: nonempty(2)?,
                name: nonempty(3)?,
                first_message: nonempty(4)?,
                created_at_ms: millis(5, 6)?,
                updated_at_ms: millis(7, 8)?,
                rollout_path: nonempty(9)?.map(PathBuf::from),
                parent: nonempty(10)?,
                internal: nonempty(11)?.is_some_and(|source| source.starts_with("{\"subagent")),
            },
        ))
    })?;
    let mut threads: BTreeMap<String, Thread> = rows.collect::<rusqlite::Result<_>>()?;
    // Databases from older Codex versions have no spawn table.
    if database.table_exists(None, "thread_spawn_edges")? {
        let mut query =
            database.prepare("SELECT child_thread_id, parent_thread_id FROM thread_spawn_edges")?;
        let mut edges = query.query([])?;
        while let Some(edge) = edges.next()? {
            if let Some(thread) = threads.get_mut(&edge.get::<_, String>(0)?) {
                thread.parent = Some(edge.get(1)?);
            }
        }
    }
    Ok(threads)
}

fn fold(value: &Value, draft: &mut Draft) {
    if let Some(at) = timestamp(&value["timestamp"]) {
        draft.record_time(at);
    }
    let payload = &value["payload"];
    // A forked rollout repeats its source's metadata after its own.
    let own = draft.row.id.is_empty() || payload["id"] == draft.row.id.as_str();
    if value["type"] == "session_meta" && own {
        if let Some(at) = timestamp(&payload["timestamp"]) {
            draft.record_time(at);
        }
        draft.row.id = text(&payload["id"]).unwrap_or_default().to_owned();
        draft.row.folder = text(&payload["cwd"]).unwrap_or_default().into();
        let parent = [
            &payload["parent_thread_id"],
            &payload["source"]["subagent"]["thread_spawn"]["parent_thread_id"],
            &payload["forked_from_id"],
        ];
        if let Some(id) = parent.into_iter().find_map(text) {
            draft.row.parent = (id != draft.row.id).then(|| key(id.to_owned()));
        }
    }
    if draft.row.first_message.is_none() {
        draft.row.first_message = message(value, &draft.row)
            .filter(|(_, first)| first.role == Role::User)
            .map(|(_, first)| first.text);
    }
}

/// Codex records one message in up to three forms. The last one, what the model
/// was given, can also hold context that the user did not write.
fn message(value: &Value, _: &Conversation) -> Option<(u8, Message)> {
    let payload = &value["payload"];
    let (form, role, text) = match (value["type"].as_str()?, payload["type"].as_str()?) {
        ("event_msg", "item_completed") => {
            let item = &payload["item"];
            let role = match item["type"].as_str()? {
                "UserMessage" => Role::User,
                "AgentMessage" => Role::Assistant,
                _ => return None,
            };
            let kinds = ["text", "Text", "input_text", "output_text"];
            (3, role, content_text(&item["content"], &kinds)?)
        }
        ("event_msg", "user_message") => (2, Role::User, text(&payload["message"])?.into()),
        ("event_msg", "agent_message") => (2, Role::Assistant, text(&payload["message"])?.into()),
        ("response_item", "message") => {
            let role = match payload["role"].as_str()? {
                "user" => Role::User,
                "assistant" => Role::Assistant,
                _ => return None,
            };
            let text = content_text(&payload["content"], &["input_text", "output_text"])?;
            if role == Role::User && (text.starts_with('<') || text.starts_with("# AGENTS.md")) {
                return None;
            }
            (1, role, text)
        }
        _ => return None,
    };
    let text = text.into_owned();
    Some((form, Message { role, text }))
}

pub(crate) fn steps(
    value: &Value,
    row: &Conversation,
    entries: &mut Vec<(u8, crate::transcript::PreviewEntry)>,
) {
    use crate::transcript::{tool_step, PreviewEntry};

    let payload = &value["payload"];
    if value["type"] == "response_item" {
        if let Some(name) = text(&payload["name"]) {
            let args = match payload["type"].as_str() {
                Some("function_call") => Some(
                    payload["arguments"]
                        .as_str()
                        .and_then(|args| serde_json::from_str(args).ok())
                        .unwrap_or_else(|| payload["arguments"].clone()),
                ),
                Some("custom_tool_call") => Some(payload["input"].clone()),
                _ => None,
            };
            if let Some(args) = args {
                entries.push(tool_step(name, &args));
                return;
            }
        }
    }
    if let Some((form, message)) = message(value, row) {
        if message.role == Role::Assistant {
            entries.push((form, PreviewEntry::Message(message)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::PreviewEntry;
    use serde_json::json;

    #[test]
    fn timeline_keeps_prose_around_calls_and_suppresses_mirrored_messages() {
        use crate::transcript::{preview_page, PreviewFrom};
        use std::io::Write;

        let mut file = tempfile::NamedTempFile::new_in(".").unwrap();
        for line in [
            r#"{"type":"event_msg","payload":{"type":"user_message","message":"Check the tests"}}"#,
            r#"{"type":"event_msg","payload":{"type":"agent_message","message":"Running them."}}"#,
            r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Running them."}]}}"#,
            r#"{"type":"response_item","payload":{"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"cargo test\"}"}}"#,
            r#"{"type":"response_item","payload":{"type":"function_call_output","output":"5 passed"}}"#,
            r#"{"type":"event_msg","payload":{"type":"agent_message","message":"All passed."}}"#,
        ] {
            writeln!(file, "{line}").unwrap();
        }
        let mut row = Conversation::new(Agent::Codex, "spawned");
        row.parent = Some(key("root".to_owned()));
        let page = preview_page(
            file.path(),
            &Format { fold, message },
            &row,
            PreviewFrom::Latest,
        )
        .unwrap();
        let entries: Vec<_> = page
            .entries
            .iter()
            .map(|entry| match entry {
                PreviewEntry::Tool(summary) => summary.as_str(),
                PreviewEntry::Message(message) => message.text.as_str(),
            })
            .collect();
        assert_eq!(
            entries,
            ["Running them.", "exec_command cargo test", "All passed."]
        );
    }

    #[test]
    fn child_rollout_summarizes_function_calls() {
        let row = Conversation::new(Agent::Codex, "spawned");
        let mut entries = Vec::new();
        for (name, arguments) in [
            ("exec_command", r#"{"cmd":"cargo test"}"#),
            (
                "spawn_agent",
                r#"{"task_name":"worker","message":"Check the tests"}"#,
            ),
        ] {
            steps(
                &json!({"type":"response_item","payload":{"type":"function_call",
                "name":name,"arguments":arguments,"call_id":"call_1"}}),
                &row,
                &mut entries,
            );
        }
        let summaries: Vec<_> = entries
            .iter()
            .filter_map(|(_, entry)| match entry {
                PreviewEntry::Tool(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            summaries,
            ["exec_command cargo test", "spawn_agent Check the tests"]
        );
    }
}
