//! Change detection and catalog loading for the interactive browser.

use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender},
    thread,
    time::{Duration, Instant},
};

use crate::{error::Result, hc::TerminalSummary, watch::Wake, Catalog, HcClient, Paths};

const INTERVAL: Duration = Duration::from_secs(1);

/// With watchers running, a missed event is still noticed after this long.
const FALLBACK: Duration = Duration::from_secs(30);

pub struct CatalogReloader {
    requests: Sender<Wake>,
    updates: Receiver<CatalogUpdate>,
}

pub struct CatalogUpdate {
    pub requested: bool,
    pub catalog: Result<Catalog>,
}

impl CatalogReloader {
    pub fn start(paths: Paths, hc: HcClient) -> Result<(Self, Catalog)> {
        Self::start_with_wake(paths, hc, || {})
    }

    pub fn start_with_wake(
        paths: Paths,
        hc: HcClient,
        wake_ui: impl Fn() + Send + 'static,
    ) -> Result<(Self, Catalog)> {
        let (requests, incoming) = mpsc::channel();
        let watching = crate::watch::start(&paths, &hc, &requests);
        // Make the update available before waking the UI. Bound the queue so
        // a busy UI cannot accumulate replacement catalogs.
        let (outgoing, updates) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("catalog-reload".into())
            .stack_size(1024 * 1024)
            .spawn(move || reload_loop(&paths, &hc, &watching, incoming, outgoing, wake_ui))?;
        let initial = updates.recv()?.catalog?;
        Ok((Self { requests, updates }, initial))
    }

    pub fn request(&self, full_text: bool) -> Result<()> {
        self.requests.send(Wake::Request(full_text))?;
        Ok(())
    }

    pub fn poll(&self) -> Option<CatalogUpdate> {
        self.updates.try_recv().ok()
    }
}

fn reload_loop(
    paths: &Paths,
    hc: &HcClient,
    watching: &AtomicBool,
    wakes: Receiver<Wake>,
    updates: SyncSender<CatalogUpdate>,
    wake_ui: impl Fn(),
) {
    let mut loaded = None::<Snapshot>;
    let mut previous = std::sync::Arc::default();
    let mut cache = crate::catalog::HistoryCache::for_startup(paths);
    let mut known_panes = Vec::new();
    let mut full_text = false;
    // The first load reports an error just like an explicit refresh.
    let mut requested = true;
    let (mut files_changed, mut panes_changed) = (true, true);
    loop {
        let checked = Instant::now();
        let result = (|| {
            // Read the change indicators before loading so concurrent writes are
            // discovered on the next check, even if they happen during the load.
            // Watched indicators are read again only after their watcher fired.
            let files = match &loaded {
                Some(old) if !requested && !files_changed => old.files,
                _ => file_fingerprint(paths),
            };
            let panes = match &loaded {
                Some(old) if !requested && !panes_changed => old.panes.clone(),
                _ => hc.terminal_summaries(requested)?,
            };
            let snapshot = Snapshot { files, panes };
            if !requested && loaded.as_ref() == Some(&snapshot) {
                return Ok(None);
            }
            let catalog = Catalog::reload_history(
                paths,
                full_text,
                &previous,
                &mut cache,
                Some(snapshot.files.1),
            )?
            .with_live_terminals(paths, hc, {
                // An explicit refresh fetches every pane again.
                if requested {
                    known_panes.clear();
                }
                hc.terminal_details(&snapshot.panes, &mut known_panes)?
            })?;
            previous = catalog.shared_history();
            loaded = Some(snapshot);
            Ok(Some(catalog))
        })();
        let failed = result.is_err();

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
            wake_ui();
        }

        // Without working watchers, or after a failed read, check everything
        // every second as before. Otherwise sleep until a watcher fires, and
        // then still check at most once a second.
        let polling = failed || !watching.load(Ordering::Relaxed);
        (requested, files_changed, panes_changed) = (false, polling, polling);
        if !polling {
            match wakes.recv_timeout(FALLBACK) {
                Ok(wake) => {
                    requested = note(wake, &mut full_text, &mut files_changed, &mut panes_changed)
                }
                // A missed event is noticed by the occasional full check.
                Err(RecvTimeoutError::Timeout) => (files_changed, panes_changed) = (true, true),
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        // Coalesce events until a second has passed since the last check.
        while !requested {
            let left = (checked + INTERVAL).saturating_duration_since(Instant::now());
            match wakes.recv_timeout(left) {
                Ok(wake) => {
                    requested = note(wake, &mut full_text, &mut files_changed, &mut panes_changed);
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

/// Records a wake-up and returns whether it was an explicit refresh.
fn note(wake: Wake, full_text: &mut bool, files: &mut bool, panes: &mut bool) -> bool {
    match wake {
        Wake::Request(index) => {
            *full_text = index;
            return true;
        }
        Wake::Files => *files = true,
        Wake::Panes => *panes = true,
    }
    false
}

#[derive(PartialEq)]
struct Snapshot {
    /// Claude and Codex file fingerprints.
    files: (u64, u64),
    panes: Vec<TerminalSummary>,
}

fn file_fingerprint(paths: &Paths) -> (u64, u64) {
    let mut files = 0_u64;
    let mut codex = 0_u64;
    let record = |files: &mut u64, path: &Path| {
        if let Ok(metadata) = fs::metadata(path) {
            let mut hash = DefaultHasher::new();
            path.hash(&mut hash);
            metadata.len().hash(&mut hash);
            metadata.modified().ok().hash(&mut hash);
            crate::claude::FileStamp::read(&metadata).hash(&mut hash);
            // Directory iteration order is unspecified. Combine each file's
            // hash independently without retaining a list of the files.
            *files = files.wrapping_add(hash.finish());
        }
    };

    record(&mut files, &paths.config_file);
    record(&mut files, &paths.data_dir.join("state.json"));
    record(&mut files, &paths.claude_home.join("history.jsonl"));
    transcript_metadata(
        &paths.claude_home.join("projects"),
        crate::claude::DEPTH,
        &mut |path| {
            record(&mut files, path);
        },
    );
    record(&mut codex, &paths.codex_home.join("session_index.jsonl"));
    for directory in ["sessions", "archived_sessions"] {
        transcript_metadata(&paths.codex_home.join(directory), usize::MAX, &mut |path| {
            record(&mut codex, path);
        });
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
            record(&mut codex, &entry.path());
        }
    }
    (files, codex)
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
