use std::{fs, path::PathBuf};

use rusqlite::Connection;
use serde_json::{json, Value};
use sheepdg::{
    schedules::{self, ScheduleChange},
    Agent, Paths,
};

fn fixture() -> (tempfile::TempDir, Paths, PathBuf) {
    let dir = tempfile::tempdir_in(".").unwrap();
    let home = fs::canonicalize(dir.path()).unwrap();
    let mut paths = Paths::new(home.clone(), &home, &home);
    paths.codex_home = home.join("custom-codex");
    let claude = if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Claude")
    } else {
        home.join(".config/Claude")
    };
    (dir, paths, claude)
}

fn write_tasks(claude: &std::path::Path, source: &str, data: &Value) -> PathBuf {
    let dir = claude.join(source).join("profile").join("workspace");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("scheduled-tasks.json");
    fs::write(&file, serde_json::to_vec(data).unwrap()).unwrap();
    file
}

#[test]
fn lists_both_claude_sources_and_edits_only_the_latest_matching_entry() {
    let (_dir, paths, claude) = fixture();
    let prompt = paths.home.join("prompts/job/SKILL.md");
    fs::create_dir_all(prompt.parent().unwrap()).unwrap();
    fs::write(&prompt, "Prompt").unwrap();
    let mut document = json!({
        "scheduledTasks": [
            {"id": "job", "displayName": "Daily job search", "cronExpression": "0 8 * * *",
             "enabled": true, "lastRunAt": "2026-12-02T12:12:16.810Z",
             "lastScheduledFor": "2026-12-02T08:00:00Z", "cwd": "/work",
             "filePath": prompt, "future": {"mode": "auto"}},
            {"id": "other", "enabled": false},
            {"invalid": true}
        ],
        "recordedSkips": {"job": 3},
        "future": [1, 2]
    });
    let file = write_tasks(&claude, "claude-code-sessions", &document);
    let second = write_tasks(
        &claude,
        "local-agent-mode-sessions",
        &json!({"scheduledTasks": [{"id": "job", "displayName": "Local job", "enabled": true}]}),
    );
    let untouched = fs::read(&second).unwrap();
    let (rows, warnings) = schedules::list(&paths);
    assert!(warnings.is_empty());
    assert_eq!(rows.len(), 3);
    let job = rows
        .iter()
        .find(|row| row.name == "Daily job search")
        .unwrap();
    assert_eq!(job.key.agent(), Some(Agent::Claude));
    assert_eq!(job.rule.as_deref(), Some("0 8 * * *"));
    assert_eq!(job.enabled, Some(true));
    assert_eq!(job.last_run_ms, Some(1_796_213_536_810));
    assert_eq!(job.next_run_ms, None);
    assert_eq!(job.cwds, ["/work"]);

    document["scheduledTasks"][0]["enabled"] = json!(false);
    document["scheduledTasks"][1]["enabled"] = json!(true);
    document["newFromApp"] = json!(["retained"]);
    fs::write(&file, serde_json::to_vec(&document).unwrap()).unwrap();
    schedules::change(&job.key, ScheduleChange::Toggle).unwrap();
    document["scheduledTasks"][0]["enabled"] = json!(true);
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap(),
        document
    );

    schedules::change(&job.key, ScheduleChange::Delete).unwrap();
    document["scheduledTasks"].as_array_mut().unwrap().remove(0);
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap(),
        document
    );
    assert_eq!(fs::read(second).unwrap(), untouched);
    assert_eq!(fs::read_to_string(prompt).unwrap(), "Prompt");
    let contents = fs::read(&file).unwrap();
    assert!(schedules::change(&job.key, ScheduleChange::Delete).is_err());
    assert_eq!(fs::read(&file).unwrap(), contents);
}

#[test]
fn missing_and_malformed_sources_keep_healthy_rows_available() {
    let (_dir, paths, claude) = fixture();
    let database = paths.codex_home.join("sqlite/codex.db");
    let (rows, warnings) = schedules::list(&paths);
    assert!(rows.is_empty() && warnings.is_empty());
    assert!(!database.exists());
    fs::create_dir_all(database.parent().unwrap()).unwrap();
    let _db = Connection::open(database).unwrap();
    let invalid = write_tasks(&claude, "claude-code-sessions", &json!({}));
    fs::write(invalid, b"{").unwrap();
    write_tasks(
        &claude,
        "local-agent-mode-sessions",
        &json!({"scheduledTasks": [{"id": "good", "enabled": true}]}),
    );
    let (rows, warnings) = schedules::list(&paths);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "good");
    assert_eq!(warnings.len(), 1);
}

#[test]
fn codex_actions_use_the_configured_database_and_preserve_run_history() {
    let (_dir, paths, _) = fixture();
    let database = paths.codex_home.join("sqlite/codex.db");
    fs::create_dir_all(database.parent().unwrap()).unwrap();
    let db = Connection::open(database).unwrap();
    db.execute_batch(
        "CREATE TABLE automations (
            id TEXT PRIMARY KEY, name TEXT, prompt TEXT, status TEXT DEFAULT 'ACTIVE',
            next_run_at INTEGER, last_run_at INTEGER, cwds TEXT, rrule TEXT,
            created_at INTEGER, updated_at INTEGER, future TEXT
        );
        CREATE TABLE automation_runs (
            automation_id TEXT REFERENCES automations(id) ON DELETE CASCADE
        );
        INSERT INTO automations VALUES
            ('work', 'Work report', 'prompt', 'ACTIVE', 1800000000000, 1799000000,
             '[\"/work\",\"/other\"]', 'FREQ=DAILY', 1798000000000, 1798000000000, 'keep'),
            ('old', NULL, NULL, 'PAUSED', NULL, NULL, 'broken', NULL, 1798000000, NULL, NULL);
        INSERT INTO automation_runs VALUES ('work');",
    )
    .unwrap();

    let (rows, warnings) = schedules::list(&paths);
    assert!(warnings.is_empty());
    assert_eq!(rows.len(), 2);
    let work = rows.iter().find(|row| row.name == "Work report").unwrap();
    let old = rows.iter().find(|row| row.name == "old").unwrap();
    assert_eq!(work.key.agent(), Some(Agent::Codex));
    assert_eq!(work.rule.as_deref(), Some("FREQ=DAILY"));
    assert_eq!(work.enabled, Some(true));
    assert_eq!(work.last_run_ms, Some(1_799_000_000_000));
    assert_eq!(work.next_run_ms, Some(1_800_000_000_000));
    assert_eq!(work.cwds, ["/work", "/other"]);
    assert!(old.cwds.is_empty());

    let before = sheepdg::now_ms();
    schedules::change(&work.key, ScheduleChange::Toggle).unwrap();
    schedules::change(&old.key, ScheduleChange::Toggle).unwrap();
    let read = |id: &str| {
        db.query_row(
            "SELECT status, updated_at, future FROM automations WHERE id = ?",
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .unwrap()
    };
    let (status, updated, future) = read("work");
    assert_eq!(status, "PAUSED");
    assert!((before..=sheepdg::now_ms()).contains(&updated));
    assert_eq!(future.as_deref(), Some("keep"));
    let (status, updated, _) = read("old");
    assert_eq!(status, "ACTIVE");
    assert!((before / 1000..=sheepdg::now_ms() / 1000).contains(&updated));

    schedules::change(&work.key, ScheduleChange::Delete).unwrap();
    assert!(schedules::change(&work.key, ScheduleChange::Toggle).is_err());
    let count = |sql| db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    assert_eq!(
        count("SELECT count(*) FROM automation_runs WHERE automation_id = 'work'"),
        1
    );
    assert_eq!(count("SELECT count(*) FROM automations"), 1);
}
