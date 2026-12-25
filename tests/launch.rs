#![cfg(unix)]

mod common;

use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        mpsc::{self, Receiver},
        OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

use portable_pty::{native_pty_system, Child, CommandBuilder, PtySize};
use serde_json::json;
use tempfile::{tempdir_in, TempDir};

fn fixture_peer() -> &'static Path {
    static PEER: OnceLock<PathBuf> = OnceLock::new();
    PEER.get_or_init(|| {
        // Cargo does not build examples for a targeted `cargo test --test launch`.
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
        let target = repo.join("target");
        let status = Command::new(env!("CARGO"))
            .current_dir(repo)
            .args([
                "build",
                "--locked",
                "--example",
                "fixture-peer",
                "--target-dir",
            ])
            .arg(&target)
            .status()
            .expect("build the fixture peer");
        assert!(status.success(), "fixture peer build failed");
        target.join("debug/examples/fixture-peer")
    })
}

struct Fixture {
    dir: TempDir,
    home: PathBuf,
    work: PathBuf,
    paths: sheepdg::Paths,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempdir_in(".").unwrap();
        let home = dir.path().canonicalize().unwrap();
        let work = home.join("work with spaces");
        let paths = common::cli_paths(&home);
        for folder in [
            work.clone(),
            home.join("claude/projects/work"),
            home.join("codex/sessions"),
            paths.config_file.parent().unwrap().to_path_buf(),
            home.join("bin"),
        ] {
            fs::create_dir_all(folder).unwrap();
        }

        for (id, title, time) in [
            ("claude-closed", "Claude Draft", 2024),
            ("claude-live", "Live Chat", 2023),
        ] {
            let mut rows = vec![
                json!({"type":"custom-title", "customTitle":title, "sessionId":id}),
                json!({"type":"user","sessionId":id,"cwd":work,"entrypoint":"cli",
                    "timestamp":format!("{time}-01-01T00:00:00Z"),"message":{"content":"first turn"}}),
            ];
            if id == "claude-closed" {
                for n in 0..8 {
                    let body = if n == 0 {
                        "older-claude-needle"
                    } else {
                        "recent turn"
                    };
                    rows.push(
                        json!({"type":"assistant","sessionId":id,"message":{"content":body}}),
                    );
                }
            }
            fs::write(
                home.join(format!("claude/projects/work/{id}.jsonl")),
                rows.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
            .unwrap();
        }
        let mut rows = vec![
            json!({"type":"session_meta","payload":{"id":"codex-closed","cwd":work,"source":"cli",
                "timestamp":"2022-01-01T00:00:00Z"}}),
            json!({"type":"event_msg","payload":{"type":"user_message","message":"Codex Notes"}}),
        ];
        for n in 0..8 {
            let body = if n == 0 {
                "OLDER-CODEX-NEEDLE"
            } else {
                "recent turn"
            };
            rows.push(
                json!({"type":"event_msg","payload":{"type":"agent_message","message":body}}),
            );
        }
        rows.push(
            json!({"type":"event_msg","payload":{"type":"item_completed","item":{
                "type":"AgentMessage","content":[{"type":"text","text":"new structured turn"}]
            }}}),
        );
        fs::write(
            home.join("codex/sessions/rollout.jsonl"),
            rows.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();

        let fake = home.join("bin/hc");
        fs::write(
            &fake,
            r#"#!/bin/sh
if [ "$1" = connect ]; then
  if [ -f "$HOME/link-terminal.json" ]; then exec "$FIXTURE_PEER" connect-links; fi
  exec "$FIXTURE_PEER" connect
fi
IFS='	'
printf '%s\n' "$*" >> "$HOME/hc.log"
unset IFS
case "$1" in
  ls)
    if [ "$2" = "--all" ] && [ -f "$HOME/slow-list" ]; then
      > "$HOME/listing"
      /bin/sleep 3
    fi
    if [ -f "$HOME/shell.json" ]; then
      printf '{"terminals":[{"address":"t1","state":"live"},'
      /bin/cat "$HOME/shell.json"
      printf ']}\n'
    elif [ -f "$HOME/killed" ]; then
      echo '{"terminals":[]}'
    elif [ -f "$HOME/pending" ]; then
      echo '{"terminals":[{"address":"t1","state":"live"},{"address":"t99","state":"live"}]}'
    elif [ -f "$HOME/launched-shell.json" ]; then
      printf '{"terminals":[{"address":"t1","state":"live"},{"address":"t99","state":"live","agent":"bash","cwd":"%s/work with spaces","name":"bash-2"}]}\n' "$HOME"
    else
      echo '{"terminals":[{"address":"t1","state":"live"}]}'
    fi ;;
  get)
    if [ "$3" = t26 ]; then
      /bin/cat "$HOME/shell.json"
    elif [ "$3" = t99 ] && [ -f "$HOME/launched-shell.json" ]; then
      /bin/cat "$HOME/launched-shell.json"
    elif [ "$3" = t99 ]; then
      read launch < "$HOME/pending"
      session=
      if [ -f "$HOME/pending-label" ]; then read session < "$HOME/pending-label"; fi
      printf '{"address":"t99","state":"live","cwd":"%s/work with spaces","labels":{"sheepdg":"1","agent":"codex","launch_ms":"%s","session_id":"%s"}}\n' "$HOME" "$launch" "$session"
    elif [ -f "$HOME/link-terminal.json" ]; then
      /bin/cat "$HOME/link-terminal.json"
    else
      echo '{"address":"t1","state":"live","name":"live-chat","labels":{"sheepdg":"1","agent":"claude","session_id":"claude-live"}}'
    fi ;;
  run)
    if [ "$9" = bash ]; then
      echo '{"error":{"kind":"name_taken"}}' >&2
      exit 1
    fi
    if [ "$9" = bash-2 ]; then
      echo '{"address":"t99","state":"live","labels":{"sheepdg":"1","agent":"bash"}}' > "$HOME/launched-shell.json"
    fi
    echo '{"address":"t99","state":"live"}' ;;
  label)
    if [ "$3" = t99 ]; then printf '%s\n' "${4#session_id=}" > "$HOME/pending-label"; fi
    echo '{}' ;;
  kill)
    if [ "$3" = t26 ]; then
      /bin/rm -- "$HOME/shell.json"
    else
      > "$HOME/killed"
    fi
    echo '{}' ;;
  *) exit 2 ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(fake, fs::Permissions::from_mode(0o700)).unwrap();
        let codex = home.join("codex-cli");
        fs::create_dir(&codex).unwrap();
        fs::write(
            codex.join("codex"),
            r#"#!/bin/sh
printf '%s\n' "$*" >> "$HOME/codex.log"
"#,
        )
        .unwrap();
        fs::set_permissions(codex.join("codex"), fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            dir,
            home,
            work,
            paths,
        }
    }

    fn start(&self) -> Tui {
        self.start_with_title("Live Chat")
    }

    fn start_with_title(&self, title: &str) -> Tui {
        let pty = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 100,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_sheepdg"));
        command.cwd(self.dir.path().canonicalize().unwrap());
        command.env_clear();
        command.env("FIXTURE_PEER", fixture_peer());
        command.env("TERM", "xterm-256color");
        command.env("TZ", "Asia/Taipei");
        // Only fixture commands are on PATH. In particular, there is no rg.
        command.env(
            "PATH",
            std::env::join_paths([
                self.home.join("bin"),
                self.home.join("codex-cli"),
                self.home.join("claude-cli"),
            ])
            .unwrap(),
        );
        command.env("HOME", &self.home);
        command.env("TMPDIR", &self.home);
        for (key, folder) in [
            ("CLAUDE_CONFIG_DIR", "claude"),
            ("CODEX_HOME", "codex"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_CACHE_HOME", "cache"),
            ("XDG_STATE_HOME", "state"),
            ("XDG_RUNTIME_DIR", "runtime"),
        ] {
            command.env(key, self.home.join(folder));
        }
        let child = pty.slave.spawn_command(command).unwrap();
        drop(pty.slave);
        let mut reader = pty.master.try_clone_reader().unwrap();
        let writer = pty.master.take_writer().unwrap();
        let (send, output) = mpsc::channel();
        thread::spawn(move || {
            let mut buf = [0; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || send.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let mut tui = Tui {
            _pty: pty.master,
            child,
            writer,
            output,
            pending: Vec::new(),
            parser: vt100::Parser::new(vt100::Parser::DEFAULT_ROWS, 100.try_into().unwrap(), 0),
        };
        tui.expect_screen(title);
        tui
    }

    fn calls(&self) -> Vec<Vec<String>> {
        fs::read_to_string(self.home.join("hc.log"))
            .unwrap()
            .lines()
            .map(|line| {
                line.trim_end_matches('\t')
                    .split('\t')
                    .map(str::to_owned)
                    .collect()
            })
            .collect()
    }
}

struct Tui {
    _pty: Box<dyn portable_pty::MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    writer: Box<dyn Write + Send>,
    output: Receiver<Vec<u8>>,
    pending: Vec<u8>,
    parser: vt100::Parser,
}

impl Tui {
    fn expect(&mut self, text: &str) {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(index) = self
                .pending
                .windows(text.len())
                .position(|window| window == text.as_bytes())
            {
                self.pending.drain(..index + text.len());
                return;
            }
            self.read_output(until, text);
        }
    }

    fn expect_screen(&mut self, text: &str) {
        self.expect_screen_within(text, Duration::from_secs(5));
    }

    fn expect_screen_within(&mut self, text: &str, timeout: Duration) {
        let until = Instant::now() + timeout;
        while !self.parser.screen().contents().contains(text) {
            self.read_output(until, text);
        }
        self.pending.clear();
    }

    fn read_output(&mut self, until: Instant, text: &str) {
        let chunk = self
            .output
            .recv_timeout(until.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|error| {
                panic!(
                    "waiting for {text:?}: {error}; screen: {}",
                    self.parser.screen().contents()
                )
            });
        self.parser.process(&chunk);
        self.pending.extend(chunk);
    }

    fn send(&mut self, keys: &str) {
        self.writer.write_all(keys.as_bytes()).unwrap();
        self.writer.flush().unwrap();
    }

    fn back_to_list(&mut self) {
        self.send("\x1b[24~"); // F12
        self.expect_screen("Resize");
    }

    fn quit(&mut self) {
        self.send("q");
        self.expect("\x1b[?1049l");
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            assert!(Instant::now() < until, "sheepdg did not exit");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Tui {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn run_args(
    folder: &Path,
    name: &str,
    agent: &str,
    session: Option<&str>,
    argv: &[&str],
) -> Vec<String> {
    let labels = format!("agent={agent}");
    let session = session.map(|id| format!("session_id={id}"));
    let mut args = vec![
        "run",
        "--bg",
        "--json",
        "--outlive-parent",
        "--no-notify",
        "--cwd",
        folder.as_os_str().to_str().unwrap(),
        "--name",
        name,
        "--label",
        "sheepdg=1",
        "--label",
        &labels,
    ];
    if let Some(session) = &session {
        args.extend(["--label", session]);
    }
    args.push("--");
    args.extend_from_slice(argv);
    args.into_iter().map(str::to_owned).collect()
}

#[test]
fn desktop_open_resume_and_new() {
    let fixture = Fixture::new();
    assert!(!fixture.paths.incognito_folder().exists());
    let mut tui = fixture.start();
    let expected = [
        ("j\r", "live-chat", None),
        (
            "jo",
            "claude-draft",
            Some(run_args(
                &fixture.work,
                "claude-draft",
                "claude",
                Some("claude-closed"),
                &["claude", "--resume", "claude-closed"],
            )),
        ),
        (
            "j 1",
            "codex-notes",
            Some(run_args(
                &fixture.work,
                "codex-notes",
                "codex",
                Some("codex-closed"),
                &["codex", "resume", "codex-closed"],
            )),
        ),
        (
            "kkk\r11",
            "claude",
            Some(run_args(
                &fixture.work,
                "claude",
                "claude",
                None,
                &["claude"],
            )),
        ),
        (
            "\r12",
            "codex",
            Some(run_args(&fixture.work, "codex", "codex", None, &["codex"])),
        ),
        (
            "\r13",
            "claude-incognito",
            Some(run_args(
                &fixture.paths.incognito_folder(),
                "claude-incognito",
                "claude-incognito",
                None,
                &["claude-incognito"],
            )),
        ),
        (
            "\r14",
            "codex-incognito",
            Some(run_args(
                &fixture.paths.incognito_folder(),
                "codex-incognito",
                "codex-incognito",
                None,
                &["codex-incognito"],
            )),
        ),
        (
            "\r15",
            "bash-2",
            Some(run_args(&fixture.work, "bash-2", "bash", None, &["bash"])),
        ),
    ];
    let mut expected_calls = Vec::new();
    for (keys, name, run) in expected {
        tui.send(keys);
        if name == "bash-2" {
            expected_calls.push(run_args(&fixture.work, "bash", "bash", None, &["bash"]));
        }
        let address = if let Some(run) = run {
            expected_calls.push(run);
            "t99"
        } else {
            "t1"
        };
        tui.expect_screen(&format!("EDIT {address}"));
        assert!(tui
            .parser
            .screen()
            .contents()
            .contains("Folders and conversations"));
        tui.back_to_list();
        if name == "bash-2" {
            // The launch refresh lands asynchronously; move only once the row exists.
            tui.expect_screen("[Shell] bash-2 · t99");
            tui.send("j");
            tui.expect_screen("VIEW t1");
            tui.send("k");
            tui.expect_screen("VIEW t99");
        }
    }
    tui.quit();
    let mut actual = fixture
        .calls()
        .into_iter()
        .filter(|call| call[0] == "run")
        .collect::<Vec<_>>();
    for call in &mut actual {
        if call.iter().any(|arg| arg == "claude") && !call.iter().any(|arg| arg == "--resume") {
            let id = call.last().unwrap().clone();
            assert_eq!(id.len(), 36);
            assert_eq!(id.as_bytes()[14], b'4');
            assert!(call.contains(&format!("session_id={id}")));
            assert_eq!(call[call.len() - 2], "--session-id");
            call.truncate(call.len() - 2);
            let label = call
                .iter()
                .position(|arg| arg == &format!("session_id={id}"))
                .unwrap();
            call.drain(label - 1..=label);
        }
        if matches!(
            call.last().map(String::as_str),
            Some("codex" | "codex-incognito" | "claude-incognito")
        ) {
            let label = call
                .iter()
                .position(|arg| arg.starts_with("launch_ms="))
                .unwrap();
            call.drain(label - 1..=label);
        }
    }
    assert_eq!(actual, expected_calls);
    assert!(fixture.paths.data_dir.join("state.json").is_file());
    assert!(fixture.paths.incognito_folder().is_dir());
}

#[test]
fn usage_retries_unconfirmed_codex_resets_with_the_same_key() {
    let fixture = Fixture::new();
    fs::write(
        fixture.home.join("codex-cli/codex"),
        r#"#!/bin/sh
[ "$1" = app-server ] || exit 1
read -r init
case "$init" in *'"method":"initialize"'*) ;; *) exit 1 ;; esac
echo '{"id":1,"result":{}}'
read -r initialized
case "$initialized" in *'"method":"initialized"'*) ;; *) exit 1 ;; esac
read -r request
case "$request" in
  *'"method":"account/rateLimits/read"'*)
    echo '{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":40}},"rateLimitResetCredits":{"availableCount":2,"credits":null}}}' ;;
  *'"method":"account/rateLimitResetCredit/consume"'*'"params":{"idempotencyKey":"'*)
    key=${request#*'"idempotencyKey":"'}
    key=${key%%\"*}
    [ ${#key} = 36 ] || exit 1
    if [ ! -f "$HOME/reset-keys" ]; then
      printf '%s\n' "$key" > "$HOME/reset-keys"
      while [ -d "$HOME" ] && [ ! -f "$HOME/release-reset" ]; do /bin/sleep 0.02; done
      exit 0
    fi
    printf '%s\n' "$key" >> "$HOME/reset-keys"
    if [ -f "$HOME/reset-confirmed" ]; then
      echo '{"id":2,"result":{"outcome":"nothingToReset"}}'
    else
      > "$HOME/reset-confirmed"
      echo '{"id":2,"result":{"outcome":"reset"}}'
    fi ;;
esac
"#,
    )
    .unwrap();
    let mut tui = fixture.start();
    tui.send("gu");
    tui.expect_screen("1  Use a reset (2 left)");
    tui.send("10");
    tui.expect_screen("Enter/Space Switch left/used");
    let log = fixture.home.join("reset-keys");
    assert!(!log.exists());
    tui.send("11");
    tui.expect_screen("Resetting…");
    tui.send("11\r");
    tui.expect_screen("40% used");
    fs::write(fixture.home.join("release-reset"), "").unwrap();
    tui.expect_screen("Could not confirm");
    assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 1);
    for status in ["Limits reset", "Nothing to reset. No reset used."] {
        tui.expect_screen("1  Use a reset (2 left)");
        tui.send("11");
        tui.expect_screen(status);
    }
    tui.quit();
    let keys = fs::read_to_string(log).unwrap();
    let keys: Vec<_> = keys.lines().collect();
    assert_eq!(keys.len(), 3);
    assert_eq!(keys[0], keys[1]);
    assert_ne!(keys[1], keys[2]);
}

#[test]
fn usage_opens_claude_reset_in_the_selected_folder() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.home.join("claude-cli")).unwrap();
    let claude = fixture.home.join("claude-cli/claude");
    fs::write(
        &claude,
        "#!/bin/sh\n[ \"$1\" = -p ] && [ \"$2\" = /usage ] || exit 1\necho '{\"result\":\"Current session: 11% used\"}'\n",
    )
    .unwrap();
    fs::set_permissions(claude, fs::Permissions::from_mode(0o700)).unwrap();
    let mut tui = fixture.start();
    tui.send("gu");
    tui.expect_screen("2  Open Claude Code's limit reset");
    tui.send("2");
    tui.expect_screen("/limit-reset");
    assert!(!fixture.calls().iter().any(|call| call[0] == "run"));
    tui.send("1");
    tui.expect_screen("EDIT t99");
    assert!(tui
        .parser
        .screen()
        .contents()
        .contains("Folders and conversations"));
    tui.back_to_list();
    tui.quit();
    let calls = fixture.calls();
    let call = calls.iter().find(|call| call[0] == "run").unwrap();
    let id = &call[call.len() - 2];
    assert_eq!(id.len(), 36);
    assert_eq!(id.as_bytes()[14], b'4');
    assert_eq!(
        *call,
        run_args(
            &fixture.work,
            "claude",
            "claude",
            Some(id),
            &["claude", "--session-id", id, "/limit-reset"]
        ),
    );
}

#[test]
fn catalog_follows_session_files_and_panes_without_input() {
    let fixture = Fixture::new();
    let mut tui = fixture.start();
    let timeout = Duration::from_secs(2);

    let transcript = fixture.home.join("claude/projects/work/added.jsonl");
    let write_claude = |title| {
        fs::write(
            &transcript,
            format!(
                "{}\n{}\n",
                json!({"type":"custom-title", "customTitle":title, "sessionId":"added"}),
                json!({"type":"user","sessionId":"added","cwd":fixture.work,"entrypoint":"cli",
                    "timestamp":"2025-01-01T00:00:00Z","message":{"content":"new turn"}}),
            ),
        )
        .unwrap();
    };
    write_claude("New conversation");
    tui.expect_screen_within("New conversation", timeout);
    tui.send("/with spaces\rj\r");
    tui.expect_screen("EDIT t1");
    write_claude("Renamed conversation");
    tui.expect_screen_within("Renamed conversation", timeout);

    let rollout = fixture
        .home
        .join("codex/sessions/2025/01/01/rollout-new.jsonl");
    fs::create_dir_all(rollout.parent().unwrap()).unwrap();
    fs::write(
        rollout,
        format!(
            "{}\n{}\n",
            json!({"type":"session_meta","payload":{"id":"added-codex","cwd":fixture.work,
                "source":"cli","timestamp":"2025-01-01T00:00:00Z"}}),
            json!({"type":"event_msg","payload":{"type":"user_message","message":"New Codex"}}),
        ),
    )
    .unwrap();
    tui.expect_screen_within("New Codex", timeout);

    let shell = fixture.home.join("shell.json");
    let write_shell = |title| {
        let pending = shell.with_extension("tmp");
        fs::write(
            &pending,
            json!({"address":"t26","state":"live","agent":"bash","cwd":fixture.work,
                "name":"bash","title":title})
            .to_string(),
        )
        .unwrap();
        fs::rename(pending, &shell).unwrap();
    };
    write_shell("New shell");
    tui.expect_screen_within("New shell · t26", timeout);
    write_shell("Renamed shell");
    tui.expect_screen_within("Renamed shell · t26", timeout);
    fs::remove_file(shell).unwrap();
    let until = Instant::now() + timeout;
    while tui.parser.screen().contents().contains("Renamed shell") {
        tui.read_output(until, "shell to disappear");
    }

    let screen = tui.parser.screen().contents();
    assert!(screen.contains("EDIT t1"));
    assert!(screen.contains("›   ● [Claude] Live Chat"));
    assert!(screen.lines().nth(1).unwrap().contains("with spaces"));
    tui.back_to_list();
    tui.quit();
}

#[test]
fn input_remains_responsive_during_a_slow_manual_refresh() {
    let fixture = Fixture::new();
    let mut tui = fixture.start();
    let slow_list = fixture.home.join("slow-list");
    fs::write(&slow_list, "").unwrap();
    tui.send("r");
    let until = Instant::now() + Duration::from_secs(2);
    while !fixture.home.join("listing").exists() {
        assert!(Instant::now() < until, "hc listing did not start");
        thread::sleep(Duration::from_millis(10));
    }
    fs::remove_file(slow_list).unwrap();

    tui.send("/Claude Draft\r");
    tui.expect_screen_within("› Claude Draft", Duration::from_secs(2));
    tui.quit();
}

#[test]
fn full_text_search_without_rg_finds_messages_older_than_the_preview() {
    let fixture = Fixture::new();
    let mut tui = fixture.start();
    tui.send("/older-claude-needle\r");
    tui.expect_screen("No matching conversations");
    tui.send("f");
    tui.expect_screen("Claude Draft");
    tui.send("j");
    tui.expect_screen("Search match");
    tui.send("\x1b");
    tui.expect_screen("Live Chat");
    tui.send("\x12/^older-codex-needl[e]$\r");
    tui.expect_screen("Codex Notes");
    tui.send("j");
    tui.expect_screen("OLDER-CODEX-NEEDLE");
    tui.quit();
}

#[test]
fn refresh_links_newest_unclaimed_codex_thread_in_the_launch_folder() {
    let fixture = Fixture::new();
    let mut tui = fixture.start();
    tui.send("\r12");
    tui.expect_screen("EDIT t99");
    tui.back_to_list();
    let calls = fixture.calls();
    let start = calls.iter().find(|call| call[0] == "run").unwrap();
    let launched: i64 = start
        .iter()
        .find_map(|arg| arg.strip_prefix("launch_ms="))
        .unwrap()
        .parse()
        .unwrap();
    fs::write(fixture.home.join("pending"), launched.to_string()).unwrap();
    let db = rusqlite::Connection::open(fixture.home.join("codex/state_5.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TABLE threads(id TEXT, cwd TEXT, created_at_ms INTEGER, source TEXT, title TEXT);",
    )
    .unwrap();
    for (id, cwd, time) in [
        ("old", fixture.work.clone(), launched - 1),
        ("first", fixture.work.clone(), launched + 1),
        ("newest", fixture.work.clone(), launched + 2),
        ("other", fixture.home.join("other"), launched + 3),
    ] {
        db.execute(
            "INSERT INTO threads VALUES (?1, ?2, ?3, 'cli', ?1)",
            rusqlite::params![id, cwd.to_str(), time],
        )
        .unwrap();
    }
    tui.send("r");
    tui.expect_screen("● [Codex] newest");
    tui.send("j\r");
    tui.expect_screen("EDIT t99");
    tui.back_to_list();
    tui.quit();
    let calls = fixture.calls();
    assert!(calls
        .iter()
        .any(|call| call == &["label", "--json", "t99", "session_id=newest"]));
    assert_eq!(calls.iter().filter(|call| call[0] == "run").count(), 1);
}

#[test]
fn rename_persists_and_empty_input_restores_the_agent_title() {
    let fixture = Fixture::new();
    let mut tui = fixture.start();
    tui.send("j 2");
    tui.expect_screen("Rename");
    tui.send(&format!("{}新標題\r", "\x7f".repeat("Live Chat".len())));
    tui.expect_screen("● [Claude] 新標題");
    tui.quit();

    let mut tui = fixture.start_with_title("新標題");
    tui.send("j 2\x7f\x7f\x7f\r");
    tui.expect_screen("● [Claude] Live Chat");
    tui.quit();
}

#[test]
fn add_pin_hide_and_unhide_folder() {
    let fixture = Fixture::new();
    let added = fixture.home.join("手動加入");
    fs::create_dir(&added).unwrap();
    let mut tui = fixture.start();
    tui.send("m1~pmissing\r");
    tui.expect_screen("Folder does not exist");
    tui.send("m1~/手動加入\ra");
    tui.expect_screen("~/手動加入");
    tui.send("\r2");
    tui.expect_screen("Folder pinned");
    tui.send("/手動加入\r\r2");
    tui.expect_screen("Folder unpinned");
    tui.send("\r3");
    tui.expect_screen("No matching conversations");
    tui.send("m2");
    tui.expect_screen("Hidden folders");
    tui.expect_screen("~/手動加入");
    tui.send("\r");
    tui.expect_screen("No hidden folders");
    tui.send("0");
    tui.expect_screen("~/手動加入");
    tui.quit();
}

#[test]
fn trash_displays_the_local_deletion_date() {
    let fixture = Fixture::new();
    let data = &fixture.paths.data_dir;
    fs::create_dir_all(data).unwrap();
    // 2024-12-31 23:00 UTC is already January 1 in Taipei.
    fs::write(
        data.join("state.json"),
        r#"{"trash":{"claude":{"claude-closed":1735686000000}}}"#,
    )
    .unwrap();

    let mut tui = fixture.start();
    tui.send("m3");
    tui.expect_screen("2025-01-01 [Claude] Claude Draft");
    assert!(tui.parser.screen().contents().contains("Date deleted ─"));
    tui.send("0");
    tui.quit();
}

#[test]
fn trash_running_conversation_then_restore_and_permanently_delete() {
    let fixture = Fixture::new();
    let transcript = fixture.home.join("claude/projects/work/claude-live.jsonl");
    let children = transcript.with_extension("");
    fs::create_dir(&children).unwrap();
    fs::write(children.join("child.jsonl"), "synthetic").unwrap();
    let duplicate = fixture.home.join("claude/projects/other/claude-live.jsonl");
    fs::create_dir(duplicate.parent().unwrap()).unwrap();
    fs::write(&duplicate, "{}").unwrap();
    let unrelated = duplicate.with_extension("");
    fs::write(&unrelated, "leave regular sibling files alone").unwrap();
    let history = fixture.home.join("claude/history.jsonl");
    let retained = "{\"sessionId\":\"unrelated\"}\r\ninvalid partial row";
    fs::write(
        &history,
        format!("{{\"sessionId\":\"claude-live\"}}\n{retained}"),
    )
    .unwrap();

    let mut tui = fixture.start();
    tui.send("j 30");
    tui.expect_screen("● [Claude] Live Chat");
    assert!(!fixture.calls().iter().any(|call| call[0] == "kill"));
    tui.send(" 31");
    tui.expect_screen("Moved to Trash");
    assert!(transcript.exists());
    assert!(children.exists());
    assert!(fixture
        .calls()
        .iter()
        .any(|call| call == &["kill", "--json", "t1"]));
    tui.send("m3\r1");
    tui.expect_screen("Trash is empty");
    tui.send("0");
    tui.expect_screen("[Claude] Live Chat");
    tui.send("/Live Chat\rj 31");
    tui.expect_screen("Moved to Trash");
    tui.send("m3\r201");
    assert!(transcript.exists());
    tui.send("\r21");
    tui.expect_screen("Trash is empty");
    tui.quit();
    assert!(!transcript.exists());
    assert!(!children.exists());
    assert!(!duplicate.exists());
    assert!(unrelated.exists());
    assert_eq!(fs::read_to_string(history).unwrap(), retained);
}

#[test]
fn trash_permanent_codex_delete_invokes_the_fake_cli() {
    let fixture = Fixture::new();
    let mut tui = fixture.start();
    tui.send("/Codex Notes\rj 31");
    tui.expect_screen("Moved to Trash");
    tui.send("m3\r21");
    tui.expect_screen("Trash is empty");
    tui.quit();
    assert_eq!(
        fs::read_to_string(fixture.home.join("codex.log")).unwrap(),
        "delete --force codex-closed\n"
    );
}

#[test]
fn observe_focus_input_resize_and_switch_in_place() {
    let fixture = Fixture::new();
    let mut tui = fixture.start();
    tui.send("j");
    tui.expect_screen("VIEW t1 56x18");
    tui.send(">");
    tui.expect_screen("VIEW t1 56x18"); // the observer keeps its remote grid
    tui.send("\x1b[<0;55;6M"); // click the observed terminal
    tui.expect_screen("EDIT t1 51x18");
    for (input, bytes) in [
        ("q", "71"),
        ("\r", "0d"),
        ("\x1b[13;2u", "1b5b31333b3275"),
        ("\x03", "03"),
        ("\x1bx", "1b78"),
        ("\x1b[A", "1b5b41"),
        ("\x1b[15~", "1b5b31357e"),
        (
            "\x1b[200~中\nx\x1b[201~",
            "1b5b3230307ee4b8ad0a781b5b3230317e",
        ),
        ("\x1b[<0;50;5M", "1b5b3c303b323b324d"),
    ] {
        tui.send(input);
        tui.expect_screen(&format!("KEY {bytes}"));
    }
    tui.send("\x1b[<0;48;7M\x1b[<32;61;7M\x1b[<0;61;7m");
    tui.expect_screen("SIZE 38x18");
    tui.back_to_list();
    tui.expect_screen("VIEW t1 38x18");
    tui.send("j");
    tui.expect_screen("recent turn");
    assert!(!tui.parser.screen().contents().contains("VIEW t1"));
    tui.quit();

    let state: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.paths.data_dir.join("state.json")).unwrap())
            .unwrap();
    assert_eq!(state["list_width_percent"], 60);
    let mut tui = fixture.start();
    tui.send("j");
    tui.expect_screen("VIEW t1 38x18");
    tui.quit();
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn link_opens_in_the_current_directory_after_an_attach_repaint() {
    let fixture = Fixture::new();
    let terminal = fixture.home.join("link-terminal.json");
    let mut details = json!({
        "address": "t1", "state": "live", "name": "live-chat",
        "cwd": fixture.work,
        "labels": {"sheepdg": "1", "agent": "claude", "session_id": "claude-live"},
    });
    fs::write(&terminal, details.to_string()).unwrap();
    let opener = fixture.home.join("bin").join(if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    });
    fs::write(&opener, "#!/bin/sh\nprintf '%s' \"$1\" > \"$HOME/opening\"\n/bin/mv \"$HOME/opening\" \"$HOME/opened\"\n").unwrap();
    fs::set_permissions(&opener, fs::Permissions::from_mode(0o700)).unwrap();

    let mut tui = fixture.start();
    tui.send("j");
    tui.expect_screen("OPEN LINK");
    tui.send("\x1b[<0;55;6M\x1b[<0;55;6m");
    tui.expect_screen("LINK READY");
    let cwd = fixture.work.join("current folder");
    details["foreground"] = json!({"cwd": cwd});
    fs::write(&terminal, details.to_string()).unwrap();
    let (row, col) = tui
        .parser
        .screen()
        .rows(0, 100)
        .enumerate()
        .find_map(|(row, text)| {
            let index = text.find("OPEN LINK")?;
            Some((row + 1, text[..index].chars().count() + 1))
        })
        .unwrap();
    tui.send(&format!("\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m"));

    let opened = fixture.home.join("opened");
    let until = Instant::now() + Duration::from_secs(5);
    while !opened.exists() {
        assert!(Instant::now() < until, "link never reached the opener");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        fs::read_to_string(opened).unwrap(),
        cwd.join("result.png").to_str().unwrap()
    );
    tui.back_to_list();
    tui.quit();
}

#[test]
fn shell_focus_and_close_use_the_live_terminal() {
    let fixture = Fixture::new();
    let shell = fixture.home.join("shell.json");
    let mut tui = fixture.start();
    fs::write(
        &shell,
        json!({
            "address": "t26", "state": "live", "agent": "bash",
            "cwd": fixture.work, "name": "bash", "title": "Scratch",
        })
        .to_string(),
    )
    .unwrap();
    tui.send("r");
    tui.expect_screen("Scratch · t26");
    tui.send("j");
    tui.expect_screen("VIEW t26");
    tui.send("cpo");
    tui.expect_screen("EDIT t26");
    tui.back_to_list();
    tui.expect_screen("VIEW t26");
    tui.send("\r1");
    tui.expect_screen("EDIT t26");
    tui.back_to_list();
    tui.expect_screen("VIEW t26");
    tui.send("\x1b[<0;55;6M");
    tui.expect_screen("EDIT t26");
    tui.back_to_list();
    tui.send("\r2");
    tui.expect_screen("Confirm close terminal");
    assert!(shell.exists());
    tui.send("0");
    tui.send("\r2");
    tui.expect_screen("Confirm close terminal");
    assert!(!fixture.calls().iter().any(|call| call[0] == "kill"));
    tui.send("1");
    tui.expect_screen("Terminal closed");
    assert!(!tui.parser.screen().contents().contains("Scratch · t26"));
    assert!(!shell.exists());
    let kills: Vec<_> = fixture
        .calls()
        .into_iter()
        .filter(|call| call[0] == "kill")
        .collect();
    assert_eq!(kills, [vec!["kill", "--json", "t26"]]);
    tui.quit();
}

#[test]
fn tui_reads_traditional_chinese_from_config() {
    let fixture = Fixture::new();
    fs::write(&fixture.paths.config_file, "language = \"zh-TW\"\n").unwrap();
    let mut tui = fixture.start();
    tui.expect_screen("資料夾與對話");
    tui.send("m1pnonexistent\r");
    tui.expect_screen("操作失敗：資料夾不存在或無法開啟");
    tui.quit();
}

#[test]
fn tui_switches_language_and_saves_it_for_the_next_launch() {
    let fixture = Fixture::new();
    let mut tui = fixture.start();
    tui.expect_screen("Ctrl+L Language");
    tui.send("\x0c"); // Ctrl+L
    tui.expect_screen("已切換為繁體中文");
    tui.send("m1pnonexistent\r");
    tui.expect_screen("操作失敗：資料夾不存在或無法開啟");
    tui.quit();

    let mut tui = fixture.start();
    tui.expect_screen("資料夾與對話");
    tui.send("\x0c");
    tui.expect_screen("Switched to English");
    tui.quit();
    assert_eq!(
        sheepdg::Config::load(&fixture.paths).unwrap().language,
        sheepdg::Language::English
    );
}

#[test]
fn description_search_expands_phrases_ranks_history_and_opens_a_result() {
    let fixture = Fixture::new();
    let claude = fixture.home.join("claude-cli");
    fs::create_dir(&claude).unwrap();
    fs::write(
        claude.join("claude"),
        "#!/bin/sh\nexec \"$FIXTURE_PEER\" describe \"$@\"\n",
    )
    .unwrap();
    fs::set_permissions(claude.join("claude"), fs::Permissions::from_mode(0o700)).unwrap();
    let private = fixture.paths.incognito_folder();
    fs::write(
        fixture.home.join("claude/projects/work/private.jsonl"),
        format!(
            "{}\n",
            json!({"type":"user","sessionId":"private","entrypoint":"cli","cwd":private,
                "message":{"content":"Private stash older-claude-needle"}})
        ),
    )
    .unwrap();

    let mut tui = fixture.start();
    tui.send("\x07");
    tui.expect_screen("Describe a conversation");
    tui.send("cancel me\r");
    tui.expect_screen("Finding search phrases");
    tui.send("\x1b");
    tui.expect_screen("Search canceled");

    tui.send("\x07half remembered database\r");
    tui.expect_screen("Confirmed the database issue in Codex.");
    assert!(tui.parser.screen().contents().contains("Claude Draft"));
    assert!(!tui
        .parser
        .screen()
        .contents()
        .contains("Invented candidate"));
    tui.send("j");
    tui.expect_screen("Claude investigated the same symptom.");
    tui.send("\r");
    tui.expect_screen("claude-draft");
    assert!(fixture.calls().contains(&run_args(
        &fixture.work,
        "claude-draft",
        "claude",
        Some("claude-closed"),
        &["claude", "--resume", "claude-closed"],
    )));
    tui.back_to_list();
    tui.quit();
}

#[test]
fn missing_claude_leaves_description_search_available_to_dismiss() {
    let fixture = Fixture::new();
    let mut tui = fixture.start();
    tui.send("\x07database\r");
    tui.expect_screen("Claude CLI was not found");
    tui.send("jj");
    tui.expect_screen("live-chat");
    tui.quit();
}
