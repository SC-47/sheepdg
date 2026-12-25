use std::{
    collections::VecDeque,
    env,
    io::{self, Stdout},
    path::{Path, PathBuf},
    pin::Pin,
    process::ExitCode,
    sync::{mpsc, Arc},
    task::{Context, Poll, Wake, Waker},
    time::Duration,
};

#[cfg(unix)]
use crossterm::event::{
    DisableBracketedPaste, EnableBracketedPaste, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::{
    event::{DisableMouseCapture, EnableMouseCapture, Event, EventStream, KeyEventKind},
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
    i18n::{text, LocalizedContext},
    now_ms,
    reload::CatalogReloader,
    schedules::{self, ScheduleChange},
    trash::{move_to_trash, purge_trash, CodexCli},
    tui::{launch, Action, App, FolderAction, LaunchTarget},
    Config, HcClient, Herdr, Language, Paths, Store,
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
    let mut language = Language::default();
    let result = (|| {
        let paths = Paths::from_env()?;
        language = Config::load(&paths)?.language;
        run(&paths, &HcClient::default(), &mut language)
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!(
                "{}",
                text::cli_error(language.error(error.as_ref())).get(language)
            );
            ExitCode::FAILURE
        }
    }
}

fn run(paths: &Paths, herdr: &HcClient, language: &mut Language) -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => {}
        [command, flags @ ..] if command == "cleanup" => {
            let dry_run = match flags {
                [] => false,
                [flag] if flag == "--dry-run" => true,
                [flag] if flag == "--help" || flag == "-h" => {
                    println!("{}", text::CLEANUP_USAGE.get(*language));
                    println!("{}", text::CLEANUP_HELP.get(*language));
                    return Ok(());
                }
                _ => sheepdg::bail!(text::CLEANUP_USAGE.diagnostic()),
            };
            return cleanup::run(
                paths,
                herdr,
                &CodexCli,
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
            println!("{}", text::USAGE.get(*language));
            println!("{}", text::LANGUAGE_HELP.get(*language));
            return Ok(());
        }
        _ => sheepdg::bail!(text::USAGE.diagnostic()),
    }
    let (notify_ui, ready) = mpsc::sync_channel(1);
    let wake = Waker::from(Arc::new(UiWake(notify_ui.clone())));
    let mut context = Context::from_waker(&wake);
    let (worker, catalog) =
        CatalogReloader::start_with_wake(paths.clone(), herdr.clone(), move || {
            let _ = notify_ui.try_send(());
        })?;
    let mut reload = RefreshQueue {
        worker,
        pending: VecDeque::new(),
    };
    let mut app = App::new(catalog, paths.home.clone()).with_language(*language);
    app = match Config::load_keys(paths) {
        Ok(keys) => app.with_keys(&keys),
        Err(error) => {
            app.status(language.error(error.as_ref()));
            app
        }
    };
    app = app.with_keep_awake(Config::load(paths)?.keep_awake);
    let mut awake = Awake::new(&paths.data_dir);
    let mut screen = Screen::new()?;
    let mut events = EventStream::new();
    loop {
        let area = (ratatui::layout::Position::ORIGIN, screen.0.size()?).into();
        app.sync_stream(herdr, area);
        screen.0.draw(|frame| app.draw(frame))?;
        let action = loop {
            let catalog_changed = reload.poll(&mut app);
            if catalog_changed && reload.pending.is_empty() && app.needs_index() {
                break Some(Action::Index);
            }
            if let Err(error) = awake.set(app.wants_awake()) {
                app.status(app.language().error(error.as_ref()));
            }
            let (stream_changed, action) = app.poll_stream();
            if action.is_some() {
                break action;
            }
            let description_changed = app.poll_description();
            if catalog_changed || description_changed {
                app.sync_stream(herdr, area);
            }
            let usage_changed = app.poll_usage();
            if catalog_changed || stream_changed || description_changed || usage_changed {
                screen.0.draw(|frame| app.draw(frame))?;
            }
            let event = match Pin::new(&mut events).poll_next(&mut context) {
                Poll::Ready(Some(event)) => event?,
                Poll::Ready(None) => return Ok(()),
                Poll::Pending => {
                    // Terminal input and catalog delivery wake this thread. Only
                    // live output, descriptions and usage need periodic checks.
                    if app.streaming() || app.description_working() || app.usage_working() {
                        let _ = ready.recv_timeout(Duration::from_millis(33));
                    } else {
                        ready.recv()?;
                    }
                    continue;
                }
            };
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
        *language = app.language();
        if let Err(error) = perform(action, &mut app, &mut reload, paths, herdr) {
            app.status(text::action_failed(language.error(error.as_ref())).get(*language));
        }
    }
}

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
    herdr: &impl Herdr,
) -> Result<()> {
    let language = app.language();
    let new_session = matches!(action, Action::Launch(LaunchTarget::New(..)));
    let (opened, folder) = match action {
        Action::Launch(target) => {
            let store = Store::new(paths);
            match target {
                LaunchTarget::Open(key) => {
                    let entry = app
                        .conversation(&key)
                        .localized_context(|| text::MISSING_CONVERSATION)?;
                    let observed = app.observed_conversation(&key);
                    let was_observed = observed.is_some();
                    let folder = entry.conversation.folder.clone();
                    let opened = store.update(|state| {
                        sheepdg::ensure!(
                            state.deleted_at(&key).is_none(),
                            text::ALREADY_TRASHED.diagnostic()
                        );
                        let opened = match observed {
                            Some(opened) => opened,
                            None => launch::open_with_language(herdr, &entry, language)?,
                        };
                        state.remember_folder(folder.clone());
                        Ok(opened)
                    })?;
                    if was_observed {
                        app.remember_folder(folder);
                        app.open_terminal(opened, false);
                        return Ok(());
                    }
                    (opened, None)
                }
                LaunchTarget::New(folder, program) => (
                    launch::start(herdr, paths, &folder, program)?,
                    (!program.incognito()).then_some(folder),
                ),
            }
        }
        Action::CloseShell(address) => {
            herdr.kill(&address)?;
            return reload.request(
                app,
                AfterRefresh::Status(text::SHELL_CLOSED.get(language).into()),
            );
        }
        Action::SaveWidth(percent) => {
            return Store::new(paths).update(|state| {
                state.list_width_percent = Some(percent);
                Ok(())
            })
        }
        Action::SaveLanguage(language) => return Config::save_language(paths, language),
        Action::Describe(query) => {
            app.start_description(paths.clone(), query);
            return Ok(());
        }
        Action::OpenLink(target) => return app.open_link(herdr, &target),
        Action::Index => {
            app.status(text::INDEXING.get(language).into());
            if let Err(error) = reload.request(app, AfterRefresh::Index) {
                app.disable_full_text();
                return Err(error);
            }
            return Ok(());
        }
        Action::Rename(key, title) => {
            Store::new(paths).update(|state| {
                state.rename(&key, Some(title.trim()));
                Ok(())
            })?;
            return reload.request(app, AfterRefresh::None);
        }
        Action::AddFolder(input) => {
            sheepdg::ensure!(
                !input.as_os_str().is_empty(),
                text::PATH_REQUIRED.diagnostic()
            );
            let folder = if input.as_os_str() == "~" {
                paths.home.clone()
            } else {
                input
                    .to_str()
                    .and_then(|path| path.strip_prefix('~'))
                    .and_then(|rest| rest.strip_prefix(std::path::is_separator))
                    .map(|relative| paths.home.join(relative))
                    .unwrap_or(input)
            };
            let folder = sheepdg::canonicalize(&folder)
                .localized_context(|| text::folder_unavailable(folder.display()))?;
            sheepdg::ensure!(folder.is_dir(), text::NOT_A_FOLDER.diagnostic());
            sheepdg::ensure!(
                !folder.starts_with(paths.incognito_folder()),
                text::INCOGNITO_FOLDER.diagnostic()
            );
            remember_folder(paths, &folder)?;
            return reload.request(app, AfterRefresh::SelectFolder(folder));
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
            return reload.request(app, AfterRefresh::Status(message.get(language).into()));
        }
        Action::Trash(key, close) => {
            move_to_trash(paths, herdr, &key, close)?;
            return reload.request(
                app,
                AfterRefresh::Status(text::MOVED_TO_TRASH.get(language).into()),
            );
        }
        Action::Restore(key) => {
            Store::new(paths).update(|state| {
                state.restore(&key);
                Ok(())
            })?;
            return reload.request(
                app,
                AfterRefresh::Status(text::RESTORED.get(language).into()),
            );
        }
        Action::Purge(key, close) => {
            purge_trash(paths, herdr, &CodexCli, &key, close)?;
            return reload.request(app, AfterRefresh::Status(text::PURGED.get(language).into()));
        }
        Action::SaveKeepAwake(on) => {
            return Config::save_keep_awake(paths, on);
        }
        Action::SaveKeys(keys) => return Config::save_keys(paths, &keys),
        Action::CloseIdle(addresses) => {
            let closed = cleanup::close_idle(herdr, &addresses)?;
            return reload.request(
                app,
                AfterRefresh::Status(text::closed_idle(closed).get(language)),
            );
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
                    ScheduleChange::Toggle => text::SCHEDULE_UPDATED.get(language),
                    ScheduleChange::Delete => text::SCHEDULE_DELETED.get(language),
                    ScheduleChange::Run => text::SCHEDULE_STARTED.get(language),
                }
                .into(),
            );
            refresh_schedules(app, paths);
            return Ok(());
        }
        Action::SetScheduleTime(key, time) => {
            schedules::set_time(&key, &time)?;
            app.status(text::SCHEDULE_UPDATED.get(language).into());
            refresh_schedules(app, paths);
            return Ok(());
        }
        Action::ScheduleLog(key) => {
            let lines = schedules::log(&key)?;
            app.show_schedule_log(key, lines);
            return Ok(());
        }
        Action::Refresh => return reload.request(app, AfterRefresh::None),
        Action::Quit => return Ok(()),
    };
    let remember = folder
        .as_deref()
        .map(|folder| remember_folder(paths, folder))
        .transpose();

    let after = AfterRefresh::Launch(opened.address.clone());
    app.open_terminal(opened, new_session);
    let refresh = reload.request(app, after);
    if let Err(error) = remember.map(|_| ()).and(refresh) {
        app.append_status(text::refresh_failed(language.error(error.as_ref())).get(language));
    }
    Ok(())
}

fn refresh_schedules(app: &mut App, paths: &Paths) {
    let (rows, errors) = schedules::list(paths);
    app.update_schedules(rows);
    if let Some(error) = errors.into_iter().next() {
        app.status(app.language().error(error.as_ref()));
    }
}

fn remember_folder(paths: &Paths, folder: &Path) -> Result<()> {
    Store::new(paths).update(|state| {
        state.remember_folder(folder.to_path_buf());
        Ok(())
    })
}

enum AfterRefresh {
    None,
    Index,
    Launch(String),
    SelectFolder(PathBuf),
    Status(String),
}

struct RefreshQueue {
    worker: CatalogReloader,
    pending: VecDeque<AfterRefresh>,
}

impl RefreshQueue {
    fn request(&mut self, app: &App, after: AfterRefresh) -> Result<()> {
        self.worker.request(app.full_text())?;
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
                    AfterRefresh::Index => app.clear_status(),
                    AfterRefresh::Launch(address) => app.select_opened_shell(&address),
                    AfterRefresh::SelectFolder(folder) => app.select_folder(&folder),
                    AfterRefresh::Status(message) => app.status(message),
                }
            }
            Err(error) => {
                let message = app.language().error(error.as_ref());
                if matches!(after, AfterRefresh::Index) {
                    app.disable_full_text();
                }
                match after {
                    AfterRefresh::Launch(_) => {
                        app.append_status(text::refresh_failed(message).get(app.language()));
                    }
                    _ => app.status(text::action_failed(message).get(app.language())),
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
            EnableMouseCapture
        )?;
        #[cfg(unix)]
        execute!(
            self.0.backend_mut(),
            EnableBracketedPaste,
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        )?;
        // The render buffers are already empty on startup. Clear the screen without a cursor query.
        self.0.backend_mut().clear()?;
        Ok(())
    }

    fn leave(&mut self) -> Result<()> {
        let raw = terminal::disable_raw_mode();
        #[cfg(unix)]
        let keyboard = execute!(
            self.0.backend_mut(),
            PopKeyboardEnhancementFlags,
            DisableBracketedPaste
        );
        #[cfg(not(unix))]
        let keyboard = Ok(());
        let display = execute!(
            self.0.backend_mut(),
            DisableMouseCapture,
            LeaveAlternateScreen
        );
        let cursor = self.0.show_cursor();
        raw.and(keyboard).and(display).and(cursor)?;
        Ok(())
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.leave();
    }
}
