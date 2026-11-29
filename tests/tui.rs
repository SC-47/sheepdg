use std::path::PathBuf;

use crossterm::event::KeyCode;
use ratatui::{backend::TestBackend, Terminal};
use sheepdg::{
    tui::{Action, App, LaunchTarget, Mode, Program, Row},
    Agent, Catalog, Config, Conversation, HcTerminal, Message, Paths, Role, State,
};

fn app(sessions: usize, running: bool, second_folder: bool) -> App {
    app_with_state(sessions, running, second_folder, State::default())
}

fn app_with_state(sessions: usize, running: bool, second_folder: bool, state: State) -> App {
    app_in_mode(sessions, running, second_folder, state, Mode::Phone)
}

fn app_in_mode(
    sessions: usize,
    running: bool,
    second_folder: bool,
    state: State,
    mode: Mode,
) -> App {
    let home = PathBuf::from("/fixture");
    let paths =
        Paths::from_lookup(|name| (name == "HOME").then(|| home.clone().into_os_string())).unwrap();
    let mut rows: Vec<_> = (1..=sessions)
        .map(|i| Conversation {
            agent: if i % 2 == 1 {
                Agent::Claude
            } else {
                Agent::Codex
            },
            id: i.to_string(),
            folder: home.join("牧場"),
            native_title: None,
            agent_title: Some(format!("對話 {i}")),
            first_message: Some("整理草稿".into()),
            created_at_ms: i as i64,
            updated_at_ms: i as i64,
            interactive: i != 8,
            preview: vec![
                Message {
                    role: Role::User,
                    text: "整理草稿".into(),
                },
                Message {
                    role: Role::Assistant,
                    text: "已整理完畢。".into(),
                },
            ],
        })
        .collect();
    if second_folder {
        let mut row = rows[0].clone();
        row.id = "other".into();
        row.folder = home.join("工作");
        row.agent_title = Some("工作筆記".into());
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
        mode,
        home,
    )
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
fn list_footer_lines_fit_before_and_after_status() {
    const HEIGHT: u16 = 16;
    let narrow = [
        "↑↓ 移動　Enter 選單　/ 搜尋",
        "f 範圍　a 篩選　r 更新　q 離開",
        "p 預覽　m 管理",
    ];
    let wide = [
        "↑↓ 移動  Enter 選單  o 開啟  n 新建  / 搜尋  f 範圍  a 篩選  r 更新  q 離開",
        "p 預覽  m 管理  [ ] 捲動",
    ];
    let mut app = app(1, false, false);
    for width in 60..=100 {
        let mut terminal = Terminal::new(TestBackend::new(width, HEIGHT)).unwrap();
        let (help, status_help): (&[&str], _) = if width < 75 {
            (&narrow, "Enter 選單　/ 搜尋　q 離開")
        } else {
            (&wide, wide[0])
        };
        let list = draw_screen(&mut app, &mut terminal);
        app.status("已更新".into());
        let shown = draw_screen(&mut app, &mut terminal);
        app.clear_status();
        let cleared = draw_screen(&mut app, &mut terminal);

        for (state, screen, expected) in [
            ("list", &list, help),
            ("status shown", &shown, std::slice::from_ref(&status_help)),
            ("status cleared", &cleared, help),
        ] {
            let actual: Vec<_> = screen
                .lines()
                .skip(usize::from(HEIGHT) - expected.len())
                .collect();
            assert_eq!(actual, expected, "{width} columns, {state}");
        }
        assert_eq!(
            shown.lines().nth(usize::from(HEIGHT) - help.len()),
            Some("已更新")
        );
    }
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
            "recent_folders":["/fixture/A pinned","/fixture/工作"]}"#,
    )
    .unwrap();
    let mut app = app_with_state(2, true, true, state);
    let rows = app.rows();
    let folders: Vec<_> = rows
        .iter()
        .filter_map(|row| match row {
            Row::Folder(folder) => folder.to_str(),
            _ => None,
        })
        .collect();
    assert_eq!(
        folders,
        [
            "/fixture/Z pinned",
            "/fixture/A pinned",
            "/fixture/牧場",
            "/fixture/工作"
        ]
    );
    assert!(
        matches!(app.selected(), Some(Row::Folder(folder)) if folder.to_str() == Some(folders[0]))
    );
    insta::assert_snapshot!(screen(&mut app, 80, 16));
}

#[test]
fn running_conversation() {
    let mut app = app(2, true, false);
    press(&mut app, [KeyCode::Down]);
    insta::assert_snapshot!(screen(&mut app, 80, 16));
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
    press(&mut app, [KeyCode::Down, KeyCode::Enter]);
    insta::assert_snapshot!(screen(&mut app, 80, 16));
    assert!(matches!(
        app.key(KeyCode::Char('1')),
        Some(Action::Launch { target: LaunchTarget::Open(key), hide_hint: false }) if key.id == "2"
    ));
}

#[test]
fn desktop_detach_hint() {
    let old_state = serde_json::from_str("{}").unwrap();
    let mut app = app_in_mode(1, true, false, old_state, Mode::Desktop);
    press(&mut app, [KeyCode::Down, KeyCode::Char('o')]);
    insta::assert_snapshot!(screen(&mut app, 80, 16));
    assert!(matches!(
        app.key(KeyCode::Enter),
        Some(Action::Launch { target: LaunchTarget::Open(key), hide_hint: false }) if key.id == "1"
    ));
}

#[test]
fn new_conversation_menu() {
    let mut app = app(1, false, false);
    press(&mut app, [KeyCode::Enter, KeyCode::Char('1')]);
    insta::assert_snapshot!(screen(&mut app, 42, 20));
    assert_eq!(
        app.key(KeyCode::Char('4')),
        Some(Action::Launch {
            target: LaunchTarget::New(PathBuf::from("/fixture/牧場"), Program::IncognitoCodex),
            hide_hint: false,
        })
    );
}

#[test]
fn search_active() {
    let mut app = app(7, false, true);
    press(
        &mut app,
        [
            KeyCode::Char('/'),
            KeyCode::Char('對'),
            KeyCode::Char('話'),
            KeyCode::Char(' '),
            KeyCode::Char('1'),
        ],
    );
    assert_eq!(app.rows().len(), 2);
    insta::assert_snapshot!(screen(&mut app, 80, 16));
}

#[test]
fn phone_opened() {
    let mut app = app(1, false, false);
    app.opened("dui-hua-1");
    insta::assert_snapshot!(screen(&mut app, 42, 20));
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
    press(&mut app, [KeyCode::Enter, KeyCode::Char('0')]);
    assert!(matches!(
        app.key(KeyCode::Char('o')),
        Some(Action::Launch { target: LaunchTarget::Open(key), hide_hint: false }) if key.id == "1"
    ));
    press(&mut app, [KeyCode::Char('/'), KeyCode::Char('q')]);
    assert!(app.rows().is_empty());
    press(&mut app, [KeyCode::Esc]);
    assert!(!app.rows().is_empty());
    assert_eq!(app.key(KeyCode::Char('q')), Some(Action::Quit));
}

#[test]
fn full_text_search_includes_message_text_and_title_search_does_not() {
    let mut app = app(2, false, false);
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
fn phone_list_at_45_columns() {
    let mut app = app(2, false, false);
    press(&mut app, [KeyCode::Down]);
    let list = screen(&mut app, 45, 16);
    assert!(!list.contains("已整理完畢"));
    insta::assert_snapshot!(list);
    press(&mut app, [KeyCode::Enter, KeyCode::Char('4')]);
    assert!(screen(&mut app, 45, 16).contains("已整理完畢"));
    press(&mut app, [KeyCode::Esc]);
    assert!(!screen(&mut app, 45, 16).contains("已整理完畢"));
}

#[test]
fn rename_input() {
    let mut app = app(2, false, false);
    press(
        &mut app,
        [KeyCode::Down, KeyCode::Enter, KeyCode::Char('2')],
    );
    insta::assert_snapshot!(screen(&mut app, 45, 16));
    press(&mut app, [KeyCode::Home, KeyCode::Delete]);
    app.paste("新\n");
    assert!(
        matches!(app.key(KeyCode::Enter), Some(Action::Rename(key, value))
        if key.id == "2" && value == "新話 2")
    );
}

#[test]
fn folder_menu() {
    let mut app = app(2, false, false);
    press(&mut app, [KeyCode::Enter]);
    insta::assert_snapshot!(screen(&mut app, 45, 16));
    assert_eq!(
        app.key(KeyCode::Char('2')),
        Some(Action::Folder(
            PathBuf::from("/fixture/牧場"),
            sheepdg::tui::FolderAction::TogglePin
        ))
    );
}

#[test]
fn delete_confirmation() {
    let mut app = app(1, true, false);
    press(
        &mut app,
        [KeyCode::Down, KeyCode::Enter, KeyCode::Char('3')],
    );
    let view = screen(&mut app, 45, 16);
    assert!(view.contains("關閉終端機"));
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
    let mut app = app_with_state(2, false, false, state);
    press(&mut app, [KeyCode::Char('m'), KeyCode::Char('3')]);
    let view = screen(&mut app, 45, 16);
    let local_date = chrono::DateTime::from_timestamp_millis(deleted_at)
        .unwrap()
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d");
    let date_prefix = format!("{local_date} [Claude]");
    assert!(view.contains(&date_prefix));
    let normalized = view.replace(&date_prefix, "2025-01-01 [Claude]");
    insta::assert_snapshot!(normalized);
    press(&mut app, [KeyCode::Enter, KeyCode::Char('2')]);
    assert!(screen(&mut app, 45, 16).contains("永久刪除"));
    press(&mut app, [KeyCode::Char('0'), KeyCode::Enter]);
    assert!(matches!(app.key(KeyCode::Char('1')), Some(Action::Restore(key)) if key.id == "1"));
}
