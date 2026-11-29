use std::{collections::BTreeMap, io::Write, process::Command};

use regex::{Regex, RegexBuilder};

use crate::SessionKey;

pub(crate) struct Index {
    documents: BTreeMap<SessionKey, String>,
    // Each entry identifies the first line of a conversation in the decoded corpus.
    starts: Vec<(usize, SessionKey)>,
    corpus: Option<tempfile::NamedTempFile>,
}

impl Index {
    pub(crate) fn new(documents: BTreeMap<SessionKey, String>) -> Self {
        let mut starts = Vec::new();
        let mut line = 1;
        let corpus = (|| {
            let mut corpus = tempfile::NamedTempFile::new()?;
            for (key, content) in &documents {
                if !content.is_empty() {
                    starts.push((line, key.clone()));
                    corpus.write_all(content.as_bytes())?;
                    line += content.lines().count();
                }
            }
            Ok::<_, std::io::Error>(corpus)
        })()
        .ok();
        Self {
            documents,
            starts,
            corpus,
        }
    }

    pub(crate) fn find(&self, matcher: &Regex) -> BTreeMap<SessionKey, String> {
        self.ripgrep(matcher).unwrap_or_else(|| {
            self.documents
                .iter()
                .filter_map(|(key, content)| {
                    let hit = content
                        .lines()
                        .find_map(|line| match_snippet(line, matcher))?;
                    Some((key.clone(), hit))
                })
                .collect()
        })
    }

    fn ripgrep(&self, matcher: &Regex) -> Option<BTreeMap<SessionKey, String>> {
        let output = Command::new("rg")
            .args([
                "--no-config",
                "--color=never",
                "--no-heading",
                "--no-filename",
                "--line-number",
                "--column",
                "--text",
                "--ignore-case",
                "--",
                matcher.as_str(),
            ])
            .arg(self.corpus.as_ref()?.path())
            .output()
            .ok()?;
        if output.status.code() == Some(1) {
            return Some(BTreeMap::new());
        }
        if !output.status.success() {
            return None;
        }
        let mut hits = BTreeMap::new();
        for row in std::str::from_utf8(&output.stdout).ok()?.lines() {
            let mut fields = row.splitn(3, ':');
            let line = fields.next()?.parse::<usize>().ok()?;
            let column = fields.next()?.parse::<usize>().ok()?.checked_sub(1)?;
            let content = fields.next()?;
            let (_, key) = self.starts.get(
                self.starts
                    .partition_point(|(start, _)| *start <= line)
                    .checked_sub(1)?,
            )?;
            hits.entry(key.clone()).or_insert_with(|| {
                let offset = content
                    .get(..column)
                    .map_or(0, |prefix| prefix.chars().count());
                snippet(content, offset)
            });
        }
        Some(hits)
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
    fn corpus_search_falls_back_without_ripgrep_and_keeps_original_text() {
        let key = SessionKey {
            agent: Agent::Claude,
            id: "fixture".into(),
        };
        let documents = BTreeMap::from([(key.clone(), "First line\nÉchec Exact\n".into())]);
        let mut index = Index::new(documents);
        let pattern = matcher("échec exact", false).unwrap();
        let fast = index.find(&pattern);
        let regex = matcher(r"^échec\s+ex.ct$", true).unwrap();
        assert_eq!(index.find(&regex), fast);
        index.corpus = None;
        assert_eq!(index.find(&regex), fast);
        let fallback = index.find(&pattern);
        assert_eq!(fallback, BTreeMap::from([(key, "Échec Exact".into())]));
        assert_eq!(fast, fallback);
        assert!(index
            .find(&matcher("exact first", false).unwrap())
            .is_empty());
    }
}
