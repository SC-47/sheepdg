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

#[derive(Default)]
struct History {
    folder: PathBuf,
    first_prompt: Option<(i64, String)>,
    times: Times,
}

pub fn read_claude(home: &Path) -> Result<Vec<Conversation>> {
    read_claude_with_text(home, None, std::convert::identity)
}

pub(crate) fn read_claude_with_text<T: Borrow<Conversation>>(
    home: &Path,
    mut index: Option<&mut crate::search::IndexBuilder<'_>>,
    retain: impl Fn(Conversation) -> T,
) -> Result<Vec<T>> {
    let mut history = BTreeMap::<String, History>::new();
    let history_path = home.join("history.jsonl");
    jsonl(&history_path, |row| {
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

fn read_session(
    path: &Path,
    history: &BTreeMap<String, History>,
    index_text: bool,
) -> Result<Option<(Conversation, String)>> {
    let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
        return Ok(None);
    };
    let mut folder = None::<PathBuf>;
    let mut relocated = None;
    let mut native_title = None;
    let mut agent_title = None;
    let mut first_message = None;
    let mut preview = VecDeque::new();
    let mut search_text = String::new();
    let mut times = Times::default();
    let mut known_entrypoint = false;
    let mut interactive = false;
    let mut has_rows = false;
    jsonl(path, |row| {
        if row["isSidechain"] == true || text(&row["sessionId"]).is_some_and(|id| id != stem) {
            return;
        }
        has_rows = true;
        if let Some(cwd) = text(&row["cwd"])
            .filter(|cwd| folder.as_ref().is_none_or(|path| path.as_os_str() != *cwd))
        {
            folder = Some(PathBuf::from(cwd));
        }
        if let Some(at) = timestamp(&row["timestamp"]) {
            times.record(at);
        }
        match row["type"].as_str() {
            Some("relocated") => relocated = text(&row["relocatedCwd"]).map(PathBuf::from),
            Some("custom-title") => native_title = text(&row["customTitle"]).map(str::to_owned),
            Some("ai-title") => agent_title = text(&row["aiTitle"]).map(str::to_owned),
            Some("user" | "assistant") => {
                if let Some(entrypoint) = text(&row["entrypoint"]) {
                    known_entrypoint = true;
                    interactive |= matches!(entrypoint, "cli" | "claude-desktop");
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
                if index_text {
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
                            add_search_text(&mut search_text, &extra);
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
                        first_message.get_or_insert_with(|| text.clone());
                    }
                    if index_text {
                        add_search_text(&mut search_text, &text);
                    }
                    push_recent(&mut preview, Message { role, text });
                }
            }
            _ => {}
        }
    })?;
    if !has_rows {
        return Ok(None);
    }

    let history = history.get(stem);
    let Some(folder) = relocated
        .or(folder)
        .or_else(|| history.map(|row| row.folder.clone()))
    else {
        // Escaped project directory names cannot be reversed unambiguously.
        return Ok(None);
    };
    let history_first = history.and_then(|row| row.times.first);
    let history_last = history.and_then(|row| row.times.last);
    let created_at_ms = times.first.or(history_first).unwrap_or_default();
    Ok(Some((
        Conversation {
            agent: Agent::Claude,
            id: stem.to_owned(),
            folder,
            native_title,
            agent_title,
            first_message: first_message.or_else(|| {
                history?
                    .first_prompt
                    .as_ref()
                    .map(|(_, prompt)| prompt.clone())
            }),
            created_at_ms,
            updated_at_ms: times
                .last
                .into_iter()
                .chain(history_last)
                .max()
                .unwrap_or(created_at_ms),
            interactive: interactive || (!known_entrypoint && history.is_some()),
            preview: preview.into(),
        },
        search_text,
    )))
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
