use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    path::Path,
    process::Command,
};

use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use tempfile::NamedTempFile;

use crate::{
    codex::link_live_threads, now_ms, source::entries, Agent, HcTerminal, Herdr, Paths, SessionKey,
    Store,
};

pub trait CodexDelete {
    fn delete(&self, home: &Path, id: &str) -> Result<()>;
}

pub struct CodexCli;

impl CodexDelete for CodexCli {
    fn delete(&self, home: &Path, id: &str) -> Result<()> {
        let output = Command::new("codex")
            .env("CODEX_HOME", home)
            .args(["delete", "--force", id])
            .output()
            .context("無法執行 codex delete")?;
        ensure!(
            output.status.success(),
            "codex delete 執行失敗（{}）{}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(())
    }
}

pub fn move_to_trash(paths: &Paths, hc: &impl Herdr, key: &SessionKey, close: bool) -> Result<()> {
    Store::new(paths).update(|state| {
        if state.deleted_at(key).is_none() {
            close_live(paths, hc, key, close)?;
            state.trash(key, now_ms());
        }
        Ok(())
    })
}

pub fn purge_trash(
    paths: &Paths,
    hc: &impl Herdr,
    codex: &impl CodexDelete,
    key: &SessionKey,
    close: bool,
) -> Result<()> {
    Store::new(paths).update(|state| {
        ensure!(state.deleted_at(key).is_some(), "對話已不在垃圾桶");
        close_live(paths, hc, key, close)?;
        delete_records(paths, codex, key)?;
        state.restore(key);
        state.rename(key, None);
        Ok(())
    })
}

fn close_live(paths: &Paths, hc: &impl Herdr, key: &SessionKey, close: bool) -> Result<()> {
    let mut terminals = hc.live_terminals()?;
    if key.agent == Agent::Codex {
        link_live_threads(&paths.codex_home, hc, &mut terminals)?;
    }
    let matching: Vec<_> = terminals
        .iter()
        .filter(|term| is_session(term, key))
        .collect();
    if !matching.is_empty() && !close {
        bail!("對話正在執行，請更新清單後確認關閉終端機");
    }
    for term in matching {
        hc.kill(&term.address)?;
    }
    Ok(())
}

pub(crate) fn is_session(term: &HcTerminal, key: &SessionKey) -> bool {
    term.session_key().as_ref() == Some(key)
}

pub(crate) fn delete_records(
    paths: &Paths,
    codex: &impl CodexDelete,
    key: &SessionKey,
) -> Result<()> {
    let id = key.id.as_bytes();
    ensure!(
        id.first().is_some_and(u8::is_ascii_alphanumeric)
            && id
                .iter()
                .all(|c| c.is_ascii_alphanumeric() || *c == b'-' || *c == b'_'),
        "無效的對話 ID：{}",
        key.id
    );
    match key.agent {
        Agent::Claude => delete_claude(&paths.claude_home, &key.id),
        Agent::Codex => codex.delete(&paths.codex_home, &key.id),
    }
}

fn delete_claude(home: &Path, id: &str) -> Result<()> {
    for project in entries(&home.join("projects"))? {
        if project.file_type()?.is_dir() {
            let transcript = project.path().join(format!("{id}.jsonl"));
            let children = project.path().join(id);
            remove_if_present(&transcript, |path| fs::remove_file(path))?;
            remove_if_present(&children, |path| {
                if fs::symlink_metadata(path)?.is_dir() {
                    fs::remove_dir_all(path)?;
                }
                Ok(())
            })?;
        }
    }
    filter_history(home, id)
}

fn remove_if_present(path: &Path, remove: impl FnOnce(&Path) -> io::Result<()>) -> Result<()> {
    match remove(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result.with_context(|| format!("無法移除 {}", path.display())),
    }
}

fn filter_history(home: &Path, id: &str) -> Result<()> {
    let path = home.join("history.jsonl");
    let file = match File::open(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result.with_context(|| format!("無法開啟 {}", path.display()))?,
    };
    let before = file.metadata()?;
    let mut reader = BufReader::new(file);
    let mut output = NamedTempFile::new_in(home)?;
    let mut line = Vec::new();
    let mut changed = false;
    while reader.read_until(b'\n', &mut line)? != 0 {
        if serde_json::from_slice::<Value>(&line)
            .ok()
            .is_some_and(|row| row["sessionId"].as_str() == Some(id))
        {
            changed = true;
        } else {
            output.write_all(&line)?;
        }
        line.clear();
    }
    if changed {
        output.as_file().set_permissions(before.permissions())?;
        output.as_file().sync_all()?;
        let current = fs::metadata(&path)?;
        ensure!(
            before.len() == current.len() && before.modified()? == current.modified()?,
            "history.jsonl 已在清理期間變更，請重試"
        );
        output.persist(&path)?;
        File::open(home)?.sync_all()?;
    }
    Ok(())
}
