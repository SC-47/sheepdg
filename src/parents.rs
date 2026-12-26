use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{BufRead, BufReader, ErrorKind, Seek, Write},
    sync::Arc,
};

use serde::Deserialize;

use crate::{
    ensure, error::Result, i18n::text, store::replace_file, Agent, Conversation, Paths, SessionKey,
};

const FILE: &str = "parents.jsonl";

#[derive(Deserialize)]
struct Link {
    agent: Agent,
    id: String,
    parent_agent: Agent,
    parent_id: String,
}

/// Rows are ordered by agent and ID. The transcript cache keeps the native parents.
pub(crate) fn apply(paths: &Paths, rows: &mut [Arc<Conversation>]) {
    let Ok(file) = File::open(paths.data_dir.join(FILE)) else {
        return;
    };
    let find = |rows: &[Arc<Conversation>], agent, id: &str| {
        rows.binary_search_by(|row| (row.agent, row.id.as_str()).cmp(&(agent, id)))
    };
    for line in BufReader::new(file)
        .split(b'\n')
        .map_while(std::result::Result::ok)
    {
        let Ok(link) = serde_json::from_slice::<Link>(&line) else {
            continue;
        };
        let Ok(child) = find(rows, link.agent, &link.id) else {
            continue;
        };
        if rows[child].parent.is_some()
            || !find(rows, link.parent_agent, &link.parent_id).is_ok_and(|parent| parent != child)
        {
            continue;
        }
        Arc::make_mut(&mut rows[child]).parent = Some(SessionKey {
            agent: link.parent_agent,
            id: link.parent_id,
        });
    }
}

pub(crate) fn prune(paths: &Paths, dry_run: bool) -> Result<usize> {
    let path = paths.data_dir.join(FILE);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error.into()),
    };
    let before = file.metadata()?;
    let mut source = BufReader::new(file);
    let mut children = BTreeMap::<Agent, BTreeSet<String>>::new();
    let mut line = Vec::new();
    while source.read_until(b'\n', &mut line)? != 0 {
        if let Ok(link) = serde_json::from_slice::<Link>(&line) {
            children.entry(link.agent).or_default().insert(link.id);
        }
        line.clear();
    }
    for (&agent, ids) in &mut children {
        for row in agent.conversations(paths, &mut Default::default())? {
            ids.remove(&row.id);
        }
    }
    if children.values().all(BTreeSet::is_empty) {
        return Ok(0);
    }

    let mut count = 0;
    source.rewind()?;
    let mut filter = |mut output: Option<&mut File>| -> Result<()> {
        while source.read_until(b'\n', &mut line)? != 0 {
            if serde_json::from_slice::<Link>(&line).is_ok_and(|link| {
                children
                    .get(&link.agent)
                    .is_some_and(|ids| ids.contains(&link.id))
            }) {
                count += 1;
            } else if let Some(file) = output.as_deref_mut() {
                file.write_all(&line)?;
            }
            line.clear();
        }
        Ok(())
    };
    if dry_run {
        filter(None)?;
    } else {
        replace_file(&path, |file| {
            filter(Some(file))?;
            // Leave a file that changed during the scan for a later cleanup.
            let current = fs::metadata(&path)?;
            ensure!(
                current.len() == before.len() && current.modified()? == before.modified()?,
                text::PARENT_LINKS_CHANGED.diagnostic()
            );
            Ok(())
        })?;
    }
    Ok(count)
}
