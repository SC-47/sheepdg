use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{backend::TestBackend, Terminal};
use sheepdg::{
    tui::{Action, App, LaunchTarget, Program, Row},
    Agent, Catalog, Config, Conversation, HcTerminal, Language, Message, Paths, Role, State,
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
            interactive: i != 8,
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
    App::new(
        Catalog::new(&paths, Config::default(), state, rows, terminals),
        home,
    )
    .with_language(language)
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
    app.sync_stream(&PaintFixture, ratatui::layout::Rect::new(0, 0, 80, 16));
    assert!(app.poll_stream().0);
    insta::assert_snapshot!(screen(&mut app, 80, 16));
}

#[test]
fn language_shortcut_retranslates_an_existing_connection_error() {
    use sheepdg::stream::{Grid, StreamSource, TerminalStream};

    struct FailedConnection;
    impl StreamSource for FailedConnection {
        fn connect(&self, _: &str, _: bool, _: Grid) -> anyhow::Result<Box<dyn TerminalStream>> {
            anyhow::bail!("fixture")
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
    press(&mut app, [KeyCode::Enter, KeyCode::Char('1')]);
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
fn keymap_filters_cancels_and_keeps_selection() {
    let mut app = app(8, true, false);
    press(
        &mut app,
        [KeyCode::Char('k'), KeyCode::Up, KeyCode::Char('j')],
    );
    assert!(
        matches!(app.selected(), Some(Row::Conversation { entry }) if entry.conversation.id == "1")
    );
    press(&mut app, [KeyCode::Char('a')]);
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

struct PaintFixture;

impl sheepdg::stream::StreamSource for PaintFixture {
    fn connect(
        &self,
        address: &str,
        observe: bool,
        _: sheepdg::stream::Grid,
    ) -> anyhow::Result<Box<dyn sheepdg::stream::TerminalStream>> {
        assert_eq!(address, "t1");
        assert!(observe);
        Ok(Box::new(Observer(std::cell::Cell::new(false))))
    }
}

struct Observer(std::cell::Cell<bool>);

impl sheepdg::stream::TerminalStream for Observer {
    fn input(&self, _: Vec<u8>) {
        panic!("typed into an observer")
    }
    fn resize(&self, _: sheepdg::stream::Grid) {
        panic!("resized an observer")
    }
    fn poll(&self) -> anyhow::Result<Option<sheepdg::stream::Update>> {
        Ok((!self.0.replace(true)).then(|| {
            sheepdg::stream::Update::Paint(
                "\x1b[2J\x1b[1;32mClaude Code\x1b[m\r\n❯ Revise the draft"
                    .as_bytes()
                    .to_vec(),
            )
        }))
    }
}

#[test]
fn full_text_groups_tool_and_thinking_matches_and_previews_the_hit() {
    use sheepdg::{Herdr, OpenedTerminal, StartTerminal};
    use std::fs;

    struct NoHerdr;
    impl Herdr for NoHerdr {
        fn live_terminals(&self) -> anyhow::Result<Vec<HcTerminal>> {
            Ok(vec![])
        }
        fn start(&self, _: StartTerminal<'_>) -> anyhow::Result<OpenedTerminal> {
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
