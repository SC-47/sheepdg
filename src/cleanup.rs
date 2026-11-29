use std::{collections::BTreeSet, io::Write};

use anyhow::{ensure, Result};

use crate::{
    codex::pending_thread_links,
    read_codex,
    trash::{delete_records, CodexDelete},
    Agent, Config, HcTerminal, Herdr, Paths, Store,
};

const HOUR_MS: i64 = 60 * 60 * 1000;
const DAY_MS: i64 = 24 * HOUR_MS;

pub fn run(
    paths: &Paths,
    hc: &impl Herdr,
    codex: &impl CodexDelete,
    dry_run: bool,
    now: i64,
    out: &mut impl Write,
) -> Result<()> {
    let config = Config::load(paths)?.cleanup;
    let store = Store::new(paths);
    let state = store.load()?;
    let codex_rows = read_codex(&paths.codex_home)?;
    let mut terminals = resolved_terminals(paths, hc)?;
    let mut failures = 0;
    let mut reported = 0;

    let idle_before = now.saturating_sub(i64::from(config.idle_hours) * HOUR_MS);
    let mut closed = BTreeSet::new();
    for terminal in terminals
        .iter()
        .filter(|terminal| expired_idle(terminal, idle_before))
    {
        if !dry_run {
            let result = hc.live_terminal(&terminal.address).and_then(|live| {
                if live.is_some_and(|live| expired_idle(&live, idle_before)) {
                    hc.kill(&terminal.address)?;
                    Ok(true)
                } else {
                    Ok(false)
                }
            });
            match result {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    failures += 1;
                    writeln!(out, "關閉閒置終端機 {} 失敗：{error:#}", terminal.address)?;
                    continue;
                }
            }
        }
        closed.insert(terminal.address.clone());
        reported += 1;
        let action = if dry_run { "將關閉" } else { "已關閉" };
        writeln!(out, "{action}閒置終端機 {}", terminal.address)?;
    }
    if !closed.is_empty() {
        if dry_run {
            terminals.retain(|terminal| !closed.contains(&terminal.address));
        } else {
            terminals = resolved_terminals(paths, hc)?;
        }
    }
    let running: BTreeSet<_> = terminals
        .iter()
        .filter_map(HcTerminal::session_key)
        .collect();

    let trash_before = now.saturating_sub(i64::from(config.trash_days) * DAY_MS);
    let codex_before = now.saturating_sub(i64::from(config.codex_days) * DAY_MS);
    let trash = state
        .trashed_sessions()
        .filter(|(_, deleted_at)| *deleted_at < trash_before)
        .map(|(key, deleted_at)| (key, Some(deleted_at)));
    let retention = codex_rows
        .into_iter()
        .filter(|row| row.updated_at_ms > 0 && row.updated_at_ms < codex_before)
        .map(|row| row.key())
        .filter(|key| state.deleted_at(key).is_none())
        .map(|key| (key, None));
    for (key, deleted_at) in trash.chain(retention) {
        if running.contains(&key) {
            continue;
        }
        let target = match (key.agent, deleted_at) {
            (Agent::Claude, _) => "垃圾桶中的 Claude 對話",
            (Agent::Codex, Some(_)) => "垃圾桶中的 Codex 對話",
            (Agent::Codex, None) => "過期的 Codex 對話",
        };
        if !dry_run {
            let result = store.update(|state| {
                if state.deleted_at(&key) != deleted_at
                    || resolved_terminals(paths, hc)?
                        .iter()
                        .any(|terminal| terminal.session_key().as_ref() == Some(&key))
                {
                    return Ok(false);
                }
                delete_records(paths, codex, &key)?;
                state.restore(&key);
                state.rename(&key, None);
                Ok(true)
            });
            match result {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    failures += 1;
                    writeln!(out, "永久刪除{target} {} 失敗：{error:#}", key.id)?;
                    continue;
                }
            }
        }
        reported += 1;
        let action = if dry_run {
            "將永久刪除"
        } else {
            "已永久刪除"
        };
        writeln!(out, "{action}{target} {}", key.id)?;
    }

    if reported == 0 && failures == 0 {
        writeln!(out, "沒有需要清理的項目")?;
    }
    ensure!(failures == 0, "{failures} 個清理項目失敗");
    Ok(())
}

fn resolved_terminals(paths: &Paths, hc: &impl Herdr) -> Result<Vec<HcTerminal>> {
    let mut terminals = hc.live_terminals()?;
    for (index, id) in pending_thread_links(&paths.codex_home, &terminals)? {
        terminals[index].labels.insert("session_id".into(), id);
    }
    Ok(terminals)
}

fn expired_idle(terminal: &HcTerminal, cutoff: i64) -> bool {
    terminal.state == "live"
        && terminal
            .labels
            .get("sheepdg")
            .is_some_and(|label| label == "1")
        && terminal
            .status
            .as_ref()
            .is_some_and(|status| status.state == "idle")
        && terminal.status_ms.is_some_and(|since| since < cutoff)
}
