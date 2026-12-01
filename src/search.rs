use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    ops::Range,
    sync::Mutex,
};

use regex::{Regex, RegexBuilder};

use crate::SessionKey;

pub(crate) struct Index {
    file: Mutex<File>,
    documents: Vec<(SessionKey, Range<u64>)>,
}

pub(crate) struct Matcher {
    regex: Regex,
    line_literal: bool,
}

impl Matcher {
    pub(crate) fn is_match(&self, text: &str) -> bool {
        self.regex.is_match(text)
    }

    pub(crate) fn match_snippet(&self, line: &str) -> Option<String> {
        let hit = self.regex.find(line)?;
        Some(snippet(line, line[..hit.start()].chars().count()))
    }

    fn document_snippet(&self, content: &str) -> Option<String> {
        if !self.line_literal {
            return content.lines().find_map(|line| self.match_snippet(line));
        }

        if let Some(hit) = self.match_snippet(content.lines().next()?) {
            return Some(hit);
        }
        // A literal without line breaks can only match within one line.
        // Scan the document at once to avoid running the regex on each line.
        let hit = self.regex.find(content)?.start();
        let start = content[..hit].rfind('\n').map_or(0, |newline| newline + 1);
        let line = content[start..].lines().next()?;
        Some(snippet(line, content[start..hit].chars().count()))
    }
}

impl Index {
    pub(crate) fn new(documents: BTreeMap<SessionKey, String>) -> io::Result<Self> {
        // The snapshot lives only as long as this catalog. tempfile creates
        // a private file that is removed automatically, including on exit.
        let mut file = tempfile::tempfile()?;
        let mut ranges = Vec::with_capacity(documents.len());
        let mut start = 0;
        for (key, text) in documents {
            file.write_all(text.as_bytes())?;
            let end = start + text.len() as u64;
            ranges.push((key, start..end));
            start = end;
        }
        Ok(Self {
            file: Mutex::new(file),
            documents: ranges,
        })
    }

    pub(crate) fn find(&self, matcher: &Matcher) -> io::Result<BTreeMap<SessionKey, String>> {
        let mut file = self.file.lock().unwrap();
        let mut reader = BufReader::new(&mut *file);
        let mut hits = BTreeMap::new();
        let mut block = String::new();
        for (key, range) in &self.documents {
            reader.seek(SeekFrom::Start(range.start))?;
            let mut document = (&mut reader).take(range.end - range.start);
            while document.limit() > 0 {
                block.clear();
                // End each batch at a line boundary so regex anchors, UTF-8
                // and snippet context are independent of the batch size.
                while block.len() < 64 * 1024 && document.limit() > 0 {
                    if document.read_line(&mut block)? == 0 {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                }
                if let Some(hit) = matcher.document_snippet(&block) {
                    hits.insert(key.clone(), hit);
                    break;
                }
            }
        }
        drop(block);
        crate::catalog::release_scan_pages();
        Ok(hits)
    }
}

pub(crate) fn matcher(query: &str, regex: bool) -> Result<Matcher, regex::Error> {
    let pattern = if regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    Ok(Matcher {
        regex: RegexBuilder::new(&pattern).case_insensitive(true).build()?,
        line_literal: !regex && !query.is_empty() && !query.contains(['\r', '\n']),
    })
}

fn snippet(line: &str, offset: usize) -> String {
    let start = offset.saturating_sub(36);
    let mut chars = line.chars().skip(start);
    let mut excerpt = String::new();
    if start > 0 {
        excerpt.push('…');
    }
    excerpt.extend(
        chars
            .by_ref()
            .take(160)
            .map(|c| if c.is_control() { ' ' } else { c }),
    );
    if chars.next().is_some() {
        excerpt.push('…');
    }
    excerpt
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Agent;

    #[test]
    fn search_returns_first_matching_line_per_conversation() {
        let claude = SessionKey {
            agent: Agent::Claude,
            id: "fixture".into(),
        };
        let codex = SessionKey {
            agent: Agent::Codex,
            id: "fixture".into(),
        };
        let index = Index::new(BTreeMap::from([
            (
                claude.clone(),
                "Échec Exact!\nÉchec Exact?\nÉCHEC EXACT?\n".into(),
            ),
            (codex.clone(), "first line\nÉCHEC Exact?\n".into()),
        ]))
        .unwrap();
        let phrase = matcher("échec exact?", false).unwrap();
        assert_eq!(
            index.find(&phrase).unwrap(),
            BTreeMap::from([
                (claude.clone(), "Échec Exact?".into()),
                (codex.clone(), "ÉCHEC Exact?".into()),
            ])
        );
        let regex = matcher(r"^échec\s+ex.ct[!?]$", true).unwrap();
        assert_eq!(
            index.find(&regex).unwrap(),
            BTreeMap::from([
                (claude, "Échec Exact!".into()),
                (codex, "ÉCHEC Exact?".into())
            ])
        );
        assert!(index
            .find(&matcher("first line\nÉCHEC", false).unwrap())
            .unwrap()
            .is_empty());
    }

    #[test]
    fn search_preserves_line_boundaries_and_unicode_context() {
        let key = SessionKey {
            agent: Agent::Claude,
            id: "fixture".into(),
        };
        let line = format!("{}ÉCHEC\tsuite", "界".repeat(40));
        let index = Index::new(BTreeMap::from([(
            key.clone(),
            format!(
                "{}\r\n{line}\r\néchec again\nlast\r",
                "界".repeat(24 * 1024)
            ),
        )]))
        .unwrap();
        for (query, regex, expected) in [
            (
                "échec",
                false,
                Some(format!("…{}ÉCHEC suite", "界".repeat(36))),
            ),
            ("^échec", true, Some("échec again".into())),
            ("suite\r", false, None),
            ("last\r", false, Some("last ".into())),
            ("\r\néchec", false, None),
            ("^$", true, None),
        ] {
            let hits = index.find(&matcher(query, regex).unwrap()).unwrap();
            assert_eq!(hits.get(&key), expected.as_ref(), "{query:?}");
        }
    }
}
