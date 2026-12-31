use std::{
    collections::VecDeque,
    env,
    io::{self, Stdout},
    pin::Pin,
    process::ExitCode,
    sync::{mpsc, Arc},
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};

use crossterm::{
    event::{
        DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, EventStream, KeyEventKind, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
        PushKeyboardEnhancementFlags,
    },
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use futures_core::Stream;
use ratatui::{
    backend::{Backend, CrosstermBackend},
    Terminal,
};
use sheepdg::error::Result;
use sheepdg::{
    awake::Awake,
    cleanup,
    i18n::{explain, text, LocalizedContext},
    now_ms,
    reload::CatalogReloader,
    schedules::{self, ScheduleChange},
    trash::{move_to_trash, purge_trash},
    tui::{launch, links, Action, App, FolderAction, LaunchTarget},
    Agent, Config, HcClient, Herdr, Paths, Store,
};

fn main() -> ExitCode {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: these glibc options take integer values. Configure them
    // before starting workers; the settings are local to this executable.
    unsafe {
        // The I/O workers need very little heap. A separate arena for each
        // can fault in a whole huge page on its first small allocation.
        libc::mallopt(libc::M_ARENA_MAX, 1);
        // Keep large transient JSONL buffers out of the long-lived catalog
        // heap even after previous large frees raise glibc's adaptive cutoff.
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
    }
    let result = Paths::from_env().and_then(|paths| {
        let config = Config::load(&paths);
        if let Ok(config) = &config {
            config.language.show();
        }
        run(&paths, &HcClient::default(), config)
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", text::cli_error(explain(&error)).get());
            ExitCode::FAILURE
        }
    }
}

fn run(paths: &Paths, herdr: &HcClient, config: Result<Config>) -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => {}
        [command, flags @ ..] if command == "cleanup" => {
            let dry_run = match flags {
                [] => false,
                [flag] if flag == "--dry-run" => true,
                [flag] if flag == "--help" || flag == "-h" => {
                    println!("{}", text::CLEANUP_USAGE.get());
                    println!("{}", text::CLEANUP_HELP.get());
                    return Ok(());
                }
                _ => sheepdg::bail!(text::CLEANUP_USAGE.diagnostic()),
            };
            if !dry_run {
                // Ends a Stay Awake that a crash left on.
                drop(Awake::new(&paths.data_dir));
            }
            return cleanup::run(
                paths,
                herdr,
                config?.cleanup,
                dry_run,
                now_ms(),
                &mut io::stdout().lock(),
            );
        }
        [flag] if flag == "--version" || flag == "-V" => {
            println!("sheepdg {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        [flag] if flag == "--help" || flag == "-h" => {
            println!("{}", text::USAGE.get());
            println!("{}", text::LANGUAGE_HELP.get());
            return Ok(());
        }
        _ => sheepdg::bail!(text::USAGE.diagnostic()),
    }
    let (notify_ui, ready) = mpsc::sync_channel(1);
    let wake = Waker::from(Arc::new(UiWake(notify_ui.clone())));
    let mut context = Context::from_waker(&wake);
    let (worker, catalog) = CatalogReloader::start(paths.clone(), herdr.clone(), move || {
        let _ = notify_ui.try_send(());
    })?;
    let mut reload = RefreshQueue {
        worker,
        pending: VecDeque::new(),
    };
    let mut app = App::new(catalog, paths.home.clone());
    // The system's own name for the Enter key, such as "Return" on macOS.
    app = app.with_enter_name(&crossterm::event::KeyCode::Enter.to_string());
    let path = env::var_os("PATH").unwrap_or_default();
    app.agents = Agent::installed(&path);
    match config {
        Ok(config) => app = app.with_config(&config),
        Err(error) => app.status(explain(&error)),
    }
    app.initialize_usage_corner(paths, &path);
    let mut awake = Awake::new(&paths.data_dir);
    let mut screen = Screen::new()?;
    let mut events = EventStream::new();
    let terminals = herdr.clone().waking(wake.clone());
    // Set after output is drawn, to limit how often a busy program is drawn.
    let mut next_paint = None;
    loop {
        let area = (ratatui::layout::Position::ORIGIN, screen.0.size()?).into();
        app.sync_stream(&terminals, area);
        screen.0.draw(|frame| app.draw(frame))?;
        let action = loop {
            let catalog_changed = reload.poll(&mut app);
            if let Err(error) = awake.set(app.wants_awake()) {
                app.status(explain(&error));
            }
            let now = Instant::now();
            next_paint = next_paint.filter(|at| *at > now);
            let (stream_changed, action) = match next_paint {
                None => app.poll_stream(),
                Some(_) => (false, None),
            };
            if stream_changed {
                next_paint = Some(now + FRAME);
            }
            if action.is_some() {
                break action;
            }
            if catalog_changed {
                app.sync_stream(&terminals, area);
            }
            let work_done = app.poll_usage();
            let next_usage = app.refresh_usage_corner(paths, now);
            if catalog_changed || stream_changed || work_done {
                screen.0.draw(|frame| app.draw(frame))?;
            }
            let event = match Pin::new(&mut events).poll_next(&mut context) {
                Poll::Ready(Some(event)) => event?,
                Poll::Ready(None) => return Ok(()),
                Poll::Pending => {
                    // Input, live output and catalog delivery wake this thread.
                    // The usage worker is polled while it runs.
                    let wait = [
                        next_paint,
                        next_usage,
                        app.usage_working().then_some(now + FRAME),
                    ]
                    .into_iter()
                    .flatten()
                    .min()
                    .map(|at| at.saturating_duration_since(Instant::now()));
                    match wait {
                        Some(wait) => drop(ready.recv_timeout(wait)),
                        None => ready.recv()?,
                    }
                    continue;
                }
            };
            // Show at once how the program answers.
            next_paint = None;
            break match event {
                Event::Key(key) if key.kind != KeyEventKind::Release => app.key_event(key),
                Event::Mouse(mouse) => app.mouse(mouse, area),
                Event::Paste(text) => {
                    app.paste(&text);
                    None
                }
                _ => None,
            };
        };
        let Some(action) = action else { continue };
        if action == Action::Quit {
            return Ok(());
        }
        if let Err(error) = perform(action, &mut app, &mut reload, paths, herdr) {
            app.status(text::action_failed(explain(&error)).get());
        }
    }
}

/// The shortest time between two paints of live output.
const FRAME: Duration = Duration::from_millis(33);

struct UiWake(mpsc::SyncSender<()>);

impl Wake for UiWake {
    fn wake(self: Arc<Self>) {
        let _ = self.0.try_send(());
    }

    fn wake_by_ref(self: &Arc<Self>) {
        let _ = self.0.try_send(());
    }
}

fn perform(
    action: Action,
    app: &mut App,
    reload: &mut RefreshQueue,
    paths: &Paths,
    herdr: &(impl Herdr + Sync),
) -> Result<()> {
    let new_session = matches!(action, Action::Launch(LaunchTarget::New(..)));
    let opened = match action {
        Action::Launch(target) => match target {
            LaunchTarget::Open(key) => {
                let entry = app
                    .conversation(&key)
                    .localized_context(|| text::MISSING_CONVERSATION)?;
                sheepdg::ensure!(
                    Store::new(paths).load()?.deleted_at(&key).is_none(),
                    text::ALREADY_TRASHED.diagnostic()
                );
                launch::open(herdr, &entry)?
            }
            LaunchTarget::New(folder, program) => launch::start(herdr, paths, &folder, program)?,
        },
        Action::CloseShell(address) => {
            herdr.kill(&address)?;
            return reload.request(AfterRefresh::Status(text::SHELL_CLOSED.get().into()));
        }
        Action::SaveWidth(percent) => {
            return Store::new(paths).update(|state| {
                state.list_width_percent = Some(percent);
                Ok(())
            })
        }
        Action::SaveSetting(setting) => return app.save_setting(paths, setting),
        Action::OpenLink(target) => {
            links::open(&target);
            return Ok(());
        }
        Action::Rename(key, title) => {
            Store::new(paths).update(|state| {
                state.rename(&key, Some(title.trim()));
                Ok(())
            })?;
            return reload.request(AfterRefresh::None);
        }
        Action::Folder(folder, change) => {
            let message = Store::new(paths).update(|state| {
                Ok(match change {
                    FolderAction::TogglePin => {
                        if state.toggle_pin(folder) {
                            text::PINNED
                        } else {
                            text::UNPINNED
                        }
                    }
                    FolderAction::Hide => {
                        state.hidden_folders.insert(folder);
                        text::HIDDEN
                    }
                    FolderAction::Unhide => {
                        state.hidden_folders.remove(&folder);
                        text::UNHIDDEN
                    }
                })
            })?;
            return reload.request(AfterRefresh::Status(message.get().into()));
        }
        Action::Group(change) => {
            change.save(&Store::new(paths))?;
            return reload.request(AfterRefresh::None);
        }
        Action::Trash(key, close, restore_only) => {
            move_to_trash(paths, herdr, &key, close, restore_only)?;
            return reload.request(AfterRefresh::Status(text::MOVED_TO_TRASH.get().into()));
        }
        Action::Restore(key) => {
            Store::new(paths).update(|state| {
                state.restore(&key);
                Ok(())
            })?;
            return reload.request(AfterRefresh::Status(text::RESTORED.get().into()));
        }
        Action::Purge(key, close) => {
            purge_trash(paths, herdr, &key, close)?;
            return reload.request(AfterRefresh::Status(text::PURGED.get().into()));
        }
        Action::SaveKeys(keys) => return Config::save_keys(paths, &keys),
        Action::CloseIdle(addresses) => {
            let closed = cleanup::close_idle(herdr, &addresses)?;
            return reload.request(AfterRefresh::Status(text::closed_idle(closed).get()));
        }
        Action::RefreshUsage => {
            app.start_usage(paths);
            return Ok(());
        }
        Action::ResetUsage => {
            app.start_usage_reset(paths);
            return Ok(());
        }
        Action::SaveUsageMode(used) => {
            return Store::new(paths).update(|state| {
                state.usage_shows_used = used;
                Ok(())
            })
        }
        Action::RefreshSchedules => {
            refresh_schedules(app, paths);
            return Ok(());
        }
        Action::ChangeSchedule(key, change) => {
            schedules::change(&key, change)?;
            app.status(
                match change {
                    ScheduleChange::Toggle => text::SCHEDULE_UPDATED.get(),
                    ScheduleChange::Run => text::SCHEDULE_STARTED.get(),
                }
                .into(),
            );
            refresh_schedules(app, paths);
            return Ok(());
        }
        Action::SetScheduleTime(key, time) => {
            schedules::set_time(&key, &time)?;
            app.status(text::SCHEDULE_UPDATED.get().into());
            refresh_schedules(app, paths);
            return Ok(());
        }
        Action::ScheduleLog(key) => {
            let lines = schedules::log(&key)?;
            app.show_schedule_log(key, lines);
            return Ok(());
        }
        Action::Refresh => return reload.request(AfterRefresh::None),
        Action::Quit => return Ok(()),
    };
    let after = AfterRefresh::Launch(opened.address.clone());
    app.open_terminal(opened, new_session);
    let refresh = reload.request(after);
    if let Err(error) = refresh {
        app.append_status(text::refresh_failed(explain(&error)).get());
    }
    Ok(())
}

fn refresh_schedules(app: &mut App, paths: &Paths) {
    match schedules::list(paths) {
        Ok(rows) => app.update_schedules(rows),
        Err(error) => app.status(explain(&error)),
    }
}

enum AfterRefresh {
    None,
    Launch(String),
    Status(String),
}

struct RefreshQueue {
    worker: CatalogReloader,
    pending: VecDeque<AfterRefresh>,
}

impl RefreshQueue {
    fn request(&mut self, after: AfterRefresh) -> Result<()> {
        self.worker.request()?;
        self.pending.push_back(after);
        Ok(())
    }

    fn poll(&mut self, app: &mut App) -> bool {
        let Some(update) = self.worker.poll() else {
            return false;
        };
        if !update.requested {
            // An automatic load can predate an action that mutated the catalog.
            if self.pending.is_empty() {
                if let Ok(catalog) = update.catalog {
                    app.update_catalog(catalog);
                    return true;
                }
            }
            return false;
        }
        let after = self.pending.pop_front().expect("requested refresh");
        match update.catalog {
            Ok(catalog) => {
                app.replace_catalog(catalog);
                match after {
                    AfterRefresh::None => {}
                    AfterRefresh::Launch(address) => app.select_opened_shell(&address),
                    AfterRefresh::Status(message) => app.status(message),
                }
            }
            Err(error) => {
                let message = explain(&error);
                match after {
                    AfterRefresh::Launch(_) => {
                        app.append_status(text::refresh_failed(message).get());
                    }
                    _ => app.status(text::action_failed(message).get()),
                }
            }
        }
        true
    }
}

struct Screen(Terminal<CrosstermBackend<Stdout>>);

impl Screen {
    fn new() -> Result<Self> {
        let mut screen = Self(Terminal::new(CrosstermBackend::new(io::stdout()))?);
        screen.enter()?;
        Ok(screen)
    }

    fn enter(&mut self) -> Result<()> {
        terminal::enable_raw_mode()?;
        execute!(
            self.0.backend_mut(),
            EnterAlternateScreen,
            EnableMouseCapture,
            EnableBracketedPaste,
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        )?;
        // The render buffers are already empty on startup. Clear the screen without a cursor query.
        self.0.backend_mut().clear()?;
        Ok(())
    }

    fn leave(&mut self) -> Result<()> {
        let raw = terminal::disable_raw_mode();
        let display = execute!(
            self.0.backend_mut(),
            PopKeyboardEnhancementFlags,
            DisableBracketedPaste,
            DisableMouseCapture,
            LeaveAlternateScreen
        );
        let cursor = self.0.show_cursor();
        raw.and(display).and(cursor)?;
        Ok(())
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.leave();
    }
}
