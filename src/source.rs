use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{self, BufRead, BufReader},
    path::Path,
};

use serde_json::Value;

pub(crate) const PREVIEW_LIMIT: usize = 5;

pub(crate) fn push_recent<T>(items: &mut VecDeque<T>, item: T) {
    if items.len() == PREVIEW_LIMIT {
        items.pop_front();
    }
    items.push_back(item);
}

pub(crate) fn add_search_text(buffer: &mut String, text: &str) {
    if !text.trim().is_empty() {
        buffer.push_str(text);
        buffer.push('\n');
    }
}

// Render structured tool inputs and outputs without escaping strings a second time.
pub(crate) fn render_value(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(value) => value.clone(),
        Value::Array(items) => items
            .iter()
            .map(render_value)
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(fields) => fields
            .iter()
            .map(|(key, value)| format!("{key}: {}", render_value(value)))
            .collect::<Vec<_>>()
            .join("\n"),
        value => value.to_string(),
    }
}

pub(crate) fn entries(path: &Path) -> io::Result<Vec<fs::DirEntry>> {
    match fs::read_dir(path) {
        Ok(entries) => entries.collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

pub(crate) fn jsonl(path: &Path, mut visit: impl FnMut(Value)) -> io::Result<()> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for line in BufReader::new(file).split(b'\n') {
        // A live writer can leave a partial row at EOF.
        if let Ok(row) = serde_json::from_slice(&line?) {
            visit(row);
        }
    }
    Ok(())
}

pub(crate) fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|value| !value.trim().is_empty())
}

pub(crate) fn content_text(value: &Value, kinds: &[&str]) -> Option<String> {
    if let Some(content) = text(value) {
        return Some(content.to_owned());
    }
    let content = value
        .as_array()?
        .iter()
        .filter(|block| text(&block["type"]).is_some_and(|kind| kinds.contains(&kind)))
        .filter_map(|block| text(&block["text"]))
        .collect::<Vec<_>>()
        .join("\n");
    (!content.is_empty()).then_some(content)
}

pub(crate) fn timestamp(value: &Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|value| value.timestamp_millis())
}

#[derive(Default)]
pub(crate) struct Times {
    pub(crate) first: Option<i64>,
    pub(crate) last: Option<i64>,
}

impl Times {
    pub(crate) fn record(&mut self, at: i64) {
        self.first = Some(self.first.map_or(at, |first| first.min(at)));
        self.last = Some(self.last.map_or(at, |last| last.max(at)));
    }
}
