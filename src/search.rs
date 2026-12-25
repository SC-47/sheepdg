//! Matching of search text, and the search through whole conversations.

use std::sync::{
    mpsc::{self, Receiver},
    Arc,
};

use regex::{bytes, RegexBuilder};

use crate::{worker, Conversation, SessionKey};

/// Finds text whatever its letter case.
#[derive(Clone)]
pub(crate) struct Matcher {
    text: regex::Regex,
    /// The longest word, which no file format writes in another way.
    word: bytes::Regex,
}

impl Matcher {
    pub(crate) fn new(query: &str) -> Self {
        let word = query
            .split(|c: char| !c.is_alphanumeric())
            .max_by_key(|word| word.len())
            .unwrap_or_default();
        let valid = "escaped text is a valid expression";
        Self {
            text: RegexBuilder::new(&regex::escape(query))
                .case_insensitive(true)
                .size_limit(usize::MAX)
                .build()
                .expect(valid),
            word: bytes::RegexBuilder::new(&regex::escape(word))
                .case_insensitive(true)
                .size_limit(usize::MAX)
                .build()
                .expect(valid),
        }
    }

    pub(crate) fn is_match(&self, text: &str) -> bool {
        self.text.is_match(text)
    }

    pub(crate) fn match_snippet(&self, line: &str) -> Option<String> {
        let hit = self.text.find(line)?;
        Some(snippet(line, line[..hit.start()].chars().count()))
    }

    /// Where unparsed bytes may hold the text.
    pub(crate) fn find_raw(&self, bytes: &[u8]) -> Option<usize> {
        Some(self.word.find(bytes)?.start())
    }
}

/// A search through whole conversations, which stops when this is dropped.
pub(crate) struct Search(Receiver<Option<(SessionKey, String)>>);

pub(crate) enum Progress {
    Found(SessionKey, String),
    Waiting,
    Finished,
}

impl Search {
    pub(crate) fn start(matcher: Matcher, rows: Vec<Arc<Conversation>>) -> Self {
        let (sender, results) = mpsc::sync_channel(64);
        worker::spawn(512 * 1024, move || {
            for row in rows {
                let hit = row.transcript.as_ref().and_then(|path| {
                    let format = &row.agent.spec().format;
                    crate::transcript::find(path, format, &row, &matcher)
                        .ok()
                        .flatten()
                });
                // Also report files without a hit, to notice a stopped search.
                if sender.send(hit.map(|hit| (row.key(), hit))).is_err() {
                    break;
                }
            }
            crate::catalog::release_scan_pages();
        });
        Self(results)
    }

    pub(crate) fn poll(&self) -> Progress {
        loop {
            match self.0.try_recv() {
                Ok(Some((key, hit))) => return Progress::Found(key, hit),
                Ok(None) => {}
                Err(mpsc::TryRecvError::Empty) => return Progress::Waiting,
                Err(mpsc::TryRecvError::Disconnected) => return Progress::Finished,
            }
        }
    }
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
