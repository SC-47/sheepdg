use std::{collections::BTreeSet, io::Write};

use crate::{ensure, error::Result};

use crate::i18n::text;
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
    let config = Config::load(paths)?;
    let language = config.language;
    let config = config.cleanup;
    let store = Store::new(paths);
    let state = store.load()?;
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
                    writeln!(
                        out,
                        "{}",
                        text::close_idle_failed(&terminal.address, language.error(error.as_ref()))
                            .get(language)
                    )?;
                    continue;
                }
            }
        }
        closed.insert(terminal.address.clone());
        reported += 1;
        let message = if dry_run {
            text::close_idle(&terminal.address)
        } else {
            text::close_idle_done(&terminal.address)
        };
        writeln!(out, "{}", message.get(language))?;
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
    let retention = read_codex(&paths.codex_home)?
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
            (Agent::Claude, _) => text::TRASHED_CLAUDE.get(language),
            (Agent::Codex, Some(_)) => text::TRASHED_CODEX.get(language),
            (Agent::Codex, None) => text::EXPIRED_CODEX.get(language),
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
                    writeln!(
                        out,
                        "{}",
                        text::purge_failed(target, &key.id, language.error(error.as_ref()))
                            .get(language)
                    )?;
                    continue;
                }
            }
        }
        reported += 1;
        let message = if dry_run {
            text::purge(target, &key.id)
        } else {
            text::purge_done(target, &key.id)
        };
        writeln!(out, "{}", message.get(language))?;
    }

    if reported == 0 && failures == 0 {
        writeln!(out, "{}", text::NO_CLEANUP.get(language))?;
    }
    ensure!(failures == 0, text::cleanup_failures(failures).diagnostic());
    Ok(())
}

/// Closes terminals that are still idle. Returns how many were closed.
pub fn close_idle(hc: &impl Herdr, addresses: &[String]) -> Result<usize> {
    let mut closed = 0;
    for address in addresses {
        // A conversation may have started working since the list was made.
        if hc
            .live_terminal(address)?
            .is_some_and(|live| expired_idle(&live, i64::MAX))
        {
            hc.kill(address)?;
            closed += 1;
        }
    }
    Ok(closed)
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
        && terminal.labels.contains_key("sheepdg")
        && terminal
            .status
            .as_ref()
            .is_some_and(crate::HcStatus::finished)
        && terminal.status_ms.is_some_and(|since| since < cutoff)
}
