//! Qwen Code's conversations: `projects/<folder>/chats/<id>.jsonl`.

use std::{path::Path, sync::Arc};

use serde_json::Value;

use crate::{
    agent::{History, Source, Spec},
    error::Result,
    transcript::{jsonl_files, newest, render_value, text, timestamp, Draft, Format, Transcripts},
    Agent, Conversation, Message, Role, SessionKey,
};

pub(crate) const SPEC: Spec = Spec {
    id: "qwen-code",
    name: "Qwen Code",
    start: &["qwen"],
    history: Some(History {
        id_option: None,
        resume: &["qwen", "--resume"],
        resumes_file: false,
        home: (".qwen", Some("QWEN_HOME")),
        source: Source::Files {
            folders: &["projects"],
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
};

fn list(
    agent: Agent,
    format: &Format,
    home: &Path,
    transcripts: &mut Transcripts,
) -> Result<Vec<Arc<Conversation>>> {
    let root = home.join("projects");
    let mut files = jsonl_files(&root)?;
    files.retain(|path| {
        let parts: Vec<_> = path.strip_prefix(&root).unwrap_or(path).iter().collect();
        // Files beside a conversation have a second extension.
        matches!(parts[..], [_, chats, name] if chats == "chats"
            && !name.to_string_lossy().trim_end_matches(".jsonl").contains('.'))
    });
    let mut rows = transcripts.read(files, format, |path| {
        let id = path.file_stem().unwrap_or_default().to_string_lossy();
        Conversation::new(agent, &id)
    })?;
    rows.retain(|row| !row.folder.as_os_str().is_empty());
    Ok(newest(rows))
}

fn fold(value: &Value, draft: &mut Draft) {
    if let Some(at) = timestamp(&value["timestamp"]) {
        draft.record_time(at);
    }
    let first = draft
        .row
        .first_message
        .is_none()
        .then(|| message(value, &draft.row));
    let row = &mut draft.row;
    if row.folder.as_os_str().is_empty() {
        row.folder = text(&value["cwd"]).unwrap_or_default().into();
    }
    let details = &value["systemPayload"];
    if row.parent.is_none() {
        let parent = text(&value["forkedFrom"]["sessionId"])
            .or_else(|| text(&details["parentSessionId"]))
            .filter(|id| *id != row.id);
        row.parent = parent.map(|id| SessionKey {
            agent: row.agent,
            id: id.to_owned(),
        });
    }
    if value["subtype"] == "custom_title" {
        row.native_title = text(&details["customTitle"]).map(str::to_owned);
    }
    if let Some((_, first)) = first
        .flatten()
        .filter(|(_, first)| first.role == Role::User)
    {
        row.first_message = Some(first.text);
    }
}

fn message(value: &Value, _: &Conversation) -> Option<(u8, Message)> {
    let role = match (value["type"].as_str()?, value["subtype"].as_str()) {
        ("user", None | Some("mid_turn_user_message")) => Role::User,
        ("assistant", _) => Role::Assistant,
        _ => return None,
    };
    let written_by_program =
        |source: &str| source == "mod_prompt" || source == "system" || source.starts_with("goal_");
    if value["provenance"].as_str().is_some_and(written_by_program) {
        return None;
    }
    let typed = text(&value["systemPayload"]["displayText"]).filter(|_| role == Role::User);
    let text = match typed {
        Some(typed) => typed.to_owned(),
        None => {
            let parts = value["message"]["parts"].as_array()?.iter();
            let parts = parts.filter(|part| part["thought"] != true);
            parts
                .filter_map(|part| text(&part["text"]))
                .collect::<Vec<_>>()
                .join("\n")
        }
    };
    (!text.is_empty()).then_some((0, Message { role, text }))
}

fn hidden_text(value: &Value, _: &Conversation) -> Vec<String> {
    let parts = value["message"]["parts"].as_array().into_iter().flatten();
    let render = |part: &Value| {
        let hidden = ["functionCall", "functionResponse"]
            .into_iter()
            .find_map(|kind| part.get(kind))
            .or_else(|| part.get("text").filter(|_| part["thought"] == true))?;
        Some(render_value(hidden))
    };
    parts.filter_map(render).collect()
}
