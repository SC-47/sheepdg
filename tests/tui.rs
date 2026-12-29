use std::{
    cell::{Cell, RefCell},
    fs,
    hash::{Hash, Hasher},
    io::Write,
    path::PathBuf,
    rc::Rc,
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{backend::TestBackend, layout::Rect, widgets::Block, Terminal};
use sheepdg::{
    stream::{Grid, StreamSource, TerminalStream, Update},
    tui::{Action, App, LaunchTarget, Program, Row},
    Agent, Catalog, Config, Conversation, HcTerminal, Herdr, Language, OpenedTerminal, Paths,
    Setting, StartTerminal, State, Store, UsageCornerAgent,
};

/// Writes messages into a file that lasts as long as the build folder.
fn transcript(rows: impl Iterator<Item = serde_json::Value>) -> PathBuf {
    let text: String = rows.map(|row| format!("{row}\n")).collect();
    let mut hash = std::hash::DefaultHasher::new();
    text.hash(&mut hash);
    let name = format!("{:016x}.jsonl", hash.finish());
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    // Tests run at once, so never show a half-written file.
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap()).unwrap();
    file.write_all(text.as_bytes()).unwrap();
    file.persist(&path).unwrap();
    path
}

fn claude_transcript(messages: &[(&str, &str)]) -> PathBuf {
    transcript(
        messages
            .iter()
            .map(|(role, text)| serde_json::json!({"type": role, "message": {"content": text}})),
    )
}

fn codex_transcript(request: &str, reply: &str) -> PathBuf {
    let rows = [("user_message", request), ("agent_message", reply)];
    transcript(rows.into_iter().map(|(kind, text)| {
        serde_json::json!({"type": "event_msg", "payload": {"type": kind, "message": text}})
    }))
}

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
            transcript: Some(if i % 2 == 1 {
                claude_transcript(&[("user", request), ("assistant", reply)])
            } else {
                codex_transcript(request, reply)
            }),
            parent: None,
            subagent: false,
            run_active: false,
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
    language.show();
    App::new(Catalog::new(&paths, state, rows, terminals), home)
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
        state.toggle_pin(home.join("project"));
    }
    let catalog = Catalog::new(&paths, state, vec![], vec![]);
    language.show();
    let mut app = App::new(catalog, home);
    press(&mut app, "m1".chars().map(KeyCode::Char));
    (app, fixture)
}

/// Starts a conversation from the menu of the folder that was just chosen.
fn chosen_folder(app: &mut App) -> PathBuf {
    press(app, [KeyCode::Char('1')]);
    match app.key(KeyCode::Char('1')) {
        Some(Action::Launch(LaunchTarget::New(folder, Program::Agent(Agent::Claude)))) => folder,
        other => panic!("no folder chosen: {other:?}"),
    }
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
fn folder_browser_navigates_and_opens_the_highlighted_directory() {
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
    press(&mut app, "h. ".chars().map(KeyCode::Char));
    assert!(!screen(&mut app, 100, 16).contains("Use current folder"));
    assert_eq!(chosen_folder(&mut app), project.join(".git"));
}

#[test]
fn folder_browser_search_moves_from_the_cursor_and_wraps_without_filtering() {
    let (mut app, _fixture) = folder_browser_fixture(Language::English, true);
    press(&mut app, "j/".chars().map(KeyCode::Char));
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

    // An empty query repeats the last one.
    press(&mut app, [KeyCode::Char('/'), KeyCode::Enter]);
    assert!(screen(&mut app, 100, 16).contains("› beta"));
    press(&mut app, "/gamma".chars().map(KeyCode::Char));
    press(&mut app, [KeyCode::Esc]);
    assert!(screen(&mut app, 100, 16).contains("› beta"));
    press(&mut app, "/missing".chars().map(KeyCode::Char));
    press(&mut app, [KeyCode::Enter]);
    assert!(screen(&mut app, 100, 16).contains("› beta"));
    press(&mut app, [KeyCode::Esc]);
    assert!(!screen(&mut app, 100, 16).contains("Use current folder"));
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
fn folder_browser_jumps_to_home_and_opens_current_or_typed_path() {
    let (mut app, fixture) = folder_browser_fixture(Language::English, false);
    let home = fs::canonicalize(fixture.path()).unwrap();
    press(&mut app, [KeyCode::Enter, KeyCode::Left, KeyCode::Enter]);
    press(&mut app, "~A".chars().map(KeyCode::Char));
    assert_eq!(chosen_folder(&mut app), home);

    for (typed, status) in [
        ("missing", "does not exist"),
        ("project/notes.txt", "not a folder"),
    ] {
        press(&mut app, "m1:".chars().map(KeyCode::Char));
        app.paste(typed);
        press(&mut app, [KeyCode::Enter]);
        assert!(screen(&mut app, 100, 16).contains(status), "{typed}");
    }
    press(&mut app, "m1:".chars().map(KeyCode::Char));
    app.paste("project");
    press(&mut app, [KeyCode::Enter]);
    assert_eq!(chosen_folder(&mut app), home.join("project"));

    press(&mut app, "m1/zz".chars().map(KeyCode::Char));
    press(&mut app, [KeyCode::Esc]);
    assert!(screen(&mut app, 100, 16).contains("Use current folder"));
    press(&mut app, [KeyCode::Esc]);
    assert!(!screen(&mut app, 100, 16).contains("Use current folder"));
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
    press(&mut app, [KeyCode::Char('a')]);
    assert_eq!(chosen_folder(&mut app), home.join("dir-05"));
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

fn selected_index(app: &App) -> usize {
    let selected = app.selected().unwrap();
    app.rows()
        .iter()
        .position(|row| match (row, &selected) {
            (Row::Folder(a, _), Row::Folder(b, _)) => a == b,
            (Row::Conversation { entry: a, .. }, Row::Conversation { entry: b, .. }) => {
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
fn the_preview_scrolls_by_lines() {
    let mut fixture = app(1, false, false);
    press(&mut fixture, [KeyCode::Down]);
    let Some(Row::Conversation { entry, .. }) = fixture.selected() else {
        panic!("expected a conversation");
    };
    let mut conversation = entry.conversation.clone();
    let lines: String = (1..=24).map(|line| format!("line {line:02}\n")).collect();
    conversation.transcript = Some(claude_transcript(&[("assistant", &lines)]));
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

    press(&mut app, "[[".chars().map(KeyCode::Char));
    assert!(!screen(&mut app, 100, 14).contains("line 23"));
    press(&mut app, "]]".chars().map(KeyCode::Char));
    assert!(screen(&mut app, 100, 14).contains("line 24"));
}

#[test]
fn the_shortcut_page_lists_every_key_in_both_languages() {
    for (language, title, fixed) in [
        (Language::English, "Keyboard shortcuts", "cannot be changed"),
        (Language::TraditionalChinese, "快捷鍵", "無法修改"),
    ] {
        let mut app = app_with_state(1, false, false, State::default(), language);
        let question = KeyEvent::new(KeyCode::Char('?'), KeyModifiers::SHIFT);
        assert_eq!(app.key_event(question), None);
        let shown = screen(&mut app, 80, 50);
        assert!(shown.contains(title) && shown.contains("Ctrl+D"), "{shown}");
        press(
            &mut app,
            [KeyCode::Char('G'), KeyCode::Char('k'), KeyCode::Enter],
        );
        assert!(screen(&mut app, 80, 50).contains(fixed));
        press(&mut app, [KeyCode::Esc]);
        assert_eq!(app.key(KeyCode::Char('q')), Some(Action::Quit));
    }
}

#[test]
fn vim_bindings_are_text_or_ignored_in_text_entry() {
    let mut app = app(1, false, false);
    let keys = "gggsGc?[]q";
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

fn settings_paths() -> (tempfile::TempDir, Paths) {
    let fixture = tempfile::tempdir_in(".").unwrap();
    let home = fixture.path().canonicalize().unwrap();
    let paths = Paths::new(home.clone(), &home, &home);
    (fixture, paths)
}

fn change_setting(app: &mut App, paths: &Paths, setting: Setting) {
    assert_eq!(app.key(KeyCode::Enter), Some(Action::SaveSetting(setting)));
    app.save_setting(paths, setting).unwrap();
}

#[test]
fn switching_the_language_updates_the_list_and_subsequent_menus() {
    let (_fixture, paths) = settings_paths();
    let mut app = app(0, false, false);
    press(&mut app, [KeyCode::Char('m'), KeyCode::Char('6')]);
    change_setting(
        &mut app,
        &paths,
        Setting::Language(Language::TraditionalChinese),
    );
    assert!(screen(&mut app, 80, 16).contains("語言: zh-TW"));
    assert_eq!(
        Config::load(&paths).unwrap().language,
        Language::TraditionalChinese
    );
    press(&mut app, [KeyCode::Esc]);
    assert!(screen(&mut app, 80, 16).contains("尚無對話"));
    press(&mut app, [KeyCode::Char('m'), KeyCode::Char('6')]);
    change_setting(&mut app, &paths, Setting::Language(Language::English));
    press(&mut app, [KeyCode::Esc]);
    assert!(screen(&mut app, 80, 16).contains("No conversations yet"));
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
            "recent_folders":["/fixture/ignored"]}"#,
    )
    .unwrap();
    let mut app = app_with_state(2, true, true, state, Language::default());
    let rows = app.rows();
    let folders: Vec<_> = rows
        .iter()
        .filter_map(|row| match row {
            Row::Folder(folder, _) => Some(*folder),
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
    assert!(matches!(app.selected(), Some(Row::Folder(folder, _)) if folder == folders[0]));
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
fn selecting_a_running_conversation_observes_until_it_has_the_keyboard() {
    let mut app = app(2, true, false);
    let area = Rect::new(0, 0, 80, 16);
    let source = PaintFixture {
        address: "t1",
        paint: "Running tests",
        ..Default::default()
    };
    press(&mut app, [KeyCode::Down]);
    app.sync_stream(&source, area);
    assert!(app.poll_stream().0);
    let inner = Block::bordered().inner(app.panes(area).1);
    assert_eq!(
        *source.sizes.borrow(),
        [(Grid::new(inner.width, inner.height), true)]
    );
    let watching = screen(&mut app, 80, 16);
    assert!(watching.contains("Watching ·") && watching.contains("Running tests"));
    app.paste("not for the program");
    assert!(source.inputs.borrow().is_empty());

    click_terminal(&mut app, area, 0);
    app.sync_stream(&source, area);
    let typing = screen(&mut app, 80, 16);
    assert!(typing.contains("Input ·") && typing.contains("Running tests"));
    press(&mut app, [KeyCode::Char('z')]);
    assert!(app.poll_stream().0);
    assert_eq!(*source.inputs.borrow(), [b"z".to_vec()]);
    assert_eq!(
        *source.sizes.borrow(),
        [
            (Grid::new(inner.width, inner.height), true),
            (Grid::new(inner.width, inner.height), false)
        ]
    );
}

#[test]
fn input_before_the_first_paint_is_sent_in_order_using_its_modes() {
    let mut app = app(2, true, false);
    let area = Rect::new(0, 0, 80, 16);
    let source = PaintFixture {
        address: "t1",
        paint: "Running tests\x1b[?1h\x1b[?2004h",
        ..Default::default()
    };
    press(&mut app, [KeyCode::Down]);
    app.sync_stream(&source, area);
    assert_eq!(app.key(KeyCode::Enter), None);
    app.sync_stream(&source, area);

    press(&mut app, [KeyCode::Up]);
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
    let Row::Conversation { entry, .. } = &history.rows()[1] else {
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
    press(&mut app, [KeyCode::Down]);
    Language::TraditionalChinese.show();
    press(&mut app, [KeyCode::Char(' ')]);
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
    let codex = paths.agent_home(Agent::Codex).join("sessions");
    let claude = paths.agent_home(Agent::Claude).join("projects/incognito");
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
    let live = Catalog::load(&paths, &FakeHerdr(terminals.clone())).unwrap();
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
                matches!(row, Row::Shell { folder, terminal, .. }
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
                ..Default::default()
            },
            Rect::new(0, 0, 100, 14),
        );
        let focused = screen(&mut app, 100, 14);
        assert!(focused.contains(&format!("Input · {name}")), "{focused}");
        press(&mut app, [KeyCode::F(12)]);
    }

    let mut finished = FakeHerdr(terminals);
    for terminal in &mut finished.0 {
        terminal.state = "finished".into();
    }
    app.replace_catalog(Catalog::load(&paths, &finished).unwrap());
    assert!(app.rows().is_empty());
    press(&mut app, [KeyCode::Char('/')]);
    app.paste("secret needle");
    press(&mut app, [KeyCode::Enter]);
    assert!(app.rows().is_empty());
}

#[test]
fn switching_the_language_retranslates_an_existing_connection_error() {
    use sheepdg::stream::{Grid, StreamSource, TerminalStream};

    struct FailedConnection;
    impl StreamSource for FailedConnection {
        fn connect(
            &self,
            _: &str,
            _: Grid,
            _: bool,
        ) -> sheepdg::error::Result<Box<dyn TerminalStream>> {
            sheepdg::bail!("fixture")
        }
    }

    let mut app = app(2, true, false);
    press(&mut app, [KeyCode::Down]);
    app.sync_stream(&FailedConnection, ratatui::layout::Rect::new(0, 0, 80, 16));
    assert!(screen(&mut app, 80, 16).contains("Connection failed"));

    let (_fixture, paths) = settings_paths();
    press(&mut app, [KeyCode::Char('m'), KeyCode::Char('6')]);
    change_setting(
        &mut app,
        &paths,
        Setting::Language(Language::TraditionalChinese),
    );
    press(&mut app, [KeyCode::Esc]);
    assert!(screen(&mut app, 80, 16).contains("無法連接：fixture"));
}

#[test]
fn opening_a_conversation_retries_a_failed_connection() {
    struct FailedConnection;
    impl StreamSource for FailedConnection {
        fn connect(
            &self,
            _: &str,
            _: Grid,
            _: bool,
        ) -> sheepdg::error::Result<Box<dyn TerminalStream>> {
            sheepdg::bail!("fixture")
        }
    }

    let mut app = app(2, true, false);
    let area = Rect::new(0, 0, 80, 16);
    let source = PaintFixture {
        address: "t1",
        paint: "Running tests",
        ..Default::default()
    };
    press(&mut app, [KeyCode::Down]);
    app.sync_stream(&FailedConnection, area);
    app.sync_stream(&source, area);
    assert!(screen(&mut app, 80, 16).contains("Connection failed"));
    press(&mut app, [KeyCode::Enter]);
    app.sync_stream(&source, area);
    app.poll_stream();
    assert!(screen(&mut app, 80, 16).contains("Running tests"));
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
    // Quitting never needs the menu to be closed first.
    assert_eq!(app.key(KeyCode::Char('q')), Some(Action::Quit));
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
            Program::Incognito(Agent::Codex)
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
        matches!(app.selected(), Some(Row::Conversation { entry, .. }) if entry.conversation.id == "1")
    );
    assert!(app
        .rows()
        .iter()
        .any(|row| matches!(row, Row::Conversation { entry, .. } if entry.conversation.id == "8")));
    press(&mut app, [KeyCode::Char(' '), KeyCode::Char('0')]);
    assert_eq!(app.key(KeyCode::Enter), None);
    press(&mut app, [KeyCode::F(12), KeyCode::Down]);
    assert!(matches!(
        app.key(KeyCode::Enter),
        Some(Action::Launch(LaunchTarget::Open(key))) if key.id != "1"
    ));
    press(&mut app, [KeyCode::Char('/'), KeyCode::Char('q')]);
    assert!(app.rows().is_empty());
    press(&mut app, [KeyCode::Esc]);
    assert!(!app.rows().is_empty());
    assert_eq!(app.key(KeyCode::Char('q')), Some(Action::Quit));
}

#[test]
fn title_search_does_not_match_message_text() {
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

const GROUPS: &str = r#"{
    "groups": [
        {"name": "Projects", "folders": ["/fixture/farm", "/elsewhere/empty", "/fixture/hidden"]},
        {"name": "Archive", "folders": ["/fixture/farm"], "collapsed": true}
    ],
    "pinned_folders": ["/fixture/extra", "/fixture/work", "/fixture/farm"],
    "hidden_folders": ["/fixture/hidden"]
}"#;

#[test]
fn group_list_and_menus() {
    let state = serde_json::from_str(GROUPS).unwrap();
    let mut app = app_with_state(1, false, true, state, Language::English);
    insta::assert_snapshot!("groups_list", screen(&mut app, 100, 16));
    press(&mut app, [KeyCode::Char(' ')]);
    insta::assert_snapshot!("group_menu", screen(&mut app, 100, 16));
    press(&mut app, [KeyCode::Char('2')]);
    insta::assert_snapshot!("dissolve_group_confirmation", screen(&mut app, 100, 16));
    press(
        &mut app,
        [KeyCode::Char('0'), KeyCode::Down, KeyCode::Char(' ')],
    );
    insta::assert_snapshot!("grouped_folder_menu", screen(&mut app, 100, 16));
    press(
        &mut app,
        [
            KeyCode::Char('0'),
            KeyCode::Down,
            KeyCode::Down,
            KeyCode::Char(' '),
            KeyCode::Char('4'),
        ],
    );
    insta::assert_snapshot!("add_to_group_menu", screen(&mut app, 100, 16));
}

#[test]
fn group_search_opens_matches_and_restores_saved_collapse() {
    let state = serde_json::from_str(GROUPS).unwrap();
    let mut app = app_with_state(1, false, true, state, Language::English);
    press(&mut app, [KeyCode::Char('/')]);
    app.paste("chat 1");
    press(&mut app, [KeyCode::Enter]);
    let view = screen(&mut app, 100, 16);
    assert!(view.contains("▾ Projects"));
    assert!(view.contains("▾ Archive"));
    assert_eq!(view.matches("[Claude] Chat 1").count(), 2);
    assert!(!view.contains("/elsewhere/empty"));
    press(&mut app, "h".chars().map(KeyCode::Char));
    assert_eq!(
        screen(&mut app, 100, 16).matches("[Claude] Chat 1").count(),
        1
    );
    press(
        &mut app,
        [KeyCode::Right, KeyCode::Char('G'), KeyCode::Char('/')],
    );
    app.paste(" ");
    press(&mut app, [KeyCode::Enter]);
    assert!(matches!(
        app.selected(),
        Some(Row::Conversation {
            group: Some("Archive"),
            ..
        })
    ));
    press(&mut app, [KeyCode::Esc]);
    let view = screen(&mut app, 100, 16);
    assert!(view.contains("▸ Archive"));
    assert_eq!(view.matches("[Claude] Chat 1").count(), 1);
}

#[test]
fn group_edits_round_trip_through_the_store() {
    let fixture = tempfile::tempdir_in(".").unwrap();
    let home = fixture.path().canonicalize().unwrap();
    let paths = Paths::new(home.clone(), &home, &home);
    let store = Store::new(&paths);
    fs::create_dir_all(&paths.data_dir).unwrap();
    fs::write(paths.data_dir.join("state.json"), r#"{"renames": {}}"#).unwrap();
    let mut app = app_with_state(1, false, true, store.load().unwrap(), Language::English);
    let apply = |app: &mut App, key| {
        let Some(Action::Group(change)) = app.key(key) else {
            panic!("expected a group action");
        };
        change.save(&store)
    };
    let load = || app_with_state(1, false, true, store.load().unwrap(), Language::English);
    press(&mut app, " 41".chars().map(KeyCode::Char));
    app.paste("   ");
    assert!(apply(&mut app, KeyCode::Enter).is_err());
    press(&mut app, " 41".chars().map(KeyCode::Char));
    app.paste(" Projects ");
    apply(&mut app, KeyCode::Enter).unwrap();

    let mut app = load();
    apply(&mut app, KeyCode::Left).unwrap();
    let mut app = load();
    assert!(screen(&mut app, 100, 16).contains("▸ Projects"));
    apply(&mut app, KeyCode::Char('l')).unwrap();
    let mut app = load();
    press(&mut app, " 1".chars().map(KeyCode::Char));
    app.paste(" v2");
    apply(&mut app, KeyCode::Enter).unwrap();

    let mut app = load();
    press(&mut app, [KeyCode::Char('G'), KeyCode::Up]);
    press(&mut app, " 4".chars().map(KeyCode::Char));
    apply(&mut app, KeyCode::Char('1')).unwrap();
    let mut app = load();
    let view = screen(&mut app, 100, 16);
    assert!(view.contains("▾ Projects v2"));
    assert!(view.find("  ~/farm").unwrap() < view.find("  ~/work").unwrap());
    press(&mut app, [KeyCode::Down]);
    press(&mut app, " 41".chars().map(KeyCode::Char));
    app.paste("Projects v2");
    assert!(apply(&mut app, KeyCode::Enter).is_err());
    press(&mut app, [KeyCode::Char(' ')]);
    apply(&mut app, KeyCode::Char('5')).unwrap();
    let mut app = load();
    press(&mut app, [KeyCode::Down, KeyCode::Char(' ')]);
    apply(&mut app, KeyCode::Char('5')).unwrap();
    let mut app = load();
    let state = serde_json::to_value(store.load().unwrap()).unwrap();
    assert_eq!(state["groups"][0]["folders"], serde_json::json!([]));
    press(&mut app, " 2".chars().map(KeyCode::Char));
    apply(&mut app, KeyCode::Char('1')).unwrap();
    let view = screen(&mut load(), 100, 16);
    assert!(!view.contains("Projects"));
    assert!(view.contains("[Claude] Chat 1"));
    assert!(view.contains("[Claude] Work notes"));
}

#[test]
fn group_menu_traditional_chinese() {
    let state = serde_json::from_str(r#"{"groups":[{"name":"專案","folders":["/fixture/牧場"]}]}"#)
        .unwrap();
    let mut app = app_with_state(1, false, false, state, Language::TraditionalChinese);
    press(&mut app, [KeyCode::Char(' ')]);
    insta::assert_snapshot!(screen(&mut app, 100, 16));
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
    assert!(
        matches!(app.key(KeyCode::Char('1')), Some(Action::Trash(key, true, false)) if key.id == "1")
    );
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
    sizes: RefCell<Vec<(Grid, bool)>>,
    inputs: Rc<RefCell<Vec<Vec<u8>>>>,
}

impl StreamSource for PaintFixture {
    fn connect(
        &self,
        address: &str,
        size: Grid,
        observe: bool,
    ) -> sheepdg::error::Result<Box<dyn TerminalStream>> {
        assert_eq!(address, self.address);
        self.sizes.borrow_mut().push((size, observe));
        Ok(Box::new(FixtureStream {
            paint: Cell::new(Some(self.paint)),
            inputs: self.inputs.clone(),
        }))
    }
}

struct FixtureStream {
    paint: Cell<Option<&'static str>>,
    inputs: Rc<RefCell<Vec<Vec<u8>>>>,
}

impl TerminalStream for FixtureStream {
    fn input(&self, bytes: Vec<u8>) {
        self.inputs.borrow_mut().push(bytes);
    }
    fn resize(&self, _: Grid) {}
    fn poll(&self) -> sheepdg::error::Result<Option<Update>> {
        Ok(self
            .paint
            .take()
            .map(|paint| Update::Paint(paint.as_bytes().to_vec())))
    }
}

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
        transcript: None,
        parent: parent.map(|id| sheepdg::SessionKey {
            agent: Agent::Claude,
            id: id.into(),
        }),
        subagent: false,
        run_active: false,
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
            Row::Conversation { entry, .. } => Some((entry.conversation.id.clone(), entry.depth)),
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
        if matches!(app.selected(), Some(Row::Conversation { entry, .. }) if entry.conversation.id == id)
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
        .any(|row| matches!(row, Row::Folder(path, _) if path.ends_with("barn"))));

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
        matches!(app.selected(), Some(Row::Conversation { entry, .. }) if entry.conversation.id == "2")
    );
    press(&mut app, [KeyCode::Left, KeyCode::Left, KeyCode::Left]);
    assert_eq!(tree(&app), [row("1", 0), row("5", 0)]);
    assert!(
        matches!(app.selected(), Some(Row::Conversation { entry, .. }) if entry.conversation.id == "1")
    );
}

#[test]
fn a_child_match_shows_its_parents_and_stays_selected_after_the_search() {
    let mut app = family(State::default(), |_| {});
    press(&mut app, "/Grandchild".chars().map(KeyCode::Char));
    press(&mut app, [KeyCode::Enter]);
    assert_eq!(ids(&app), "124");
    press(&mut app, [KeyCode::Char('G')]);
    assert!(
        matches!(app.selected(), Some(Row::Conversation { entry, .. }) if entry.conversation.id == "4")
    );
    press(&mut app, [KeyCode::Esc]);
    assert!(
        matches!(app.selected(), Some(Row::Conversation { entry, .. }) if entry.conversation.id == "4")
    );
}

#[test]
fn a_search_result_tree_can_be_collapsed_and_reopened() {
    let mut app = family(State::default(), |_| {});
    press(&mut app, "/Grandchild".chars().map(KeyCode::Char));
    press(&mut app, [KeyCode::Enter]);
    select(&mut app, "1");
    assert_eq!(ids(&app), "124");

    press(&mut app, [KeyCode::Left]);
    assert_eq!(ids(&app), "1");
    assert!(
        matches!(app.selected(), Some(Row::Conversation { entry, .. })
        if entry.conversation.id == "1" && entry.child_count == 1 && !entry.expanded)
    );

    press(&mut app, [KeyCode::Right]);
    assert_eq!(ids(&app), "124");
    assert!(
        matches!(app.selected(), Some(Row::Conversation { entry, .. })
        if entry.conversation.id == "1" && entry.expanded)
    );

    press(&mut app, [KeyCode::Left, KeyCode::Esc]);
    press(&mut app, "/Survey".chars().map(KeyCode::Char));
    press(&mut app, [KeyCode::Enter]);
    assert_eq!(ids(&app), "13");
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
fn recorded_codex_run_shows_its_steps_under_claude() {
    use serde_json::json;

    struct NoTerminals;
    impl Herdr for NoTerminals {
        fn live_terminals(&self) -> sheepdg::error::Result<Vec<HcTerminal>> {
            Ok(vec![])
        }

        fn start(&self, _: StartTerminal<'_>) -> sheepdg::error::Result<OpenedTerminal> {
            panic!("unexpected launch")
        }
    }

    let fixture = tempfile::tempdir_in(".").unwrap();
    let home = fixture.path().canonicalize().unwrap();
    let paths = Paths::new(home.clone(), &home, &home);
    let claude = paths.agent_home(Agent::Claude).join("projects/work");
    let runs = paths.data_dir.join("runs");
    for dir in [&claude, &runs] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(
        claude.join("lead.jsonl"),
        json!({
            "type":"user","sessionId":"lead","cwd":"/fixture/work",
            "message":{"content":"Review the release"}
        })
        .to_string(),
    )
    .unwrap();
    let header = json!({"type":"sheepdg.run","agent":"codex","parent_agent":"claude",
        "parent_id":"lead","folder":"/fixture/checkout","started_at_ms":1798254000000_i64,
        "task":"Check the tests\nReport what you find"});
    let record = runs.join("1798254000000-test.jsonl");
    let events = [
        header.clone(),
        json!({"type":"item.completed","item":{"type":"command_execution",
            "command":"/bin/bash -lc 'cargo test'","aggregated_output":"hidden output","exit_code":1}}),
        json!({"type":"item.completed","item":{"type":"other_step","text":"Checked the fixture"}}),
        json!({"type":"item.completed","item":{"type":"agent_message","text":"I found one failure.","phase":"commentary"}}),
        json!({"type":"item.completed","item":{"type":"agent_message","text":"One test failed.","phase":"final_answer"}}),
        json!({"type":"turn.completed"}),
    ];
    let contents: String = events.iter().map(|event| format!("{event}\n")).collect();
    fs::write(&record, &contents).unwrap();
    let mut other = header.clone();
    other["parent_id"] = json!("missing");
    fs::write(
        runs.join("1798254000000-orphan.jsonl"),
        format!("{other}\n"),
    )
    .unwrap();
    other = header.clone();
    other["agent"] = json!("unknown");
    fs::write(
        runs.join("1798254000000-unknown.jsonl"),
        format!("{other}\n"),
    )
    .unwrap();
    let id = "run:1798254000000-test";
    let running = || {
        let mut app = App::new(
            Catalog::load(&paths, &NoTerminals).unwrap(),
            "/fixture".into(),
        );
        select(&mut app, "lead");
        press(&mut app, [KeyCode::Right]);
        select(&mut app, id);
        matches!(app.selected(), Some(Row::Conversation { entry, .. }) if entry.running())
    };
    fs::write(&record, format!("{header}\n")).unwrap();
    assert!(running());
    fs::File::options()
        .write(true)
        .open(&record)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(181))
        .unwrap();
    assert!(!running());
    fs::write(&record, format!("{header}\n{{\"type\":\"turn.failed\"}}\n")).unwrap();
    assert!(!running());
    fs::write(&record, &contents).unwrap();
    assert!(!running());
    let mut app = App::new(
        Catalog::load(&paths, &NoTerminals).unwrap(),
        "/fixture".into(),
    );
    assert_eq!(tree(&app), [("lead".into(), 0)]);
    select(&mut app, "lead");
    assert!(
        matches!(app.selected(), Some(Row::Conversation { entry, .. }) if entry.child_count == 1)
    );
    press(&mut app, [KeyCode::Right]);
    assert_eq!(tree(&app), [("lead".into(), 0), (id.into(), 1)]);
    press(&mut app, [KeyCode::Left]);
    assert_eq!(tree(&app), [("lead".into(), 0)]);
    press(&mut app, [KeyCode::Right]);
    select(&mut app, id);
    let preview = screen(&mut app, 100, 14);
    assert!(preview.contains("cargo test (exit code 1)"));
    assert!(preview.contains("other_step Checked the fixture"));
    assert!(preview.contains("One test failed."));
    assert!(!preview.contains("hidden output"));
    assert!(!preview.contains("/bin/bash -lc"));
    insta::assert_snapshot!("recorded_codex_run", preview);
    let mut paged = format!("{header}\n{}\n", events[1]);
    let step =
        json!({"type":"item.completed","item":{"type":"agent_message","text":"More progress"}});
    paged.push_str(&format!("{step}\n").repeat(64));
    paged.push_str(&format!("{}\n{}\n", events[4], events[5]));
    fs::write(&record, paged).unwrap();
    let mut longer = App::new(
        Catalog::load(&paths, &NoTerminals).unwrap(),
        "/fixture".into(),
    );
    select(&mut longer, "lead");
    press(&mut longer, [KeyCode::Right]);
    select(&mut longer, id);
    let latest = screen(&mut longer, 100, 80);
    assert!(latest.contains("One test failed.") && !latest.contains("cargo test"));
    press(&mut longer, [KeyCode::Char('[')]);
    let earlier = screen(&mut longer, 100, 80);
    assert!(earlier.contains("cargo test") && !earlier.contains("One test failed."));
    press(&mut longer, [KeyCode::Char(']')]);
    assert_eq!(screen(&mut longer, 100, 80), latest);
    assert!(app.key(KeyCode::Enter).is_none());
    press(
        &mut app,
        [KeyCode::Esc, KeyCode::Char(' '), KeyCode::Char('1')],
    );
    let Some(Action::Trash(key, false, false)) = app.key(KeyCode::Char('1')) else {
        panic!("expected a trash action for a run record");
    };
    let store = Store::new(&paths);
    sheepdg::trash::move_to_trash(&paths, &NoTerminals, &key, false, false).unwrap();
    assert!(record.exists());
    let mut app = App::new(
        Catalog::load(&paths, &NoTerminals).unwrap(),
        "/fixture".into(),
    );
    assert_eq!(tree(&app), [("lead".into(), 0)]);
    select(&mut app, "lead");
    assert!(
        matches!(app.selected(), Some(Row::Conversation { entry, .. }) if entry.child_count == 0)
    );
    press(
        &mut app,
        [KeyCode::Char('m'), KeyCode::Char('3'), KeyCode::Enter],
    );
    assert_eq!(
        app.key(KeyCode::Char('1')),
        Some(Action::Restore(key.clone()))
    );
    store
        .update(|state| {
            assert!(state.deleted_at(&key).is_some());
            state.restore(&key);
            Ok(())
        })
        .unwrap();
    let mut app = App::new(
        Catalog::load(&paths, &NoTerminals).unwrap(),
        "/fixture".into(),
    );
    select(&mut app, "lead");
    press(&mut app, [KeyCode::Right]);
    select(&mut app, id);
    sheepdg::trash::move_to_trash(&paths, &NoTerminals, &key, false, false).unwrap();
    let mut app = App::new(
        Catalog::load(&paths, &NoTerminals).unwrap(),
        "/fixture".into(),
    );
    press(
        &mut app,
        [
            KeyCode::Char('m'),
            KeyCode::Char('3'),
            KeyCode::Enter,
            KeyCode::Char('2'),
        ],
    );
    assert_eq!(
        app.key(KeyCode::Char('1')),
        Some(Action::Purge(key.clone(), false))
    );
    sheepdg::trash::purge_trash(&paths, &NoTerminals, &key, false).unwrap();
    assert!(!record.exists());
    assert!(store.load().unwrap().deleted_at(&key).is_none());
}

#[test]
fn subagent_preview_and_trash() {
    use serde_json::json;

    let fixture = |state| {
        family(state, |rows| {
            rows[2].first_message = Some("Survey the code".into());
            rows[2].transcript = Some(transcript([
            json!({"type":"user","sessionId":"1","isSidechain":true,
                "message":{"content":"Survey the code"}}),
            json!({"type":"assistant","sessionId":"1","isSidechain":true,
                "message":{"content":[
                    {"type":"text","text":"I will check the entry point."},
                    {"type":"tool_use","name":"Read","input":{"file_path":"src/main.rs"}},
                    {"type":"tool_use","name":"Grep","input":{
                        "pattern":"a_long_search_pattern_that_exceeds_the_available_preview_width"
                    }},
                    {"type":"tool_use","name":"Bash","input":{"command":"cargo test\nextra command"}}
                ]}}),
            json!({"type":"user","message":{"content":[{"type":"tool_result","content":"ignored"}]}}),
            json!({"type":"assistant","message":{"content":"The tests passed."}}),
        ].into_iter()));
        })
    };
    let mut state = State::default();
    let mut app = fixture(state.clone());
    select(&mut app, "1");
    press(&mut app, [KeyCode::Right]);
    select(&mut app, "3");
    insta::assert_snapshot!("subagent_preview", screen(&mut app, 100, 19));
    press(&mut app, [KeyCode::Enter]);
    assert!(screen(&mut app, 100, 19).contains("Open the conversation above"));
    press(&mut app, [KeyCode::Char(' ')]);
    insta::assert_snapshot!("subagent_menu", screen(&mut app, 100, 19));
    press(&mut app, [KeyCode::Char('1')]);
    let Some(Action::Trash(key, false, true)) = app.key(KeyCode::Char('1')) else {
        panic!("expected a restore-only trash action");
    };
    state.trash_with_policy(&key, 1_735_689_600_000, true);
    let mut app = fixture(state.clone());
    select(&mut app, "1");
    assert!(
        matches!(app.selected(), Some(Row::Conversation { entry, .. }) if entry.child_count == 1)
    );
    press(&mut app, [KeyCode::Right]);
    assert!(!ids(&app).contains('3'));
    press(
        &mut app,
        [KeyCode::Char('m'), KeyCode::Char('3'), KeyCode::Enter],
    );
    assert!(!screen(&mut app, 100, 19).contains("Permanently delete"));
    assert_eq!(
        app.key(KeyCode::Char('1')),
        Some(Action::Restore(key.clone()))
    );
    state.restore(&key);
    let mut app = fixture(state);
    select(&mut app, "1");
    press(&mut app, [KeyCode::Right]);
    assert!(ids(&app).contains('3'));
}

#[test]
fn preview_pages_in_both_directions_and_resets_on_selection_change() {
    let mut app = family(State::default(), |rows| {
        rows[0].transcript = Some(transcript((1..=8).map(
            |i| serde_json::json!({"type":"user","message":{"content":format!("Message {i}")}}),
        )));
    });
    select(&mut app, "1");
    let latest = screen(&mut app, 96, 24);
    assert!(latest.contains("Message 4") && !latest.contains("Message 3"));
    assert!(latest.contains("Scroll up for earlier"));
    press(&mut app, [KeyCode::Char('[')]);
    let older = screen(&mut app, 96, 24);
    assert!(older.contains("Message 1") && !older.contains("Message 4"));
    assert!(older.contains("Start of conversation"));
    insta::assert_snapshot!("preview_start", older);
    press(&mut app, [KeyCode::Char(']')]);
    assert_eq!(screen(&mut app, 96, 24), latest);
    press(&mut app, [KeyCode::Char('[')]);
    screen(&mut app, 96, 24);
    press(&mut app, [KeyCode::Up, KeyCode::Down]);
    assert_eq!(screen(&mut app, 96, 24), latest);
}

#[test]
fn usage_corner_fits_both_footer_hints_and_shares_the_saved_mode() {
    use sheepdg::usage::{Limit, Usage, Window};

    let mut app = app_with_state(
        0,
        false,
        false,
        State::default(),
        Language::TraditionalChinese,
    );
    let footer = |app: &mut App, width| {
        screen(app, width, 12)
            .lines()
            .skip(10)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let empty = footer(&mut app, 145);
    let empty_narrow = footer(&mut app, 62);
    let limit = |window, model: Option<&str>, used_percent| Limit {
        window,
        model: model.map(str::to_owned),
        used_percent,
        resets: None,
    };
    let codex = || Usage {
        agent: Agent::Codex,
        limits: Ok(Some(vec![
            limit(Window::Session, None, 79),
            limit(Window::Week, None, 12),
        ])),
        reset_credits: None,
    };
    app.show_usage(codex());
    assert!(footer(&mut app, 145)
        .lines()
        .next()
        .unwrap()
        .contains("剩餘  Codex"));
    assert_eq!(footer(&mut app, 145).lines().last(), empty.lines().last());
    app.show_usage(Usage {
        agent: Agent::Claude,
        limits: Ok(Some(vec![
            limit(Window::Session, None, 18),
            limit(Window::Week, None, 93),
            limit(Window::Week, Some("Fable"), 82),
        ])),
        reset_credits: None,
    });
    app.show_usage(Usage {
        agent: Agent::Gemini,
        ..codex()
    });
    assert!(footer(&mut app, 145).contains("7% !!"));
    assert!(footer(&mut app, 145).contains("18% !"));
    insta::assert_snapshot!("usage_corner", footer(&mut app, 145));
    insta::assert_snapshot!("usage_corner_narrow", footer(&mut app, 124));
    let single = footer(&mut app, 88);
    assert!(!single.lines().next().unwrap().contains("Claude"));
    assert!(single
        .lines()
        .last()
        .unwrap()
        .ends_with("剩餘  Codex   階段  21% !   週  88%"));
    assert_eq!(footer(&mut app, 62), empty_narrow);

    press(
        &mut app,
        [
            KeyCode::Char('m'),
            KeyCode::Char('6'),
            KeyCode::Down,
            KeyCode::Down,
            KeyCode::Down,
            KeyCode::Down,
            KeyCode::Down,
        ],
    );
    assert_eq!(app.key(KeyCode::Enter), Some(Action::SaveUsageMode(true)));
    assert!(screen(&mut app, 80, 14).contains("額度顯示：已使用"));
    press(&mut app, [KeyCode::Esc]);
    insta::assert_snapshot!("usage_corner_used", footer(&mut app, 145));

    press(&mut app, [KeyCode::Char('g')]);
    assert_eq!(app.key(KeyCode::Char('u')), Some(Action::RefreshUsage));
    assert!(screen(&mut app, 80, 16).contains("使用額度：已用"));
    assert_eq!(app.key(KeyCode::Enter), Some(Action::SaveUsageMode(false)));
    press(&mut app, [KeyCode::Esc]);
    assert!(footer(&mut app, 145).contains("剩餘  Claude"));

    let before_failure = footer(&mut app, 145);
    for agent in [Agent::Claude, Agent::Codex, Agent::Gemini] {
        app.show_usage(Usage {
            agent,
            limits: Err("offline".into()),
            reset_credits: None,
        });
    }
    assert_eq!(footer(&mut app, 145), before_failure);

    let mut app = app.with_config(&Config {
        usage_corner: false,
        ..Config::default()
    });
    app.show_usage(codex());
    assert_eq!(footer(&mut app, 145), empty);
}

#[test]
fn settings_page_shows_current_values() {
    let (_fixture, paths) = settings_paths();
    for binary in ["claude", "codex"] {
        fs::write(paths.home.join(binary), "").unwrap();
    }
    let mut app = app(0, false, false);
    app.initialize_usage_corner(&paths, paths.home.as_os_str());
    press(&mut app, [KeyCode::Char('m'), KeyCode::Char('6')]);
    insta::assert_snapshot!("settings_page", screen(&mut app, 80, 18));
    assert!(screen(&mut app, 80, 18).contains("Show usage corner: on"));
}

#[test]
fn settings_cycles_and_saves_both_usage_corner_lines() {
    let (_fixture, paths) = settings_paths();
    for binary in ["claude", "codex"] {
        fs::write(paths.home.join(binary), "").unwrap();
    }
    let mut app = app(0, false, false);
    app.initialize_usage_corner(&paths, paths.home.as_os_str());
    press(&mut app, [KeyCode::Char('m'), KeyCode::Char('6')]);
    let page = screen(&mut app, 80, 18);
    assert!(page.contains("Usage corner line 1: Claude"));
    assert!(page.contains("Usage corner line 2: Codex"));
    press(&mut app, [KeyCode::Down; 3]);
    change_setting(
        &mut app,
        &paths,
        Setting::UsageCornerFirst(UsageCornerAgent::Agent(Agent::Codex)),
    );
    press(&mut app, [KeyCode::Down]);
    change_setting(
        &mut app,
        &paths,
        Setting::UsageCornerSecond(UsageCornerAgent::None),
    );

    let saved = fs::read_to_string(&paths.config_file).unwrap();
    assert!(saved.contains("usage_corner_first = \"codex\""));
    assert!(saved.contains("usage_corner_second = \"none\""));
    let config = Config::load(&paths).unwrap();
    let mut reopened = app_with_state(
        0,
        false,
        false,
        State::default(),
        Language::TraditionalChinese,
    )
    .with_config(&config);
    press(&mut reopened, [KeyCode::Char('m'), KeyCode::Char('6')]);
    let page = screen(&mut reopened, 80, 18);
    assert!(page.contains("右下角第一行: Codex"));
    assert!(page.contains("右下角第二行: 不顯示"));
}

#[test]
fn settings_edits_usage_thresholds_with_range_validation() {
    let (_fixture, paths) = settings_paths();
    let mut app = app(0, false, false);
    press(&mut app, [KeyCode::Char('m'), KeyCode::Char('6')]);
    for _ in 0..6 {
        press(&mut app, [KeyCode::Down]);
    }
    let replace_number = |app: &mut App, digit| {
        press(
            app,
            [
                KeyCode::Enter,
                KeyCode::Backspace,
                KeyCode::Backspace,
                KeyCode::Char(digit),
            ],
        );
    };
    replace_number(&mut app, '0');
    assert_eq!(app.key(KeyCode::Enter), None);
    assert!(screen(&mut app, 80, 14).contains("Enter a whole number within range"));
    assert!(!paths.config_file.exists());
    replace_number(&mut app, '4');
    press(&mut app, [KeyCode::Char('0')]);
    change_setting(&mut app, &paths, Setting::UsageYellowPercent(40));
    press(&mut app, [KeyCode::Down]);
    replace_number(&mut app, '6');
    press(&mut app, [KeyCode::Char('0')]);
    change_setting(&mut app, &paths, Setting::UsageRedPercent(60));
    let page = screen(&mut app, 80, 14);
    assert!(page.contains("Usage turns yellow at (% used): 40"));
    assert!(page.contains("Usage turns red at (% used): 60"));
}

#[test]
fn settings_edits_save_individual_values_and_preserve_config_comments() {
    let (_fixture, paths) = settings_paths();
    let config = "# personal settings\nunknown = true\n\n[cleanup] # cleanup settings\nidle_hours = 24 # idle comment\n# memory comment\nlow_memory_mb = 512 # threshold comment\nfuture_key = 1\n";
    fs::create_dir_all(paths.config_file.parent().unwrap()).unwrap();
    fs::write(&paths.config_file, config).unwrap();
    let mut app = app(0, false, false).with_config(&Config::load(&paths).unwrap());
    press(
        &mut app,
        [
            KeyCode::Char('m'),
            KeyCode::Char('6'),
            KeyCode::Down,
            KeyCode::Down,
        ],
    );
    change_setting(&mut app, &paths, Setting::UsageCorner(false));
    assert!(!Config::load(&paths).unwrap().usage_corner);
    assert_eq!(
        app.refresh_usage_corner(&paths, std::time::Instant::now()),
        None
    );
    assert!(!app.usage_working());
    press(&mut app, [KeyCode::Down; 5]);

    press(
        &mut app,
        [
            KeyCode::Down,
            KeyCode::Enter,
            KeyCode::Char('x'),
            KeyCode::Enter,
        ],
    );
    assert!(screen(&mut app, 80, 14).contains("Enter a whole number within range"));
    assert_eq!(Config::load(&paths).unwrap().cleanup.idle_hours, 24);
    press(
        &mut app,
        [
            KeyCode::Enter,
            KeyCode::Backspace,
            KeyCode::Backspace,
            KeyCode::Char('8'),
        ],
    );
    change_setting(&mut app, &paths, Setting::IdleHours(8));

    press(
        &mut app,
        [
            KeyCode::Down,
            KeyCode::Enter,
            KeyCode::Backspace,
            KeyCode::Backspace,
            KeyCode::Backspace,
        ],
    );
    change_setting(&mut app, &paths, Setting::LowMemoryMb(None));
    let cleanup = Config::load(&paths).unwrap().cleanup;
    assert_eq!(cleanup.idle_hours, 8);
    assert_eq!(cleanup.low_memory_mb, None);
    let saved = fs::read_to_string(&paths.config_file).unwrap();
    for kept in [
        "# personal settings",
        "unknown = true",
        "[cleanup] # cleanup settings",
        "idle_hours = 8 # idle comment",
        "# memory comment",
        "# threshold comment",
        "future_key = 1",
    ] {
        assert!(saved.contains(kept), "{saved}");
    }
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
    let page = screen(&mut app, 80, 16);
    assert!(page.contains("89% left"), "{page}");
    assert!(page.contains("25% left !"), "{page}");
    assert!(page.contains("0% left !!"), "{page}");
    insta::assert_snapshot!("usage_left", screen(&mut app, 80, 16));
    assert_eq!(app.key(KeyCode::Enter), Some(Action::SaveUsageMode(true)));
    let used = screen(&mut app, 80, 16);
    assert!(
        used.contains(" 11% used") && used.contains("75% used !") && used.contains("100% used !!"),
        "{used}"
    );
    assert_eq!(
        app.key(KeyCode::Char(' ')),
        Some(Action::SaveUsageMode(false))
    );
    assert_eq!(app.key(KeyCode::Char('r')), Some(Action::RefreshUsage));
    press(&mut app, [KeyCode::Esc]);
    assert!(matches!(app.selected(), Some(Row::Folder(_, _))));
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
    press(&mut app, [KeyCode::Char('3')]);
    let menu = screen(&mut app, 80, 16);
    assert!(
        menu.contains("cannot be undone") && menu.contains("40% used"),
        "{menu}"
    );
    press(&mut app, [KeyCode::Char('0')]);
    let page = screen(&mut app, 36, 18);
    let row = page
        .lines()
        .position(|line| line.contains("3  Use a reset"))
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
    press(&mut app, [KeyCode::Char('3')]);
    assert!(!screen(&mut app, 80, 16).contains("cannot be undone"));
    app.show_usage(codex(0));
    assert!(screen(&mut app, 80, 16).contains("Resets left: 0"));
    press(&mut app, [KeyCode::Char('3')]);
    assert!(!screen(&mut app, 80, 16).contains("3  Use a reset"));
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
    let mut app = self::app(1, false, false).with_config(&Config {
        keys,
        ..Config::default()
    });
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
            KeyCode::Char('r'),
            KeyCode::Enter,
        ],
    );
    insta::assert_snapshot!("shortcut_conflict", screen(&mut app, 100, 24));
    // Cancelling keeps both; moving the key leaves the other without one.
    press(&mut app, [KeyCode::Esc]);
    let shortcuts = screen(&mut app, 100, 24);
    assert!(shortcuts.contains("c               Open the new-conversation menu"));
    assert!(shortcuts.contains("r               Reload the list"));
    press(&mut app, [KeyCode::Enter, KeyCode::Char('1')]);
    press(&mut app, [KeyCode::Char('r'), KeyCode::Enter]);
    let Some(Action::SaveKeys(keys)) = app.key(KeyCode::Char('2')) else {
        panic!("not saved")
    };
    assert_eq!(keys["new"], ["r"]);
    assert!(keys["reload"].is_empty());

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

    // Every shortcut that would lose a key is named.
    press(
        &mut app,
        [
            KeyCode::Enter,
            KeyCode::Char('1'),
            KeyCode::Char('g'),
            KeyCode::Enter,
        ],
    );
    let conflict = screen(&mut app, 100, 40);
    for lost in [
        "│Jump to the first row",
        "│Open the schedules",
        "│Open the subscription limits",
        "│See or change the shortcuts",
    ] {
        assert!(conflict.contains(lost), "{conflict}");
    }
    press(&mut app, [KeyCode::Esc]);
    // Nor can the only way out of a terminal, or a key saved as another one.
    press(
        &mut app,
        [
            KeyCode::Enter,
            KeyCode::Char('1'),
            KeyCode::F(12),
            KeyCode::Char('2'),
        ],
    );
    assert!(screen(&mut app, 100, 24).contains("Shortcut conflict"));
    press(
        &mut app,
        [
            KeyCode::Esc,
            KeyCode::Enter,
            KeyCode::Char('1'),
            KeyCode::Char('u'),
            KeyCode::Char('p'),
        ],
    );
    assert!(screen(&mut app, 100, 24).contains("cannot be a shortcut"));
    press(&mut app, [KeyCode::Esc]);

    press(&mut app, [KeyCode::Char('R')]);
    assert_eq!(
        app.key(KeyCode::Char('1')),
        Some(Action::SaveKeys(Default::default()))
    );
}

#[test]
fn invalid_saved_shortcuts_warn_and_use_the_defaults() {
    let keys = [("search".to_owned(), vec!["r".to_owned()])].into();
    let mut app = app(1, false, false).with_config(&Config {
        keys,
        ..Config::default()
    });
    let list = screen(&mut app, 120, 20);
    assert!(list.contains("use their defaults: search"), "{list}");
    press(&mut app, [KeyCode::Char('/'), KeyCode::Char('z')]);
    assert!(screen(&mut app, 120, 20).contains("z▏"));
}

#[test]
fn staying_awake_is_off_until_turned_on_in_settings() {
    let (_fixture, paths) = settings_paths();
    let mut app = app(1, false, false);
    assert!(!app.wants_awake());
    press(
        &mut app,
        [KeyCode::Char('m'), KeyCode::Char('6'), KeyCode::Down],
    );
    assert!(screen(&mut app, 100, 24).contains("Stay awake while agents work: off"));
    change_setting(&mut app, &paths, Setting::KeepAwake(true));
    assert!(screen(&mut app, 100, 24).contains("Stay awake while agents work: on"));
    assert!(Config::load(&paths).unwrap().keep_awake);
}

#[test]
fn the_computer_stays_awake_only_while_an_agent_works() {
    let config = Config {
        keep_awake: true,
        ..Config::default()
    };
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
        assert_eq!(app.with_config(&config).wants_awake(), awake, "{state}");
    }
}

#[test]
fn idle_conversations_are_closed_after_a_confirmation() {
    let home = PathBuf::from("/fixture");
    let paths = Paths::new(home.clone(), &home, &home);
    let terminal = |state: &str| {
        serde_json::from_value(serde_json::json!({
            "address": state, "state": "live", "status": {"state": state},
            "labels": {"sheepdg": "1", "agent": "claude", "session_id": state}
        }))
        .unwrap()
    };
    let terminals = vec![terminal("done"), terminal("working")];
    let catalog = Catalog::new(&paths, State::default(), vec![], terminals);
    let mut app = App::new(catalog, home);
    let close = ['m', '5'].map(KeyCode::Char);
    press(&mut app, close);
    assert!(screen(&mut app, 100, 24).contains("Close idle conversations"));
    press(&mut app, [KeyCode::Char('0')]);
    press(&mut app, close);
    assert_eq!(
        app.key(KeyCode::Char('1')),
        Some(Action::CloseIdle(vec!["done".into()]))
    );
    assert_eq!(app.key(KeyCode::Char('1')), None);
}

#[test]
fn other_agents_are_offered_if_installed_and_listed_while_they_run() {
    let home = PathBuf::from("/fixture");
    let paths = Paths::new(home.clone(), &home, &home);
    let terminal = |agent: &str| -> HcTerminal {
        serde_json::from_value(serde_json::json!({
            "address": agent, "name": agent, "state": "live", "cwd": "/fixture/farm",
            "status": {"state": "done"}, "created_ms": 1,
            "labels": {"sheepdg": "1", "agent": agent}
        }))
        .unwrap()
    };
    let terminals = vec![terminal("gemini"), terminal("pi")];
    let catalog = |rows, terminals| Catalog::new(&paths, State::default(), rows, terminals);
    let mut app = App::new(catalog(vec![], terminals), home);
    let list = screen(&mut app, 100, 14);
    assert!(list.contains("● [Gemini] gemini · gemini"), "{list}");
    assert!(list.contains("● [Pi] pi · pi"), "{list}");

    // Gemini could not go on after its terminal is closed.
    press(&mut app, ['m', '5'].map(KeyCode::Char));
    assert_eq!(
        app.key(KeyCode::Char('1')),
        Some(Action::CloseIdle(vec!["pi".into()]))
    );

    app.agents = Agent::ALL[2..].to_vec();
    let farm = PathBuf::from("/fixture/farm");
    for (key, agent) in [('6', 2), ('9', 5), ('a', 6), ('p', 21), ('r', 22)] {
        press(&mut app, [KeyCode::Char('c')]);
        let program = Program::Agent(Agent::ALL[agent]);
        assert_eq!(
            app.key(KeyCode::Char(key)),
            Some(Action::Launch(LaunchTarget::New(farm.clone(), program)))
        );
    }

    // The cursor stays when the terminal turns into a conversation.
    press(&mut app, [KeyCode::Char('G')]);
    assert!(
        matches!(app.selected(), Some(Row::Shell { terminal, .. }) if terminal.address == "pi")
    );
    let mut row = Conversation::new(Agent::Pi, "id");
    row.folder = farm;
    let mut pi = terminal("pi");
    pi.labels.insert("session_id".into(), "id".into());
    app.update_catalog(catalog(vec![row], vec![terminal("gemini"), pi]));
    assert!(matches!(
        app.selected(),
        Some(Row::Conversation { entry, .. }) if entry.conversation.id == "id"
    ));
}

#[test]
fn records_that_sheepdg_cannot_delete_stay_in_the_trash() {
    let home = PathBuf::from("/fixture");
    let paths = Paths::new(home.clone(), &home, &home);
    let row = Conversation::new(Agent::Pi, "id");
    let mut state = State::default();
    state.trash(&row.key(), 1);
    let mut app = App::new(Catalog::new(&paths, state, vec![row], vec![]), home);
    press(
        &mut app,
        [KeyCode::Char('m'), KeyCode::Char('3'), KeyCode::Enter],
    );
    let menu = screen(&mut app, 100, 14);
    assert!(
        menu.contains("1  Restore") && !menu.contains("2  "),
        "{menu}"
    );
    assert_eq!(app.key(KeyCode::Char('2')), None);
}
