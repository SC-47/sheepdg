use std::collections::BTreeMap;

use regex::{Regex, RegexBuilder};

use crate::SessionKey;

pub(crate) struct Index {
    documents: BTreeMap<SessionKey, String>,
}

impl Index {
    pub(crate) fn new(documents: BTreeMap<SessionKey, String>) -> Self {
        Self { documents }
    }

    pub(crate) fn find(&self, matcher: &Regex) -> BTreeMap<SessionKey, String> {
        self.documents
            .iter()
            .filter_map(|(key, content)| {
                let hit = content
                    .lines()
                    .find_map(|line| match_snippet(line, matcher))?;
                Some((key.clone(), hit))
            })
            .collect()
    }
}

pub(crate) fn matcher(query: &str, regex: bool) -> Result<Regex, regex::Error> {
    let pattern = if regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    RegexBuilder::new(&pattern).case_insensitive(true).build()
}

pub(crate) fn match_snippet(line: &str, matcher: &Regex) -> Option<String> {
    let hit = matcher.find(line)?;
    Some(snippet(line, line[..hit.start()].chars().count()))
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
}
