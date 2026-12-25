//! Claude Code's conversations: `projects/<folder>/<id>.jsonl`, and
//! `projects/<folder>/<id>/subagents/**/agent-*.jsonl` for its subagents.

use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    path::Path,
    sync::Arc,
};

use serde_json::Value;
use tempfile::NamedTempFile;

use crate::{
    agent::Spec,
    ensure,
    error::Result,
    i18n::{text as texts, LocalizedContext},
    transcript::{
        content_text, entries, jsonl_files, newest, render_value, text, timestamp, Draft, Format,
        Transcripts,
    },
    Agent, Conversation, Message, Role, SessionKey,
};

pub(crate) const SPEC: Spec = Spec {
    id: "claude",
    name: "Claude",
    start: &["claude"],
    id_option: Some("--session-id"),
    resume: &["claude", "--resume"],
    home: (".claude", "CLAUDE_CONFIG_DIR"),
    folders: &["projects"],
    list,
    format: Format {
        fold,
        message,
        hidden_text,
    },
    delete,
    usage: crate::usage::claude,
};

fn list(home: &Path, transcripts: &mut Transcripts) -> Result<Vec<Arc<Conversation>>> {
    let root = home.join("projects");
    let mut files = jsonl_files(&root)?;
    files.retain(|path| owner(&root, path).is_some());
    let mut conversations = transcripts.read(files, &SPEC.format, |path| {
        let id = path.file_stem().unwrap_or_default().to_string_lossy();
        let mut row = Conversation::new(Agent::Claude, &id);
        if let Some(Some(parent)) = owner(&root, path) {
            row.subagent = true;
            row.agent_title = description(path);
            row.parent = Some(key(parent));
        }
        row
    })?;
    conversations.retain(|row| !row.folder.as_os_str().is_empty());
    Ok(newest(conversations))
}

/// The conversation that a subagent's file belongs to, `Some(None)` for a
/// conversation of its own, and `None` for a file of another kind.
fn owner(root: &Path, path: &Path) -> Option<Option<String>> {
    let parts: Vec<_> = path
        .strip_prefix(root)
        .ok()?
        .iter()
        .map(|part| part.to_str())
        .collect::<Option<_>>()?;
    match parts[..] {
        [_, _] => Some(None),
        [_, id, "subagents", .., file] if file.starts_with("agent-") => Some(Some(id.to_owned())),
        _ => None,
    }
}

fn description(transcript: &Path) -> Option<String> {
    let meta = fs::read(transcript.with_extension("meta.json")).ok()?;
    let meta: Value = serde_json::from_slice(&meta).ok()?;
    text(&meta["description"]).map(str::to_owned)
}

fn key(id: String) -> SessionKey {
    SessionKey {
        agent: Agent::Claude,
        id,
    }
}

/// Whether a row belongs to another conversation that is recorded in this file.
fn foreign(value: &Value, row: &Conversation) -> bool {
    // A subagent's rows carry the ID of the conversation that started it.
    let id = match &row.parent {
        Some(parent) if row.subagent => &parent.id,
        _ => &row.id,
    };
    (value["isSidechain"] == true && !row.subagent)
        || text(&value["sessionId"]).is_some_and(|other| other != id)
}

fn fold(value: &Value, draft: &mut Draft) {
    if foreign(value, &draft.row) {
        return;
    }
    if draft.row.parent.is_none() {
        draft.row.parent = origin(value)
            .filter(|id| *id != draft.row.id)
            .map(|id| key(id.to_owned()));
    }
    if let Some(at) = timestamp(&value["timestamp"]) {
        draft.record_time(at);
    }
    if let Some(folder) = text(&value["cwd"]).filter(|_| !draft.folder_is_fixed) {
        draft.row.folder = folder.into();
    }
    let owned = |value| text(value).map(str::to_owned);
    match value["type"].as_str() {
        Some("relocated") => {
            if let Some(folder) = text(&value["relocatedCwd"]) {
                draft.row.folder = folder.into();
                draft.folder_is_fixed = true;
            }
        }
        Some("custom-title") => draft.row.native_title = owned(&value["customTitle"]),
        Some("ai-title") => draft.row.agent_title = owned(&value["aiTitle"]),
        Some("user") if draft.row.first_message.is_none() => {
            draft.row.first_message = message(value, &draft.row).map(|(_, first)| first.text);
        }
        _ => {}
    }
}

/// The conversation that this one was forked from, moved to the background
/// from, or started by through a command.
fn origin(value: &Value) -> Option<&str> {
    text(&value["forkedFrom"]["sessionId"]).or_else(|| {
        let origins = value["sessions"].as_array()?;
        let origin = origins
            .iter()
            .find(|origin| matches!(origin["via"].as_str(), Some("fork" | "subprocess")))?;
        text(&origin["id"])
    })
}

/// Whether Claude Code wrote a row itself, for the model or as an error.
fn internal(value: &Value) -> bool {
    value["isMeta"] == true
        || value["isCompactSummary"] == true
        || value["isApiErrorMessage"] == true
        || value["promptSource"] == "system"
}

fn message(value: &Value, row: &Conversation) -> Option<(u8, Message)> {
    let role = match value["type"].as_str()? {
        "user" => Role::User,
        "assistant" => Role::Assistant,
        _ => return None,
    };
    if internal(value) || foreign(value, row) {
        return None;
    }
    let content = content_text(&value["message"]["content"], &["text"])?;
    let text = match role {
        Role::User => user_text(&content)?.to_owned(),
        Role::Assistant => content.into_owned(),
    };
    Some((0, Message { role, text }))
}

fn hidden_text(value: &Value, row: &Conversation) -> Vec<String> {
    if internal(value) || foreign(value, row) {
        return Vec::new();
    }
    let blocks = value["message"]["content"].as_array();
    let blocks = blocks.into_iter().flatten();
    let render = |block: &Value| match block["type"].as_str()? {
        "thinking" => Some(render_value(&block["thinking"])),
        kind if kind.ends_with("tool_use") => Some(format!(
            "{} {}",
            render_value(&block["name"]),
            render_value(&block["input"])
        )),
        kind if kind.ends_with("tool_result") => Some(render_value(&block["content"])),
        _ => None,
    };
    blocks.filter_map(render).collect()
}

/// What the user typed, without the notes that Claude Code adds around it.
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

fn delete(home: &Path, id: &str) -> Result<()> {
    for project in entries(&home.join("projects"))? {
        if project.file_type()?.is_dir() {
            let transcript = project.path().join(format!("{id}.jsonl"));
            let children = project.path().join(id);
            remove_if_present(&transcript, |path| fs::remove_file(path))?;
            remove_if_present(&children, |path| {
                if fs::symlink_metadata(path)?.is_dir() {
                    fs::remove_dir_all(path)?;
                }
                Ok(())
            })?;
        }
    }
    filter_history(home, id)
}

fn remove_if_present(path: &Path, remove: impl FnOnce(&Path) -> io::Result<()>) -> Result<()> {
    match remove(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result.localized_context(|| texts::remove_path(path.display())),
    }
}

fn filter_history(home: &Path, id: &str) -> Result<()> {
    let path = home.join("history.jsonl");
    let file = match File::open(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result.localized_context(|| texts::open_path(path.display()))?,
    };
    let before = file.metadata()?;
    let mut reader = BufReader::new(file);
    let mut output = NamedTempFile::new_in(home)?;
    let mut line = Vec::new();
    let mut changed = false;
    while reader.read_until(b'\n', &mut line)? != 0 {
        if serde_json::from_slice::<Value>(&line)
            .ok()
            .is_some_and(|row| row["sessionId"].as_str() == Some(id))
        {
            changed = true;
        } else {
            output.write_all(&line)?;
        }
        line.clear();
    }
    if changed {
        output.as_file().set_permissions(before.permissions())?;
        output.as_file().sync_all()?;
        let current = fs::metadata(&path)?;
        ensure!(
            before.len() == current.len() && before.modified()? == current.modified()?,
            texts::HISTORY_CHANGED.diagnostic()
        );
        output.persist(&path)?;
        File::open(home)?.sync_all()?;
    }
    Ok(())
}
