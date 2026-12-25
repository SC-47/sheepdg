use std::{cell::RefCell, collections::VecDeque, fs, path::PathBuf, rc::Rc};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{backend::TestBackend, layout::Rect, widgets::Block, Terminal};
use sheepdg::{
    stream::{Grid, StreamSource, TerminalStream, Update},
    tui::{Action, App, LaunchTarget, Program, Row},
    Agent, Catalog, Conversation, HcTerminal, Herdr, Language, Message, OpenedTerminal, Paths,
    Role, StartTerminal, State,
};

fn app(sessions: usize, running: bool, second_folder: bool) -> App {
    app_with_state(
        sessions,
        running,
        second_folder,
        State::default(),
        Language::default(),
    )
}

fn app_with_state(
    sessions: usize,
    running: bool,
    second_folder: bool,
    state: State,
    language: Language,
) -> App {
    let (farm, work, title, notes, request, reply) = match language {
        Language::English => (
            "farm",
            "work",
            "Chat",
            "Work notes",
            "Revise the draft",
            "The draft is ready.",
        ),
        Language::TraditionalChinese => (
            "牧場",
            "工作",
            "對話",
            "工作筆記",
            "整理草稿",
            "已整理完畢。",
        ),
    };
    let home = PathBuf::from("/fixture");
    let paths = Paths::new(home.clone(), &home, &home);
    let mut rows: Vec<_> = (1..=sessions)
        .map(|i| Conversation {
            agent: if i % 2 == 1 {
                Agent::Claude
            } else {
                Agent::Codex
            },
            id: i.to_string(),
            folder: home.join(farm),
            native_title: None,
            agent_title: Some(format!("{title} {i}")),
            first_message: Some(request.into()),
            created_at_ms: i as i64,
            updated_at_ms: i as i64,
            preview: vec![
                Message {
                    role: Role::User,
                    text: request.into(),
                },
                Message {
                    role: Role::Assistant,
                    text: reply.into(),
                },
            ],
            parent: None,
            subagent: false,
        })
        .collect();
    if second_folder {
        let mut row = rows[0].clone();
        row.id = "other".into();
        row.folder = home.join(work);
        row.agent_title = Some(notes.into());
        rows.push(row);
    }
    let terminals = running
        .then(|| serde_json::from_str::<HcTerminal>(
            r#"{"address":"t1","state":"live","labels":{"sheepdg":"1","agent":"claude","session_id":"1"}}"#,
        ).unwrap())
        .into_iter()
        .collect();
    App::new(Catalog::new(&paths, state, rows, terminals), home).with_language(language)
}

fn press(app: &mut App, keys: impl IntoIterator<Item = KeyCode>) {
    for key in keys {
        assert_eq!(app.key(key), None);
    }
}

fn screen(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    draw_screen(app, &mut terminal)
}

fn draw_screen(app: &mut App, terminal: &mut Terminal<TestBackend>) -> String {
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let (width, height) = (buffer.area.width, buffer.area.height);
    (0..height)
        .map(|y| {
            let mut line = String::new();
            let mut x = 0;
            while x < width {
                let symbol = buffer[(x, y)].symbol();
                line.push_str(symbol);
                x += unicode_width::UnicodeWidthStr::width(symbol).max(1) as u16;
            }
            line.trim_end().to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn ctrl(app: &mut App, key: char) {
    assert_eq!(
        app.key_event(KeyEvent::new(KeyCode::Char(key), KeyModifiers::CONTROL)),
        None
    );
}

fn folder_browser_fixture(language: Language, selected: bool) -> (App, tempfile::TempDir) {
    let fixture = tempfile::tempdir_in(".").unwrap();
    let home = fs::canonicalize(fixture.path()).unwrap();
    for folder in [
        ".hidden",
        "project/.git",
        "project/Alpha",
        "project/beta/child",
        "project/gamma",
        "project/zeta",
    ] {
        fs::create_dir_all(home.join(folder)).unwrap();
    }
    fs::write(home.join("project/notes.txt"), "").unwrap();
    let paths = Paths::new(home.clone(), &home, &home);
    let mut state = State::default();
    if selected {
        state.remember_folder(home.join("project"));
    }
    let catalog = Catalog::new(&paths, state, vec![], vec![]);
    let mut app = App::new(catalog, home).with_language(language);
    press(&mut app, "m1".chars().map(KeyCode::Char));
    (app, fixture)
}

#[test]
fn folder_browser_english() {
    let (mut app, _fixture) = folder_browser_fixture(Language::English, true);
    insta::assert_snapshot!(screen(&mut app, 100, 16));
}

#[test]
fn folder_browser_traditional_chinese() {
    let (mut app, _fixture) = folder_browser_fixture(Language::TraditionalChinese, true);
    press(&mut app, "./GIT".chars().map(KeyCode::Char));
    let prompt = screen(&mut app, 100, 16);
    assert!(prompt.contains("Enter 跳至符合項目　Esc 取消"));
    assert_eq!(prompt.lines().last(), Some("/GIT▏"));
    press(&mut app, [KeyCode::Enter]);
    insta::assert_snapshot!(screen(&mut app, 100, 16));
}

#[test]
fn folder_browser_navigates_and_adds_the_highlighted_directory() {
    let (mut app, fixture) = folder_browser_fixture(Language::English, true);
    let project = fs::canonicalize(fixture.path()).unwrap().join("project");
    let rendered = screen(&mut app, 100, 16);
    assert!(rendered.find("Alpha").unwrap() < rendered.find("beta").unwrap());
    assert!(!rendered.contains(".git"));
    assert!(!rendered.contains("notes.txt"));

    press(&mut app, [KeyCode::Down, KeyCode::Right]);
    assert!(screen(&mut app, 100, 16).contains("child"));
    press(&mut app, [KeyCode::Backspace]);
    press(&mut app, "Gggjl".chars().map(KeyCode::Char));
    assert!(screen(&mut app, 100, 16).contains("child"));
    press(&mut app, "h.".chars().map(KeyCode::Char));
    assert_eq!(
        app.key(KeyCode::Char(' ')),
        Some(Action::AddFolder(project.join(".git")))
    );
    assert!(!screen(&mut app, 100, 16).contains("Add current folder"));
}

#[test]
fn folder_browser_search_moves_from_the_cursor_and_wraps_without_filtering() {
    let (mut app, _fixture) = folder_browser_fixture(Language::English, true);
    press(&mut app, "nNj/".chars().map(KeyCode::Char));
    app.paste("TA");
    let rendered = screen(&mut app, 100, 16);
    assert!(rendered.contains("Enter Jump to match  Esc Cancel"));
    assert_eq!(rendered.lines().last(), Some("/TA▏"));
    assert!(rendered.contains("› beta"));
    assert!(rendered.contains("Alpha"));
    press(&mut app, [KeyCode::Enter]);
    let rendered = screen(&mut app, 100, 16);
    assert!(rendered.contains("› zeta"));
    assert!(rendered.contains("Alpha"));
    assert!(rendered.contains("gamma"));
    assert!(!rendered.contains("/TA"));

    press(&mut app, [KeyCode::Char('n')]);
    assert!(screen(&mut app, 100, 16).contains("› beta"));
    press(&mut app, [KeyCode::Char('N')]);
    assert!(screen(&mut app, 100, 16).contains("› zeta"));
    press(&mut app, [KeyCode::Char('N')]);
    assert!(screen(&mut app, 100, 16).contains("› beta"));

    press(&mut app, [KeyCode::Char('/'), KeyCode::Enter]);
    assert!(screen(&mut app, 100, 16).contains("› zeta"));
    press(&mut app, [KeyCode::Char('n')]);
    press(&mut app, "/gamma".chars().map(KeyCode::Char));
    press(&mut app, [KeyCode::Esc]);
    assert!(screen(&mut app, 100, 16).contains("› beta"));
    press(&mut app, "lnhn".chars().map(KeyCode::Char));
    assert!(screen(&mut app, 100, 16).contains("› beta"));

    press(&mut app, "/missing".chars().map(KeyCode::Char));
    press(&mut app, [KeyCode::Enter, KeyCode::Char('n')]);
    assert!(screen(&mut app, 100, 16).contains("› beta"));
    press(&mut app, [KeyCode::Esc]);
    assert!(!screen(&mut app, 100, 16).contains("Add current folder"));
}

#[test]
fn folder_browser_requires_two_consecutive_g_keys_to_jump_to_top() {
    let (mut app, _fixture) = folder_browser_fixture(Language::English, true);
    press(&mut app, "Gg".chars().map(KeyCode::Char));
    assert!(screen(&mut app, 100, 16).contains("› zeta"));
    press(&mut app, [KeyCode::Char('g')]);
    assert!(screen(&mut app, 100, 16).contains("› Alpha"));
    press(&mut app, "Ggkg".chars().map(KeyCode::Char));
    assert!(screen(&mut app, 100, 16).contains("› gamma"));
    press(&mut app, [KeyCode::Char('g')]);
    assert!(screen(&mut app, 100, 16).contains("› Alpha"));
    press(&mut app, "Ggxg".chars().map(KeyCode::Char));
    assert!(screen(&mut app, 100, 16).contains("› zeta"));
}

#[test]
fn folder_browser_jumps_to_home_and_adds_current_or_typed_path() {
    let (mut app, fixture) = folder_browser_fixture(Language::English, false);
    let home = fs::canonicalize(fixture.path()).unwrap();
    press(&mut app, [KeyCode::Enter, KeyCode::Left, KeyCode::Enter]);
    press(&mut app, [KeyCode::Char('~')]);
    assert_eq!(
        app.key(KeyCode::Char('A')),
        Some(Action::AddFolder(home.clone()))
    );

    press(&mut app, "m1p".chars().map(KeyCode::Char));
    app.paste("project");
    assert_eq!(
        app.key(KeyCode::Enter),
        Some(Action::AddFolder(home.join("project")))
    );

    press(&mut app, "m1/zz".chars().map(KeyCode::Char));
    press(&mut app, [KeyCode::Esc]);
    assert!(screen(&mut app, 100, 16).contains("Add current folder"));
    press(&mut app, [KeyCode::Esc]);
    assert!(!screen(&mut app, 100, 16).contains("Add current folder"));
}

#[test]
fn folder_browser_scrolls_by_half_of_its_visible_list() {
    let (mut app, fixture) = folder_browser_fixture(Language::English, false);
    let home = fs::canonicalize(fixture.path()).unwrap();
    for index in 0..20 {
        fs::create_dir(home.join(format!("dir-{index:02}"))).unwrap();
    }
    press(&mut app, [KeyCode::Char('~')]);
    screen(&mut app, 100, 16);
    ctrl(&mut app, 'd');
    ctrl(&mut app, 'd');
    ctrl(&mut app, 'u');
    assert_eq!(
        app.key(KeyCode::Char('a')),
        Some(Action::AddFolder(home.join("dir-05")))
    );
}

#[test]
fn folder_browser_handles_a_directory_that_cannot_be_listed() {
    let (mut app, fixture) = folder_browser_fixture(Language::English, false);
    fixture.close().unwrap();
    press(
        &mut app,
        [KeyCode::Char('~'), KeyCode::Enter, KeyCode::Char('a')],
    );
    assert!(screen(&mut app, 100, 16).contains("Unable to read this folder"));
}

#[test]
fn added_folder_can_be_selected_after_catalog_refresh() {
    let (mut app, fixture) = folder_browser_fixture(Language::English, true);
    let home = fs::canonicalize(fixture.path()).unwrap();
    let project = home.join("project");
    let Some(Action::AddFolder(added)) = app.key(KeyCode::Char('a')) else {
        panic!("expected the highlighted folder to be added");
    };
    let added = sheepdg::canonicalize(&added).unwrap();
    let paths = Paths::new(home.clone(), &home, &home);
    let mut state = State::default();
    state.toggle_pin(project.clone());
    state.remember_folder(added.clone());
    app.replace_catalog(Catalog::new(&paths, state, vec![], vec![]));
    assert!(matches!(app.selected(), Some(Row::Folder(folder)) if folder == project));
    app.select_folder(&added);
    assert!(matches!(app.selected(), Some(Row::Folder(folder)) if folder == added));
}

fn selected_index(app: &App) -> usize {
    let selected = app.selected().unwrap();
    app.rows()
        .iter()
        .position(|row| match (row, &selected) {
            (Row::Folder(a), Row::Folder(b)) => a == b,
            (Row::Conversation { entry: a }, Row::Conversation { entry: b }) => {
                a.conversation.key() == b.conversation.key()
            }
            (Row::More { folder: a, .. }, Row::More { folder: b, .. }) => a == b,
            _ => false,
        })
        .unwrap()
}

#[test]
fn vim_list_navigation_uses_the_visible_height_and_cancels_pending_g() {
    let mut app = app(7, false, true);
    screen(&mut app, 100, 14);
    let last = app.rows().len() - 1;
    press(&mut app, "Gg".chars().map(KeyCode::Char));
    assert_eq!(selected_index(&app), last);
    press(&mut app, "kg".chars().map(KeyCode::Char));
    assert_eq!(selected_index(&app), last - 1);
    press(&mut app, [KeyCode::Char('g')]);
    assert_eq!(selected_index(&app), 0);
    ctrl(&mut app, 'd');
    assert_eq!(selected_index(&app), 4);
    ctrl(&mut app, 'u');
    assert_eq!(selected_index(&app), 0);
    ctrl(&mut app, 'u');
    assert_eq!(selected_index(&app), 0);

    press(&mut app, [KeyCode::Char('g')]);
    ctrl(&mut app, 'd');
    press(&mut app, [KeyCode::Char('g')]);
    assert_eq!(selected_index(&app), 4);
    press(&mut app, [KeyCode::Char('g')]);
    assert_eq!(selected_index(&app), 0);
}

#[test]
fn schedules_shortcut_requires_consecutive_g_and_s() {
    let mut app = app(2, false, false);
    assert_eq!(app.key(KeyCode::Char('s')), None);
    assert_eq!(app.key(KeyCode::Char('r')), Some(Action::Refresh));

    press(&mut app, "Ggk".chars().map(KeyCode::Char));
    assert_eq!(selected_index(&app), app.rows().len() - 2);
    assert_eq!(app.key(KeyCode::Char('s')), None);
    assert_eq!(app.key(KeyCode::Char('r')), Some(Action::Refresh));

    press(&mut app, "Ggg".chars().map(KeyCode::Char));
    assert_eq!(selected_index(&app), 0);
    assert_eq!(app.key(KeyCode::Char('g')), None);
    assert_eq!(app.key(KeyCode::Char('s')), Some(Action::RefreshSchedules));
}

#[test]
fn vim_preview_navigation_scrolls_by_lines_and_half_pages() {
    let mut fixture = app(1, false, false);
    press(&mut fixture, [KeyCode::Down]);
    let Some(Row::Conversation { entry }) = fixture.selected() else {
        panic!("expected a conversation");
    };
    let mut conversation = entry.conversation.clone();
    conversation.preview = vec![Message {
        role: Role::Assistant,
        text: (1..=24).map(|line| format!("line {line:02}\n")).collect(),
    }];
    let home = PathBuf::from("/fixture");
    let paths = Paths::new(home.clone(), &home, &home);
    let mut app = App::new(
        Catalog::new(&paths, State::default(), vec![conversation], vec![]),
        home,
    );

    press(&mut app, [KeyCode::Down]);
    assert!(screen(&mut app, 100, 14).contains("line 24"));
    ctrl(&mut app, 'y');
    assert!(!screen(&mut app, 100, 14).contains("line 24"));
    ctrl(&mut app, 'e');
    assert!(screen(&mut app, 100, 14).contains("line 24"));

    press(&mut app, "pgg".chars().map(KeyCode::Char));
    let top = screen(&mut app, 100, 14);
    assert!(top.contains("line 01"));
    assert!(!top.contains("Folders and conversations"));
    assert!(!top.contains("line 08"));
    ctrl(&mut app, 'd');
    assert!(screen(&mut app, 100, 14).contains("line 04"));
    assert!(!screen(&mut app, 100, 14).contains("line 03"));
    ctrl(&mut app, 'y');
    assert!(screen(&mut app, 100, 14).contains("line 03"));
    press(&mut app, [KeyCode::Char(']')]);
    assert!(!screen(&mut app, 100, 14).contains("line 03"));
    press(&mut app, [KeyCode::Char('[')]);
    assert!(screen(&mut app, 100, 14).contains("line 03"));
    ctrl(&mut app, 'e');
    assert!(!screen(&mut app, 100, 14).contains("line 03"));
    ctrl(&mut app, 'u');
    assert!(screen(&mut app, 100, 14).contains("line 01"));
    press(&mut app, [KeyCode::Char('G')]);
    assert!(screen(&mut app, 100, 14).contains("line 24"));
}

#[test]
fn search_navigation_wraps_between_matching_rows() {
    let mut app = app(3, false, true);
    press(&mut app, [KeyCode::Down]);
    let previous = selected_index(&app);
    for key in ['n', 'N'] {
        press(&mut app, [KeyCode::Char(key)]);
        assert_eq!(selected_index(&app), previous);
        assert!(screen(&mut app, 100, 16).contains("No active search"));
    }
    assert_eq!(
        app.key_event(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL)),
        Some(Action::SaveLanguage(Language::TraditionalChinese))
    );
    press(&mut app, [KeyCode::Char('n')]);
    assert!(screen(&mut app, 100, 16).contains("目前沒有搜尋"));

    press(&mut app, "/Chat".chars().map(KeyCode::Char));
    press(
        &mut app,
        [KeyCode::Enter, KeyCode::Char('g'), KeyCode::Char('g')],
    );
    for (key, index) in [('n', 1), ('n', 2), ('n', 3), ('n', 1), ('N', 3), ('N', 2)] {
        press(&mut app, [KeyCode::Char(key)]);
        assert_eq!(selected_index(&app), index);
    }
    press(&mut app, [KeyCode::Esc]);
    press(&mut app, "/farm".chars().map(KeyCode::Char));
    press(
        &mut app,
        [KeyCode::Enter, KeyCode::Char('G'), KeyCode::Char('n')],
    );
    assert_eq!(selected_index(&app), 0);
}

#[test]
fn help_is_localized_scrollable_and_consumes_quit() {
    for (language, title, half_page) in [
        (Language::English, "Keyboard shortcuts", "half a page"),
        (Language::TraditionalChinese, "鍵盤快捷鍵", "半頁"),
    ] {
        let mut app = app_with_state(1, false, false, State::default(), language);
        for close in [KeyCode::Esc, KeyCode::Char('q'), KeyCode::Char('?')] {
            assert_eq!(
                app.key_event(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::SHIFT)),
                None
            );
            let shown = screen(&mut app, 80, 16);
            assert!(shown.contains(title));
            assert!(shown.contains("Ctrl+D"));
            assert!(shown.contains(half_page));
            ctrl(&mut app, 'd');
            assert_ne!(screen(&mut app, 80, 16), shown);
            press(&mut app, [close]);
            assert!(!screen(&mut app, 80, 16).contains(title));
        }
        assert_eq!(app.key(KeyCode::Char('q')), Some(Action::Quit));
    }
}

#[test]
fn vim_bindings_are_text_or_ignored_in_text_entry() {
    let mut app = app(1, false, false);
    let keys = "gggsddGnNc?[]q";
    let type_keys = |app: &mut App| {
        press(app, keys.chars().map(KeyCode::Char));
        for key in ['d', 'u', 'e', 'y'] {
            ctrl(app, key);
        }
    };
    press(&mut app, [KeyCode::Char('/')]);
    type_keys(&mut app);
    assert!(screen(&mut app, 100, 16).contains(keys));
    press(&mut app, [KeyCode::Esc]);

    ctrl(&mut app, 'g');
    type_keys(&mut app);
    assert_eq!(app.key(KeyCode::Enter), Some(Action::Describe(keys.into())));

    press(
        &mut app,
        [KeyCode::Down, KeyCode::Char(' '), KeyCode::Char('2')],
    );
    type_keys(&mut app);
    assert!(matches!(app.key(KeyCode::Enter),
        Some(Action::Rename(_, value)) if value == format!("Chat 1{keys}")));
}

#[test]
fn focus_hint_survives_status_and_window_resize() {
    let mut app = app(2, false, false);
    app.status("Refreshed".into());
    for width in [45, 60, 80, 100] {
        let shown = screen(&mut app, width, 16);
        assert!(shown.contains("Refreshed"));
        assert!(shown
            .lines()
            .last()
            .unwrap()
            .starts_with("F12 Back to list"));
    }
}

#[test]
fn language_shortcut_updates_the_list_and_subsequent_menus() {
    let mut app = app(0, false, false);
    let shortcut = KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL);
    assert!(screen(&mut app, 45, 16).contains("Ctrl+L Language"));

    assert_eq!(
        app.key_event(shortcut),
        Some(Action::SaveLanguage(Language::TraditionalChinese))
    );
    assert_eq!(app.language(), Language::TraditionalChinese);
    let shown = screen(&mut app, 80, 16);
    assert!(shown.contains("尚無對話"));
    assert!(shown.contains("已切換為繁體中文"));
    assert!(shown.contains("Ctrl+L 語言"));

    press(&mut app, [KeyCode::Char('m')]);
    assert!(screen(&mut app, 80, 16).contains("新增資料夾"));
    assert_eq!(app.key_event(shortcut), None);
    press(&mut app, [KeyCode::Esc]);

    assert_eq!(
        app.key_event(shortcut),
        Some(Action::SaveLanguage(Language::English))
    );
    assert_eq!(app.language(), Language::English);
    let shown = screen(&mut app, 80, 16);
    assert!(shown.contains("No conversations yet"));
    assert!(shown.contains("Switched to English"));
}

#[test]
fn empty_list() {
    insta::assert_snapshot!(screen(&mut app(0, false, false), 80, 16));
}

#[test]
fn several_folders() {
    insta::assert_snapshot!(screen(&mut app(2, false, true), 80, 16));
}

#[test]
fn pinned_folders_lead_in_pin_order_and_the_first_row_is_selected() {
    let state = serde_json::from_str(
        r#"{"pinned_folders":["/fixture/Z pinned","/fixture/A pinned"],
            "recent_folders":["/fixture/A pinned","/fixture/work"]}"#,
    )
    .unwrap();
    let mut app = app_with_state(2, true, true, state, Language::default());
    let rows = app.rows();
    let folders: Vec<_> = rows
        .iter()
        .filter_map(|row| match row {
            Row::Folder(folder) => Some(*folder),
            _ => None,
        })
        .collect();
    assert_eq!(
        folders,
        [
            std::path::Path::new("/fixture/Z pinned"),
            std::path::Path::new("/fixture/A pinned"),
            std::path::Path::new("/fixture/farm"),
            std::path::Path::new("/fixture/work")
        ]
    );
    assert!(matches!(app.selected(), Some(Row::Folder(folder)) if folder == folders[0]));
    insta::assert_snapshot!(screen(&mut app, 80, 16));
}

#[test]
fn running_conversation() {
    let mut app = app(2, true, false);
    press(&mut app, [KeyCode::Down]);
    app.sync_stream(
        &PaintFixture {
            address: "t1",
            paint: "\x1b[2J\x1b[1;32mClaude Code\x1b[m\r\n❯ Revise the draft",
            ..Default::default()
        },
        ratatui::layout::Rect::new(0, 0, 80, 16),
    );
    assert!(app.poll_stream().0);
    insta::assert_snapshot!(screen(&mut app, 80, 16));
}

#[test]
fn clicking_a_running_conversation_shows_the_observed_screen_until_edit_paints() {
    let mut app = app(2, true, false);
    let area = Rect::new(0, 0, 80, 16);
    let source = PaintFixture {
        address: "t1",
        paint: "Observed conversation",
        edit_paint: &[
            Some("\x18\x1b[!p\x1b[H\x1b[2J"),
            None,
            Some("Editing conversation\x1b[?9001l"),
        ],
        ..Default::default()
    };
    press(&mut app, [KeyCode::Down]);
    app.sync_stream(&source, area);
    assert!(app.poll_stream().0);
    assert!(screen(&mut app, 80, 16).contains("Observed conversation"));

    click_terminal(&mut app, area, 0);
    app.sync_stream(&source, area);
    let focused = screen(&mut app, 80, 16);
    assert!(focused.contains("Input ·"), "{focused}");
    assert!(focused.contains("Observed conversation"), "{focused}");

    assert!(!app.poll_stream().0);
    assert!(screen(&mut app, 80, 16).contains("Observed conversation"));
    assert!(app.poll_stream().0);
    assert!(screen(&mut app, 80, 16).contains("Editing conversation"));
}

#[test]
fn keys_and_paste_during_focus_are_sent_in_order_using_the_edit_modes() {
    let mut app = app(2, true, false);
    let area = Rect::new(0, 0, 80, 16);
    let source = PaintFixture {
        address: "t1",
        paint: "Observed conversation",
        edit_paint: &[
            Some("\x18\x1b[!p\x1b[H\x1b[2JEditing conversation"),
            None,
            Some("\x1b[?1h\x1b[?2004h\x1b[?9001l"),
        ],
        ..Default::default()
    };
    press(&mut app, [KeyCode::Down]);
    app.sync_stream(&source, area);
    app.poll_stream();
    let Some(Action::Launch(LaunchTarget::Open(key))) = app.key(KeyCode::Enter) else {
        panic!("expected to open the selected conversation");
    };
    let opened = app.observed_conversation(&key).unwrap();
    app.open_terminal(opened, false);
    app.sync_stream(&source, area);

    press(&mut app, [KeyCode::Up]);
    assert!(!app.poll_stream().0);
    app.paste("text");
    press(&mut app, [KeyCode::Char('z')]);
    assert!(source.inputs.borrow().is_empty());

    assert!(app.poll_stream().0);
    press(&mut app, [KeyCode::Enter]);
    assert_eq!(
        *source.inputs.borrow(),
        [
            b"\x1bOA".to_vec(),
            b"\x1b[200~text\x1b[201~".to_vec(),
            b"z".to_vec(),
            b"\r".to_vec(),
        ]
    );
}

#[test]
fn osc8_links_survive_a_split_edit_repaint_until_their_cells_change() {
    let mut app = app(2, true, false);
    let area = Rect::new(0, 0, 80, 16);
    let source = PaintFixture {
        address: "t1",
        paint: "\x1b]8;;relative\x07go\x1b]8;;\x07 \x1b]8;;old\x07old\x1b]8;;\x07 \x1b]8;;gone\x07gone\x1b]8;;\x07",
        edit_paint: &[
            Some("\x18\x1b[!"),
            Some("p\x1b[H\x1b[2Jgo new gone\x1b[?90"),
            None,
            Some("01l\x1b[1;8Hgone"),
        ],
        ..Default::default()
    };
    press(&mut app, [KeyCode::Down]);
    app.sync_stream(&source, area);
    app.poll_stream();
    click_terminal(&mut app, area, 2);
    app.sync_stream(&source, area);

    let link = Some(Action::OpenLink("relative".into()));
    assert!(!app.poll_stream().0);
    assert_eq!(click_terminal(&mut app, area, 0), link);
    assert!(app.poll_stream().0);
    assert_eq!(click_terminal(&mut app, area, 0), link);
    assert_eq!(click_terminal(&mut app, area, 3), None);
    assert_eq!(click_terminal(&mut app, area, 7), None);
}

fn click_terminal(app: &mut App, area: Rect, x: u16) -> Option<Action> {
    let inner = Block::bordered().inner(app.panes(area).1);
    let mut mouse = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: inner.x + x,
        row: inner.y,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(app.mouse(mouse, area), None);
    mouse.kind = MouseEventKind::Up(MouseButton::Left);
    app.mouse(mouse, area)
}

#[test]
fn live_shells_share_folder_order_and_title_search() {
    let home = PathBuf::from("/fixture");
    let paths = Paths::new(home.clone(), &home, &home);
    let mut state = State::default();
    state.toggle_pin(home.join("shells"));
    state.hidden_folders.insert(home.join("hidden"));
    let history = app(1, false, false);
    let Row::Conversation { entry } = &history.rows()[1] else {
        panic!("expected fixture conversation");
    };
    let terminals = [
        r#"{"address":"t26","agent":"bash","state":"live","name":"bash","cwd":"/fixture/farm"}"#,
        r#"{"address":"t27","agent":"zsh","state":"live","name":"phone","title":"Build logs","cwd":"/fixture/shells"}"#,
        r#"{"address":"t28","agent":"fish","state":"live","name":"private","cwd":"/fixture/sheepdg/incognito"}"#,
        r#"{"address":"t29","agent":"sh","state":"live","name":"private child","cwd":"/fixture/sheepdg/incognito/sub"}"#,
        r#"{"address":"t30","agent":"bash","state":"finished","name":"finished","cwd":"/fixture/farm"}"#,
        r#"{"address":"t31","agent":"claude-code","state":"live","name":"external agent","cwd":"/fixture/farm"}"#,
        r#"{"address":"t32","agent":"bash","state":"live","name":"hidden","cwd":"/fixture/hidden"}"#,
        r#"{"address":"t33","agent":"fish","state":"live","name":"fish","cwd":"/fixture/standalone"}"#,
    ]
    .map(|json| serde_json::from_str(json).unwrap())
    .to_vec();
    let mut app = App::new(
        Catalog::new(&paths, state, vec![entry.conversation.clone()], terminals),
        home,
    );
    let list = screen(&mut app, 100, 14);
    assert!(list.contains("● [Shell] Build logs · t27"));
    assert_eq!(app.rows().len(), 7);
    insta::assert_snapshot!(list);
    for (query, count) in [
        ("build logs", 2),
        ("phone", 2),
        ("zsh", 2),
        ("shells", 2),
        ("standalone", 2),
        ("private", 0),
        ("hidden", 0),
    ] {
        press(&mut app, [KeyCode::Char('/')]);
        app.paste(query);
        press(&mut app, [KeyCode::Enter]);
        assert_eq!(app.rows().len(), count, "{query}");
        press(&mut app, [KeyCode::Esc]);
    }
    assert_eq!(app.key(KeyCode::Char('f')), Some(Action::Index));
    press(&mut app, [KeyCode::Char('/')]);
    app.paste("Build logs");
    press(&mut app, [KeyCode::Enter]);
    assert!(app.rows().is_empty());
    press(
        &mut app,
        [
            KeyCode::Esc,
            KeyCode::Char('f'),
            KeyCode::Down,
            KeyCode::Enter,
        ],
    );
    let mut app = app.with_language(Language::TraditionalChinese);
    app.sync_stream(
        &PaintFixture {
            address: "t27",
            paint: "\x1b[2J\x1b[H❯ ",
            ..Default::default()
        },
        ratatui::layout::Rect::new(0, 0, 110, 15),
    );
    assert!(app.poll_stream().0);
    let menu = screen(&mut app, 110, 15);
    assert!(menu.contains("2  關閉終端機"));
    insta::assert_snapshot!("traditional_chinese_shell_menu", menu);
    press(&mut app, [KeyCode::Char('2')]);
    assert!(screen(&mut app, 110, 15).contains("確認關閉終端機"));
}

#[test]
fn live_incognito_terminals_are_focusable_without_listing_their_conversations() {
    struct FakeHerdr(Vec<HcTerminal>);

    impl Herdr for FakeHerdr {
        fn live_terminals(&self) -> sheepdg::error::Result<Vec<HcTerminal>> {
            Ok(self.0.clone())
        }

        fn start(&self, _: StartTerminal<'_>) -> sheepdg::error::Result<OpenedTerminal> {
            panic!("unexpected launch")
        }

        fn label_session(&self, address: &str, id: &str) -> sheepdg::error::Result<()> {
            assert_eq!((address, id), ("t2", "private-claude"));
            Ok(())
        }
    }

    let fixture = tempfile::tempdir_in(".").unwrap();
    let home = fixture.path().canonicalize().unwrap();
    let paths = Paths::new(home.clone(), &home, &home);
    let incognito = paths.incognito_folder();
    let work = home.join("work");
    let claude_work = home.join("wrapper-work");
    let codex = paths.codex_home.join("sessions");
    let claude = paths.claude_home.join("projects/incognito");
    fs::create_dir_all(&codex).unwrap();
    fs::create_dir_all(&claude).unwrap();
    let meta = serde_json::json!({"type":"session_meta","payload":{
        "id":"private-codex","cwd":work,"source":"cli","timestamp":"2026-01-01T00:00:00Z"
    }});
    fs::write(
        codex.join("private.jsonl"),
        format!(
            "{meta}\n{}\n",
            serde_json::json!({"type":"event_msg","payload":{
                "type":"user_message","message":"secret needle"
            }})
        ),
    )
    .unwrap();
    fs::write(
        claude.join("private-claude.jsonl"),
        format!(
            "{}\n",
            serde_json::json!({"type":"user","sessionId":"private-claude",
                "cwd":claude_work,"entrypoint":"cli","timestamp":"2026-01-01T00:00:00Z",
                "message":{"content":"secret needle"}
            })
        ),
    )
    .unwrap();
    let terminals: Vec<HcTerminal> = [
        serde_json::json!({"address":"t1","state":"live","name":"codex-incognito",
        "title":"secret needle","cwd":incognito,"foreground":{"cwd":work},"labels":{
            "sheepdg":"1","agent":"codex-incognito","session_id":"private-codex",
            "launch_ms":"1767225600000"
        }}),
        serde_json::json!({"address":"t2","state":"live","name":"claude-incognito",
            "cwd":incognito,"foreground":{"cwd":claude_work},
            "labels":{"sheepdg":"1","agent":"claude-incognito","launch_ms":"1767225600000"}}),
    ]
    .map(|json| serde_json::from_value(json).unwrap())
    .into();
    let live = Catalog::load_with_text(&paths, &FakeHerdr(terminals.clone()), true).unwrap();
    let mut app = App::new(live, home);
    assert!(app
        .rows()
        .iter()
        .all(|row| !matches!(row, Row::Conversation { .. })));
    assert!(!screen(&mut app, 100, 14).contains("secret needle"));
    press(&mut app, [KeyCode::Char('/')]);
    app.paste("secret needle");
    press(&mut app, [KeyCode::Enter]);
    assert!(app.rows().is_empty());
    press(&mut app, [KeyCode::Esc]);

    for (address, name, id) in [
        ("t1", "codex-incognito", "private-codex"),
        ("t2", "claude-incognito", "private-claude"),
    ] {
        let index = app
            .rows()
            .iter()
            .position(|row| {
                matches!(row, Row::Shell { folder, terminal }
                    if *folder == incognito
                        && terminal.address == address
                        && terminal.session_key().is_some_and(|key| key.id == id))
            })
            .unwrap_or_else(|| panic!("missing live row for {name}"));
        let list = screen(&mut app, 100, 14);
        assert!(list
            .lines()
            .any(|line| line.contains('●') && line.contains(name)));
        press(&mut app, [KeyCode::Char('g'), KeyCode::Char('g')]);
        press(&mut app, std::iter::repeat_n(KeyCode::Down, index));
        press(&mut app, [KeyCode::Enter]);
        app.sync_stream(
            &PaintFixture {
                address,
                edit_paint: &[Some("\x18\x1b[!p\x1b[?9001l")],
                ..Default::default()
            },
            Rect::new(0, 0, 100, 14),
        );
        let focused = screen(&mut app, 100, 14);
        assert!(focused.contains(&format!("Input · {name}")), "{focused}");
        press(&mut app, [KeyCode::F(12)]);
    }

    let assert_no_text_matches = |app: &mut App| {
        press(app, [KeyCode::Char('f'), KeyCode::Char('/')]);
        app.paste("secret needle");
        press(app, [KeyCode::Enter]);
        assert!(app.rows().is_empty());
        press(app, [KeyCode::Esc, KeyCode::Char('f')]);
    };
    assert_no_text_matches(&mut app);

    let mut finished = FakeHerdr(terminals);
    for terminal in &mut finished.0 {
        terminal.state = "finished".into();
    }
    app.replace_catalog(Catalog::load_with_text(&paths, &finished, true).unwrap());
    assert!(app.rows().is_empty());
    assert_no_text_matches(&mut app);
}

#[test]
fn language_shortcut_retranslates_an_existing_connection_error() {
    use sheepdg::stream::{Grid, StreamSource, TerminalStream};

    struct FailedConnection;
    impl StreamSource for FailedConnection {
        fn connect(
            &self,
            _: &str,
            _: bool,
            _: Grid,
        ) -> sheepdg::error::Result<Box<dyn TerminalStream>> {
            sheepdg::bail!("fixture")
        }
    }

    let mut app = app(2, true, false);
    press(&mut app, [KeyCode::Down]);
    app.sync_stream(&FailedConnection, ratatui::layout::Rect::new(0, 0, 80, 16));
    assert!(screen(&mut app, 80, 16).contains("Connection failed"));

    let shortcut = KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL);
    assert_eq!(
        app.key_event(shortcut),
        Some(Action::SaveLanguage(Language::TraditionalChinese))
    );
    assert!(screen(&mut app, 80, 16).contains("無法連接：fixture"));
}

#[test]
fn more_expanded() {
    let mut app = app(7, false, false);
    press(&mut app, [KeyCode::Char('j'); 6]);
    assert!(matches!(app.selected(), Some(Row::More { .. })));
    press(&mut app, [KeyCode::Enter]);
    insta::assert_snapshot!(screen(&mut app, 80, 16));
    press(&mut app, [KeyCode::Enter]);
    assert_eq!(app.rows().len(), 7);
}

#[test]
fn action_menu() {
    let mut app = app(2, false, false);
    press(&mut app, [KeyCode::Down, KeyCode::Char(' ')]);
    insta::assert_snapshot!(screen(&mut app, 80, 16));
    assert!(matches!(
        app.key(KeyCode::Char('1')),
        Some(Action::Launch(LaunchTarget::Open(key))) if key.id == "2"
    ));
}

#[test]
fn new_conversation_menu() {
    let mut app = app(1, false, false);
    press(&mut app, [KeyCode::Char('c')]);
    insta::assert_snapshot!(screen(&mut app, 100, 20));
    assert_eq!(
        app.key(KeyCode::Char('4')),
        Some(Action::Launch(LaunchTarget::New(
            PathBuf::from("/fixture/farm"),
            Program::IncognitoCodex
        )))
    );
}

#[test]
fn search_active() {
    let mut app = app(7, false, true);
    press(&mut app, "/Chat 1".chars().map(KeyCode::Char));
    assert_eq!(app.rows().len(), 2);
    insta::assert_snapshot!(screen(&mut app, 80, 16));
}

#[test]
fn traditional_chinese_search_and_menu() {
    let mut app = app_with_state(
        7,
        false,
        true,
        State::default(),
        Language::TraditionalChinese,
    );
    press(&mut app, "/對話 1".chars().map(KeyCode::Char));
    assert_eq!(app.rows().len(), 2);
    insta::assert_snapshot!("traditional_chinese_search", screen(&mut app, 80, 16));
    press(
        &mut app,
        [KeyCode::Enter, KeyCode::Down, KeyCode::Char(' ')],
    );
    insta::assert_snapshot!("traditional_chinese_menu", screen(&mut app, 80, 16));
}

#[test]
fn keymap_moves_cancels_and_searches() {
    let mut app = app(8, true, false);
    press(
        &mut app,
        [KeyCode::Char('k'), KeyCode::Up, KeyCode::Char('j')],
    );
    assert!(
        matches!(app.selected(), Some(Row::Conversation { entry }) if entry.conversation.id == "1")
    );
    assert!(app
        .rows()
        .iter()
        .any(|row| matches!(row, Row::Conversation { entry } if entry.conversation.id == "8")));
    press(&mut app, [KeyCode::Char(' '), KeyCode::Char('0')]);
    assert!(matches!(
        app.key(KeyCode::Char('o')),
        Some(Action::Launch(LaunchTarget::Open(key))) if key.id == "1"
    ));
    press(&mut app, [KeyCode::Char('/'), KeyCode::Char('q')]);
    assert!(app.rows().is_empty());
    press(&mut app, [KeyCode::Esc]);
    assert!(!app.rows().is_empty());
    assert_eq!(app.key(KeyCode::Char('q')), Some(Action::Quit));
}

#[test]
fn full_text_search_includes_message_text_and_title_search_does_not() {
    let mut app = app_with_state(
        2,
        false,
        false,
        State::default(),
        Language::TraditionalChinese,
    );
    press(
        &mut app,
        [
            KeyCode::Char('/'),
            KeyCode::Char('完'),
            KeyCode::Char('畢'),
            KeyCode::Enter,
        ],
    );
    assert!(app.rows().is_empty());
    assert_eq!(app.key(KeyCode::Char('f')), Some(Action::Index));
    assert_eq!(app.rows().len(), 3);
}

#[test]
fn rename_input() {
    let mut app = app(2, false, false);
    press(
        &mut app,
        [KeyCode::Down, KeyCode::Char(' '), KeyCode::Char('2')],
    );
    insta::assert_snapshot!(screen(&mut app, 100, 16));
    press(&mut app, [KeyCode::Home, KeyCode::Delete]);
    app.paste("新\n");
    assert!(
        matches!(app.key(KeyCode::Enter), Some(Action::Rename(key, value))
        if key.id == "2" && value == "新hat 2")
    );
}

#[test]
fn folder_menu() {
    let mut app = app(2, false, false);
    press(&mut app, [KeyCode::Enter]);
    insta::assert_snapshot!(screen(&mut app, 100, 16));
    assert_eq!(
        app.key(KeyCode::Char('2')),
        Some(Action::Folder(
            PathBuf::from("/fixture/farm"),
            sheepdg::tui::FolderAction::TogglePin
        ))
    );
}

#[test]
fn delete_confirmation() {
    let mut app = app(1, true, false);
    press(
        &mut app,
        [KeyCode::Down, KeyCode::Char(' '), KeyCode::Char('3')],
    );
    let view = screen(&mut app, 100, 16);
    assert!(view.contains("The terminal will close first"));
    insta::assert_snapshot!(view);
    assert!(matches!(app.key(KeyCode::Char('1')), Some(Action::Trash(key, true)) if key.id == "1"));
}

#[test]
fn trash_view() {
    let mut state = State::default();
    let deleted_at = 1_735_689_600_000;
    state.trash(
        &sheepdg::SessionKey {
            agent: Agent::Claude,
            id: "1".into(),
        },
        deleted_at,
    );
    let mut app = app_with_state(2, false, false, state, Language::default());
    press(&mut app, [KeyCode::Char('m'), KeyCode::Char('3')]);
    let view = screen(&mut app, 100, 16);
    let local_date = chrono::DateTime::from_timestamp_millis(deleted_at)
        .unwrap()
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d");
    let date_prefix = format!("{local_date} [Claude]");
    assert!(view.contains(&date_prefix));
    let normalized = view.replace(&date_prefix, "2025-01-01 [Claude]");
    insta::assert_snapshot!(normalized);
    press(&mut app, [KeyCode::Enter, KeyCode::Char('2')]);
    assert!(screen(&mut app, 100, 16).contains("Confirm permanent deletion"));
    press(&mut app, [KeyCode::Char('0'), KeyCode::Enter]);
    assert!(matches!(app.key(KeyCode::Char('1')), Some(Action::Restore(key)) if key.id == "1"));
}

#[test]
fn divider_drag_and_keys_resize_and_preserve_both_panes() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::layout::Rect;

    let mut app = app(2, false, false);
    let area = Rect::new(0, 0, 100, 20);
    let (_, right) = app.panes(area);
    let mouse = |kind, column| MouseEvent {
        kind,
        column,
        row: 5,
        modifiers: KeyModifiers::NONE,
    };
    let left = MouseButton::Left;
    app.mouse(mouse(MouseEventKind::Down(left), right.x), area);
    app.mouse(mouse(MouseEventKind::Drag(left), 60), area);
    assert_eq!(app.panes(area).1.x, 60);
    assert_eq!(
        app.mouse(mouse(MouseEventKind::Up(left), 60), area),
        Some(Action::SaveWidth(60))
    );
    assert_eq!(app.key(KeyCode::Char('<')), Some(Action::SaveWidth(55)));
    assert_eq!(app.panes(Rect::new(0, 0, 200, 20)).1.x, 110);
    for width in [1, 2, 10, 35, 60] {
        let _ = screen(&mut app, width, 10);
    }
}

#[derive(Default)]
struct PaintFixture {
    address: &'static str,
    paint: &'static str,
    edit_paint: &'static [Option<&'static str>],
    inputs: Rc<RefCell<Vec<Vec<u8>>>>,
}

impl StreamSource for PaintFixture {
    fn connect(
        &self,
        address: &str,
        observe: bool,
        _: Grid,
    ) -> sheepdg::error::Result<Box<dyn TerminalStream>> {
        assert_eq!(address, self.address);
        let paint = if observe {
            [Some(self.paint)].into()
        } else {
            assert!(!self.edit_paint.is_empty(), "unexpected edit connection");
            self.edit_paint.iter().copied().collect()
        };
        Ok(Box::new(FixtureStream {
            paint: RefCell::new(paint),
            inputs: (!observe).then(|| self.inputs.clone()),
        }))
    }
}

struct FixtureStream {
    paint: RefCell<VecDeque<Option<&'static str>>>,
    inputs: Option<Rc<RefCell<Vec<Vec<u8>>>>>,
}

impl TerminalStream for FixtureStream {
    fn input(&self, bytes: Vec<u8>) {
        self.inputs
            .as_ref()
            .expect("typed into observer")
            .borrow_mut()
            .push(bytes);
    }
    fn resize(&self, _: Grid) {
        panic!("unexpected resize")
    }
    fn poll(&self) -> sheepdg::error::Result<Option<Update>> {
        Ok(self
            .paint
            .borrow_mut()
            .pop_front()
            .flatten()
            .map(|paint| Update::Paint(paint.as_bytes().to_vec())))
    }
}

#[test]
fn full_text_groups_tool_and_thinking_matches_and_previews_the_hit() {
    use sheepdg::{Herdr, OpenedTerminal, StartTerminal};
    use std::fs;

    struct NoHerdr;
    impl Herdr for NoHerdr {
        fn live_terminals(&self) -> sheepdg::error::Result<Vec<HcTerminal>> {
            Ok(vec![])
        }
        fn start(&self, _: StartTerminal<'_>) -> sheepdg::error::Result<OpenedTerminal> {
            unreachable!()
        }
    }

    let home = tempfile::tempdir_in(".").unwrap();
    let home = home.path().canonicalize().unwrap();
    let paths = Paths::new(home.clone(), &home, &home);
    let project = paths.claude_home.join("projects/fixture");
    let sessions = paths.codex_home.join("sessions");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&sessions).unwrap();
    fs::write(project.join("claude.jsonl"), r#"
{"type":"user","entrypoint":"cli","cwd":"/fixture","message":{"content":"Investigate the database"}}
{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"Consider POOL Timeout behavior"},{"type":"tool_use","name":"Bash","input":{"command":"echo pool timeout"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","content":[{"type":"text","text":"Saw an exact pool timeout"}]}]}}
"#).unwrap();
    fs::write(sessions.join("rollout.jsonl"), r#"
{"type":"session_meta","payload":{"id":"codex","cwd":"/fixture","source":"cli"}}
{"type":"event_msg","payload":{"type":"user_message","message":"Investigate requests"}}
{"type":"response_item","payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"Reasoning on pool timeout"}]}}
{"type":"response_item","payload":{"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"detect pool timeout\"}"}}
{"type":"response_item","payload":{"type":"function_call_output","output":"confirmed pool timeout in Codex"}}
"#).unwrap();
    let mut app = App::new(
        Catalog::load_with_text(&paths, &NoHerdr, true).unwrap(),
        home,
    );
    press(&mut app, [KeyCode::Char('f'), KeyCode::Char('/')]);
    app.paste("pool time");
    press(&mut app, [KeyCode::Enter, KeyCode::Down]);
    assert_eq!(app.rows().len(), 3);
    insta::assert_snapshot!("full_text_hit", screen(&mut app, 100, 16));
    press(&mut app, [KeyCode::Down]);
    assert!(screen(&mut app, 100, 16).contains("Reasoning on pool timeout"));
    for (query, expected) in [
        ("saw an exact", "Saw an exact pool timeout"),
        ("echo pool", "echo pool timeout"),
        ("confirmed pool", "confirmed pool timeout"),
        ("detect pool", "detect pool timeout"),
    ] {
        press(&mut app, [KeyCode::Esc, KeyCode::Char('/')]);
        app.paste(query);
        press(&mut app, [KeyCode::Enter]);
        assert_eq!(app.rows().len(), 2, "{query}");
        if matches!(app.selected(), Some(Row::Folder(_))) {
            press(&mut app, [KeyCode::Down]);
        }
        assert!(screen(&mut app, 100, 16).contains(expected), "{query}");
    }
    press(&mut app, [KeyCode::Esc, KeyCode::Char('/')]);
    app.paste("timeout pool");
    assert!(app.rows().is_empty());
}

#[test]
fn regex_toggle_matches_text_and_reports_invalid_patterns() {
    use crossterm::event::{KeyEvent, KeyModifiers};

    let mut app = app(2, false, false);
    let ctrl_r = KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL);
    press(&mut app, [KeyCode::Char('/')]);
    app.paste("^chat [12]$");
    assert!(app.rows().is_empty());
    assert_eq!(app.key_event(ctrl_r), None);
    assert_eq!(app.rows().len(), 3);
    insta::assert_snapshot!("regex_search", screen(&mut app, 100, 16));

    press(&mut app, [KeyCode::Esc, KeyCode::Char('/')]);
    app.paste("[");
    assert!(screen(&mut app, 100, 16).contains("Invalid regular expression"));
    assert!(app.rows().is_empty());
    assert_eq!(app.key_event(ctrl_r), None);
    assert!(!screen(&mut app, 100, 16).contains("Invalid regular expression"));

    press(&mut app, [KeyCode::Esc]);
    assert_eq!(app.key(KeyCode::Char('f')), Some(Action::Index));
    press(&mut app, [KeyCode::Char('/')]);
    app.paste(r"draft\s+is.*ready\.");
    assert_eq!(app.key_event(ctrl_r), None);
    press(&mut app, [KeyCode::Enter, KeyCode::Down]);
    assert_eq!(app.rows().len(), 3);
    assert!(screen(&mut app, 100, 16).contains("The draft is ready."));
}

#[test]
fn traditional_chinese_description_prompt() {
    use crossterm::event::{KeyEvent, KeyModifiers};

    let mut app = app_with_state(
        1,
        false,
        false,
        State::default(),
        Language::TraditionalChinese,
    );
    assert_eq!(
        app.key_event(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL)),
        None
    );
    app.paste("哪次整理了草稿");
    insta::assert_snapshot!("traditional_chinese_description", screen(&mut app, 80, 16));
    assert_eq!(
        app.key(KeyCode::Enter),
        Some(Action::Describe("哪次整理了草稿".into()))
    );
}

#[test]
fn schedules_view_localizes_details_and_requires_delete_confirmation() {
    use sheepdg::schedules::{self, ScheduleChange};

    let dir = tempfile::tempdir_in(".").unwrap();
    let home = fs::canonicalize(dir.path()).unwrap();
    let paths = Paths::new(home.clone(), &home, &home);
    let database = paths.codex_home.join("sqlite/codex.db");
    fs::create_dir_all(database.parent().unwrap()).unwrap();
    let db = rusqlite::Connection::open(database).unwrap();
    db.execute_batch(
        "CREATE TABLE automations (id TEXT PRIMARY KEY, name TEXT, status TEXT,
            next_run_at INTEGER, last_run_at INTEGER, cwds TEXT, rrule TEXT,
            created_at INTEGER, updated_at INTEGER);
        INSERT INTO automations VALUES ('fixture', 'My schedule', 'PAUSED', 1799000000000,
            NULL, '[\"/work\"]', 'FREQ=DAILY', NULL, NULL);",
    )
    .unwrap();

    for (language, labels) in [
        (
            Language::English,
            [
                "Schedules",
                "Paused",
                "Last run",
                "Next run",
                "restart",
                "Confirm schedule deletion",
            ],
        ),
        (
            Language::TraditionalChinese,
            [
                "排程",
                "已暫停",
                "上次執行",
                "下次執行",
                "重新啟動",
                "確認刪除排程",
            ],
        ),
    ] {
        let mut app = app_with_state(1, false, false, State::default(), language);
        for width in [45, 100] {
            assert!(screen(&mut app, width, 22).contains(&format!("gs {}", labels[0])));
        }
        assert_eq!(app.key(KeyCode::Char('g')), None);
        assert_eq!(app.key(KeyCode::Char('s')), Some(Action::RefreshSchedules));
        let (rows, warnings) = schedules::list(&paths);
        assert!(warnings.is_empty());
        let key = rows[0].key.clone();
        app.update_schedules(rows);
        let shown = screen(&mut app, 100, 22);
        assert!(shown.contains("dd "));
        for text in
            labels[..5]
                .iter()
                .copied()
                .chain(["Codex", "My schedule", "/work", "FREQ=DAILY"])
        {
            assert!(shown.contains(text), "missing {text}: {shown}");
        }

        press(&mut app, [KeyCode::Enter, KeyCode::Char('2')]);
        assert!(screen(&mut app, 100, 22).contains(labels[5]));
        press(&mut app, [KeyCode::Esc, KeyCode::Char('1')]);
        assert_eq!(app.key(KeyCode::Char('r')), Some(Action::RefreshSchedules));
        press(&mut app, [KeyCode::Char(' ')]);
        assert_eq!(
            app.key(KeyCode::Char('1')),
            Some(Action::ChangeSchedule(key.clone(), ScheduleChange::Toggle))
        );
        press(&mut app, [KeyCode::Char('d')]);
        assert!(!screen(&mut app, 100, 22).contains(labels[5]));
        assert_eq!(app.key(KeyCode::Char('r')), Some(Action::RefreshSchedules));
        press(&mut app, [KeyCode::Char('d')]);
        assert!(!screen(&mut app, 100, 22).contains(labels[5]));
        press(&mut app, [KeyCode::Char('d')]);
        assert!(screen(&mut app, 100, 22).contains(labels[5]));
        assert_eq!(
            app.key(KeyCode::Char('1')),
            Some(Action::ChangeSchedule(key, ScheduleChange::Delete))
        );
        press(&mut app, [KeyCode::Esc]);
        assert_eq!(app.key(KeyCode::Char('r')), Some(Action::Refresh));
    }
}

/// main (1) has a fork (2) in another folder and a subagent (3); the
/// fork has a fork of its own (4). 5 is unrelated and newer than main.
fn family(state: State, change: impl FnOnce(&mut Vec<Conversation>)) -> App {
    let home = PathBuf::from("/fixture");
    let paths = Paths::new(home.clone(), &home, &home);
    let row = |id: &str, folder: &str, title: &str, at, parent: Option<&str>| Conversation {
        agent: Agent::Claude,
        id: id.into(),
        folder: home.join(folder),
        native_title: None,
        agent_title: Some(title.into()),
        first_message: None,
        created_at_ms: at,
        updated_at_ms: at,
        preview: Vec::new(),
        parent: parent.map(|id| sheepdg::SessionKey {
            agent: Agent::Claude,
            id: id.into(),
        }),
        subagent: false,
    };
    let mut rows = vec![
        row("1", "farm", "Main", 1, None),
        row("2", "barn", "Fork", 9, Some("1")),
        row("3", "farm", "Survey", 3, Some("1")),
        row("4", "farm", "Grandchild", 4, Some("2")),
        row("5", "farm", "Other", 5, None),
    ];
    rows[2].subagent = true;
    change(&mut rows);
    App::new(Catalog::new(&paths, state, rows, vec![]), home)
}

fn tree(app: &App) -> Vec<(String, usize)> {
    app.rows()
        .iter()
        .filter_map(|row| match row {
            Row::Conversation { entry } => Some((entry.conversation.id.clone(), entry.depth)),
            _ => None,
        })
        .collect()
}

fn ids(app: &App) -> String {
    let mut ids: Vec<_> = tree(app).into_iter().map(|(id, _)| id).collect();
    ids.sort();
    ids.concat()
}

fn select(app: &mut App, id: &str) {
    press(app, [KeyCode::Char('g'), KeyCode::Char('g')]);
    for _ in 0..app.rows().len() {
        if matches!(app.selected(), Some(Row::Conversation { entry }) if entry.conversation.id == id)
        {
            return;
        }
        press(app, [KeyCode::Down]);
    }
    panic!("{id} is not listed");
}

#[test]
fn children_nest_under_their_parent_and_expand_with_arrows() {
    let mut app = family(State::default(), |_| {});
    let row = |id: &str, depth| (id.to_owned(), depth);
    // The latest activity of the whole tree places it above the newer sibling.
    assert_eq!(tree(&app), [row("1", 0), row("5", 0)]);
    assert!(!app
        .rows()
        .iter()
        .any(|row| matches!(row, Row::Folder(path) if path.ends_with("barn"))));

    select(&mut app, "1");
    press(&mut app, [KeyCode::Right, KeyCode::Right, KeyCode::Right]);
    assert_eq!(
        tree(&app),
        [
            row("1", 0),
            row("2", 1),
            row("4", 2),
            row("3", 1),
            row("5", 0)
        ]
    );
    insta::assert_snapshot!("expanded_tree", screen(&mut app, 100, 14));

    select(&mut app, "4");
    press(&mut app, [KeyCode::Left]);
    assert!(
        matches!(app.selected(), Some(Row::Conversation { entry }) if entry.conversation.id == "2")
    );
    press(&mut app, [KeyCode::Left, KeyCode::Left, KeyCode::Left]);
    assert_eq!(tree(&app), [row("1", 0), row("5", 0)]);
    assert!(
        matches!(app.selected(), Some(Row::Conversation { entry }) if entry.conversation.id == "1")
    );
}

#[test]
fn a_child_match_shows_its_parents_and_stays_selected_after_the_search() {
    let mut app = family(State::default(), |_| {});
    press(&mut app, "/Grandchild".chars().map(KeyCode::Char));
    press(&mut app, [KeyCode::Enter]);
    assert_eq!(ids(&app), "124");
    // Parents shown for context are not matches.
    press(
        &mut app,
        [KeyCode::Char('g'), KeyCode::Char('g'), KeyCode::Char('n')],
    );
    assert!(
        matches!(app.selected(), Some(Row::Conversation { entry }) if entry.conversation.id == "4")
    );
    press(&mut app, [KeyCode::Esc]);
    assert!(
        matches!(app.selected(), Some(Row::Conversation { entry }) if entry.conversation.id == "4")
    );
}

#[test]
fn a_folder_match_leaves_trees_collapsed() {
    let mut app = family(State::default(), |_| {});
    press(&mut app, "/farm".chars().map(KeyCode::Char));
    assert_eq!(ids(&app), "15");
}

#[test]
fn conversations_without_a_listed_parent_are_roots_but_subagents_are_not() {
    let mut state = State::default();
    state.trash(
        &sheepdg::SessionKey {
            agent: Agent::Claude,
            id: "1".into(),
        },
        1,
    );
    assert_eq!(ids(&family(state, |_| {})), "25");
    assert_eq!(
        ids(&family(State::default(), |rows| drop(rows.remove(0)))),
        "25"
    );
}

#[test]
fn a_parent_cycle_keeps_every_conversation_reachable() {
    let mut app = family(State::default(), |rows| {
        rows[0].parent = Some(rows[3].key());
        rows[4].parent = Some(rows[4].key());
    });
    for _ in 0..4 {
        for id in ids(&app).chars() {
            select(&mut app, &id.to_string());
            press(&mut app, [KeyCode::Right]);
        }
    }
    assert_eq!(ids(&app), "12345");
}

#[test]
fn subagents_are_preview_only() {
    let mut app = family(State::default(), |_| {});
    select(&mut app, "1");
    press(&mut app, [KeyCode::Right]);
    for key in [KeyCode::Enter, KeyCode::Char('o'), KeyCode::Char(' ')] {
        select(&mut app, "3");
        assert_eq!(app.key(key), None);
        assert!(screen(&mut app, 100, 14).contains("Subagents are preview only"));
        // No menu is open, so its numbers do nothing.
        press(&mut app, [KeyCode::Char('3'), KeyCode::Char('1')]);
    }
    press(&mut app, [KeyCode::Char('p')]);
    assert!(screen(&mut app, 100, 14).contains("Esc"));
}

#[test]
fn usage_page_separates_model_limits_and_switches_between_left_and_used() {
    use sheepdg::usage::{Limit, Reset, Usage, Window};
    let limit = |window, model: Option<&str>, used_percent| Limit {
        window,
        model: model.map(str::to_owned),
        used_percent,
        resets: Some(Reset::Text("Jan 3, 9pm".into())),
    };
    let mut app = app(1, false, false);
    press(&mut app, [KeyCode::Char('g')]);
    assert_eq!(app.key(KeyCode::Char('u')), Some(Action::RefreshUsage));
    app.show_usage(Usage {
        agent: Agent::Codex,
        limits: Err("offline".into()),
        reset_credits: None,
    });
    app.show_usage(Usage {
        agent: Agent::Claude,
        limits: Ok(Some(vec![
            limit(Window::Session, None, 11),
            limit(Window::Week, None, 75),
            limit(Window::Week, Some("Fable"), 100),
        ])),
        reset_credits: None,
    });
    insta::assert_snapshot!("usage_left", screen(&mut app, 80, 16));
    assert_eq!(app.key(KeyCode::Enter), Some(Action::SaveUsageMode(true)));
    let used = screen(&mut app, 80, 16);
    assert!(
        used.contains(" 11% used") && used.contains("100% used"),
        "{used}"
    );
    assert_eq!(
        app.key(KeyCode::Char(' ')),
        Some(Action::SaveUsageMode(false))
    );
    assert_eq!(app.key(KeyCode::Char('r')), Some(Action::RefreshUsage));
    press(&mut app, [KeyCode::Esc]);
    assert!(matches!(app.selected(), Some(Row::Folder(_))));
}

#[test]
fn usage_reset_options_require_confirmation_and_a_visible_line() {
    use sheepdg::usage::{Limit, ResetCredits, Usage, Window};
    let mut app = app(1, false, false);
    press(&mut app, [KeyCode::Char('g')]);
    assert_eq!(app.key(KeyCode::Char('u')), Some(Action::RefreshUsage));
    let codex = |count| Usage {
        agent: Agent::Codex,
        limits: Ok(Some(vec![Limit {
            window: Window::Session,
            model: None,
            used_percent: 40,
            resets: Some(sheepdg::usage::Reset::Text("Jan 3, 9pm".into())),
        }])),
        reset_credits: Some(ResetCredits {
            count,
            first_expiry: None,
        }),
    };
    app.show_usage(codex(2));
    app.show_usage(Usage {
        agent: Agent::Claude,
        limits: Ok(Some(vec![])),
        reset_credits: None,
    });
    screen(&mut app, 80, 16);
    press(&mut app, [KeyCode::Char('1')]);
    let menu = screen(&mut app, 80, 16);
    assert!(
        menu.contains("cannot be undone") && menu.contains("40% used"),
        "{menu}"
    );
    press(&mut app, [KeyCode::Char('0')]);
    let page = screen(&mut app, 36, 18);
    let row = page
        .lines()
        .position(|line| line.contains("1  Use a reset"))
        .unwrap();
    assert_eq!(
        app.mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: 4,
                row: row as u16,
                modifiers: KeyModifiers::NONE,
            },
            Rect::new(0, 0, 36, 18)
        ),
        None,
    );
    assert!(screen(&mut app, 80, 16).contains("cannot be undone"));
    press(&mut app, [KeyCode::Esc, KeyCode::Char('2')]);
    assert!(screen(&mut app, 80, 16).contains("/limit-reset"));
    press(&mut app, [KeyCode::Char('0')]);

    screen(&mut app, 36, 7);
    press(&mut app, [KeyCode::Char('1')]);
    assert!(!screen(&mut app, 80, 16).contains("cannot be undone"));
    app.show_usage(codex(0));
    assert!(screen(&mut app, 80, 16).contains("Resets left: 0"));
    press(&mut app, [KeyCode::Char('1')]);
    assert!(!screen(&mut app, 80, 16).contains("1  Use a reset"));
    assert!(!app.usage_working());
}

fn select_shortcut(app: &mut App, description: &str) {
    press(app, [KeyCode::Char('g'), KeyCode::Char(',')]);
    for _ in 0..60 {
        let page = screen(app, 110, 60);
        if page
            .lines()
            .any(|line| line.contains('›') && line.contains(description))
        {
            return;
        }
        press(app, [KeyCode::Down]);
    }
    panic!("{description} is not on the page: {}", screen(app, 110, 30));
}

#[test]
fn shortcuts_can_be_changed_and_hints_follow() {
    let mut app = app(1, false, false);
    select_shortcut(&mut app, "Open the new-conversation menu");
    press(
        &mut app,
        [KeyCode::Enter, KeyCode::Char('1'), KeyCode::Char('x')],
    );
    let Some(Action::SaveKeys(keys)) = app.key(KeyCode::Enter) else {
        panic!("not saved")
    };
    assert_eq!(keys["new"], ["x"]);
    select_shortcut(&mut app, "Search titles and folders");
    press(
        &mut app,
        [KeyCode::Enter, KeyCode::Char('1'), KeyCode::Char('g')],
    );
    let Some(Action::SaveKeys(keys)) = app.key(KeyCode::Char('x')) else {
        panic!("not saved")
    };
    assert_eq!(keys["search"], ["gx"]);
    press(&mut app, [KeyCode::Esc, KeyCode::Char('c')]);
    let list = screen(&mut app, 120, 20);
    assert!(
        list.contains("x New") && list.contains("gx Search"),
        "{list}"
    );
    press(
        &mut app,
        [KeyCode::Char('g'), KeyCode::Char('x'), KeyCode::Char('q')],
    );
    assert!(screen(&mut app, 120, 20).contains("q▏"));

    // The saved form restores the same keys.
    let mut app = self::app(1, false, false).with_keys(&keys);
    assert!(screen(&mut app, 120, 20).contains("gx Search"));
}

#[test]
fn a_conflicting_shortcut_is_refused_until_the_user_decides() {
    let mut app = app(1, false, false);
    select_shortcut(&mut app, "Open the new-conversation menu");
    press(
        &mut app,
        [
            KeyCode::Enter,
            KeyCode::Char('1'),
            KeyCode::Char('f'),
            KeyCode::Enter,
        ],
    );
    insta::assert_snapshot!("shortcut_conflict", screen(&mut app, 100, 24));
    // Cancelling keeps both; moving the key leaves the other without one.
    press(&mut app, [KeyCode::Esc, KeyCode::Enter, KeyCode::Char('1')]);
    press(&mut app, [KeyCode::Char('f'), KeyCode::Enter]);
    let Some(Action::SaveKeys(keys)) = app.key(KeyCode::Char('2')) else {
        panic!("not saved")
    };
    assert_eq!(keys["new"], ["f"]);
    assert!(keys["full_text"].is_empty());

    // Fixed keys and the only way to quit cannot be taken.
    for key in ['3', 'q'] {
        press(
            &mut app,
            [KeyCode::Enter, KeyCode::Char('1'), KeyCode::Char(key)],
        );
        press(&mut app, [KeyCode::Enter, KeyCode::Char('2')]);
        assert!(
            screen(&mut app, 100, 24).contains("Shortcut conflict"),
            "{key}"
        );
        press(&mut app, [KeyCode::Esc]);
    }

    press(&mut app, [KeyCode::Char('R')]);
    assert_eq!(
        app.key(KeyCode::Char('1')),
        Some(Action::SaveKeys(Default::default()))
    );
}

#[test]
fn invalid_saved_shortcuts_warn_and_use_the_defaults() {
    let keys = [("search".to_owned(), vec!["f".to_owned()])].into();
    let mut app = app(1, false, false).with_keys(&keys);
    let list = screen(&mut app, 120, 20);
    assert!(list.contains("Fix these in config.toml: search"), "{list}");
    press(&mut app, [KeyCode::Char('/'), KeyCode::Char('z')]);
    assert!(screen(&mut app, 120, 20).contains("z▏"));
}

#[test]
fn staying_awake_is_off_until_turned_on_in_manage() {
    let mut app = app(1, false, false);
    assert!(!app.wants_awake());
    press(&mut app, [KeyCode::Char('m')]);
    assert!(screen(&mut app, 100, 24).contains("Stay awake while agents work: off"));
    assert_eq!(
        app.key(KeyCode::Char('6')),
        Some(Action::SaveKeepAwake(true))
    );
    assert!(screen(&mut app, 100, 24).contains("Stay awake while agents work: on"));
}

#[test]
fn the_computer_stays_awake_only_while_an_agent_works() {
    let home = PathBuf::from("/fixture");
    let paths = Paths::new(home.clone(), &home, &home);
    for (state, awake) in [("working", true), ("idle", false), ("done", false)] {
        let terminal: HcTerminal = serde_json::from_str(&format!(
            r#"{{"address":"t1","state":"live","labels":{{}},"status":{{"state":"{state}"}}}}"#
        ))
        .unwrap();
        let catalog = Catalog::new(&paths, State::default(), vec![], vec![terminal]);
        let app = App::new(catalog, home.clone());
        assert!(!app.wants_awake());
        assert_eq!(app.with_keep_awake(true).wants_awake(), awake, "{state}");
    }
}
