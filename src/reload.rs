//! Change detection and catalog loading for the interactive browser.

use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    path::Path,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender},
    thread,
    time::Duration,
};

use crate::{error::Result, hc::TerminalSummary, Catalog, HcClient, Paths};

const INTERVAL: Duration = Duration::from_secs(1);

pub struct CatalogReloader {
    requests: Sender<bool>,
    updates: Receiver<CatalogUpdate>,
}

pub struct CatalogUpdate {
    pub requested: bool,
    pub catalog: Result<Catalog>,
}

impl CatalogReloader {
    pub fn start(paths: Paths, hc: HcClient) -> Result<(Self, Catalog)> {
        let (requests, incoming) = mpsc::channel();
        // Hand off each replacement before building another catalog.
        let (outgoing, updates) = mpsc::sync_channel(0);
        thread::Builder::new()
            .name("catalog-reload".into())
            .stack_size(1024 * 1024)
            .spawn(move || reload_loop(&paths, &hc, incoming, outgoing))?;
        let initial = updates.recv()?.catalog?;
        Ok((Self { requests, updates }, initial))
    }

    pub fn request(&self, full_text: bool) -> Result<()> {
        self.requests.send(full_text)?;
        Ok(())
    }

    pub fn poll(&self) -> Option<CatalogUpdate> {
        self.updates.try_recv().ok()
    }
}

fn reload_loop(
    paths: &Paths,
    hc: &HcClient,
    requests: Receiver<bool>,
    updates: SyncSender<CatalogUpdate>,
) {
    let mut loaded = None;
    let mut previous = std::sync::Arc::default();
    let mut full_text = false;
    // The first load reports an error just like an explicit refresh.
    let mut requested = true;
    loop {
        let result = (|| {
            // Read the change indicators before loading so concurrent writes are
            // discovered on the next poll, even if they happen during the load.
            let snapshot = Snapshot {
                files: file_fingerprint(paths),
                panes: hc.terminal_summaries(requested)?,
            };
            if !requested && loaded.as_ref() == Some(&snapshot) {
                return Ok(None);
            }
            let catalog = Catalog::reload_history(paths, full_text, &previous)?
                .with_live_terminals(paths, hc, hc.terminal_details(&snapshot.panes)?)?;
            previous = catalog.shared_history();
            loaded = Some(snapshot);
            Ok(Some(catalog))
        })();

        let catalog = match result {
            Ok(Some(catalog)) => Some(Ok(catalog)),
            Err(error) if requested => Some(Err(error)),
            // A failed background read keeps the last good snapshot and retries.
            _ => None,
        };
        if let Some(catalog) = catalog {
            if updates.send(CatalogUpdate { requested, catalog }).is_err() {
                return;
            }
        }
        requested = match requests.recv_timeout(INTERVAL) {
            Ok(index) => {
                full_text = index;
                true
            }
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => return,
        };
    }
}

#[derive(PartialEq)]
struct Snapshot {
    files: u64,
    panes: Vec<TerminalSummary>,
}

fn file_fingerprint(paths: &Paths) -> u64 {
    let mut files = 0_u64;
    let mut record = |path: &Path| {
        if let Ok(metadata) = fs::metadata(path) {
            let mut hash = DefaultHasher::new();
            path.hash(&mut hash);
            metadata.len().hash(&mut hash);
            metadata.modified().ok().hash(&mut hash);
            // Directory iteration order is unspecified. Combine each file's
            // hash independently without retaining a list of the files.
            files = files.wrapping_add(hash.finish());
        }
    };

    record(&paths.config_file);
    record(&paths.data_dir.join("state.json"));
    record(&paths.claude_home.join("history.jsonl"));
    record(&paths.codex_home.join("session_index.jsonl"));
    transcript_metadata(&paths.claude_home.join("projects"), 2, &mut record);
    for directory in ["sessions", "archived_sessions"] {
        transcript_metadata(&paths.codex_home.join(directory), usize::MAX, &mut record);
    }
    for entry in fs::read_dir(&paths.codex_home)
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = entry.file_name();
        if name
            .to_str()
            .and_then(|name| name.strip_prefix("state_"))
            .and_then(|name| {
                name.strip_suffix(".sqlite")
                    .or_else(|| name.strip_suffix(".sqlite-wal"))
            })
            .is_some_and(|version| version.parse::<u64>().is_ok())
        {
            record(&entry.path());
        }
    }
    files
}

fn transcript_metadata(directory: &Path, depth: usize, record: &mut impl FnMut(&Path)) {
    let mut pending = vec![(directory.to_owned(), depth)];
    while let Some((directory, depth)) = pending.pop() {
        for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() && depth > 1 {
                pending.push((path, depth - 1));
            } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "jsonl") {
                record(&path);
            }
        }
    }
}
