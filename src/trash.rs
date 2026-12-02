use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    path::Path,
    process::Command,
};

use crate::{bail, ensure, error::Result};
use serde_json::Value;
use tempfile::NamedTempFile;

use crate::i18n::{text, LocalizedContext};
use crate::{
    codex::pending_thread_links, hc::link_live_threads, now_ms, source::entries, Agent, HcTerminal,
    Herdr, Paths, SessionKey, Store,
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
            .localized_context(|| text::RUN_CODEX_DELETE)?;
        ensure!(
            output.status.success(),
            text::codex_delete_failed(
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )
            .diagnostic()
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
        ensure!(
            state.deleted_at(key).is_some(),
            text::NO_LONGER_TRASHED.diagnostic()
        );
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
        let links = pending_thread_links(&paths.codex_home, &terminals)?;
        link_live_threads(hc, &mut terminals, links)?;
    }
    let matching: Vec<_> = terminals
        .iter()
        .filter(|term| is_session(term, key))
        .collect();
    if !matching.is_empty() && !close {
        bail!(text::CONVERSATION_RUNNING.diagnostic());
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
        text::invalid_session_id(&key.id).diagnostic()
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
        result => result.localized_context(|| text::remove_path(path.display())),
    }
}

fn filter_history(home: &Path, id: &str) -> Result<()> {
    let path = home.join("history.jsonl");
    let file = match File::open(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result.localized_context(|| text::open_path(path.display()))?,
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
            text::HISTORY_CHANGED.diagnostic()
        );
        output.persist(&path)?;
        #[cfg(unix)]
        File::open(home)?.sync_all()?;
    }
    Ok(())
}
