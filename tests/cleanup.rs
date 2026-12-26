mod common;

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::json;
use sheepdg::{now_ms, Agent, Config, Paths, SessionKey, Store};
use tempfile::{tempdir_in, TempDir};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

struct Fixture {
    _root: TempDir,
    paths: Paths,
    bin: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = tempdir_in(".").unwrap();
        let home = root.path().canonicalize().unwrap();
        let mut paths = common::cli_paths(&home);
        paths.set_agent_home(Agent::Claude, home.join("claude"));
        paths.set_agent_home(Agent::Codex, home.join("codex"));
        let bin = home.join("bin");
        let projects = paths.agent_home(Agent::Claude).join("projects/work");
        for dir in [&projects, paths.agent_home(Agent::Codex), &bin] {
            fs::create_dir_all(dir).unwrap();
        }
        let now = now_ms();
        for (id, deleted_at) in [
            ("expired-trash", Some(now - 31 * DAY)),
            ("new-trash", Some(now - DAY)),
            ("live-trash", Some(now - 40 * DAY)),
            ("ordinary-claude", None),
        ] {
            fs::write(projects.join(format!("{id}.jsonl")), format!("{}\n",
                json!({"type":"user","sessionId":id,"cwd":"/work","message":{"content":"Check tests"}}))).unwrap();
            if let Some(deleted_at) = deleted_at {
                Store::new(&paths)
                    .update(|state| {
                        state.trash(&key(Agent::Claude, id), deleted_at);
                        Ok(())
                    })
                    .unwrap();
            }
        }
        Store::new(&paths)
            .update(|state| {
                state.trash(&key(Agent::Codex, "codex-trash"), now - DAY);
                state.trash_with_policy(&key(Agent::Codex, "hidden-child"), now - 50 * DAY, true);
                Ok(())
            })
            .unwrap();
        let db = rusqlite::Connection::open(paths.agent_home(Agent::Codex).join("state_5.sqlite"))
            .unwrap();
        db.execute_batch(
            "CREATE TABLE threads(id TEXT, cwd TEXT, created_at_ms INTEGER, updated_at_ms INTEGER,
                attached_thread_parent_id TEXT);",
        )
        .unwrap();
        for (id, time) in [
            ("old", Some(now - 31 * DAY)),
            ("recent", Some(now - DAY)),
            ("live", Some(now - 40 * DAY)),
            ("codex-trash", Some(now - 40 * DAY)),
            ("idle-codex", Some(now - 35 * DAY)),
            ("unknown-age", None),
            // Codex would delete `recent` along with these.
            ("old-parent", Some(now - 40 * DAY)),
            ("old-grandparent", Some(now - 50 * DAY)),
            ("pending", Some(now - 40 * DAY)),
            ("hidden-child", Some(now - 50 * DAY)),
        ] {
            let folder = if id == "pending" { "/pending" } else { "/fake" };
            let parent = match id {
                "recent" => Some("old-parent"),
                "old-parent" => Some("old-grandparent"),
                "hidden-child" => Some("recent"),
                _ => None,
            };
            db.execute(
                "INSERT INTO threads VALUES (?1, ?2, ?3, ?3, ?4)",
                rusqlite::params![id, folder, time, parent],
            )
            .unwrap();
        }
        for (address, owned, agent, session, status, since) in [
            (
                "t1",
                true,
                "codex",
                "idle-codex",
                "idle",
                Some(now - 25 * HOUR),
            ),
            (
                "t2",
                true,
                "codex",
                "live",
                "running",
                Some(now - 26 * HOUR),
            ),
            (
                "t3",
                false,
                "claude",
                "external",
                "idle",
                Some(now - 26 * HOUR),
            ),
            (
                "t4",
                true,
                "claude",
                "new-idle",
                "idle",
                Some(now - 12 * HOUR),
            ),
            ("t5", true, "claude", "unknown-idle", "idle", None),
            (
                "t6",
                true,
                "claude",
                "live-trash",
                "running",
                Some(now - 26 * HOUR),
            ),
        ] {
            let mut labels = json!({"agent":agent,"session_id":session});
            if owned {
                labels["sheepdg"] = json!("1");
            }
            fs::write(
                home.join(address),
                json!({
                    "address":address, "state":"live", "labels":labels,
                    "status":{"state":status}, "status_ms":since,
                })
                .to_string(),
            )
            .unwrap();
        }
        fs::write(
            home.join("t7"),
            json!({
                "address": "t7", "state": "live", "labels": {"sheepdg":"legacy"},
                "status": {"state":"idle"}, "status_ms": now - 25 * HOUR,
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            home.join("t8"),
            json!({
                "address": "t8", "state": "live", "agent": "bash", "cwd": home,
                "status": {"state":"idle"}, "status_ms": now - 26 * HOUR,
            })
            .to_string(),
        )
        .unwrap();
        // Its agent has written a conversation that no label names yet.
        fs::write(
            home.join("t9"),
            json!({
                "address": "t9", "state": "live", "cwd": "/pending",
                "labels": {"sheepdg": "1", "agent": "codex",
                    "launch_ms": (now - 41 * DAY).to_string()},
                "status": {"state": "running"},
            })
            .to_string(),
        )
        .unwrap();
        executable(
            &bin.join("hc"),
            r#"#!/bin/sh
case "$1" in
  ls)
    printf '{"terminals":['
    added=
    for f in "$HOME"/t[1-9]; do
      [ -f "$f" ] || continue
      printf '%s{"address":"%s","state":"live"}' "$added" "${f##*/}"
      added=,
    done
    printf ']}\n';;
  get) /bin/cat "$HOME/$3" ;;
  kill)
    printf '%s\n' "$*" >> "$HOME/hc-kill.log"
    /bin/rm -- "$HOME/$3"
    echo '{}' ;;
  *) exit 2 ;;
esac
"#,
        );
        executable(
            &bin.join("codex"),
            r#"#!/bin/sh
[ "$CODEX_HOME" = "$HOME/codex" ] || exit 3
[ "$1 $2" = 'delete --force' ] || exit 4
printf '%s\n' "$*" >> "$HOME/codex-delete.log"
"#,
        );
        Self {
            _root: root,
            paths,
            bin,
        }
    }

    fn run(&self, dry: bool) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sheepdg"));
        command
            .env_clear()
            .current_dir(&self.paths.home)
            .arg("cleanup");
        command
            .env("PATH", &self.bin)
            .env("HOME", &self.paths.home)
            .env("CLAUDE_CONFIG_DIR", self.paths.agent_home(Agent::Claude))
            .env("CODEX_HOME", self.paths.agent_home(Agent::Codex));
        for (key, folder) in [
            ("XDG_DATA_HOME", "data"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_STATE_HOME", "state"),
            ("XDG_CACHE_HOME", "cache"),
            ("XDG_RUNTIME_DIR", "runtime"),
        ] {
            command.env(key, self.paths.home.join(folder));
        }
        if dry {
            command.arg("--dry-run");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }
}

fn executable(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn key(agent: Agent, id: &str) -> SessionKey {
    SessionKey {
        agent,
        id: id.into(),
    }
}

#[test]
fn cleanup_dry_run_and_apply_respect_default_retention() {
    let fixture = Fixture::new();
    let home = &fixture.paths.home;
    let state_file = fixture.paths.data_dir.join("state.json");
    let before = fs::read(&state_file).unwrap();
    let expired = fixture
        .paths
        .agent_home(Agent::Claude)
        .join("projects/work/expired-trash.jsonl");
    let dry = fixture.run(true);
    let report = String::from_utf8(dry.stdout).unwrap();
    for action in [
        "Would close idle terminal t1",
        "t7",
        "expired-trash",
        "idle-codex",
        "old",
    ] {
        assert!(report.contains(action), "{report}");
    }
    for kept in ["unknown-age", "pending", "t8"] {
        assert!(!report.contains(kept), "{report}");
    }
    assert_eq!(fs::read(&state_file).unwrap(), before);
    assert!(expired.exists());
    assert!(!home.join("hc-kill.log").exists());
    assert!(!home.join("codex-delete.log").exists());

    let applied = fixture.run(false);
    assert!(String::from_utf8(applied.stdout)
        .unwrap()
        .contains("expired-trash"));
    assert_eq!(
        fs::read_to_string(home.join("hc-kill.log")).unwrap(),
        "kill --json t1\nkill --json t7\n"
    );
    assert!(Store::new(&fixture.paths)
        .load()
        .unwrap()
        .deleted_at(&key(Agent::Codex, "hidden-child"))
        .is_some());
    assert_eq!(
        fs::read_to_string(home.join("codex-delete.log")).unwrap(),
        "delete --force idle-codex\ndelete --force old\n"
    );
    assert!(!expired.exists());
    let state = Store::new(&fixture.paths).load().unwrap();
    assert!(state
        .deleted_at(&key(Agent::Claude, "expired-trash"))
        .is_none());
    for name in ["new-trash", "live-trash", "ordinary-claude"] {
        assert!(expired.with_file_name(format!("{name}.jsonl")).exists());
    }
}

#[test]
fn cleanup_removes_orphaned_and_expired_run_records() {
    let fixture = Fixture::new();
    let runs = fixture.paths.data_dir.join("runs");
    fs::create_dir_all(&runs).unwrap();
    let write_run = |id: &str, parent_agent: &str, parent_id: &str| {
        let path = runs.join(format!("1798254000000-{id}.jsonl"));
        fs::write(
            &path,
            format!(
                "{}\n",
                json!({"type":"sheepdg.run","agent":"codex",
            "parent_agent":parent_agent,"parent_id":parent_id,"folder":"/elsewhere",
            "started_at_ms":1798254000000_i64,"task":"Check tests"})
            ),
        )
        .unwrap();
        path
    };
    let orphan = write_run("orphan", "claude", "missing-parent");
    let deleted_parent = write_run("deleted-parent", "claude", "expired-trash");
    let expired = write_run("expired", "codex", "recent");
    let retained = write_run("retained", "codex", "recent");
    let recent = write_run("recent-trash", "codex", "recent");
    let expired_key = key(Agent::Codex, "run:1798254000000-expired");
    let recent_key = key(Agent::Codex, "run:1798254000000-recent-trash");
    Store::new(&fixture.paths)
        .update(|state| {
            state.trash(&expired_key, now_ms() - 31 * DAY);
            state.trash(&recent_key, now_ms() - DAY);
            Ok(())
        })
        .unwrap();
    for dry in [true, false] {
        let output = String::from_utf8(fixture.run(dry).stdout).unwrap();
        for (path, id) in [
            (&orphan, "orphan"),
            (&deleted_parent, "deleted-parent"),
            (&expired, "expired"),
        ] {
            assert!(output.contains(&format!("1798254000000-{id}")), "{output}");
            assert_eq!(path.exists(), dry);
        }
        assert!(retained.exists());
        assert!(recent.exists());
        let state = Store::new(&fixture.paths).load().unwrap();
        assert_eq!(state.deleted_at(&expired_key).is_some(), dry);
        assert!(state.deleted_at(&recent_key).is_some());
    }
}

#[test]
fn config_can_override_each_cleanup_threshold() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.paths.config_file.parent().unwrap()).unwrap();
    fs::write(
        &fixture.paths.config_file,
        "language = \"zh-TW\"\n[cleanup]\nidle_hours = 48\ntrash_days = 60\ncodex_days = 60\n",
    )
    .unwrap();
    let config = Config::load(&fixture.paths).unwrap();
    assert_eq!(config.cleanup.idle_hours, 48);
    assert_eq!(config.cleanup.trash_days, 60);
    assert_eq!(config.cleanup.codex_days, 60);
    let dry = fixture.run(true);
    assert!(String::from_utf8(dry.stdout)
        .unwrap()
        .contains("沒有需要清理的項目"));
}

#[cfg(target_os = "linux")]
#[test]
fn low_memory_decides_instead_of_the_hours() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.paths.config_file.parent().unwrap()).unwrap();
    let closed = |low_memory_mb: u64| {
        let config = format!("[cleanup]\nidle_hours = 1\nlow_memory_mb = {low_memory_mb}\n");
        fs::write(&fixture.paths.config_file, config).unwrap();
        fixture.run(false);
        fs::read_to_string(fixture.paths.home.join("hc-kill.log")).unwrap_or_default()
    };
    assert_eq!(closed(1), "");
    // The one that has been idle longest goes first.
    assert_eq!(
        closed(1 << 40),
        "kill --json t1\nkill --json t7\nkill --json t4\n"
    );
}
