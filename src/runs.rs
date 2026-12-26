//! Run records written by external wrappers beside sheepdg's state file.

use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Arc,
    time::UNIX_EPOCH,
};

use serde::Deserialize;
use serde_json::Value;

use crate::{
    error::Result,
    i18n::{text, LocalizedContext},
    transcript::{self, PreviewEntry, PreviewFrom, PreviewPage},
    Agent, Conversation, Message, Paths, Role, SessionKey,
};

const ID_PREFIX: &str = "run:";
const RECENT_MS: i64 = 3 * 60 * 1000;
const HEADER_LIMIT: u64 = 1 << 20;
const STATUS_TAIL: u64 = 8 << 10;

#[derive(Deserialize)]
struct Header {
    #[serde(rename = "type")]
    kind: String,
    agent: Agent,
    parent_agent: Agent,
    parent_id: String,
    folder: PathBuf,
    started_at_ms: i64,
    task: String,
}

pub(crate) fn directory(paths: &Paths) -> PathBuf {
    paths.data_dir.join("runs")
}

pub(crate) fn stem(id: &str) -> Option<&str> {
    let stem = id.strip_prefix(ID_PREFIX)?;
    let (time, random) = stem.split_once('-')?;
    (time.parse::<u64>().is_ok()
        && time.bytes().all(|byte| byte.is_ascii_digit())
        && !random.is_empty()
        && random
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')))
    .then_some(stem)
}

fn header(file: &mut File) -> io::Result<Option<Header>> {
    let mut line = Vec::new();
    BufReader::new(file.take(HEADER_LIMIT)).read_until(b'\n', &mut line)?;
    if !line.ends_with(b"\n") {
        return Ok(None);
    }
    Ok(serde_json::from_slice::<Header>(&line).ok().filter(|row| {
        row.kind == "sheepdg.run" && row.folder.is_absolute() && !row.parent_id.is_empty()
    }))
}

pub(crate) fn list(paths: &Paths, now: Option<i64>) -> Result<Vec<Arc<Conversation>>> {
    let dir = directory(paths);
    let mut rows = Vec::new();
    for entry in transcript::entries(&dir).localized_context(|| text::read_path(dir.display()))? {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "jsonl") || !entry.file_type()?.is_file() {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let id = format!("{ID_PREFIX}{name}");
        if stem(&id).is_none() {
            continue;
        }
        match record(&path, &id, now) {
            Ok(Some(row)) => rows.push(Arc::new(row)),
            Ok(None) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).localized_context(|| text::read_path(path.display())),
        }
    }
    Ok(rows)
}

fn record(path: &Path, id: &str, now: Option<i64>) -> io::Result<Option<Conversation>> {
    let mut file = File::open(path)?;
    let Some(head) = header(&mut file)? else {
        return Ok(None);
    };
    let metadata = file.metadata()?;
    let modified = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let mut row = Conversation::new(head.agent, id);
    row.folder = head.folder;
    row.first_message = head.task.lines().next().map(str::to_owned);
    row.created_at_ms = head.started_at_ms;
    row.updated_at_ms = modified.as_millis() as i64;
    row.parent = Some(SessionKey {
        agent: head.parent_agent,
        id: head.parent_id,
    });
    row.subagent = true;
    row.run_active = now.is_some_and(|now| now.saturating_sub(row.updated_at_ms) < RECENT_MS)
        && !finished(&mut file, metadata.len())?;
    row.transcript = Some(path.to_owned());
    Ok(Some(row))
}

#[derive(Deserialize)]
struct EventKind<'a> {
    #[serde(rename = "type", borrow)]
    kind: &'a str,
}

fn finished(file: &mut File, size: u64) -> io::Result<bool> {
    // Terminal events are emitted at the end. Ignore the first fragment if
    // the window starts in the middle of a line, and skip event payloads.
    let start = size.saturating_sub(STATUS_TAIL);
    file.seek(SeekFrom::Start(start.saturating_sub(1)))?;
    let mut bytes = Vec::new();
    file.take(size - start.saturating_sub(1))
        .read_to_end(&mut bytes)?;
    let lines = bytes
        .split(|byte| *byte == b'\n')
        .skip(usize::from(start > 0));
    Ok(lines
        .filter_map(|line| serde_json::from_slice::<EventKind<'_>>(line).ok())
        .any(|event| {
            matches!(
                event.kind,
                "turn.completed" | "turn.failed" | "thread.failed" | "error"
            )
        }))
}

pub(crate) fn preview(path: &Path, from: PreviewFrom) -> io::Result<PreviewPage> {
    let task = header(&mut File::open(path)?)?.map(|head| head.task);
    let mut page = transcript::file_page(path, true, from, steps)?;
    page.task = task;
    Ok(page)
}

#[derive(Deserialize)]
struct Completed<'a> {
    #[serde(rename = "type", borrow)]
    kind: &'a str,
    #[serde(borrow)]
    item: Option<Item<'a>>,
}

#[derive(Deserialize)]
struct Item<'a> {
    #[serde(rename = "type", borrow)]
    kind: &'a str,
    // Ignore tool output even when parsing unknown item types.
    #[serde(rename = "aggregated_output")]
    _output: Option<serde::de::IgnoredAny>,
    #[serde(flatten)]
    fields: Value,
}

fn steps(line: &[u8], entries: &mut Vec<(u8, PreviewEntry)>) {
    let Ok(Completed {
        kind: "item.completed",
        item: Some(item),
    }) = serde_json::from_slice(line)
    else {
        return;
    };
    let entry = match item.kind {
        "command_execution" => {
            let command = item.fields["command"].as_str().unwrap_or(item.kind);
            let mut command = if let Some(script) = command.strip_prefix("/bin/bash -lc ") {
                let script = ['\'', '"']
                    .into_iter()
                    .find_map(|quote| script.strip_prefix(quote)?.strip_suffix(quote))
                    .unwrap_or(script);
                transcript::step_summary("", Some(&script.replace("'\\''", "'")))
            } else {
                transcript::step_summary("", Some(command))
            };
            if let Some(code) = item.fields["exit_code"].as_i64().filter(|code| *code != 0) {
                command.push_str(&format!(" ({})", text::run_exit_code(code).get()));
            }
            PreviewEntry::Tool(command)
        }
        "agent_message" => {
            let text = item.fields["text"].as_str().unwrap_or(item.kind);
            if item.fields["phase"] == "final_answer" {
                PreviewEntry::Message(Message {
                    role: Role::Assistant,
                    text: text.to_owned(),
                })
            } else {
                PreviewEntry::Tool(transcript::step_summary("", Some(text)))
            }
        }
        kind => {
            let main = [
                "text",
                "message",
                "command",
                "query",
                "tool",
                "name",
                "path",
                "summary",
                "description",
            ]
            .into_iter()
            .find_map(|key| transcript::text(&item.fields[key]))
            .or_else(|| transcript::text(&item.fields["changes"][0]["path"]))
            .or_else(|| {
                item.fields
                    .as_object()?
                    .iter()
                    .filter(|(key, _)| !matches!(key.as_str(), "id" | "status" | "phase"))
                    .find_map(|(_, value)| transcript::text(value))
            });
            PreviewEntry::Tool(transcript::step_summary(kind, main))
        }
    };
    entries.push((0, entry));
}

pub(crate) fn delete(paths: &Paths, name: &str) -> Result<()> {
    let path = directory(paths).join(format!("{name}.jsonl"));
    match fs::remove_file(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result.localized_context(|| text::remove_path(path.display())),
    }
}
