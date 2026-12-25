//! Menus: a title and notes above numbered options or a line to type. An
//! option says what it does, so nothing else has to know the menu.

use std::path::PathBuf;

use crossterm::event::KeyCode;
use ratatui::{
    layout::Rect,
    style::Stylize,
    text::Line,
    widgets::{Block, Clear, Paragraph, Wrap},
    Frame,
};

use super::{
    browser::FolderBrowser,
    key_editor::Keys,
    keys::Shortcut,
    launch::Program,
    page::{HiddenFolders, Page, Trash},
    row_title, shell_target, Action, App, FolderAction, LaunchTarget, Row,
};
use crate::{
    i18n::{text, Language, Translation},
    Agent, ListedConversation, OpenedTerminal, SessionKey,
};

pub(super) struct Menu {
    title: &'static str,
    lines: Vec<Line<'static>>,
    wrap: bool,
    body: Body,
}

enum Body {
    /// With the number of the next one.
    Options(Vec<MenuOption>, u8),
    Input(TextInput, Answer),
}

type Effect = Box<dyn FnOnce(&mut App) -> Option<Action>>;
type Answer = Box<dyn FnOnce(&mut App, String) -> Option<Action>>;

struct MenuOption {
    key: char,
    label: String,
    run: Effect,
}

impl Menu {
    pub fn new(title: Translation<&'static str>) -> Self {
        Self {
            title: title.get(),
            lines: Vec::new(),
            wrap: false,
            body: Body::Options(Vec::new(), b'1'),
        }
    }

    /// Names what the menu is about.
    pub fn about(self, name: &str) -> Self {
        let name = name.lines().next().unwrap_or_default().to_owned();
        self.line(Line::from(name).bold())
    }

    pub fn line(mut self, line: impl Into<Line<'static>>) -> Self {
        self.lines.push(line.into());
        self
    }

    pub fn note(mut self, note: Translation<&'static str>) -> Self {
        self.lines.extend(note.get().lines().map(Line::from));
        self
    }

    pub fn wrapped(mut self) -> Self {
        self.wrap = true;
        self
    }

    /// Adds an option with the next number. Choosing it closes the menu.
    pub fn option(
        mut self,
        label: impl Into<String>,
        run: impl FnOnce(&mut App) -> Option<Action> + 'static,
    ) -> Self {
        if let Body::Options(options, next) = &mut self.body {
            options.push(MenuOption {
                key: (*next).into(),
                label: label.into(),
                run: Box::new(run),
            });
        }
        self.skip()
    }

    /// Leaves out a number, so that the later ones stay the same.
    pub fn skip(mut self) -> Self {
        if let Body::Options(_, next) = &mut self.body {
            // `q` quits.
            *next = match *next {
                b'9' => b'a',
                b'p' => b'r',
                key => key + 1,
            };
        }
        self
    }

    /// Asks for a text instead of offering options.
    pub fn input(
        mut self,
        value: String,
        done: impl FnOnce(&mut App, String) -> Option<Action> + 'static,
    ) -> Self {
        self.body = Body::Input(TextInput::new(value), Box::new(done));
        self
    }

    pub fn offers(&self, key: char) -> bool {
        matches!(&self.body, Body::Options(options, _) if options.iter().any(|row| row.key == key))
    }

    pub fn is_input(&self) -> bool {
        matches!(self.body, Body::Input(..))
    }

    pub fn paste(&mut self, text: &str) {
        if let Body::Input(input, _) = &mut self.body {
            input.insert(text);
        }
    }

    pub fn draw(&self, frame: &mut Frame<'_>, area: Rect) {
        let width = 46.min(area.width);
        let mut lines = self.lines.clone();
        match &self.body {
            Body::Options(options, _) => {
                let options = options.iter();
                lines.extend(options.map(|row| Line::from(format!("{}  {}", row.key, row.label))));
                lines.push(Line::from(format!("0  {}", text::CANCEL.get())));
            }
            Body::Input(input, _) => {
                let value = input.display(width.saturating_sub(2));
                lines.insert(0, Line::from(value).bold());
            }
        }
        let mut paragraph = Paragraph::new(lines);
        if self.wrap {
            paragraph = paragraph.wrap(Wrap { trim: true });
        }
        let height = (paragraph.line_count(width.saturating_sub(2)) + 2)
            .min(usize::from(area.height)) as u16;
        let area = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        frame.render_widget(Clear, area);
        frame.render_widget(paragraph.block(Block::bordered().title(self.title)), area);
    }
}

impl App {
    /// Whether what is typed goes into a text.
    pub(super) fn typing(&self) -> bool {
        self.editing || self.menu.as_ref().is_some_and(Menu::is_input)
    }

    pub(super) fn menu_key(&mut self, key: KeyCode, shortcut: Option<Shortcut>) -> Option<Action> {
        let mut menu = self.menu.take()?;
        match (&mut menu.body, shortcut, key) {
            (_, Some(Shortcut::Escape), _)
            | (Body::Options(..), _, KeyCode::Esc | KeyCode::Char('0')) => return None,
            (Body::Input(..), Some(Shortcut::Enter), _) => {
                if let Body::Input(input, done) = menu.body {
                    return done(self, input.value);
                }
                return None;
            }
            (Body::Input(input, _), ..) => input.key(key, shortcut),
            (Body::Options(options, _), _, KeyCode::Char(key)) => {
                if let Some(chosen) = options.iter().position(|option| option.key == key) {
                    return (options.swap_remove(chosen).run)(self);
                }
            }
            _ => {}
        }
        self.menu = Some(menu);
        None
    }

    /// Opens the menu of the selected row, or shows more rows.
    pub(super) fn activate(&mut self) {
        let menu = match self.selected() {
            Some(Row::Folder(folder)) => self.folder_menu(folder.to_owned()),
            Some(Row::Conversation { entry }) if entry.conversation.subagent => {
                return self.status(text::SUBAGENT_READ_ONLY.get().into());
            }
            Some(Row::Conversation { entry }) => conversation_menu(&entry),
            Some(Row::Shell { terminal, .. }) => shell_menu(shell_target(terminal)),
            Some(Row::More {
                folder, expanded, ..
            }) => {
                let folder = folder.to_path_buf();
                if expanded {
                    self.expanded.remove(&folder);
                } else {
                    self.expanded.insert(folder);
                }
                return;
            }
            None => self.manage_menu(),
        };
        self.menu = Some(menu);
    }

    pub(super) fn folder_menu(&self, folder: PathBuf) -> Menu {
        let pin = if self.catalog.pinned(&folder) {
            text::UNPIN
        } else {
            text::PIN
        };
        let folders = [folder.clone(), folder.clone(), folder.clone()];
        let [new, pinned, hidden] = folders;
        Menu::new(text::FOLDER_MENU)
            .about(&self.folder_name(&folder))
            .option(text::NEW.get(), |app| app.open_menu(app.new_menu(new)))
            .option(pin.get(), |_| {
                Some(Action::Folder(pinned, FolderAction::TogglePin))
            })
            .option(text::HIDE.get(), |_| {
                Some(Action::Folder(hidden, FolderAction::Hide))
            })
            .option(text::MANAGE.get(), |app| app.open_menu(app.manage_menu()))
    }

    pub(super) fn new_menu(&self, folder: PathBuf) -> Menu {
        let mut menu = Menu::new(text::NEW_CONVERSATION).about(&self.folder_name(&folder));
        let programs = (Agent::MAIN.map(Program::Agent).into_iter())
            .chain(Agent::MAIN.map(Program::Incognito))
            .chain([Program::Shell])
            .chain(self.agents.iter().copied().map(Program::Agent));
        for program in programs {
            let label = match program {
                Program::Incognito(agent) => text::incognito(agent.name()).get(),
                Program::Agent(agent) => agent.name().into(),
                _ => text::BASH.get().into(),
            };
            let target = LaunchTarget::New(folder.clone(), program);
            menu = menu.option(label, |_| Some(Action::Launch(target)));
        }
        menu
    }

    pub(super) fn manage_menu(&self) -> Menu {
        let awake = if self.keep_awake {
            text::KEEP_AWAKE_ON
        } else {
            text::KEEP_AWAKE_OFF
        };
        let page = |view: &'static dyn Page| {
            move |app: &mut App| {
                app.open_page(view);
                None
            }
        };
        Menu::new(text::MANAGE_MENU)
            .option(text::OPEN_FOLDER.get().trim(), |app| {
                let row = app.selected();
                let folder = row.as_ref().map(Row::folder);
                let folder = folder.filter(|path| path.is_dir()).unwrap_or(&app.home);
                app.browser = Some(FolderBrowser::new(folder));
                None
            })
            .option(text::HIDDEN_FOLDERS.get().trim(), page(&HiddenFolders))
            .option(text::TRASH_PAGE.get(), page(&Trash))
            .option(text::KEYS_PAGE.get(), page(&Keys))
            .option(text::CONFIRM_CLOSE_IDLE.get().trim(), |app| {
                app.confirm_close_idle();
                None
            })
            .option(awake.get(), |app| {
                app.keep_awake = !app.keep_awake;
                app.menu = Some(app.manage_menu());
                Some(Action::SaveKeepAwake(app.keep_awake))
            })
            .option(text::OTHER_LANGUAGE.get(), |app| {
                let language = match Language::current() {
                    Language::English => Language::TraditionalChinese,
                    Language::TraditionalChinese => Language::English,
                };
                language.show();
                app.status(text::LANGUAGE_SWITCHED.get().into());
                Some(Action::SaveLanguage(language))
            })
    }

    fn confirm_close_idle(&mut self) {
        let shown = self.live.as_ref().map(|live| live.address.as_str());
        let idle: Vec<_> = self
            .catalog
            .idle_terminals()
            .filter(|address| Some(*address) != shown)
            .map(str::to_owned)
            .collect();
        if idle.is_empty() {
            return self.status(text::NO_IDLE.get().into());
        }
        let menu = Menu::new(text::CONFIRM_CLOSE_IDLE)
            .about(&text::close_idle_count(idle.len()).get())
            .note(text::CLOSE_IDLE_NOTE)
            .option(text::CLOSE.get(), |_| Some(Action::CloseIdle(idle)));
        self.menu = Some(menu);
    }

    pub(super) fn trashed_menu(key: SessionKey, title: &str, running: bool) -> Menu {
        let (restored, deletes) = (key.clone(), key.agent.deletes());
        let confirm = confirm_deletion(
            text::CONFIRM_PURGE,
            text::PURGE_WARNING,
            title,
            running,
            Action::Purge(key, running),
        );
        let menu = Menu::new(text::TRASH_MENU)
            .about(title)
            .option(text::RESTORE.get(), |_| Some(Action::Restore(restored)));
        if !deletes {
            return menu.note(text::TRASH_KEEPS_FILES);
        }
        menu.option(text::PURGE.get(), |app| app.open_menu(confirm))
    }

    /// For an option that leads to another menu.
    pub(super) fn open_menu(&mut self, menu: Menu) -> Option<Action> {
        self.menu = Some(menu);
        None
    }
}

fn conversation_menu(entry: &ListedConversation<'_>) -> Menu {
    let key = entry.conversation.key();
    let title = row_title(entry).lines().next().unwrap_or_default();
    let running = entry.running();
    let open = if running { text::CONNECT } else { text::RESUME };
    let (opened, renamed) = (key.clone(), key.clone());
    let rename = Menu::new(text::RENAME)
        .note(text::RENAME_HINT)
        .input(title.into(), |_, title| {
            Some(Action::Rename(renamed, title))
        });
    let trash = confirm_deletion(
        text::CONFIRM_TRASH,
        text::TRASH_WARNING,
        title,
        running,
        Action::Trash(key, running),
    );
    Menu::new(text::CONVERSATION_MENU)
        .about(title)
        .option(open.get(), |app| app.open_conversation(opened))
        .option(text::RENAME.get().trim(), |app| app.open_menu(rename))
        .option(text::MOVE_TO_TRASH.get(), |app| app.open_menu(trash))
        .option(text::MANAGE.get(), |app| app.open_menu(app.manage_menu()))
}

fn confirm_deletion(
    question: Translation<&'static str>,
    warning: Translation<&'static str>,
    title: &str,
    running: bool,
    action: Action,
) -> Menu {
    let mut menu = Menu::new(question).about(title).note(warning);
    if running {
        menu = menu.line(Line::from(text::CLOSE_WARNING.get()).yellow());
    }
    menu.option(text::CONFIRM.get(), |_| Some(action))
}

fn shell_menu(terminal: OpenedTerminal) -> Menu {
    let name = terminal.name.clone();
    let address = terminal.address.clone();
    let confirm = Menu::new(text::CONFIRM_CLOSE_SHELL)
        .about(&name)
        .line(Line::from(text::CLOSE_SHELL_WARNING.get()).yellow())
        .option(text::CONFIRM.get(), |_| Some(Action::CloseShell(address)));
    Menu::new(text::SHELL_MENU)
        .about(&name)
        .option(text::FOCUS_SHELL.get(), |app| {
            app.focus_terminal(terminal);
            None
        })
        .option(text::CLOSE_SHELL.get(), |app| app.open_menu(confirm))
}

pub(super) struct TextInput {
    pub value: String,
    cursor: usize,
}

impl TextInput {
    pub fn new(value: String) -> Self {
        let cursor = value.len();
        Self { value, cursor }
    }

    pub fn insert(&mut self, text: &str) {
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        self.value.insert_str(self.cursor, &text);
        self.cursor += text.len();
    }

    pub fn key(&mut self, key: KeyCode, shortcut: Option<Shortcut>) {
        let previous = self.value[..self.cursor]
            .char_indices()
            .next_back()
            .map(|(at, _)| at);
        let next = self.value[self.cursor..]
            .chars()
            .next()
            .map(|c| self.cursor + c.len_utf8());
        match (shortcut, previous, next) {
            (Some(Shortcut::CursorLeft), Some(at), _) => self.cursor = at,
            (Some(Shortcut::CursorRight), _, Some(at)) => self.cursor = at,
            (Some(Shortcut::CursorStart), _, _) => self.cursor = 0,
            (Some(Shortcut::CursorEnd), _, _) => self.cursor = self.value.len(),
            (Some(Shortcut::DeleteBefore), Some(at), _) => {
                self.value.drain(at..self.cursor);
                self.cursor = at;
            }
            (Some(Shortcut::DeleteAfter), _, Some(at)) => {
                self.value.drain(self.cursor..at);
            }
            _ => {
                if let KeyCode::Char(c) = key {
                    if !c.is_control() {
                        self.value.insert(self.cursor, c);
                        self.cursor += c.len_utf8();
                    }
                }
            }
        }
    }

    pub fn display(&self, width: u16) -> String {
        let before = &self.value[..self.cursor];
        let mut start = self.cursor;
        let mut used = 1;
        for (at, ch) in before.char_indices().rev() {
            used += Line::from(ch.to_string()).width();
            if used > usize::from(width) {
                break;
            }
            start = at;
        }
        format!("{}▏{}", &before[start..], &self.value[self.cursor..])
    }
}
