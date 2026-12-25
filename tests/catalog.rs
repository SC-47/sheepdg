use std::path::Path;

use sheepdg::{Agent, Catalog, Conversation, HcTerminal, Paths, State, Store};
use tempfile::{tempdir_in, TempDir};

fn sandbox() -> (TempDir, Paths) {
    let dir = tempdir_in(".").unwrap();
    let home = dir.path().canonicalize().unwrap();
    let paths = Paths::new(home.clone(), &home, &home);
    (dir, paths)
}

fn session(agent: Agent, id: &str, folder: &Path, at: i64) -> Conversation {
    Conversation {
        agent,
        id: id.into(),
        folder: folder.into(),
        created_at_ms: at,
        updated_at_ms: at,
        first_message: Some("first prompt".into()),
        native_title: None,
        agent_title: None,
        preview: Vec::new(),
        parent: None,
        subagent: false,
    }
}

fn terminal(json: &str) -> HcTerminal {
    serde_json::from_str(json).unwrap()
}

#[test]
fn title_priority_is_rename_then_agent_then_first_message() {
    let mut row = session(Agent::Claude, "a", Path::new("/work"), 1);
    assert_eq!(row.title(None), Some("first prompt"));
    row.agent_title = Some("Generated title".into());
    assert_eq!(row.title(None), Some("Generated title"));
    row.native_title = Some("Claude rename".into());
    assert_eq!(row.title(None), Some("Claude rename"));
    assert_eq!(row.title(Some("Sheepdg rename")), Some("Sheepdg rename"));
    assert_eq!(row.title(Some(" ")), Some("Claude rename"));
}

#[test]
fn catalog_places_live_sessions_first_and_keeps_overflow_accessible() {
    let (_dir, paths) = sandbox();
    let work = paths.home.join("work");
    let newer = paths.home.join("newer");
    let mut sessions = vec![session(Agent::Codex, "newer", &newer, 100)];
    sessions.extend((0..7).map(|i| {
        let agent = if i % 2 == 0 {
            Agent::Claude
        } else {
            Agent::Codex
        };
        session(agent, &i.to_string(), &work, i)
    }));
    let mut state = State::default();
    state.rename(&sessions[1].key(), Some("My title"));
    let terminals = vec![
        terminal(
            r#"{"address":"t1","state":"live","labels":{"sheepdg":"1","agent":"claude","session_id":"0"}}"#,
        ),
        terminal(
            r#"{"address":"t2","state":"finished","labels":{"sheepdg":"1","agent":"claude","session_id":"2"}}"#,
        ),
        terminal(r#"{"address":"t3","state":"live","labels":{"agent":"claude","session_id":"4"}}"#),
        terminal(
            r#"{"address":"t4","state":"live","labels":{"sheepdg":"1","agent":"codex","session_id":"6"}}"#,
        ),
    ];
    let catalog = Catalog::new(&paths, state, sessions, terminals);
    let groups = catalog.groups();
    assert_eq!(groups[0].folder, work);
    let visible = groups[0].visible();
    assert_eq!(
        visible
            .iter()
            .map(|row| row.conversation.id.as_str())
            .collect::<Vec<_>>(),
        ["0", "6", "5", "4", "3"]
    );
    assert!(visible[0].running());
    assert_eq!(visible[0].terminal.unwrap().address, "t1");
    assert_eq!(visible[0].title, Some("My title"));
    assert!(visible[1..].iter().all(|row| !row.running()));
    assert_eq!(groups[0].more_count(), 2);
    assert_eq!(groups[0].more()[0].conversation.id, "2");
    assert_eq!(groups[1].folder, newer);
}

#[test]
fn catalog_keeps_private_hidden_and_trashed_sessions_out() {
    let (_dir, paths) = sandbox();
    let work = paths.home.join("work");
    let incognito = paths.incognito_folder();
    let hidden = paths.home.join("hidden");
    let recent = paths.home.join("recent");
    let sessions = vec![
        session(Agent::Claude, "interactive", &work, 1),
        session(Agent::Codex, "script", &work, 2),
        session(Agent::Claude, "private", &incognito, 3),
        session(Agent::Codex, "private-child", &incognito.join("nested"), 4),
        session(Agent::Claude, "hidden", &hidden, 5),
        session(Agent::Claude, "trashed", &work, 6),
    ];
    let mut state = Store::new(&paths).load().unwrap();
    assert!(state.pinned_folders.is_empty());
    state.toggle_pin(incognito);
    state.toggle_pin(hidden.clone());
    state.hidden_folders.insert(hidden);
    state.remember_folder(recent.clone());
    state.trash(&sessions[5].key(), 42);
    let catalog = Catalog::new(&paths, state, sessions, vec![]);
    let groups = catalog.groups();
    assert_eq!(groups[0].folder, work);
    assert_eq!(groups.len(), 2);
    assert!(groups
        .iter()
        .any(|group| group.folder == recent && group.recent_rank == Some(0)));
    assert_eq!(
        groups[0]
            .visible()
            .iter()
            .map(|row| row.conversation.id.as_str())
            .collect::<Vec<_>>(),
        ["script", "interactive"]
    );
}

#[cfg(unix)]
#[test]
fn catalog_loads_both_agents_and_queries_live_hc_details() {
    use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

    use sheepdg::HcClient;

    let (_dir, paths) = sandbox();
    let fake = paths.home.join("hc");
    fs::write(&fake, r#"#!/bin/sh
printf '%s\n' "$*" >> "${0%/*}/hc.log"
case "$*" in
  'ls --all --json')
    echo '{"terminals":[{"address":"t1","state":"live"},{"address":"t2","state":"finished"},{"address":"t3","state":"live"}]}' ;;
  'get --json t1')
    echo '{"address":"t1","state":"live","labels":{"sheepdg":"1","agent":"claude","session_id":"a"},"created_ms":100,"status_ms":200,"status":{"app":"claude-code","state":"idle"}}' ;;
  'get --json t3')
    echo '{"error":{"kind":"not_found","message":"no terminal"}}'
    exit 1 ;;
  *) exit 2 ;;
esac
"#).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
    let project = paths.claude_home.join("projects/-work");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("a.jsonl"),
        r#"{"type":"user","sessionId":"a","cwd":"/work","entrypoint":"orca","message":{"content":"hi"}}"#).unwrap();
    let rollouts = paths.codex_home.join("sessions");
    fs::create_dir_all(&rollouts).unwrap();
    fs::write(
        rollouts.join("rollout.jsonl"),
        r#"{"type":"session_meta","payload":{"id":"b","cwd":"/work","source":"vscode"}}"#,
    )
    .unwrap();
    fs::create_dir_all(paths.config_file.parent().unwrap()).unwrap();
    // Older versions wrote this filter setting. It no longer has any effect.
    fs::write(&paths.config_file, "interactive_only = true").unwrap();
    let catalog = Catalog::load(&paths, &HcClient::new(fake)).unwrap();
    let groups = catalog.groups();
    assert_eq!(groups[0].folder, PathBuf::from("/work"));
    assert_eq!(groups[0].visible().len(), 2);
    let live = groups[0].visible()[0].terminal.unwrap();
    assert_eq!(live.created_ms, Some(100));
    assert_eq!(live.status_ms, Some(200));
    assert_eq!(live.status.as_ref().unwrap().state, "idle");
    assert_eq!(
        fs::read_to_string(paths.home.join("hc.log")).unwrap(),
        "ls --all --json\nget --json t1\nget --json t3\n"
    );
}

#[test]
fn closing_idle_terminals_rechecks_each_one() {
    use sheepdg::{cleanup::close_idle, error::Result, Herdr, OpenedTerminal, StartTerminal};
    use std::cell::RefCell;

    struct Fake(Vec<HcTerminal>, RefCell<Vec<String>>);
    impl Herdr for Fake {
        fn live_terminals(&self) -> Result<Vec<HcTerminal>> {
            Ok(self.0.clone())
        }
        fn live_terminal(&self, address: &str) -> Result<Option<HcTerminal>> {
            Ok(self.0.iter().find(|row| row.address == address).cloned())
        }
        fn start(&self, _: StartTerminal<'_>) -> Result<OpenedTerminal> {
            panic!("unexpected launch")
        }
        fn kill(&self, address: &str) -> Result<()> {
            self.1.borrow_mut().push(address.into());
            Ok(())
        }
    }
    let row = |address: &str, labels: &str, state: &str| {
        terminal(&format!(
            r#"{{"address":"{address}","state":"live","labels":{labels},"status":{{"state":"{state}"}},"status_ms":5}}"#
        ))
    };
    let hc = Fake(
        vec![
            row("idle", r#"{"sheepdg":"1"}"#, "idle"),
            row("working", r#"{"sheepdg":"1"}"#, "working"),
            row("foreign", "{}", "idle"),
        ],
        RefCell::default(),
    );
    let all = ["idle", "working", "foreign", "gone"].map(String::from);
    assert_eq!(close_idle(&hc, &all).unwrap(), 1);
    assert_eq!(*hc.1.borrow(), ["idle"]);
}
