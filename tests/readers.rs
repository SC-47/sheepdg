use std::{fs, path::Path};

use rusqlite::Connection;
use sheepdg::{read_claude, read_codex, Agent, Role};
use tempfile::tempdir_in;

fn write(root: &Path, name: &str, contents: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

#[test]
fn claude_reads_messages_titles_and_relocated_folder() {
    let root = tempdir_in(".").unwrap();
    write(
        root.path(),
        "projects/-encoded/a.jsonl",
        r#"
{"type":"user","sessionId":"a","cwd":"/original","entrypoint":"cli","timestamp":"2025-01-01T00:00:00Z","isMeta":true,"message":{"content":"injected"}}
{"type":"user","sessionId":"a","cwd":"/original","entrypoint":"cli","timestamp":"2025-01-01T00:00:01Z","message":{"content":"first question"}}
{"type":"user","sessionId":"a","message":{"content":[{"type":"tool_result","content":"internal"}]}}
{"type":"assistant","sessionId":"a","timestamp":"2025-01-01T00:00:02.250Z","message":{"content":[{"type":"thinking","thinking":"internal"},{"type":"text","text":"answer"}]}}
{"type":"custom-title","sessionId":"a","customTitle":"previous rename"}
{"type":"ai-title","sessionId":"a","aiTitle":"Generated"}
{"type":"custom-title","sessionId":"a","customTitle":"Native rename"}
{"type":"relocated","sessionId":"a","relocatedCwd":"/new folder"}
{"type":"user"
"#,
    );
    let rows = read_claude(root.path()).unwrap();
    let row = &rows[0];
    assert_eq!(row.agent, Agent::Claude);
    assert_eq!(row.id, "a");
    assert_eq!(row.folder, Path::new("/new folder"));
    assert_eq!(row.created_at_ms, 1_735_689_600_000);
    assert_eq!(row.updated_at_ms, 1_735_689_602_250);
    assert_eq!(row.agent_title.as_deref(), Some("Generated"));
    assert_eq!(row.native_title.as_deref(), Some("Native rename"));
    assert_eq!(row.first_message.as_deref(), Some("first question"));
    assert_eq!(row.preview.len(), 2);
    assert_eq!(row.preview[1].role, Role::Assistant);
    assert_eq!(row.preview[1].text, "answer");
}

#[test]
fn claude_uses_history_for_legacy_rows_and_reads_every_entrypoint() {
    let root = tempdir_in(".").unwrap();
    write(
        root.path(),
        "history.jsonl",
        r#"
{"sessionId":"old","project":"/a-b/c","display":"older prompt","timestamp":1735689600000}
{"sessionId":"old","project":"/a-b/c","display":"newer prompt","timestamp":1735689601000}
{"sessionId":"script","project":"/scripts","display":"invoked","timestamp":1735689600000}
"#,
    );
    write(
        root.path(),
        "projects/-a-b-c/old.jsonl",
        r#"{"type":"assistant","message":{"content":"old reply"}}"#,
    );
    write(
        root.path(),
        "projects/-scripts/script.jsonl",
        r#"{"type":"user","entrypoint":"sdk-cli","message":{"content":"invoked"}}"#,
    );
    write(
        root.path(),
        "projects/-desktop/desktop.jsonl",
        r#"{"type":"user","sessionId":"desktop","entrypoint":"claude-desktop","cwd":"/desktop","message":{"content":"desktop prompt"}}"#,
    );
    let rows = read_claude(root.path()).unwrap();
    let old = rows.iter().find(|row| row.id == "old").unwrap();
    assert_eq!(old.folder, Path::new("/a-b/c"));
    assert_eq!(old.first_message.as_deref(), Some("older prompt"));
    assert_eq!(old.updated_at_ms, 1_735_689_601_000);
    assert!(rows.iter().any(|row| row.id == "desktop"));
    assert!(rows.iter().any(|row| row.id == "script"));
}

#[test]
fn codex_joins_sqlite_index_and_rollouts_from_every_source() {
    let root = tempdir_in(".").unwrap();
    let sql = Connection::open(root.path().join("state_5.sqlite")).unwrap();
    sql.execute_batch(
        r#"
CREATE TABLE threads(
    id TEXT, cwd TEXT, created_at INTEGER, updated_at INTEGER,
    created_at_ms INTEGER, updated_at_ms INTEGER, source TEXT,
    title TEXT, first_user_message TEXT, rollout_path TEXT, archived INTEGER, name TEXT
);
INSERT INTO threads VALUES
    ('cli','/repo',1735689600,1735689601,1735689600002,1735689601003,
     'cli','first question','first question','/stale/rollout.jsonl',0,NULL),
    ('exec','/batch',1735689600,1735689601,NULL,NULL,
     'exec','Batch title','scripted prompt','',0,NULL),
    ('desktop','/desktop',1735689600,1735689601,NULL,NULL,
     'vscode','desktop prompt','desktop prompt','',1,'Desktop title');
"#,
    )
    .unwrap();
    write(
        root.path(),
        "session_index.jsonl",
        r#"
{"id":"cli","thread_name":"Index title","updated_at":"2025-01-01T00:00:04Z"}
{"id":"desktop","thread_name":"Old name","updated_at":"2025-01-01T00:00:01Z"}
"#,
    );
    write(
        root.path(),
        "sessions/2025/01/01/rollout.jsonl",
        r#"
{"timestamp":"2025-01-01T00:00:00Z","type":"session_meta","payload":{"id":"cli","cwd":"/repo","source":"cli","originator":"codex_cli_rs"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"injected context"}]}}
{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":"first question"}]}}}
{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"answer"}]}}
{"timestamp":"2025-01-01T00:00:03Z","type":"event_msg","payload":{"type":"agent_message","message":"answer"}}
"#,
    );
    let rows = read_codex(root.path()).unwrap();
    assert_eq!(rows.len(), 3);
    let cli = rows.iter().find(|row| row.id == "cli").unwrap();
    assert_eq!(cli.agent, Agent::Codex);
    assert_eq!(cli.created_at_ms, 1_735_689_600_002);
    assert_eq!(cli.updated_at_ms, 1_735_689_604_000);
    assert_eq!(cli.agent_title.as_deref(), Some("Index title"));
    assert_eq!(cli.first_message.as_deref(), Some("first question"));
    assert_eq!(
        cli.preview
            .iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>(),
        ["first question", "answer"]
    );
    let exec = rows.iter().find(|row| row.id == "exec").unwrap();
    assert_eq!(exec.agent_title.as_deref(), Some("Batch title"));
    assert_eq!(exec.updated_at_ms, 1_735_689_601_000);
    let desktop = rows.iter().find(|row| row.id == "desktop").unwrap();
    assert_eq!(desktop.agent_title.as_deref(), Some("Desktop title"));
}

#[test]
fn codex_reads_rollout_only_and_archived_sessions_and_bounds_the_preview() {
    let root = tempdir_in(".").unwrap();
    let mut body = String::from(
        r#"{"type":"session_meta","payload":{"id":"solo","cwd":"/archive","timestamp":"2025-01-01T00:00:00Z","source":"cli"}}"#,
    );
    for i in 1..=7 {
        body.push_str(&format!(r#"
{{"timestamp":"2025-01-01T00:00:0{i}Z","type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"question {i}"}}]}}}}"#));
    }
    write(root.path(), "archived_sessions/rollout.jsonl", &body);
    let rows = read_codex(root.path()).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].first_message.as_deref(), Some("question 1"));
    assert_eq!(rows[0].preview.len(), 5);
    assert_eq!(rows[0].preview[0].text, "question 3");
    assert_eq!(rows[0].updated_at_ms, 1_735_689_607_000);
}

#[test]
fn absent_agent_directories_are_empty() {
    let root = tempdir_in(".").unwrap();
    let absent = root.path().join("absent");
    assert!(read_claude(&absent).unwrap().is_empty());
    assert!(read_codex(&absent).unwrap().is_empty());
}

#[test]
fn codex_reads_structured_assistant_text_without_a_duplicate_response_row() {
    let root = tempdir_in(".").unwrap();
    write(
        root.path(),
        "sessions/rollout.jsonl",
        r#"
{"type":"session_meta","payload":{"id":"cli","cwd":"/repo","source":"cli"}}
{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"Structured reply"}]}}}
"#,
    );
    let rows = read_codex(root.path()).unwrap();
    assert_eq!(rows[0].preview[0].text, "Structured reply");
}

#[test]
fn claude_skips_local_commands_and_removes_reminders_from_preview() {
    let root = tempdir_in(".").unwrap();
    write(
        root.path(),
        "projects/-work/a.jsonl",
        r#"
{"type":"user","cwd":"/work","entrypoint":"cli","message":{"content":"<local-command-caveat>automatic note</local-command-caveat>"}}
{"type":"user","message":{"content":"<command-name>/help</command-name>\n<command-args></command-args>"}}
{"type":"user","message":{"content":"<system-reminder>context</system-reminder>\n actual prompt \n<system-reminder>more context</system-reminder>"}}
"#,
    );
    let row = read_claude(root.path()).unwrap().pop().unwrap();
    assert_eq!(row.first_message.as_deref(), Some("actual prompt"));
    assert_eq!(row.preview.len(), 1);
    assert_eq!(row.preview[0].text, "actual prompt");
}

#[test]
fn codex_uses_the_newest_state_file_and_sees_committed_wal_rows() {
    use std::fs::{FileTimes, OpenOptions};
    use std::time::{Duration, SystemTime};

    let root = tempdir_in(".").unwrap();
    let older = root.path().join("state_4.sqlite");
    let stale = Connection::open(&older).unwrap();
    stale
        .execute_batch(
            "CREATE TABLE threads(id TEXT, cwd TEXT);
        INSERT INTO threads VALUES('stale', '/older');",
        )
        .unwrap();
    drop(stale);
    let mtime = SystemTime::now() - Duration::from_secs(3600);
    OpenOptions::new()
        .write(true)
        .open(older)
        .unwrap()
        .set_times(FileTimes::new().set_modified(mtime))
        .unwrap();
    let fresh = Connection::open(root.path().join("state_5.sqlite")).unwrap();
    fresh
        .execute_batch(
            "PRAGMA journal_mode = WAL;
        PRAGMA wal_autocheckpoint = 0;
        CREATE TABLE threads(id TEXT, cwd TEXT);
        INSERT INTO threads VALUES('fresh', '/newer');",
        )
        .unwrap();
    let rows = read_codex(root.path()).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "fresh");
}

fn parent(row: &sheepdg::Conversation) -> Option<&str> {
    row.parent.as_ref().map(|parent| parent.id.as_str())
}

#[test]
fn claude_links_forks_and_subagents_to_their_conversation() {
    let root = tempdir_in(".").unwrap();
    write(
        root.path(),
        "projects/demo/main.jsonl",
        r#"
{"type":"user","sessionId":"main","cwd":"/repo","timestamp":"2025-01-01T00:00:00Z","message":{"content":"start"}}
{"type":"user","sessionId":"main","isSidechain":true,"message":{"content":"old inline sidechain"}}
"#,
    );
    write(
        root.path(),
        "projects/demo/fork.jsonl",
        r#"
{"type":"custom-title","sessionId":"fork","customTitle":"Forked"}
{"type":"user","sessionId":"fork","cwd":"/repo","forkedFrom":{"sessionId":"main","messageUuid":"m"},"timestamp":"2025-01-01T00:00:00Z","message":{"content":"start"}}
"#,
    );
    write(
        root.path(),
        "projects/demo/moved.jsonl",
        r#"
{"type":"derived-from","sessionId":"moved","sessions":[{"type":"unknown","id":null,"via":"launch"},{"type":"claude_code_session","id":"main","via":"fork"}]}
{"type":"user","sessionId":"moved","cwd":"/repo","timestamp":"2025-01-01T00:00:00Z","message":{"content":"start"}}
"#,
    );
    write(
        root.path(),
        "projects/demo/resumed.jsonl",
        r#"
{"type":"derived-from","sessionId":"resumed","sessions":[{"type":"claude_code_session","id":"main","via":"resume"}]}
{"type":"user","sessionId":"resumed","cwd":"/repo","timestamp":"2025-01-01T00:00:00Z","message":{"content":"start"}}
"#,
    );
    let agent = r#"
{"type":"user","sessionId":"main","agentId":"a1","isSidechain":true,"cwd":"/repo/tree","timestamp":"2025-01-02T00:00:00Z","message":{"content":"look around"}}
{"type":"assistant","sessionId":"main","agentId":"a1","isSidechain":true,"message":{"content":[{"type":"text","text":"done"}]}}
"#;
    write(
        root.path(),
        "projects/demo/main/subagents/agent-a1.jsonl",
        agent,
    );
    write(
        root.path(),
        "projects/demo/main/subagents/agent-a1.meta.json",
        r#"{"description":"Survey the code","agentType":"Explore"}"#,
    );
    write(
        root.path(),
        "projects/demo/main/subagents/workflows/run/agent-a2.jsonl",
        agent,
    );
    write(
        root.path(),
        "projects/demo/main/subagents/model-calls/log.jsonl",
        agent,
    );

    let rows = read_claude(root.path()).unwrap();
    let ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(
        ids,
        ["agent-a1", "agent-a2", "fork", "main", "moved", "resumed"]
    );
    assert_eq!(rows[0].title(None), Some("Survey the code"));
    assert_eq!(rows[0].preview.len(), 2);
    assert_eq!(rows[1].title(None), Some("look around"));
    for (row, expected, subagent) in [
        (&rows[0], Some("main"), true),
        (&rows[1], Some("main"), true),
        (&rows[2], Some("main"), false),
        (&rows[3], None, false),
        (&rows[4], Some("main"), false),
        (&rows[5], None, false),
    ] {
        assert_eq!((parent(row), row.subagent), (expected, subagent), "{row:?}");
    }
    assert_eq!(rows[3].preview.len(), 1);
}

#[test]
fn codex_links_threads_from_rollouts_and_the_database() {
    let root = tempdir_in(".").unwrap();
    for (id, fields) in [
        ("top", r#""source":"cli""#),
        (
            "guardian",
            r#""parent_thread_id":"top","source":{"subagent":{"other":"guardian"}}"#,
        ),
        (
            "spawned",
            r#""source":{"subagent":{"thread_spawn":{"parent_thread_id":"top"}}}"#,
        ),
        ("own", r#""parent_thread_id":"own""#),
    ] {
        write(
            root.path(),
            &format!("sessions/{id}.jsonl"),
            &format!(
                r#"{{"type":"session_meta","payload":{{"id":"{id}","cwd":"/repo",{fields}}}}}"#
            ),
        );
    }
    write(
        root.path(),
        "sessions/fork.jsonl",
        r#"
{"type":"session_meta","payload":{"id":"fork","cwd":"/fork","forked_from_id":"top"}}
{"type":"session_meta","payload":{"id":"top","cwd":"/repo","source":"cli"}}
"#,
    );
    let sql = Connection::open(root.path().join("state_5.sqlite")).unwrap();
    sql.execute_batch(
        "CREATE TABLE threads(id TEXT, cwd TEXT, attached_thread_parent_id TEXT);
         CREATE TABLE thread_spawn_edges(parent_thread_id TEXT, child_thread_id TEXT, status TEXT);
         INSERT INTO threads VALUES ('edge','/repo',NULL), ('attached','/repo','top');
         INSERT INTO thread_spawn_edges VALUES ('top','edge','open'), ('top','missing','open');",
    )
    .unwrap();

    let rows = read_codex(root.path()).unwrap();
    let links: Vec<_> = rows
        .iter()
        .map(|row| (row.id.as_str(), parent(row)))
        .collect();
    assert_eq!(
        links,
        [
            ("attached", Some("top")),
            ("edge", Some("top")),
            ("fork", Some("top")),
            ("guardian", Some("top")),
            ("own", None),
            ("spawned", Some("top")),
            ("top", None),
        ]
    );
    assert!(rows.iter().all(|row| !row.subagent));
}
