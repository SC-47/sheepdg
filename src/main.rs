use std::{
    env, fs,
    io::{self, Stdout},
    path::Path,
    process::ExitCode,
};

use anyhow::{Context, Result};
use crossterm::{
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, KeyEventKind, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
        PushKeyboardEnhancementFlags,
    },
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use sheepdg::{
    cleanup, now_ms,
    trash::{move_to_trash, purge_trash, CodexCli},
    tui::{launch, Action, App, FolderAction, LaunchTarget},
    Catalog, HcClient, Herdr, Paths, Store,
};

fn main() -> ExitCode {
    match run(&HcClient::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("sheepdg 發生錯誤：{error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(herdr: &(impl Herdr + sheepdg::stream::StreamSource)) -> Result<()> {
    let paths = Paths::from_env()?;
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => {}
        [command, flags @ ..] if command == "cleanup" => {
            let dry_run = match flags {
                [] => false,
                [flag] if flag == "--dry-run" => true,
                [flag] if flag == "--help" || flag == "-h" => {
                    println!("用法：sheepdg cleanup [--dry-run]");
                    println!("設定 [cleanup]：idle_hours = 24、trash_days = 30、codex_days = 30");
                    return Ok(());
                }
                _ => anyhow::bail!("用法：sheepdg cleanup [--dry-run]"),
            };
            return cleanup::run(
                &paths,
                herdr,
                &CodexCli,
                dry_run,
                now_ms(),
                &mut io::stdout().lock(),
            );
        }
        [flag] if flag == "--help" || flag == "-h" => {
            println!("用法：sheepdg [cleanup [--dry-run]]");
            return Ok(());
        }
        _ => anyhow::bail!("用法：sheepdg [cleanup [--dry-run]]"),
    }
    let mut app = App::new(Catalog::load(&paths, herdr)?, paths.home.clone());
    let mut screen = Screen::new()?;
    loop {
        let area = (ratatui::layout::Position::ORIGIN, screen.0.size()?).into();
        app.sync_stream(herdr, area);
        screen.0.draw(|frame| app.draw(frame))?;
        let action = loop {
            if app.streaming() {
                let (changed, action) = app.poll_stream();
                if action.is_some() {
                    break action;
                }
                if changed {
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
        if let Err(error) = perform(action, &mut app, &mut screen, &paths, herdr) {
            app.status(format!("操作失敗：{error:#}"));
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
    let new_session = matches!(action, Action::Launch(LaunchTarget::New(..)));
    let (opened, folder) = match action {
        Action::Launch(target) => {
            let store = Store::new(paths);
            match target {
                LaunchTarget::Open(key) => {
                    let entry = app.conversation(&key).context("找不到這筆對話")?;
                    let opened = store.update(|state| {
                        anyhow::ensure!(state.deleted_at(&key).is_none(), "對話已在垃圾桶");
                        let opened = launch::open(herdr, &entry)?;
                        state.remember_folder(entry.conversation.folder.clone());
                        Ok(opened)
                    })?;
                    (opened, None)
                }
                LaunchTarget::New(folder, program) => (
                    launch::start(herdr, paths, &folder, program)?,
                    (!program.incognito()).then_some(folder),
                ),
            }
        }
        Action::SaveWidth(percent) => {
            return Store::new(paths).update(|state| {
                state.list_width_percent = Some(percent);
                Ok(())
            })
        }
        Action::Index => {
            app.status("正在讀取對話全文…".into());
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
            let input = input.trim();
            anyhow::ensure!(!input.is_empty(), "請輸入資料夾路徑");
            let folder = if input == "~" {
                paths.home.clone()
            } else if let Some(relative) = input.strip_prefix("~/") {
                paths.home.join(relative)
            } else {
                input.into()
            };
            let folder = fs::canonicalize(&folder)
                .with_context(|| format!("資料夾不存在或無法開啟：{}", folder.display()))?;
            anyhow::ensure!(folder.is_dir(), "指定路徑不是資料夾");
            anyhow::ensure!(
                !folder.starts_with(paths.incognito_folder()),
                "無痕資料夾不會加入清單"
            );
            remember_folder(paths, &folder)?;
            return refresh(app, paths, herdr);
        }
        Action::Folder(folder, change) => {
            let message = Store::new(paths).update(|state| {
                Ok(match change {
                    FolderAction::TogglePin => {
                        if state.toggle_pin(folder) {
                            "已釘選"
                        } else {
                            "已取消釘選"
                        }
                    }
                    FolderAction::Hide => {
                        state.hidden_folders.insert(folder);
                        "已隱藏資料夾"
                    }
                    FolderAction::Unhide => {
                        state.hidden_folders.remove(&folder);
                        "已取消隱藏"
                    }
                })
            })?;
            refresh(app, paths, herdr)?;
            app.status(message.into());
            return Ok(());
        }
        Action::Trash(key, close) => {
            move_to_trash(paths, herdr, &key, close)?;
            refresh(app, paths, herdr)?;
            app.status("已移至垃圾桶".into());
            return Ok(());
        }
        Action::Restore(key) => {
            Store::new(paths).update(|state| {
                state.restore(&key);
                Ok(())
            })?;
            refresh(app, paths, herdr)?;
            app.status("已還原對話".into());
            return Ok(());
        }
        Action::Purge(key, close) => {
            purge_trash(paths, herdr, &CodexCli, &key, close)?;
            refresh(app, paths, herdr)?;
            app.status("已永久刪除對話".into());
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
        app.append_status(format!("更新清單失敗：{error:#}"));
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
            EnableBracketedPaste,
            EnableMouseCapture,
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        )?;
        self.0.clear()?;
        Ok(())
    }

    fn leave(&mut self) -> Result<()> {
        let raw = terminal::disable_raw_mode();
        let display = execute!(
            self.0.backend_mut(),
            PopKeyboardEnhancementFlags,
            DisableMouseCapture,
            DisableBracketedPaste,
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
