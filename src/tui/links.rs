//! Opens the addresses and file paths that show in a terminal.

use std::{
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub fn open(target: &str) {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut command = Command::new(program);
    command
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and detaches the child from the controlling TTY.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    if let Ok(child) = command.spawn() {
        crate::worker::reap(child);
    }
}

/// Finds an `http(s)://` address under a cell, or else an existing file such as
/// `src/main.rs` or `src/main.rs:42:7` in the pane's working directory.
pub(super) fn target_at(
    screen: &vt100::Screen,
    row: u16,
    col: u16,
    cwd: Option<&Path>,
) -> Option<String> {
    let (line, clicked) = logical_line(screen, row, col)?;
    url_in(&line, clicked).or_else(|| {
        path_in(&line, clicked, cwd)?
            .into_os_string()
            .into_string()
            .ok()
    })
}

fn path_in(line: &str, clicked: usize, cwd: Option<&Path>) -> Option<PathBuf> {
    let boundary =
        |c: char| c.is_whitespace() || "\"'`()[]{}<>,;|".contains(c) || wide_punctuation(c);
    let start = line[..clicked].rfind(boundary).map_or(0, |i| {
        i + line[i..].chars().next().map_or(1, char::len_utf8)
    });
    let end = clicked
        + line[clicked..]
            .find(boundary)
            .unwrap_or(line.len() - clicked);
    let mut word = line[start..end].trim_end_matches(['.', ':', '!', '?']);
    // Drop a trailing `:line` or `:line:column`.
    for _ in 0..2 {
        if let Some((head, tail)) = word.rsplit_once(':') {
            if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) {
                word = head;
            }
        }
    }
    if word.is_empty() || !(start..start + word.len()).contains(&clicked) {
        return None;
    }
    if !word.contains(['/', '.']) || word.contains("://") {
        return None;
    }
    let path = if let Some(rest) = word.strip_prefix("~/") {
        std::env::home_dir()?.join(rest)
    } else if Path::new(word).is_absolute() {
        PathBuf::from(word)
    } else {
        cwd.filter(|cwd| cwd.is_absolute())?.join(word)
    };
    path.exists().then_some(path)
}

/// CJK and fullwidth punctuation such as `。`, `，` or `）` ends a link.
fn wide_punctuation(c: char) -> bool {
    matches!(u32::from(c), 0x3000..=0x303F | 0xFF00..=0xFFEF)
}

/// The line under a cell, following soft-wrapped rows the way terminals do.
fn logical_line(screen: &vt100::Screen, row: u16, col: u16) -> Option<(String, usize)> {
    let (rows, cols) = screen.size();
    let (rows, cols) = (rows.get(), cols.get());
    let mut first = row;
    while first > 0 && screen.row_wrapped(first - 1) {
        first -= 1;
    }
    let mut last = row;
    while last + 1 < rows && screen.row_wrapped(last) {
        last += 1;
    }
    let mut line = String::new();
    let mut clicked = None;
    for r in first..=last {
        for c in 0..cols {
            let cell = screen.cell(r, c)?;
            if (r, c) == (row, col) {
                clicked = Some(line.len());
            }
            if cell.is_wide_continuation() {
                continue;
            }
            line.push_str(if cell.has_contents() {
                cell.contents()
            } else {
                " "
            });
        }
    }
    Some((line, clicked?))
}

fn url_in(line: &str, clicked: usize) -> Option<String> {
    let mut search = 0;
    while let Some(found) = line[search..].find("http") {
        let start = search + found;
        let rest = &line[start..];
        search = start + 4;
        if !(rest.starts_with("https://") || rest.starts_with("http://")) {
            continue;
        }
        if line[..start]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric())
        {
            continue;
        }
        let mut end = start
            + rest
                .find(|c: char| {
                    c.is_whitespace()
                        || "<>\"'`".contains(c)
                        || c.is_control()
                        || wide_punctuation(c)
                })
                .unwrap_or(rest.len());
        loop {
            let url = &line[start..end];
            let Some(tail) = url.chars().next_back() else {
                break;
            };
            let unbalanced = |open, close| {
                tail == close && url.matches(close).count() > url.matches(open).count()
            };
            if ".,;:!?".contains(tail) || unbalanced('(', ')') || unbalanced('[', ']') {
                end -= tail.len_utf8();
            } else {
                break;
            }
        }
        let scheme = if rest.starts_with("https") { 8 } else { 7 };
        if end > start + scheme && (start..end).contains(&clicked) {
            return Some(line[start..end].to_owned());
        }
        search = search.max(end);
    }
    None
}

#[cfg(test)]
mod tests {
    fn url_at(bytes: &str, cols: u16, row: u16, col: u16) -> Option<String> {
        let mut parser = parser(4, cols);
        parser.process(bytes.as_bytes());
        super::target_at(parser.screen(), row, col, None)
    }

    #[test]
    fn plain_urls_open_from_any_of_their_cells() {
        let text = "see https://example.com/a_(b), then";
        assert_eq!(url_at(text, 80, 0, 3), None);
        for col in [4, 15, 28] {
            assert_eq!(
                url_at(text, 80, 0, col).as_deref(),
                Some("https://example.com/a_(b)")
            );
        }
        assert_eq!(url_at(text, 80, 0, 29), None);
        assert_eq!(
            url_at("(http://x.io/p).", 80, 0, 5).as_deref(),
            Some("http://x.io/p")
        );
        assert_eq!(url_at("xhttps://no.pe", 80, 0, 5), None);
        assert_eq!(
            url_at("看 https://a.io/x。", 80, 0, 6).as_deref(),
            Some("https://a.io/x")
        );
        assert_eq!(url_at("https:// nothing", 80, 0, 2), None);
    }

    #[test]
    fn plain_paths_open_only_when_the_file_exists() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src/tui")).unwrap();
        std::fs::write(dir.path().join("src/tui/links.rs"), "").unwrap();
        std::fs::write(dir.path().join("50% done.md"), "").unwrap();
        let text = |path: std::path::PathBuf| path.display().to_string();
        let relative = text(dir.path().join("src/tui/links.rs"));
        let path_at = |text: &str, col| {
            let mut parser = parser(4, 80);
            parser.process(text.as_bytes());
            super::target_at(parser.screen(), 0, col, Some(dir.path()))
        };
        for line in [
            "edit src/tui/links.rs now",
            "edit `src/tui/links.rs`.",
            "edit src/tui/links.rs:42:7 now",
            "例如 src/tui/links.rs。",
            "（src/tui/links.rs）",
        ] {
            assert_eq!(
                path_at(line, 8).as_deref(),
                Some(relative.as_str()),
                "{line}"
            );
        }
        assert_eq!(path_at("edit src/tui/links.rs:42 now", 23), None);
        assert_eq!(path_at("edit src/tui/missing.rs now", 8), None);
        assert_eq!(path_at("edit src/tui/links.rs now", 2), None);
        assert_eq!(path_at("see links", 6), None);
        let absolute = format!("{}/src/tui/links.rs", dir.path().display());
        assert_eq!(
            path_at(&format!("open {absolute}"), 7),
            Some(text(absolute.into()))
        );
        let mut parser = parser(4, 80);
        parser.process(b"'50% done.md'");
        assert_eq!(
            super::target_at(parser.screen(), 0, 2, Some(dir.path())),
            None
        );
    }

    #[test]
    fn plain_urls_follow_soft_wraps_but_not_hard_newlines() {
        let wrapped = "go https://example.com/very/long/path ok";
        let url = Some("https://example.com/very/long/path");
        assert_eq!(url_at(wrapped, 20, 0, 5).as_deref(), url);
        assert_eq!(url_at(wrapped, 20, 1, 5).as_deref(), url);
        assert_eq!(url_at("go https://a.io/x\r\nmore", 20, 1, 1), None);
    }

    fn parser(rows: u16, cols: u16) -> vt100::Parser {
        let size = |n: u16| n.try_into().unwrap();
        vt100::Parser::new(size(rows), size(cols), 0)
    }
}
