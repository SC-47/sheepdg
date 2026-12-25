//! Change detection and catalog loading for the interactive browser.

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    agent::read_conversations, error::Result, hc::TerminalSummary, watch::Wake, Catalog,
    Conversation, HcClient, Paths, State, Store,
};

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
    /// `wake_ui` runs after each update that `poll` can return.
    pub fn start(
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

    pub fn request(&self) -> Result<()> {
        self.requests.send(Wake::Request)?;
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
    let mut loaded = Loaded::default();
    let mut transcripts = BTreeMap::new();
    let mut known_panes = Vec::new();
    // The first load reports an error just like an explicit refresh.
    let mut due = Due::ALL;
    loop {
        let checked = Instant::now();
        let result = (|| {
            let mut next = loaded.clone();
            if due.request || due.files {
                next.conversations = read_conversations(paths, &mut transcripts)?;
                next.state = Store::new(paths).load()?;
            }
            if due.request || due.panes {
                next.panes = hc.terminal_summaries(due.request)?;
            }
            if !due.request && next == loaded {
                return Ok(None);
            }
            // An explicit refresh fetches every pane again.
            if due.request {
                known_panes.clear();
            }
            let terminals = hc.terminal_details(&next.panes, &mut known_panes)?;
            loaded = next.clone();
            Catalog::from_rows(paths, next.state, next.conversations, Vec::new())
                .with_live_terminals(paths, hc, terminals)
                .map(|mut catalog| {
                    catalog.problem = transcripts.values().find_map(|read| read.problem.clone());
                    Some(catalog)
                })
        })();
        let failed = result.is_err();

        let catalog = match result {
            Ok(Some(catalog)) => Some(Ok(catalog)),
            Err(error) if due.request => Some(Err(error)),
            // A failed background read keeps the last good snapshot and retries.
            _ => None,
        };
        if let Some(catalog) = catalog {
            let requested = due.request;
            if updates.send(CatalogUpdate { requested, catalog }).is_err() {
                return;
            }
            wake_ui();
        }

        // Without working watchers, or after a failed read, check everything
        // every second. Otherwise sleep until a watcher fires, and then still
        // check at most once a second.
        let polling = failed || !watching.load(Ordering::Relaxed);
        due = Due {
            request: false,
            files: polling,
            panes: polling,
        };
        if !polling {
            match wakes.recv_timeout(FALLBACK) {
                Ok(wake) => due.note(wake),
                // A missed event is noticed by the occasional full check.
                Err(RecvTimeoutError::Timeout) => {
                    due.note(Wake::Files);
                    due.note(Wake::Panes);
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        // Coalesce events until a second has passed since the last check.
        while !due.request {
            let left = (checked + INTERVAL).saturating_duration_since(Instant::now());
            match wakes.recv_timeout(left) {
                Ok(wake) => due.note(wake),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

/// What to look at on the next check.
struct Due {
    /// The user asked, so an answer must follow.
    request: bool,
    files: bool,
    panes: bool,
}

impl Due {
    const ALL: Self = Self {
        request: true,
        files: true,
        panes: true,
    };

    fn note(&mut self, wake: Wake) {
        match wake {
            Wake::Request => self.request = true,
            Wake::Files => self.files = true,
            Wake::Panes => self.panes = true,
        }
    }
}

/// What the last catalog was made from.
#[derive(Clone, Default, PartialEq)]
struct Loaded {
    conversations: Vec<Arc<Conversation>>,
    state: State,
    panes: Vec<TerminalSummary>,
}
