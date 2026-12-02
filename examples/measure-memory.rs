//! Measure sheepdg's memory with synthetic histories and a live shell fixture.
//!
//! Build with `cargo build --release && cargo build --example fixture-peer`,
//! then run `cargo run --release --example measure-memory` from the worktree.
//! `--full-text` also builds and queries the index. `--idle-polls N` samples
//! again after N background checks with no further UI or history changes.
//!
//! On Linux it reads `/proc/<pid>/smaps` and splits resident memory by
//! mapping, running sheepdg inside bubblewrap when `bwrap` is installed. On
//! macOS it reports the resident size and the physical footprint (the number
//! Activity Monitor shows) from `proc_pid_rusage`.
#![cfg(unix)]

use std::{
    ffi::CString,
    fs,
    io::{self, Read, Seek, Write},
    os::{
        fd::{AsRawFd, RawFd},
        unix::{ffi::OsStrExt, fs::PermissionsExt},
    },
    path::{Path, PathBuf},
    process, thread,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "usage: measure-memory [--binary PATH] [--peer PATH] [--full-text] \
                     [--cycles N] [--sessions N] [--idle-polls N]";

struct Options {
    binary: PathBuf,
    peer: PathBuf,
    full_text: bool,
    cycles: u32,
    sessions: usize,
    idle_polls: u64,
}

fn parse_args() -> Result<Options> {
    let mut options = Options {
        binary: "target/release/sheepdg".into(),
        peer: "target/debug/examples/fixture-peer".into(),
        full_text: false,
        cycles: 1,
        sessions: 128,
        idle_polls: 0,
    };
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || -> Result<String> {
            let value = args
                .next()
                .ok_or_else(|| format!("{arg:?} needs a value"))?;
            Ok(value.into_string().map_err(|_| "non-UTF-8 value")?)
        };
        match arg.to_str() {
            Some("--binary") => options.binary = value()?.into(),
            Some("--peer") => options.peer = value()?.into(),
            Some("--full-text") => options.full_text = true,
            Some("--cycles") => options.cycles = value()?.parse()?,
            Some("--sessions") => options.sessions = value()?.parse()?,
            Some("--idle-polls") => options.idle_polls = value()?.parse()?,
            Some("-h" | "--help") => {
                println!("{USAGE}");
                process::exit(0);
            }
            _ => return Err(format!("unknown argument {arg:?}\n{USAGE}").into()),
        }
    }
    if options.cycles < 1 {
        return Err("--cycles must be positive".into());
    }
    if options.sessions < 1 {
        return Err("--sessions must be positive".into());
    }
    for path in [&mut options.binary, &mut options.peer] {
        *path = path
            .canonicalize()
            .map_err(|error| format!("{}: {error}", path.display()))?;
    }
    Ok(options)
}

/// Waits until `marker` appears in the PTY output.
fn expect(fd: RawFd, marker: &[u8]) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut tail = Vec::new();
    let mut buffer = [0u8; 65536];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let mut poll = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let millis = libc::c_int::try_from(left.as_millis()).unwrap_or(libc::c_int::MAX);
        // SAFETY: `poll` points at one valid pollfd.
        let ready = unsafe { libc::poll(&mut poll, 1, millis) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error.into());
        }
        if ready == 0 {
            return Err(waiting("timed out", marker, &tail));
        }
        // SAFETY: `buffer` is valid for writes of its length.
        let read = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
        let read = match usize::try_from(read) {
            Ok(read) => read,
            Err(_) => {
                let error = io::Error::last_os_error();
                match error.raw_os_error() {
                    Some(libc::EINTR | libc::EAGAIN) => continue,
                    // Linux PTYs return EIO after the slave closes.
                    Some(libc::EIO) => 0,
                    _ => return Err(error.into()),
                }
            }
        };
        if read == 0 {
            return Err(waiting("output ended", marker, &tail));
        }
        tail.extend_from_slice(&buffer[..read]);
        if tail.windows(marker.len()).any(|window| window == marker) {
            return Ok(());
        }
        let keep = tail.len().saturating_sub(4096);
        tail.drain(..keep);
    }
}

fn waiting(what: &str, marker: &[u8], tail: &[u8]) -> Box<dyn std::error::Error> {
    format!(
        "{what} waiting for {:?}, last output {:?}",
        String::from_utf8_lossy(marker),
        String::from_utf8_lossy(tail)
    )
    .into()
}

fn write_all(fd: RawFd, mut bytes: &[u8]) -> Result<()> {
    while !bytes.is_empty() {
        // SAFETY: `bytes` is valid for reads of its length.
        let written = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
        match usize::try_from(written) {
            Ok(written) => bytes = &bytes[written..],
            Err(_) => {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error.into());
                }
            }
        }
    }
    Ok(())
}

fn header() {
    #[cfg(target_os = "linux")]
    println!("KiB               RSS     heap     anon   binary     libc    other");
    #[cfg(target_os = "macos")]
    println!("KiB               RSS footprint");
}

/// Prints resident memory in KiB, split by mapping kind.
#[cfg(target_os = "linux")]
fn sample(pid: libc::pid_t, phase: &str) -> Result<()> {
    use std::{ffi::OsStr, fmt::Write as _};
    const GROUPS: [&str; 5] = ["heap", "anon", "binary", "libc", "other"];
    let proc = PathBuf::from(format!("/proc/{pid}"));
    let binary = fs::read_link(proc.join("exe"))?;
    let binary = binary.to_string_lossy();
    let mut totals = [0u64; GROUPS.len()];
    let mut group = 0;
    for line in fs::read_to_string(proc.join("smaps"))?.lines() {
        let mut fields = line.splitn(6, char::is_whitespace);
        let first = fields.next().unwrap_or_default();
        if first.contains('-') && first.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
            let name = fields.nth(4).map_or("", str::trim);
            group = if name.is_empty() || name.starts_with("[anon:") {
                1
            } else if name == "[heap]" {
                0
            } else if name == binary {
                2
            } else if Path::new(name).file_name() == Some(OsStr::new("libc.so.6")) {
                3
            } else {
                4
            };
        } else if let Some(rest) = line.strip_prefix("Rss:") {
            let kib: u64 = rest.split_whitespace().next().unwrap_or("0").parse()?;
            totals[group] += kib;
        }
    }
    let mut row = format!("{phase:12} {:8}", totals.iter().sum::<u64>());
    for total in totals {
        write!(row, " {total:8}")?;
    }
    println!("{row}");
    Ok(())
}

/// Prints the resident size and physical footprint in KiB.
#[cfg(target_os = "macos")]
fn sample(pid: libc::pid_t, phase: &str) -> Result<()> {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
    // SAFETY: `info` is large enough for the requested RUSAGE_INFO_V2 flavor.
    let status =
        unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, info.as_mut_ptr().cast()) };
    if status != 0 {
        return Err(io::Error::last_os_error().into());
    }
    // SAFETY: proc_pid_rusage succeeded, so it filled `info`.
    let info = unsafe { info.assume_init() };
    println!(
        "{phase:12} {:8} {:9}",
        info.ri_resident_size / 1024,
        info.ri_phys_footprint / 1024
    );
    Ok(())
}

fn jsonl(rows: &[Value]) -> String {
    rows.iter().map(|row| format!("{row}\n")).collect()
}

fn seed_history(home: &Path, count: usize) -> Result<()> {
    let claude = home.join(".claude/projects/fixture");
    let codex = home.join(".codex/sessions");
    fs::create_dir_all(&claude)?;
    fs::create_dir_all(&codex)?;
    let mut threads = Vec::new();
    let mut history = Vec::new();
    for i in 0..count {
        let session = format!("fixture-{i:04}");
        let cwd = home.join(format!("Projects/project-{}", i % 8));
        let cwd = cwd.to_string_lossy();
        let title = format!("Conversation {i}");
        let mut rows = Vec::new();
        let path = if i % 2 == 1 {
            let path = codex.join(format!("rollout-{session}.jsonl"));
            threads.push([
                session.clone(),
                cwd.to_string(),
                "cli".to_owned(),
                title.clone(),
                path.to_string_lossy().into_owned(),
            ]);
            rows.push(json!({"type": "session_meta",
                             "payload": {"id": session, "cwd": cwd, "source": "cli"}}));
            path
        } else {
            history.push(json!({"sessionId": session, "project": cwd,
                                "timestamp": i, "display": title}));
            claude.join(format!("{session}.jsonl"))
        };
        for turn in 0..16 {
            let mut content = if turn == 0 {
                title.clone()
            } else {
                format!("turn {turn} in {session} ") + &"transcript content ".repeat(48 + i % 64)
            };
            // This term occurs outside the five retained preview messages.
            if turn == 2 && i == 0 {
                content = "archived needle discussion".to_owned();
            }
            rows.push(if i % 2 == 1 {
                let kind = if turn % 2 == 1 {
                    "agent_message"
                } else {
                    "user_message"
                };
                json!({"type": "event_msg", "payload": {"type": kind, "message": content}})
            } else {
                let role = if turn % 2 == 1 { "assistant" } else { "user" };
                json!({"type": role, "entrypoint": "cli", "cwd": cwd,
                       "message": {"content": content}})
            });
        }
        fs::write(path, jsonl(&rows))?;
    }
    fs::write(home.join(".claude/history.jsonl"), jsonl(&history))?;
    let mut database = rusqlite::Connection::open(home.join(".codex/state_5.sqlite"))?;
    let transaction = database.transaction()?;
    transaction.execute(
        "CREATE TABLE threads (id TEXT, cwd TEXT, source TEXT, \
         first_user_message TEXT, rollout_path TEXT)",
        [],
    )?;
    {
        let mut insert = transaction.prepare("INSERT INTO threads VALUES (?, ?, ?, ?, ?)")?;
        for thread in &threads {
            insert.execute(rusqlite::params_from_iter(thread))?;
        }
    }
    transaction.commit()?;
    Ok(())
}

fn cstring(bytes: impl AsRef<[u8]>) -> Result<CString> {
    Ok(CString::new(bytes.as_ref())?)
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

/// The child process sheepdg runs in, behind a PTY.
struct Child {
    pid: libc::pid_t,
    master: RawFd,
    reaped: bool,
}

impl Child {
    /// Starts `argv` on a new 24x100 PTY with exactly `env`. `keep` stays open
    /// in the child (for bubblewrap's --info-fd).
    fn spawn(argv: &[CString], env: &[CString], keep: Option<RawFd>) -> Result<Self> {
        let mut argv_ptrs: Vec<_> = argv.iter().map(|arg| arg.as_ptr()).collect();
        argv_ptrs.push(std::ptr::null());
        let mut env_ptrs: Vec<_> = env.iter().map(|var| var.as_ptr()).collect();
        env_ptrs.push(std::ptr::null());
        let size = libc::winsize {
            ws_row: 24,
            ws_col: 100,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let mut master = -1;
        // SAFETY: the pointers are valid; the child below only calls
        // async-signal-safe functions (fcntl, execve, write, _exit) on data
        // prepared before the fork.
        let pid = unsafe {
            libc::forkpty(
                &mut master,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                (&raw const size).cast_mut(),
            )
        };
        if pid < 0 {
            return Err(io::Error::last_os_error().into());
        }
        if pid == 0 {
            // SAFETY: see above; this branch never returns.
            unsafe {
                if let Some(fd) = keep {
                    libc::fcntl(fd, libc::F_SETFD, 0);
                }
                libc::execve(argv_ptrs[0], argv_ptrs.as_ptr(), env_ptrs.as_ptr());
                let message = b"measure-memory: exec failed\n";
                libc::write(2, message.as_ptr().cast(), message.len());
                libc::_exit(127);
            }
        }
        Ok(Self {
            pid,
            master,
            reaped: false,
        })
    }

    /// Waits for the child and fails unless it exited cleanly.
    fn wait(&mut self) -> Result<()> {
        let mut status = 0;
        // SAFETY: `status` is a valid out pointer.
        if unsafe { libc::waitpid(self.pid, &mut status, 0) } < 0 {
            return Err(io::Error::last_os_error().into());
        }
        self.reaped = true;
        if status != 0 {
            return Err(format!("child exited with wait status {status}").into());
        }
        Ok(())
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        // SAFETY: plain syscalls on the pid and fd this value owns.
        unsafe {
            if !self.reaped {
                libc::kill(self.pid, libc::SIGKILL);
                libc::waitpid(self.pid, std::ptr::null_mut(), 0);
            }
            libc::close(self.master);
        }
    }
}

fn measure(root: &Path, options: &Options) -> Result<()> {
    // Same ls/get protocol and framed connect peer as tests/launch.rs. Like
    // Herdr, ls lists each pane's full summary: sheepdg runs get again only
    // for panes whose summary changed.
    let hc = root.join("hc");
    fs::write(
        &hc,
        r#"#!/bin/sh
case "$1" in
  ls) if [ "$2" = "--json" ]; then printf . >> "$HOME/polls"; fi
      printf '{"terminals":[%s]}\n' "$(/bin/cat "$HOME/terminal.json")" ;;
  get) /bin/cat "$HOME/terminal.json" ;;
  connect) exec "$FIXTURE_PEER" connect ;;
  *) exit 2 ;;
esac
"#,
    )?;
    fs::set_permissions(&hc, fs::Permissions::from_mode(0o700))?;
    let home = root.join("home");
    seed_history(&home, options.sessions)?;
    let active = home.join(".claude/projects/fixture/fixture-0000.jsonl");
    let transcript = fs::read(&active)?;
    let polls = home.join("polls");
    fs::write(&polls, "")?;
    let terminal = json!({"address": "t1", "state": "live", "agent": "bash",
                          "cwd": home.join("Projects/chat"), "name": "memory-fixture"});
    let details = home.join("terminal.json");
    let set_name = |name: &str| -> Result<()> {
        let mut terminal = terminal.clone();
        terminal["name"] = name.into();
        Ok(fs::write(&details, terminal.to_string())?)
    };
    fs::write(&details, terminal.to_string())?;

    let mut env = vec![
        format!("HOME={}", home.display()),
        format!("PATH={}", root.display()),
        "TERM=xterm-256color".to_owned(),
        format!("TMPDIR={}", root.display()),
        format!("FIXTURE_PEER={}", options.peer.display()),
        format!("CLAUDE_CONFIG_DIR={}", home.join(".claude").display()),
        format!("CODEX_HOME={}", home.join(".codex").display()),
        format!("XDG_RUNTIME_DIR={}", root.join("runtime").display()),
    ];
    for kind in ["CONFIG", "DATA", "STATE", "CACHE"] {
        env.push(format!("XDG_{kind}_HOME={}", root.join(kind).display()));
    }
    let env = env.iter().map(cstring).collect::<Result<Vec<_>>>()?;

    // bubblewrap keeps sheepdg from writing outside `root`; it reports the
    // sandboxed pid through --info-fd.
    let mut info = fs::File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(root.join("info"))?;
    let sandbox = if cfg!(target_os = "linux") {
        which("bwrap")
    } else {
        None
    };
    let binary = options.binary.as_os_str().as_bytes();
    let argv = match &sandbox {
        Some(bwrap) => {
            let fd = info.as_raw_fd().to_string();
            let root = root.as_os_str().as_bytes();
            let args: [&[u8]; 14] = [
                bwrap.as_os_str().as_bytes(),
                b"--die-with-parent",
                b"--ro-bind",
                b"/",
                b"/",
                b"--dev",
                b"/dev",
                b"--bind",
                root,
                root,
                b"--info-fd",
                fd.as_bytes(),
                b"--",
                binary,
            ];
            args.iter().map(cstring).collect::<Result<Vec<_>>>()?
        }
        None => {
            if cfg!(target_os = "linux") {
                eprintln!("note: bwrap not found; running sheepdg without a sandbox");
            }
            vec![cstring(binary)?]
        }
    };
    let mut child = Child::spawn(&argv, &env, sandbox.as_ref().map(|_| info.as_raw_fd()))?;
    let master = child.master;

    expect(master, b"Resize")?;
    let pid = if sandbox.is_some() {
        let mut text = String::new();
        info.rewind()?;
        info.read_to_string(&mut text)?;
        let info: Value = serde_json::from_str(&text)?;
        libc::pid_t::try_from(info["child-pid"].as_i64().ok_or("no child-pid")?)?
    } else {
        child.pid
    };
    header();
    sample(pid, "startup")?;
    // Visit help, scroll, toggle the interactive filter, reload, then observe
    // the fake shell. Each marker comes from a completed draw.
    for cycle in 1..=options.cycles {
        write_all(master, b"?")?;
        expect(master, b"Keyboard shortcuts")?;
        set_name("MMMMM")?;
        write_all(master, b"j?aaGrgg")?;
        expect(master, b"MMMMM")?;
        write_all(master, b"j")?;
        expect(master, b"VIEW")?;
        // The next automatic poll sees a changed transcript. Its new catalog
        // displays the updated shell name only after handoff.
        let name = if cycle % 2 == 1 { "AAAAA" } else { "BBBBB" };
        set_name(name)?;
        // Replace one active preview while keeping history size stable.
        let update = json!({"type": "assistant",
                            "message": {"content": format!("latest reply {name}")}});
        let mut contents = transcript.clone();
        writeln!(contents, "{update}")?;
        fs::write(&active, contents)?;
        expect(master, name.as_bytes())?;
        sample(pid, &format!("reload-{cycle}"))?;
        if options.full_text {
            set_name("IIIII")?;
            write_all(master, b"kf")?;
            expect(master, b"IIIII")?;
            write_all(master, b"/needle\rggj")?;
            expect(master, b"archived")?;
            sample(pid, &format!("full-text-{cycle}"))?;
            if cycle < options.cycles {
                let mut clear = b"/".to_vec();
                clear.extend(std::iter::repeat_n(0x7f, "needle".len()));
                clear.extend_from_slice(b"\rfgg");
                write_all(master, &clear)?;
            }
        }
    }
    if options.idle_polls > 0 {
        let target = fs::metadata(&polls)?.len() + options.idle_polls;
        let deadline = Instant::now() + Duration::from_secs(3 * options.idle_polls + 15);
        while fs::metadata(&polls)?.len() < target {
            if Instant::now() >= deadline {
                return Err("background polls stopped".into());
            }
            thread::sleep(Duration::from_millis(100));
        }
        sample(pid, "idle")?;
    }
    write_all(master, b"q")?;
    expect(master, b"\x1b[?1049l")?;
    child.wait()
}

fn main() {
    let result = parse_args().and_then(|options| {
        let root = tempfile::Builder::new()
            .prefix("sheepdg-rss-")
            .tempdir_in("/tmp")?;
        // macOS links /tmp to /private/tmp; sheepdg sees the resolved path.
        let path = root.path().canonicalize()?;
        measure(&path, &options)
    });
    if let Err(error) = result {
        let _ = io::stdout().flush();
        eprintln!("measure-memory: {error}");
        process::exit(1);
    }
}
