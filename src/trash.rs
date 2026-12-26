use std::collections::BTreeSet;

use crate::{
    bail, ensure,
    error::Result,
    hc::link_pending,
    i18n::{text, LocalizedContext},
    now_ms, HcTerminal, Herdr, Paths, SessionKey, State, Store,
};

pub fn move_to_trash(
    paths: &Paths,
    hc: &impl Herdr,
    key: &SessionKey,
    close: bool,
    restore_only: bool,
) -> Result<()> {
    Store::new(paths).update(|state| {
        if state.deleted_at(key).is_none() {
            close_live(paths, hc, key, close)?;
            state.trash_with_policy(key, now_ms(), restore_only);
        }
        Ok(())
    })
}

pub fn purge_trash(paths: &Paths, hc: &impl Herdr, key: &SessionKey, close: bool) -> Result<()> {
    Store::new(paths).update(|state| {
        ensure!(
            state.deleted_at(key).is_some(),
            text::NO_LONGER_TRASHED.diagnostic()
        );
        ensure!(
            !state.restore_only(key),
            text::SUBAGENT_TRASH_KEEPS_FILES.diagnostic()
        );
        close_live(paths, hc, key, close)?;
        purge(paths, state, key)
    })
}

fn close_live(paths: &Paths, hc: &impl Herdr, key: &SessionKey, close: bool) -> Result<()> {
    if crate::runs::stem(&key.id).is_some() {
        return Ok(());
    }
    let mut terminals = live_terminals(paths, hc)?;
    terminals.retain(|terminal| terminal.session_key().as_ref() == Some(key));
    if !terminals.is_empty() && !close {
        bail!(text::CONVERSATION_RUNNING.diagnostic());
    }
    terminals
        .iter()
        .try_for_each(|terminal| hc.kill(&terminal.address))
}

/// The live terminals. Those whose agent chose the ID of its conversation
/// itself are looked up in that agent's files.
pub(crate) fn live_terminals(paths: &Paths, hc: &impl Herdr) -> Result<Vec<HcTerminal>> {
    let mut terminals = hc.live_terminals()?;
    let pending: BTreeSet<_> = terminals
        .iter()
        .filter_map(|terminal| Some(terminal.pending_launch()?.0))
        .collect();
    let mut rows = Vec::new();
    for agent in pending {
        rows.extend(agent.conversations(paths, &mut Default::default())?);
    }
    link_pending(&mut terminals, &rows);
    Ok(terminals)
}

/// Deletes the records of a conversation in the trash, and forgets it.
pub(crate) fn purge(paths: &Paths, state: &mut State, key: &SessionKey) -> Result<()> {
    ensure!(
        !state.restore_only(key),
        text::SUBAGENT_TRASH_KEEPS_FILES.diagnostic()
    );
    if let Some(name) = crate::runs::stem(&key.id) {
        crate::runs::delete(paths, name)?;
    } else {
        let delete = key.agent.history().and_then(|history| history.delete);
        let delete = delete.localized_context(|| text::CANNOT_DELETE)?;
        let id = key.id.as_bytes();
        ensure!(
            id.first().is_some_and(u8::is_ascii_alphanumeric)
                && id
                    .iter()
                    .all(|c| c.is_ascii_alphanumeric() || *c == b'-' || *c == b'_'),
            text::invalid_session_id(&key.id).diagnostic()
        );
        delete(paths.agent_home(key.agent), &key.id)?;
    }
    state.restore(key);
    state.rename(key, None);
    Ok(())
}
