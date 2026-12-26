//! Reads the files in which agents record their conversations, one JSON value
//! per line.
//!
//! These files grow to tens of megabytes, so the list is made from their start
//! and end. The messages of a conversation are read when they are shown.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use serde_json::Value;

use crate::{
    error::Result,
    i18n::{text::read_path, LocalizedContext},
    Conversation, Message, Role,
};

pub(crate) const PREVIEW_MESSAGES: usize = 5;
/// The first message is looked for in this much of a file. A parent is named
/// before it.
const HEAD: u64 = 1 << 20;
/// Holds the newest folder, time and titles, which agents write repeatedly.
const TAIL: u64 = 128 << 10;
/// The most of a file that is read for the preview.
const PREVIEW: u64 = 4 << 20;

/// How an agent writes its conversations.
pub(crate) struct Format {
    /// Adds what a row says about its conversation.
    pub fold: fn(&Value, &mut Draft),
    /// The message that a row shows. If one is recorded in several forms, the
    /// highest number is the form to show.
    pub message: fn(&Value, &Conversation) -> Option<(u8, Message)>,
}

/// A conversation while its file is read.
#[derive(Clone)]
pub(crate) struct Draft {
    pub row: Conversation,
    /// The folder was set apart from where the agent works.
    pub folder_is_fixed: bool,
}

impl Draft {
    pub fn record_time(&mut self, at: i64) {
        let row = &mut self.row;
        if row.created_at_ms == 0 || at < row.created_at_ms {
            row.created_at_ms = at;
        }
        row.updated_at_ms = row.updated_at_ms.max(at);
    }
}

/// What was read of an agent, so that a reload reads only what was added.
#[derive(Default)]
pub struct Transcripts {
    files: HashMap<PathBuf, Known>,
    pub(crate) database: Option<crate::database::Read>,
    /// The last conversations, and why there are no newer ones.
    pub(crate) last: Vec<Arc<Conversation>>,
    pub(crate) problem: Option<String>,
}

struct Known {
    size: u64,
    modified: Option<SystemTime>,
    /// Where the last complete line ends.
    end: u64,
    /// The bytes before `end`, which tell an addition from a new file.
    last: [u8; 32],
    folder_is_fixed: bool,
    row: Arc<Conversation>,
}

impl Transcripts {
    /// The conversations in these files. `new` is what is known of one without
    /// reading its file.
    pub(crate) fn read(
        &mut self,
        files: Vec<PathBuf>,
        format: &Format,
        new: impl Fn(&Path) -> Conversation,
    ) -> Result<Vec<Arc<Conversation>>> {
        if self.files.is_empty() {
            files.iter().for_each(|path| expect_to_read(path));
        }
        let mut read = HashMap::new();
        for path in files {
            let known = Known::read(self.files.remove(&path), &path, format, || new(&path))
                .localized_context(|| read_path(path.display()))?;
            read.extend(known.map(|known| (path, known)));
        }
        self.files = read;
        Ok(self.files.values().map(|known| known.row.clone()).collect())
    }
}

/// Lets the system fetch the start and end of many files at the same time.
fn expect_to_read(path: &Path) {
    #[cfg(target_os = "linux")]
    if let Ok(file) = File::open(path) {
        use std::os::fd::AsRawFd;
        let size = file.metadata().map_or(0, |metadata| metadata.len());
        for start in [0, size.saturating_sub(TAIL)] {
            // SAFETY: the descriptor is open, and the call reads no memory.
            unsafe {
                libc::posix_fadvise(
                    file.as_raw_fd(),
                    start as libc::off_t,
                    TAIL as libc::off_t,
                    libc::POSIX_FADV_WILLNEED,
                );
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = path;
}

impl Known {
    fn read(
        known: Option<Self>,
        path: &Path,
        format: &Format,
        new: impl FnOnce() -> Conversation,
    ) -> io::Result<Option<Self>> {
        let metadata = match fs::metadata(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            metadata => metadata?,
        };
        let (size, modified) = (metadata.len(), metadata.modified().ok());
        let known = match known {
            Some(known) if (known.size, known.modified) == (size, modified) => {
                return Ok(Some(known))
            }
            known => known.filter(|known| known.size < size),
        };
        let mut file = File::open(path)?;
        let (mut draft, start) = match known {
            Some(known) if last_bytes(&mut file, known.end)? == known.last => {
                let draft = Draft {
                    row: Conversation::clone(&known.row),
                    folder_is_fixed: known.folder_is_fixed,
                };
                (draft, known.end)
            }
            _ => {
                let mut draft = Draft {
                    row: new(),
                    folder_is_fixed: false,
                };
                draft.row.transcript = Some(path.to_owned());
                let start = fold_start(&mut file, format, &mut draft)?;
                let tail = size.saturating_sub(TAIL);
                (draft, start.max(line_after(&mut file, tail)?))
            }
        };
        let end = fold_from(&mut file, start, format, &mut draft)?;
        Ok(Some(Self {
            size,
            modified,
            end,
            last: last_bytes(&mut file, end)?,
            folder_is_fixed: draft.folder_is_fixed,
            row: Arc::new(draft.row),
        }))
    }
}

/// Reads the first rows and returns where they end.
fn fold_start(file: &mut File, format: &Format, draft: &mut Draft) -> io::Result<u64> {
    lines(file, 0, |line, end| {
        if let Ok(row) = serde_json::from_slice(line) {
            (format.fold)(&row, draft);
        }
        if end >= HEAD || draft.row.first_message.is_some() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
}

/// Reads all rows from a position and returns where the last complete one ends.
fn fold_from(file: &mut File, start: u64, format: &Format, draft: &mut Draft) -> io::Result<u64> {
    lines(file, start, |line, _| {
        if let Ok(row) = serde_json::from_slice(line) {
            (format.fold)(&row, draft);
        }
        ControlFlow::Continue(())
    })
}

/// Visits each line with the position of its end. Returns the end of the last
/// complete line, because a live writer can leave a partial one.
fn lines(
    file: &mut File,
    start: u64,
    mut visit: impl FnMut(&[u8], u64) -> ControlFlow<()>,
) -> io::Result<u64> {
    file.seek(SeekFrom::Start(start))?;
    let mut reader = BufReader::with_capacity(64 << 10, file);
    let mut line = Vec::new();
    let mut end = start;
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line)? as u64;
        let complete = line.ends_with(b"\n");
        if read == 0 || visit(&line, end + read).is_break() {
            return Ok(if complete { end + read } else { end });
        }
        if complete {
            end += read;
        }
    }
}

fn last_bytes(file: &mut File, end: u64) -> io::Result<[u8; 32]> {
    let mut bytes = [0; 32];
    let start = end.saturating_sub(bytes.len() as u64);
    file.seek(SeekFrom::Start(start))?;
    file.read_exact(&mut bytes[..(end - start) as usize])?;
    Ok(bytes)
}

/// The start of the first line that begins at or after a position.
fn line_after(file: &mut File, position: u64) -> io::Result<u64> {
    let Some(before) = position.checked_sub(1) else {
        return Ok(0);
    };
    file.seek(SeekFrom::Start(before))?;
    let mut skipped = Vec::new();
    let read = BufReader::new(file).read_until(b'\n', &mut skipped)?;
    Ok(before + read as u64)
}

/// The most recent messages, oldest first.
pub(crate) fn preview(
    path: &Path,
    format: &Format,
    row: &Conversation,
) -> io::Result<Vec<Message>> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut window = 64 << 10;
    loop {
        let start = line_after(&mut file, size.saturating_sub(window))?;
        let mut messages = Vec::new();
        lines(&mut file, start, |line, _| {
            if let Ok(value) = serde_json::from_slice(line) {
                messages.extend((format.message)(&value, row));
            }
            ControlFlow::Continue(())
        })?;
        for role in [Role::User, Role::Assistant] {
            let forms = messages.iter().filter(|(_, message)| message.role == role);
            let shown = forms.map(|(form, _)| *form).max();
            messages.retain(|(form, message)| message.role != role || Some(*form) == shown);
        }
        if messages.len() >= PREVIEW_MESSAGES || window >= size.min(PREVIEW) {
            let skipped = messages.len().saturating_sub(PREVIEW_MESSAGES);
            let recent = messages.into_iter().skip(skipped);
            return Ok(recent.map(|(_, message)| message).collect());
        }
        window *= 4;
    }
}

/// One selected page per pane. Cursors are byte positions for files and
/// distances from the newest message for databases.
#[derive(Default)]
pub(crate) struct PreviewPage {
    pub entries: Vec<PreviewEntry>,
    pub task: Option<String>,
    pub older: Option<u64>,
    pub newer: Option<u64>,
}

pub(crate) enum PreviewEntry {
    Message(Message),
    Tool(String),
}

#[derive(Clone, Copy)]
pub(crate) enum PreviewFrom {
    Latest,
    Before(u64),
    After(u64),
}

/// One disk read per step, plus a byte to recognize a line boundary.
const PREVIEW_CHUNK: u64 = 256 << 10;
const TIMELINE_RECORDS: usize = 64;

pub(crate) fn preview_page(
    path: &Path,
    format: &Format,
    row: &Conversation,
    from: PreviewFrom,
) -> io::Result<PreviewPage> {
    let detailed = row.step_preview();
    file_page(path, detailed, from, |line, entries| {
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        if detailed {
            match row.agent {
                crate::Agent::Claude => crate::claude::steps(&value, row, entries),
                crate::Agent::Codex => crate::codex::steps(&value, row, entries),
                _ => unreachable!(),
            }
        } else if let Some((form, message)) = (format.message)(&value, row) {
            entries.push((form, PreviewEntry::Message(message)));
        }
    })
}

pub(crate) fn file_page(
    path: &Path,
    detailed: bool,
    from: PreviewFrom,
    mut decode: impl FnMut(&[u8], &mut Vec<(u8, PreviewEntry)>),
) -> io::Result<PreviewPage> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let forward = matches!(from, PreviewFrom::After(_));
    let (start, end) = match from {
        PreviewFrom::Latest => (size.saturating_sub(PREVIEW_CHUNK), size),
        PreviewFrom::Before(end) => {
            let end = end.min(size);
            (end.saturating_sub(PREVIEW_CHUNK), end)
        }
        PreviewFrom::After(start) => {
            let start = start.min(size);
            (start, (start + PREVIEW_CHUNK).min(size))
        }
    };
    let read_start = start.saturating_sub(1);
    let mut bytes = vec![0; (end - read_start) as usize];
    file.seek(SeekFrom::Start(read_start))?;
    file.read_exact(&mut bytes)?;

    let mut page = PreviewPage::default();
    let mut records = Vec::new();
    let mut offset = read_start;
    let mut first_boundary = None;
    let mut last_boundary = None;
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        let at = offset;
        offset += line.len() as u64;
        if offset >= start && line.ends_with(b"\n") {
            first_boundary.get_or_insert(offset);
            last_boundary = Some(offset);
        }
        if at < start || (offset == end && end < size && !line.ends_with(b"\n")) {
            continue;
        }
        let mut entries = Vec::new();
        decode(line, &mut entries);
        if !entries.is_empty() {
            records.push((at, offset, entries));
        }
    }

    if !detailed {
        for role in [Role::User, Role::Assistant] {
            let shown = records
                .iter()
                .flat_map(|(_, _, entries)| entries)
                .filter_map(|(form, entry)| match entry {
                    PreviewEntry::Message(message) if message.role == role => Some(*form),
                    _ => None,
                })
                .max();
            records.retain(|(_, _, entries)| {
                !matches!(&entries[0].1, PreviewEntry::Message(message) if message.role == role)
                    || Some(entries[0].0) == shown
            });
        }
    }

    let limit = if detailed {
        TIMELINE_RECORDS
    } else {
        PREVIEW_MESSAGES
    };
    let skipped = records.len().saturating_sub(limit);
    let older = if !forward && skipped > 0 {
        records[skipped].0
    } else if start == 0 || forward {
        start
    } else {
        first_boundary.filter(|at| *at < end).unwrap_or(start)
    };
    let newer = if forward && skipped > 0 {
        records[limit - 1].1
    } else if end == size || !forward {
        end
    } else {
        last_boundary.filter(|at| *at > start).unwrap_or(end)
    };
    page.older = (older > 0).then_some(older);
    page.newer = (newer < size).then_some(newer);
    let mut last_message = None;
    for (_, _, entries) in records
        .into_iter()
        .skip(if forward { 0 } else { skipped })
        .take(limit)
    {
        for (form, entry) in entries {
            if let PreviewEntry::Message(message) = &entry {
                if detailed && form != 0 {
                    if let Some((last_form, index)) = last_message {
                        if form != last_form
                            && matches!(&page.entries[index], PreviewEntry::Message(last) if last == message)
                        {
                            last_message = Some((form.max(last_form), index));
                            continue;
                        }
                    }
                    last_message = Some((form, page.entries.len()));
                }
            }
            page.entries.push(entry);
        }
    }
    Ok(page)
}

pub(crate) fn tool_step(name: &str, input: &Value) -> (u8, PreviewEntry) {
    let argument = [
        "cmd",
        "command",
        "pattern",
        "query",
        "file_path",
        "path",
        "target_file",
        "relative_path",
        "filename",
        "description",
        "message",
        "prompt",
    ]
    .into_iter()
    .find_map(|key| text(&input[key]))
    .or_else(|| {
        input
            .as_str()
            .or_else(|| text(&input["patch"]))?
            .lines()
            .find_map(|line| {
                ["*** Update File: ", "*** Add File: ", "*** Delete File: "]
                    .into_iter()
                    .find_map(|prefix| line.strip_prefix(prefix))
            })
    });
    (0, PreviewEntry::Tool(step_summary(name, argument)))
}

pub(crate) fn step_summary(name: &str, argument: Option<&str>) -> String {
    let mut summary = name.to_owned();
    if let Some(argument) = argument {
        if !summary.is_empty() {
            summary.push(' ');
        }
        let mut chars = argument.trim_start().chars();
        summary.extend(
            chars
                .by_ref()
                .take(512)
                .map(|ch| if ch.is_control() { ' ' } else { ch }),
        );
        if chars.next().is_some() {
            summary.push('…');
        }
    }
    summary
}

/// Visits each value of a file that may not exist.
pub(crate) fn values(path: &Path, mut visit: impl FnMut(Value)) -> io::Result<()> {
    let mut file = match File::open(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        file => file?,
    };
    lines(&mut file, 0, |line, _| {
        if let Ok(value) = serde_json::from_slice(line) {
            visit(value);
        }
        ControlFlow::Continue(())
    })?;
    Ok(())
}

/// The entries of a folder that may not exist.
pub(crate) fn entries(path: &Path) -> io::Result<Vec<fs::DirEntry>> {
    match fs::read_dir(path) {
        Ok(entries) => entries.collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

/// One conversation for each ID, ordered by ID. Of several
/// copies, the one that was used last counts.
pub(crate) fn newest(rows: Vec<Arc<Conversation>>) -> Vec<Arc<Conversation>> {
    let mut newest = BTreeMap::<String, Arc<Conversation>>::new();
    for row in rows {
        let old = newest.get(&row.id);
        if !row.id.is_empty() && old.is_none_or(|old| row.updated_at_ms > old.updated_at_ms) {
            newest.insert(row.id.clone(), row);
        }
    }
    newest.into_values().collect()
}

/// Every `.jsonl` file below a folder that may not exist.
pub(crate) fn jsonl_files(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut pending = vec![folder.to_owned()];
    while let Some(folder) = pending.pop() {
        for entry in entries(&folder)? {
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "jsonl") {
                files.push(path);
            }
        }
    }
    files.sort_unstable();
    Ok(files)
}

/// A string that is not blank.
pub(crate) fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|value| !value.trim().is_empty())
}

pub(crate) fn content_text<'a>(value: &'a Value, kinds: &[&str]) -> Option<Cow<'a, str>> {
    if let Some(content) = text(value) {
        return Some(Cow::Borrowed(content));
    }
    let blocks: Vec<_> = value
        .as_array()?
        .iter()
        .filter(|block| text(&block["type"]).is_some_and(|kind| kinds.contains(&kind)))
        .filter_map(|block| text(&block["text"]))
        .collect();
    (!blocks.is_empty()).then(|| Cow::Owned(blocks.join("\n")))
}

pub(crate) fn timestamp(value: &Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|value| value.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{claude, Agent};
    use serde_json::json;
    use std::io::Write;

    fn user(text: &str) -> Value {
        json!({"type": "user", "cwd": "/work", "message": {"content": text}})
    }

    fn append(path: &Path, rows: &[Value]) {
        let mut file = File::options()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        for row in rows {
            writeln!(file, "{row}").unwrap();
        }
    }

    fn read(transcripts: &mut Transcripts, path: &Path) -> Arc<Conversation> {
        transcripts
            .read(vec![path.to_owned()], &claude::FORMAT, |_| {
                Conversation::new(Agent::Claude, "id")
            })
            .unwrap()
            .remove(0)
    }

    #[test]
    fn a_long_file_gives_its_origin_and_newest_title_without_its_middle() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let path = dir.path().join("id.jsonl");
        let long = "x".repeat(300 << 10);
        append(
            &path,
            &[
                json!({"type": "derived-from", "sessions": [{"via": "fork", "id": "parent"}]}),
                user("first"),
                user(&long),
                json!({"type": "custom-title", "customTitle": "skipped"}),
                user(&long),
                json!({"type": "ai-title", "aiTitle": "newest", "timestamp": "2026-01-01T00:00:00Z"}),
                user("last"),
            ],
        );
        let row = read(&mut Transcripts::default(), &path);
        assert_eq!(row.first_message.as_deref(), Some("first"));
        assert_eq!(row.parent.as_ref().unwrap().id, "parent");
        assert_eq!(row.native_title, None);
        assert_eq!(row.agent_title.as_deref(), Some("newest"));
        assert_eq!(row.updated_at_ms, 1_767_225_600_000);
        let messages = row.messages();
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[3].text, "last");
    }

    #[test]
    fn pages_resume_at_record_boundaries_in_both_directions() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let path = dir.path().join("id.jsonl");
        let padding = "x".repeat((PREVIEW_CHUNK / 3) as usize);
        let mut rows = vec![user("first")];
        for i in 0..8 {
            rows.push(json!({"type": "tool_result", "output": padding}));
            rows.push(user(&format!("message {i}")));
        }
        append(&path, &rows);
        let row = Conversation::new(Agent::Claude, "id");
        let read = |from| preview_page(&path, &claude::FORMAT, &row, from).unwrap();
        let messages = |page: &PreviewPage| {
            page.entries
                .iter()
                .filter_map(|entry| match entry {
                    PreviewEntry::Message(message) => Some(message.text.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let expected = std::iter::once("first".to_owned())
            .chain((0..8).map(|i| format!("message {i}")))
            .collect::<Vec<_>>();
        let mut page = read(PreviewFrom::Latest);
        let mut backward = messages(&page);
        while let Some(older) = page.older {
            page = read(PreviewFrom::Before(older));
            assert!(page.older.is_none_or(|next| next < older));
            backward.splice(..0, messages(&page));
        }
        assert_eq!(backward, expected);
        let mut forward = messages(&page);
        while let Some(newer) = page.newer {
            page = read(PreviewFrom::After(newer));
            assert!(page.newer.is_none_or(|next| next > newer));
            forward.extend(messages(&page));
        }
        assert_eq!(forward, expected);
    }

    #[test]
    fn unchanged_files_are_shared_and_additions_are_read_on_top() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let path = dir.path().join("id.jsonl");
        let mut transcripts = Transcripts::default();
        append(&path, &[user("first")]);
        let first = read(&mut transcripts, &path);
        assert!(Arc::ptr_eq(&first, &read(&mut transcripts, &path)));

        // A row that is still being written is read again once it is complete.
        let title = json!({"type": "ai-title", "aiTitle": "title"}).to_string();
        let (start, end) = title.split_at(12);
        let mut file = File::options().append(true).open(&path).unwrap();
        write!(file, "{start}").unwrap();
        assert_eq!(read(&mut transcripts, &path).agent_title, None);
        writeln!(file, "{end}").unwrap();
        let second = read(&mut transcripts, &path);
        assert_eq!(second.agent_title.as_deref(), Some("title"));
        assert_eq!(second.first_message.as_deref(), Some("first"));

        // A shorter file was written anew.
        fs::write(&path, format!("{}\n", user("new"))).unwrap();
        let third = read(&mut transcripts, &path);
        assert_eq!(third.first_message.as_deref(), Some("new"));
        assert_eq!(third.agent_title, None);
    }
}
