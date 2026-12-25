//! Byte offsets of the transcript rows needed to reconstruct the list.
//! Only the interactive browser uses this index, on its first history load.

use std::{
    collections::{hash_map::DefaultHasher, BTreeMap, VecDeque},
    fs::{self, Metadata},
    hash::{Hash, Hasher},
    io,
    io::Write,
    path::{Path, PathBuf},
    time::SystemTime,
};

use serde::{Deserialize, Serialize};

// Keep witnesses for every field used by SessionScan::finish, including
// rows that clear a title or relocation. Replaying their union in file order
// lets the ordinary reader apply its filters and the current history.jsonl.
#[derive(Default)]
pub(super) struct ListRows {
    pub first: Option<u64>,
    pub cwd: Option<u64>,
    pub relocated: Option<u64>,
    pub title: Option<u64>,
    pub ai_title: Option<u64>,
    pub earliest: Option<u64>,
    pub latest: Option<u64>,
    pub first_prompt: Option<u64>,
    pub forked: Option<u64>,
    pub preview: VecDeque<u64>,
}

impl ListRows {
    pub fn offsets(&self) -> Vec<u64> {
        let mut rows: Vec<_> = [
            self.first,
            self.cwd,
            self.relocated,
            self.title,
            self.ai_title,
            self.earliest,
            self.latest,
            self.first_prompt,
            self.forked,
        ]
        .into_iter()
        .flatten()
        .chain(self.preview.iter().copied())
        .collect();
        rows.sort_unstable();
        rows.dedup();
        rows
    }
}

// On Unix, writes (including those followed by restoring mtime) change ctime.
// If the platform cannot provide a change time, skip transcript reuse.
#[derive(Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub(crate) struct FileStamp {
    len: u64,
    modified: SystemTime,
    identity: (u64, u64, i64, i64),
}

impl FileStamp {
    #[cfg(unix)]
    pub(crate) fn read(metadata: &Metadata) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            len: metadata.len(),
            modified: metadata.modified().ok()?,
            identity: (
                metadata.dev(),
                metadata.ino(),
                metadata.ctime(),
                metadata.ctime_nsec(),
            ),
        })
    }

    #[cfg(not(unix))]
    pub(crate) fn read(_metadata: &Metadata) -> Option<Self> {
        None
    }
}

#[derive(Hash, Serialize, Deserialize)]
struct FileRows {
    stamp: FileStamp,
    offsets: Vec<u64>,
}

type Files = BTreeMap<PathBuf, FileRows>;

#[derive(Serialize, Deserialize)]
struct SavedIndex {
    checksum: u64,
    files: Files,
}

fn checksum(files: &Files) -> u64 {
    let mut hash = DefaultHasher::new();
    files.hash(&mut hash);
    hash.finish()
}

pub(super) struct StartupIndex {
    path: PathBuf,
    old: Files,
    current: Files,
    changed: bool,
}

impl StartupIndex {
    pub fn open(path: PathBuf) -> Self {
        let old = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<SavedIndex>(&bytes).ok())
            .filter(|saved| checksum(&saved.files) == saved.checksum)
            .map(|saved| saved.files)
            .unwrap_or_default();
        Self {
            path,
            old,
            current: Files::new(),
            changed: false,
        }
    }

    pub fn take(&mut self, path: &Path, stamp: Option<FileStamp>) -> Option<Vec<u64>> {
        let entry = self.old.remove(path)?;
        if stamp == Some(entry.stamp)
            && entry
                .offsets
                .last()
                .is_none_or(|&offset| offset < entry.stamp.len)
            && entry.offsets.windows(2).all(|pair| pair[0] < pair[1])
        {
            Some(entry.offsets)
        } else {
            self.changed = true;
            None
        }
    }

    pub fn record(
        &mut self,
        path: &Path,
        stamp: Option<FileStamp>,
        scan: &ListRows,
        cached: Option<Vec<u64>>,
    ) {
        if let Some(stamp) = stamp.filter(|_| path.to_str().is_some()) {
            let offsets = cached.unwrap_or_else(|| {
                self.changed = true;
                scan.offsets()
            });
            self.current
                .insert(path.to_owned(), FileRows { stamp, offsets });
        } else {
            self.changed = true;
        }
    }

    pub fn save(self) -> io::Result<()> {
        if self.changed || !self.old.is_empty() {
            let dir = self.path.parent().expect("index path includes a directory");
            fs::create_dir_all(dir)?;
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
            let saved = SavedIndex {
                checksum: checksum(&self.current),
                files: self.current,
            };
            file.write_all(&serde_json::to_vec(&saved)?)?;
            file.persist(&self.path)?;
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use crate::claude::{read_claude, read_claude_with_text, ClaudeCache};
    use crate::Conversation;
    use serde_json::json;
    use std::{fs, path::Path};

    pub(super) fn load(home: &Path, index: &Path) -> Vec<Conversation> {
        let mut cache = ClaudeCache::with_startup_index(index.to_owned());
        let result = read_claude_with_text(
            home,
            None,
            std::convert::identity,
            Some((&mut cache, &|_| None)),
        )
        .unwrap();
        assert_eq!(result, read_claude(home).unwrap());
        result
    }

    #[test]
    fn sparse_replay_matches_a_full_scan_including_the_unterminated_row() {
        let temp = tempfile::tempdir_in(".").unwrap();
        let home = temp.path();
        let project = home.join("projects/demo");
        fs::create_dir_all(&project).unwrap();
        let path = project.join("session.jsonl");
        let index = home.join("cache/rows.json");
        let mut rows = vec![
            json!({"type":"user","entrypoint":"cli","message":{"content":"first prompt"}}),
            json!({"type":"user","entrypoint":"batch","isMeta":true}),
            json!({"cwd":"/start","timestamp":"2025-08-01T00:00:00Z"}),
            json!({"type":"relocated","relocatedCwd":"/moved"}),
            json!({"type":"custom-title","customTitle":"manual"}),
            json!({"type":"ai-title","aiTitle":"generated"}),
            json!({"timestamp":"2020-01-01T00:00:00Z"}),
            json!({"timestamp":"2030-01-01T00:00:00Z"}),
        ];
        for i in 0..100 {
            rows.push(json!({"type":"assistant","cwd":"/end","message":{"content":format!("private message {i}")}}));
        }
        rows.extend([
            json!({"type":"custom-title","customTitle":null}),
            json!({"type":"custom-title","customTitle":"side","isSidechain":true}),
            json!({"type":"relocated","relocatedCwd":null}),
            json!({"type":"ai-title","aiTitle":"other","sessionId":"other"}),
        ]);
        let mut body = rows
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        body.push_str("\n{invalid}\n");
        body.push_str(r#"{"type":"assistant","message":{"content":"tail"}}"#);
        fs::write(&path, &body).unwrap();
        let first = load(home, &index);
        let saved = fs::read_to_string(&index).unwrap();
        assert!(!saved.contains("private message") && !saved.contains("first prompt"));
        let entries: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert!(
            entries["files"][path.to_str().unwrap()]["offsets"]
                .as_array()
                .unwrap()
                .len()
                <= 15
        );
        assert_eq!(load(home, &index), first);
        assert_eq!(fs::read_to_string(&index).unwrap(), saved);
    }

    #[test]
    fn startup_index_rechecks_files_and_uses_current_history() {
        let temp = tempfile::tempdir_in(".").unwrap();
        let home = temp.path();
        let project = home.join("projects/demo");
        fs::create_dir_all(&project).unwrap();
        let path = project.join("session.jsonl");
        let fallback = project.join("fallback.jsonl");
        let history = home.join("history.jsonl");
        let index = home.join("rows.json");
        let mut body = String::from(
            "{\"cwd\":\"/demo\"}\n{\"type\":\"custom-titlx\",\"customTitle\":\"edited\"}\n",
        );
        fs::write(&path, &body).unwrap();
        fs::write(&fallback, "{}\n").unwrap();
        let load = || load(home, &index);
        assert_eq!(load().len(), 1);

        // Change an unindexed row without changing the file size.
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        body = body.replace("custom-titlx", "custom-title");
        fs::write(&path, &body).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified + std::time::Duration::from_secs(1))
            .unwrap();
        assert_eq!(load()[0].native_title.as_deref(), Some("edited"));

        // Previously folderless, this transcript now gets a row from history.
        fs::write(
            &history,
            r#"{"sessionId":"fallback","project":"/new","display":"new prompt","timestamp":4000}"#,
        )
        .unwrap();
        assert_eq!(load().len(), 2);
        body.push_str("\n{\"type\":\"ai-title\",\"aiTitle\":\"appended\"}\n");
        fs::write(&path, &body).unwrap();
        assert_eq!(
            load().last().unwrap().agent_title.as_deref(),
            Some("appended")
        );
        fs::write(&path, "{\"cwd\":\"/replacement\"}\n").unwrap();
        assert_eq!(load().last().unwrap().folder, Path::new("/replacement"));
        fs::remove_file(&path).unwrap();
        assert_eq!(load().len(), 1);
        assert!(!fs::read_to_string(&index)
            .unwrap()
            .contains("session.jsonl"));
        // A damaged index is disposable, even if it is still valid JSON.
        let mut damaged: serde_json::Value =
            serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
        damaged["files"][fallback.to_str().unwrap()]["offsets"] = json!([]);
        fs::write(&index, damaged.to_string()).unwrap();
        assert_eq!(load().len(), 1);
        fs::write(&index, "{truncated").unwrap();
        assert_eq!(load().len(), 1);
    }
}

#[cfg(all(test, unix))]
mod stamp_tests {
    use super::tests::load;
    use crate::claude::{read_claude_with_text, ClaudeCache};
    use std::fs;

    #[test]
    fn index_rechecks_same_size_edits_even_when_mtime_is_restored() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let home = dir.path();
        let project = home.join("projects/demo");
        fs::create_dir_all(&project).unwrap();
        let path = project.join("session.jsonl");
        let index = home.join("rows.json");
        let old = "{\"cwd\":\"/demo\"}\n{\"type\":\"custom-titlx\",\"customTitle\":\"edited\"}\n";
        fs::write(&path, old).unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(load(home, &index)[0].native_title, None);
        fs::write(&path, old.replace("custom-titlx", "custom-title")).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(
            load(home, &index)[0].native_title.as_deref(),
            Some("edited")
        );
    }

    #[test]
    fn unchanged_subagents_are_reused_from_memory_and_the_startup_index() {
        let temp = tempfile::tempdir_in(".").unwrap();
        let home = temp.path();
        let agents = home.join("projects/demo/main/subagents");
        fs::create_dir_all(&agents).unwrap();
        fs::write(
            home.join("projects/demo/main.jsonl"),
            "{\"sessionId\":\"main\",\"cwd\":\"/work\"}\n",
        )
        .unwrap();
        fs::write(
            home.join("projects/demo/fork.jsonl"),
            "{\"cwd\":\"/work\"}\n{\"forkedFrom\":{\"sessionId\":\"main\"}}\n{}\n",
        )
        .unwrap();
        fs::write(
            agents.join("agent-1.jsonl"),
            "{\"type\":\"user\",\"sessionId\":\"main\",\"isSidechain\":true,\"cwd\":\"/work\",\"message\":{\"content\":\"task\"}}\n",
        )
        .unwrap();
        let index = home.join("cache/rows.json");
        // The second load replays the offsets that the first one saved.
        let first = load(home, &index);
        assert_eq!(first, load(home, &index));
        assert_eq!(first.iter().filter(|row| row.parent.is_some()).count(), 2);

        let mut cache = ClaudeCache::default();
        let none = |_: &str| None;
        read_claude_with_text(
            home,
            None,
            std::convert::identity,
            Some((&mut cache, &none)),
        )
        .unwrap();
        let reused = std::cell::RefCell::new(Vec::new());
        let reuse = |id: &str| {
            reused.borrow_mut().push(id.to_owned());
            first.iter().find(|row| row.id == id).cloned()
        };
        let rows = read_claude_with_text(
            home,
            None,
            std::convert::identity,
            Some((&mut cache, &reuse)),
        )
        .unwrap();
        assert_eq!(rows, first);
        assert!(reused.borrow().contains(&"agent-1".to_owned()));
    }
}
