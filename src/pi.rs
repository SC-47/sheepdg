//! Pi and the programs made from it: `sessions/<folder>/<time>_<id>.jsonl`, or
//! the files directly in `sessions`.

use std::{path::Path, sync::Arc};

use serde_json::Value;

use crate::{
    agent::{History, Source, Spec},
    error::Result,
    transcript::{
        content_text, jsonl_files, newest, render_value, text, timestamp, Draft, Format,
        Transcripts,
    },
    Agent, Conversation, Message, Role, SessionKey,
};

pub(crate) const PI: Spec = spec(
    "pi",
    "Pi",
    &["pi"],
    &["pi", "--session"],
    (".pi/agent", Some("PI_CODING_AGENT_DIR")),
);

// The variable that moves its folder moves that of Pi too.
pub(crate) const OMP: Spec = spec(
    "omp",
    "OMP",
    &["omp"],
    &["omp", "--resume"],
    (".omp/agent", None),
);

pub(crate) const PRIME: Spec = spec(
    "prime-agent",
    "Prime Agent",
    &["prime-agent"],
    &["prime-agent", "--resume"],
    (".prime/agent", Some("PRIME_AGENT_CODING_AGENT_DIR")),
);

const fn spec(
    id: &'static str,
    name: &'static str,
    start: &'static [&'static str],
    resume: &'static [&'static str],
    home: (&'static str, Option<&'static str>),
) -> Spec {
    Spec {
        id,
        name,
        start,
        history: Some(History {
            id_option: None,
            resume,
            resumes_file: true,
            home,
            source: Source::Files {
                folders: &["sessions"],
                list,
                format: Format {
                    fold,
                    message,
                    hidden_text,
                },
            },
            delete: None,
        }),
        usage: None,
    }
}

fn list(
    agent: Agent,
    format: &Format,
    home: &Path,
    transcripts: &mut Transcripts,
) -> Result<Vec<Arc<Conversation>>> {
    let root = home.join("sessions");
    let mut files = jsonl_files(&root)?;
    // Helpers are recorded in folders further below.
    files.retain(|path| {
        path.strip_prefix(&root)
            .is_ok_and(|path| path.iter().count() <= 2)
    });
    let mut rows = transcripts.read(files, format, |_| Conversation::new(agent, ""))?;
    rows.retain(|row| !row.folder.as_os_str().is_empty());
    Ok(newest(rows))
}

fn fold(value: &Value, draft: &mut Draft) {
    let owned = |value| text(value).map(str::to_owned);
    match value["type"].as_str() {
        Some("session") => {
            let row = &mut draft.row;
            row.id = owned(&value["id"]).unwrap_or_default();
            row.folder = text(&value["cwd"]).unwrap_or_default().into();
            row.parent = text(&value["parentSession"]).map(|parent| SessionKey {
                agent: row.agent,
                id: id_in_name(parent).to_owned(),
            });
            row.subagent = value["rlmDepth"].as_u64() > Some(0);
            if let Some(at) = timestamp(&value["timestamp"]) {
                draft.record_time(at);
            }
        }
        Some("title") => draft.row.agent_title = owned(&value["title"]),
        Some("session_info") => draft.row.native_title = owned(&value["name"]),
        Some("message") => {
            if let Some(at) = value["message"]["timestamp"].as_i64() {
                draft.record_time(at);
            }
            if draft.row.first_message.is_none() {
                draft.row.first_message = message(value, &draft.row)
                    .filter(|(_, first)| first.role == Role::User)
                    .map(|(_, first)| first.text);
            }
        }
        _ => {}
    }
}

/// The ID in the path of a conversation's file, or the ID itself.
fn id_in_name(parent: &str) -> &str {
    let name = parent.rsplit(['/', '\\']).next().unwrap_or(parent);
    let name = name.strip_suffix(".jsonl").unwrap_or(name);
    name.split_once('_').map_or(name, |(_, id)| id)
}

fn message(value: &Value, _: &Conversation) -> Option<(u8, Message)> {
    let message = value
        .get("message")
        .filter(|_| value["type"] == "message")?;
    let role = match message["role"].as_str()? {
        "user" if message["attribution"] != "agent" && message["synthetic"] != true => Role::User,
        "assistant" => Role::Assistant,
        _ => return None,
    };
    let text = content_text(&message["content"], &["text"])?.into_owned();
    Some((0, Message { role, text }))
}

fn hidden_text(value: &Value, _: &Conversation) -> Vec<String> {
    let message = &value["message"];
    let blocks = message["content"].as_array().into_iter().flatten();
    let render = |block: &Value| match block["type"].as_str()? {
        "thinking" => Some(render_value(&block["thinking"])),
        "toolCall" => Some(render_value(&block["arguments"])),
        "text" if message["role"] == "toolResult" => Some(render_value(&block["text"])),
        _ => None,
    };
    blocks.filter_map(render).collect()
}
