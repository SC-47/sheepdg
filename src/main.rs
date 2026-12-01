use std::{
    env,
    io::{self, Stdout},
    path::Path,
    process::ExitCode,
};

#[cfg(unix)]
use crossterm::event::{
    DisableBracketedPaste, EnableBracketedPaste, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::{Backend, CrosstermBackend},
    Terminal,
};
use sheepdg::error::Result;
use sheepdg::{
    cleanup,
    i18n::{text, LocalizedContext},
    now_ms,
    trash::{move_to_trash, purge_trash, CodexCli},
    tui::{launch, Action, App, FolderAction, LaunchTarget},
    Catalog, Config, HcClient, Herdr, Language, Paths, Store,
};

fn main() -> ExitCode {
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

fn run(
    paths: &Paths,
    herdr: &(impl Herdr + sheepdg::stream::StreamSource),
    language: &mut Language,
) -> Result<()> {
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
        [flag] if flag == "--help" || flag == "-h" => {
            println!("{}", text::USAGE.get(*language));
            println!("{}", text::LANGUAGE_HELP.get(*language));
            return Ok(());
        }
        _ => sheepdg::bail!(text::USAGE.diagnostic()),
    }
    let mut app =
        App::new(Catalog::load(paths, herdr)?, paths.home.clone()).with_language(*language);
    let mut screen = Screen::new()?;
    loop {
        let area = (ratatui::layout::Position::ORIGIN, screen.0.size()?).into();
        app.sync_stream(herdr, area);
        screen.0.draw(|frame| app.draw(frame))?;
        let action = loop {
            if app.streaming() || app.description_working() {
                let (changed, action) = app.poll_stream();
                let description_changed = app.poll_description();
                if description_changed {
                    app.sync_stream(herdr, area);
                }
                if action.is_some() {
                    break action;
                }
                if changed || description_changed {
                    screen.0.draw(|frame| app.draw(frame))?;
                }
                if !event::poll(std::time::Duration::from_millis(16))? {
                    continue;
                }
            }
            break match event::read()? {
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
        if let Err(error) = perform(action, &mut app, &mut screen, paths, herdr) {
            app.status(text::action_failed(language.error(error.as_ref())).get(*language));
        }
    }
}

fn perform(
    action: Action,
    app: &mut App,
    screen: &mut Screen,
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
            refresh(app, paths, herdr)?;
            app.status(text::SHELL_CLOSED.get(language).into());
            return Ok(());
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
            screen.0.draw(|frame| app.draw(frame))?;
            let result = refresh(app, paths, herdr);
            app.clear_status();
            if result.is_err() {
                app.disable_full_text();
            }
            return result;
        }
        Action::Rename(key, title) => {
            Store::new(paths).update(|state| {
                state.rename(&key, Some(title.trim()));
                Ok(())
            })?;
            return refresh(app, paths, herdr);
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
            refresh(app, paths, herdr)?;
            app.select_folder(&folder);
            return Ok(());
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
            refresh(app, paths, herdr)?;
            app.status(message.get(language).into());
            return Ok(());
        }
        Action::Trash(key, close) => {
            move_to_trash(paths, herdr, &key, close)?;
            refresh(app, paths, herdr)?;
            app.status(text::MOVED_TO_TRASH.get(language).into());
            return Ok(());
        }
        Action::Restore(key) => {
            Store::new(paths).update(|state| {
                state.restore(&key);
                Ok(())
            })?;
            refresh(app, paths, herdr)?;
            app.status(text::RESTORED.get(language).into());
            return Ok(());
        }
        Action::Purge(key, close) => {
            purge_trash(paths, herdr, &CodexCli, &key, close)?;
            refresh(app, paths, herdr)?;
            app.status(text::PURGED.get(language).into());
            return Ok(());
        }
        Action::Refresh => return refresh(app, paths, herdr),
        Action::Quit => return Ok(()),
    };
    let remember = folder
        .as_deref()
        .map(|folder| remember_folder(paths, folder))
        .transpose();

    let refresh = refresh(app, paths, herdr);
    app.open_terminal(opened, new_session);
    if let Err(error) = remember.map(|_| ()).and(refresh) {
        app.append_status(text::refresh_failed(language.error(error.as_ref())).get(language));
    }
    Ok(())
}

fn remember_folder(paths: &Paths, folder: &Path) -> Result<()> {
    Store::new(paths).update(|state| {
        state.remember_folder(folder.to_path_buf());
        Ok(())
    })
}

fn refresh(app: &mut App, paths: &Paths, herdr: &impl Herdr) -> Result<()> {
    app.replace_catalog(Catalog::load_with_text(paths, herdr, app.full_text())?);
    Ok(())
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
