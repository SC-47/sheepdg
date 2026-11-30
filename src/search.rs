use std::collections::BTreeMap;

use regex::{Regex, RegexBuilder};

use crate::SessionKey;

pub(crate) struct Index {
    documents: BTreeMap<SessionKey, String>,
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
    pub(crate) fn new(documents: BTreeMap<SessionKey, String>) -> Self {
        Self { documents }
    }

    pub(crate) fn find(&self, matcher: &Matcher) -> BTreeMap<SessionKey, String> {
        self.documents
            .iter()
            .filter_map(|(key, content)| {
                let hit = matcher.document_snippet(content)?;
                Some((key.clone(), hit))
            })
            .collect()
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
        ]));
        let phrase = matcher("échec exact?", false).unwrap();
        assert_eq!(
            index.find(&phrase),
            BTreeMap::from([
                (claude.clone(), "Échec Exact?".into()),
                (codex.clone(), "ÉCHEC Exact?".into()),
            ])
        );
        let regex = matcher(r"^échec\s+ex.ct[!?]$", true).unwrap();
        assert_eq!(
            index.find(&regex),
            BTreeMap::from([
                (claude, "Échec Exact!".into()),
                (codex, "ÉCHEC Exact?".into())
            ])
        );
        assert!(index
            .find(&matcher("first line\nÉCHEC", false).unwrap())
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
            format!("other\r\n{line}\r\néchec again\nlast\r"),
        )]));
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
            let hits = index.find(&matcher(query, regex).unwrap());
            assert_eq!(hits.get(&key), expected.as_ref(), "{query:?}");
        }
    }
}
