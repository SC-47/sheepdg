use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    thread,
};

use crate::{ensure, error::Result};

use crate::i18n::{explain, text, LocalizedContext};
use crate::{
    trash::{live_terminals, purge},
    Agent, CleanupConfig, HcTerminal, Herdr, Paths, Store,
};

const HOUR_MS: i64 = 60 * 60 * 1000;
const DAY_MS: i64 = 24 * HOUR_MS;
/// Low memory does not close a conversation that was used this recently.
const IN_USE_MS: i64 = 10 * 60 * 1000;

pub fn run(
    paths: &Paths,
    hc: &impl Herdr,
    config: CleanupConfig,
    dry_run: bool,
    now: i64,
    out: &mut impl Write,
) -> Result<()> {
    let store = Store::new(paths);
    let state = store.load()?;
    let mut terminals = live_terminals(paths, hc)?;
    let mut failures = 0;
    let mut reported = 0;

    // Where the memory cannot be read, the hours decide.
    let low_memory = config
        .low_memory_mb
        .filter(|_| available_memory_mb().is_some());
    let idle_ms = match low_memory {
        Some(_) => IN_USE_MS,
        None => i64::from(config.idle_hours) * HOUR_MS,
    };
    let idle_before = now.saturating_sub(idle_ms);
    let mut idle: Vec<_> = terminals
        .iter()
        .filter(|terminal| terminal.idle(&terminals) && idle_since(terminal, idle_before))
        .collect();
    idle.sort_by_key(|terminal| terminal.status_ms);
    let mut closed = BTreeSet::new();
    for terminal in idle {
        if low_memory.is_some_and(|low| available_memory_mb().is_some_and(|now| now >= low)) {
            break;
        }
        if !dry_run {
            let result = hc.live_terminal(&terminal.address).and_then(|live| {
                if live.is_some_and(|live| live.idle(&[]) && idle_since(&live, idle_before)) {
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
                        text::close_idle_failed(&terminal.address, explain(&error)).get()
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
        writeln!(out, "{}", message.get())?;
    }
    if !closed.is_empty() {
        if dry_run {
            terminals.retain(|terminal| !closed.contains(&terminal.address));
        } else {
            terminals = live_terminals(paths, hc)?;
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
        .filter(|(key, deleted_at)| {
            key.agent.deletes() && !state.restore_only(key) && *deleted_at < trash_before
        })
        .map(|(key, deleted_at)| (key, Some(deleted_at)));
    let codex_rows = Agent::Codex.conversations(paths, &mut Default::default())?;
    // Codex deletes a conversation together with all those below it.
    let parents: BTreeMap<_, _> = codex_rows
        .iter()
        .filter_map(|row| Some((row.key(), row.parent.clone()?)))
        .collect();
    let mut kept = BTreeSet::new();
    for row in &codex_rows {
        let key = row.key();
        let expired = match state.deleted_at(&key) {
            Some(deleted_at) => !state.restore_only(&key) && deleted_at < trash_before,
            None => row.updated_at_ms > 0 && row.updated_at_ms < codex_before,
        };
        if !expired || running.contains(&key) {
            let mut at = Some(&key);
            while let Some(parent) = at.and_then(|key| parents.get(key)) {
                at = kept.insert(parent.clone()).then_some(parent);
            }
        }
    }
    let retention = codex_rows
        .into_iter()
        .filter(|row| row.updated_at_ms > 0 && row.updated_at_ms < codex_before)
        .map(|row| row.key())
        .filter(|key| state.deleted_at(key).is_none())
        .map(|key| (key, None));
    for (key, deleted_at) in trash.chain(retention) {
        if running.contains(&key) || kept.contains(&key) {
            continue;
        }
        let name = key.agent.name();
        let target = match deleted_at {
            Some(_) => text::trashed(name),
            None => text::expired(name),
        }
        .get();
        if !dry_run {
            let result = store.update(|state| {
                if state.deleted_at(&key) != deleted_at
                    || live_terminals(paths, hc)?
                        .iter()
                        .any(|terminal| terminal.session_key().as_ref() == Some(&key))
                {
                    return Ok(false);
                }
                purge(paths, state, &key)?;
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
                        text::purge_failed(&target, &key.id, explain(&error)).get()
                    )?;
                    continue;
                }
            }
        }
        reported += 1;
        let message = if dry_run {
            text::purge(&target, &key.id)
        } else {
            text::purge_done(&target, &key.id)
        };
        writeln!(out, "{}", message.get())?;
    }

    let pruned = crate::parents::prune(paths, dry_run)
        .localized_context(|| text::PRUNE_PARENT_LINKS_FAILED)?;
    if pruned != 0 {
        let message = if dry_run {
            text::prune_parent_links(pruned)
        } else {
            text::prune_parent_links_done(pruned)
        };
        writeln!(out, "{}", message.get())?;
    }
    if reported == 0 && failures == 0 && pruned == 0 {
        writeln!(out, "{}", text::NO_CLEANUP.get())?;
    }
    ensure!(failures == 0, text::cleanup_failures(failures).diagnostic());
    Ok(())
}

/// The memory that programs can still get without swapping.
fn available_memory_mb() -> Option<u64> {
    let memory = fs::read_to_string("/proc/meminfo").ok()?;
    let line = memory
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?;
    let kilobytes: u64 = line.split_whitespace().next()?.parse().ok()?;
    Some(kilobytes / 1024)
}

/// Closes terminals that are still idle, and all it can even if one fails.
pub fn close_idle(hc: &(impl Herdr + Sync), addresses: &[String]) -> Result<usize> {
    // A conversation may have started working since the list was made.
    let terminals = hc.live_terminals()?;
    let results = thread::scope(|scope| {
        // Each program gets about a second to end, so end them together.
        let closing: Vec<_> = terminals
            .iter()
            .filter(|terminal| addresses.contains(&terminal.address) && terminal.idle(&terminals))
            .map(|terminal| scope.spawn(|| hc.kill(&terminal.address)))
            .collect();
        let results = closing.into_iter().map(|closing| closing.join().unwrap());
        results.collect::<Vec<_>>()
    });
    let closed = results.len();
    results.into_iter().collect::<Result<()>>()?;
    Ok(closed)
}

fn idle_since(terminal: &HcTerminal, cutoff: i64) -> bool {
    terminal.status_ms.is_some_and(|since| since < cutoff)
}
