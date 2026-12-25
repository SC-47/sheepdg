//! CodeBuddy's conversations, in files that are placed like Claude Code's.

use serde_json::Value;

use crate::{
    agent::{History, Source, Spec},
    claude,
    transcript::{content_text, render_value, text, Draft, Format},
    Conversation, Message, Role,
};

pub(crate) const SPEC: Spec = Spec {
    id: "codebuddy",
    name: "CodeBuddy",
    start: &["codebuddy"],
    history: Some(History {
        id_option: None,
        resume: &["codebuddy", "--resume"],
        resumes_file: false,
        home: (".codebuddy", Some("CODEBUDDY_CONFIG_DIR")),
        source: Source::Files {
            folders: &["projects"],
            list: claude::list,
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

fn fold(value: &Value, draft: &mut Draft) {
    if let Some(at) = value["timestamp"].as_i64() {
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
    let owned = |value| text(value).map(str::to_owned);
    match value["type"].as_str() {
        Some("custom-title") => row.native_title = owned(&value["customTitle"]),
        Some("ai-title") => {
            row.agent_title = owned(&value["aiTitle"]).filter(|title| title != "(No content)");
        }
        _ => {}
    }
    if let Some((_, first)) = first
        .flatten()
        .filter(|(_, first)| first.role == Role::User)
    {
        row.first_message = Some(first.text);
    }
}

fn message(value: &Value, _: &Conversation) -> Option<(u8, Message)> {
    const INTERNAL: [&str; 8] = [
        "isMeta",
        "skipRun",
        "isCompactInternal",
        "isCompacted",
        "isSummary",
        "teammateMessage",
        "backgroundTaskNotification",
        "turnAborted",
    ];
    if value["type"] != "message" {
        return None;
    }
    let details = &value["providerData"];
    let internal = |name| !matches!(details[name], Value::Null | Value::Bool(false));
    if details["agent"] == "compact" || INTERNAL.into_iter().any(internal) {
        return None;
    }
    let (role, kind) = match value["role"].as_str()? {
        "user" => (Role::User, "input_text"),
        "assistant" => (Role::Assistant, "output_text"),
        _ => return None,
    };
    let content = content_text(&value["content"], &[kind])?;
    let text = match role {
        Role::User => {
            let typed = claude::user_text(&content)?;
            let typed = typed.strip_prefix("<user_query>").unwrap_or(typed);
            let typed = typed.strip_suffix("</user_query>").unwrap_or(typed);
            typed.trim().to_owned()
        }
        Role::Assistant => content.into_owned(),
    };
    Some((0, Message { role, text }))
}

fn hidden_text(value: &Value, _: &Conversation) -> Vec<String> {
    let hidden = match value["type"].as_str() {
        Some("function_call") => &value["arguments"],
        Some("function_call_result") => &value["output"],
        Some("reasoning") => &value["content"],
        _ => return Vec::new(),
    };
    vec![render_value(hidden)]
}
