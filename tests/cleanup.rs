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
        paths.claude_home = home.join("claude");
        paths.codex_home = home.join("codex");
        let bin = home.join("bin");
        let projects = paths.claude_home.join("projects/work");
        for dir in [&projects, &paths.codex_home, &bin] {
            fs::create_dir_all(dir).unwrap();
        }
        let now = now_ms();
        for (id, deleted_at) in [
            ("expired-trash", Some(now - 31 * DAY)),
            ("new-trash", Some(now - DAY)),
            ("live-trash", Some(now - 40 * DAY)),
            ("ordinary-claude", None),
        ] {
            fs::write(projects.join(format!("{id}.jsonl")), "{}\n").unwrap();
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
                Ok(())
            })
            .unwrap();
        let db = rusqlite::Connection::open(paths.codex_home.join("state_5.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE threads(id TEXT, cwd TEXT, updated_at_ms INTEGER,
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
        ] {
            let parent = match id {
                "recent" => Some("old-parent"),
                "old-parent" => Some("old-grandparent"),
                _ => None,
            };
            db.execute(
                "INSERT INTO threads VALUES (?1, '/fake', ?2, ?3)",
                rusqlite::params![id, time, parent],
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
        executable(
            &bin.join("hc"),
            r#"#!/bin/sh
case "$1" in
  ls)
    printf '{"terminals":['
    added=
    for f in "$HOME"/t[1-8]; do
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
            .env("CLAUDE_CONFIG_DIR", &self.paths.claude_home)
            .env("CODEX_HOME", &self.paths.codex_home);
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
        .claude_home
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
    assert!(!report.contains("unknown-age"));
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
fn cleanup_preserves_unlabelled_live_shells() {
    let fixture = Fixture::new();
    let shell = fixture.paths.home.join("t8");
    let before = fs::read(&shell).unwrap();
    let report = fixture.run(true);
    assert!(!String::from_utf8(report.stdout).unwrap().contains("t8"));
    fixture.run(false);
    assert_eq!(fs::read(shell).unwrap(), before);
    assert!(!fs::read_to_string(fixture.paths.home.join("hc-kill.log"))
        .unwrap()
        .contains("t8"));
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
