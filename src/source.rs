use std::{
    borrow::Cow,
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
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? != 0 {
        // A live writer can leave a partial row at EOF.
        if let Ok(row) = serde_json::from_slice(&line) {
            visit(row);
        }
        line.clear();
    }
    Ok(())
}

pub(crate) fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|value| !value.trim().is_empty())
}

pub(crate) fn content_text<'a>(value: &'a Value, kinds: &[&str]) -> Option<Cow<'a, str>> {
    if let Some(content) = text(value) {
        return Some(Cow::Borrowed(content));
    }
    let mut blocks = value
        .as_array()?
        .iter()
        .filter(|block| text(&block["type"]).is_some_and(|kind| kinds.contains(&kind)))
        .filter_map(|block| text(&block["text"]));
    let mut content = Cow::Borrowed(blocks.next()?);
    for block in blocks {
        let joined = content.to_mut();
        joined.push('\n');
        joined.push_str(block);
    }
    Some(content)
}

pub(crate) fn timestamp(value: &Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|value| value.timestamp_millis())
}

#[derive(Clone, Default, PartialEq)]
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

#[cfg(test)]
mod tests {
    use super::jsonl;
    use serde_json::json;

    #[test]
    fn jsonl_reads_valid_rows_around_malformed_bytes_and_at_eof() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let path = dir.path().join("fixture.jsonl");
        let mut rows = Vec::new();
        std::fs::write(&path, b"1\r\n\n{\"bad\":\"\xff\"}\n2\n{\"partial\":").unwrap();
        jsonl(&path, |row| rows.push(row)).unwrap();
        assert_eq!(rows, [json!(1), json!(2)]);

        rows.clear();
        std::fs::write(&path, b"3\n4").unwrap();
        jsonl(&path, |row| rows.push(row)).unwrap();
        assert_eq!(rows, [json!(3), json!(4)]);
    }
}
