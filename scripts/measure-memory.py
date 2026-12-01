#!/usr/bin/python3
"""Measure sheepdg on Linux with synthetic histories and a live shell fixture.

Build with cargo build --release && cargo build --example fixture-peer.
Run scripts/measure-memory.py from the worktree. Use --full-text to also
build and query the index. Use --idle-polls to sample again after a chosen
number of background checks with no further UI or history changes.
Only bubblewrap, Python 3 and procfs are needed.
"""
import argparse
import collections
import errno
import json
import os
from pathlib import Path
import pty
import re
import select
import shutil
import signal
import sqlite3
import tempfile
import termios
import time


def expect(fd, marker):
    deadline = time.monotonic() + 90
    tail = b""
    while marker not in tail:
        timeout = deadline - time.monotonic()
        if timeout <= 0 or not select.select([fd], [], [], timeout)[0]:
            raise TimeoutError(f"waiting for {marker!r}, last output {tail!r}")
        try:
            chunk = os.read(fd, 65536)
        except OSError as error:
            if error.errno != errno.EIO:
                raise
            chunk = b""  # Linux PTYs return EIO after the slave closes.
        if not chunk:
            raise EOFError(f"waiting for {marker!r}, last output {tail!r}")
        tail += chunk
        if marker in tail:
            return
        tail = tail[-4096:]


def sample(pid, phase):
    proc = Path("/proc") / str(pid)
    binary = os.readlink(proc / "exe")
    totals = collections.Counter()
    for line in (proc / "smaps").read_text().splitlines():
        if re.match(r"^[0-9a-f]+-", line):
            fields = line.split(maxsplit=5)
            name = fields[5] if len(fields) == 6 else ""
            group = {"[heap]": "heap", binary: "binary"}.get(name, "other")
            if not name or name.startswith("[anon:"):
                group = "anon"
            elif Path(name).name == "libc.so.6":
                group = "libc"
        elif line.startswith("Rss:"):
            totals[group] += int(line.split()[1])
    rss = sum(totals.values())
    print(f"{phase:12} {rss:8}", *(f"{totals[k]:8}" for k in
          ("heap", "anon", "binary", "libc", "other")), flush=True)


def seed_history(home, count):
    claude = home / ".claude/projects/fixture"
    codex = home / ".codex/sessions"
    claude.mkdir(parents=True)
    codex.mkdir(parents=True)
    threads = []
    history = []
    for i in range(count):
        session = f"fixture-{i:04}"
        cwd = str(home / f"Projects/project-{i % 8}")
        title = f"Conversation {i}"
        rows = []
        if i % 2:
            path = codex / f"rollout-{session}.jsonl"
            threads.append((session, cwd, "cli", title, str(path)))
            rows.append(dict(type="session_meta", payload=dict(id=session, cwd=cwd, source="cli")))
        else:
            path = claude / f"{session}.jsonl"
            history.append(dict(sessionId=session, project=cwd, timestamp=i, display=title))
        for turn in range(16):
            content = (title if turn == 0 else
                       f"turn {turn} in {session} " + "transcript content " * (48 + i % 64))
            # This term occurs outside the five retained preview messages.
            if turn == 2 and i == 0:
                content = "archived needle discussion"
            if i % 2:
                kind = "agent_message" if turn % 2 else "user_message"
                rows.append(dict(type="event_msg", payload=dict(type=kind, message=content)))
            else:
                role = "assistant" if turn % 2 else "user"
                rows.append(dict(type=role, entrypoint="cli", cwd=cwd, message=dict(content=content)))
        path.write_text("".join(json.dumps(row) + "\n" for row in rows))
    (home / ".claude/history.jsonl").write_text(
        "".join(json.dumps(row) + "\n" for row in history))
    database = sqlite3.connect(home / ".codex/state_5.sqlite")
    with database:
        database.execute("CREATE TABLE threads (id TEXT, cwd TEXT, source TEXT, "
                         "first_user_message TEXT, rollout_path TEXT)")
        database.executemany("INSERT INTO threads VALUES (?, ?, ?, ?, ?)", threads)
    database.close()


def measure(root, binary, peer, full_text, cycles, sessions, idle_polls):
    # Same ls/get protocol and framed connect peer as tests/launch.rs.
    hc = root / "hc"
    hc.write_text("""#!/bin/sh
case "$1" in
  ls) if [ "$2" = "--json" ]; then printf . >> "$HOME/polls"; fi
      echo '{"terminals":[{"address":"t1","state":"live"}]}' ;;
  get) /bin/cat "$HOME/terminal.json" ;;
  connect) exec "$FIXTURE_PEER" connect ;;
  *) exit 2 ;;
esac
""")
    hc.chmod(0o700)
    home = root / "home"
    seed_history(home, sessions)
    active = home / ".claude/projects/fixture/fixture-0000.jsonl"
    transcript = active.read_bytes()
    polls = home / "polls"
    polls.touch()
    terminal = dict(address="t1", state="live", agent="bash",
                    cwd=str(home / "Projects/chat"), name="memory-fixture")
    details = home / "terminal.json"
    details.write_text(json.dumps(terminal))
    env = dict(HOME=str(home), PATH=str(root), TERM="xterm-256color", TMPDIR=str(root),
               FIXTURE_PEER=str(peer),
               CLAUDE_CONFIG_DIR=str(home / ".claude"), CODEX_HOME=str(home / ".codex"),
               XDG_RUNTIME_DIR=str(root / "runtime"))
    for kind in ("CONFIG", "DATA", "STATE", "CACHE"):
        env[f"XDG_{kind}_HOME"] = str(root / kind)
    sandbox = shutil.which("bwrap")
    if not sandbox or not binary.is_file() or not peer.is_file():
        raise SystemExit("bubblewrap, the sheepdg binary and fixture-peer are required")
    with (root / "info").open("w+") as info:
        child, master = pty.fork()
        if child == 0:
            try:
                termios.tcsetwinsize(0, (24, 100))
                os.set_inheritable(info.fileno(), True)
                os.execve(sandbox, [sandbox, "--die-with-parent", "--ro-bind", "/", "/", "--dev", "/dev",
                          "--bind", str(root), str(root), "--info-fd", str(info.fileno()),
                          "--", str(binary)], env)
            except BaseException as error:
                os.write(2, f"starting PTY child: {error}\n".encode())
                os._exit(1)
        try:
            expect(master, b"Resize")
            info.seek(0)
            pid = json.load(info)["child-pid"]
            print("KiB               RSS     heap     anon   binary     libc    other")
            sample(pid, "startup")
            # Visit help, scroll, toggle the interactive filter, reload, then
            # observe the fake shell. Each marker comes from a completed draw.
            for cycle in range(1, cycles + 1):
                os.write(master, b"?")
                expect(master, b"Keyboard shortcuts")
                details.write_text(json.dumps(dict(terminal, name="MMMMM")))
                os.write(master, b"j?aaGrgg")
                expect(master, b"MMMMM")
                os.write(master, b"j")
                expect(master, b"VIEW")
                # The next automatic poll sees a changed transcript. Its new
                # catalog displays the updated shell name only after handoff.
                name = "AAAAA" if cycle % 2 else "BBBBB"
                details.write_text(json.dumps(dict(terminal, name=name)))
                # Replace one active preview while keeping history size stable.
                update = dict(type="assistant", message=dict(content=f"latest reply {name}"))
                active.write_bytes(transcript + json.dumps(update).encode() + b"\n")
                expect(master, name.encode())
                sample(pid, f"reload-{cycle}")
                if full_text:
                    details.write_text(json.dumps(dict(terminal, name="IIIII")))
                    os.write(master, b"kf")
                    expect(master, b"IIIII")
                    os.write(master, b"/needle\rggj")
                    expect(master, b"archived")
                    sample(pid, f"full-text-{cycle}")
                    if cycle < cycles:
                        os.write(master, b"/" + b"\x7f" * len("needle") + b"\rfgg")
            if idle_polls:
                target = polls.stat().st_size + idle_polls
                deadline = time.monotonic() + 3 * idle_polls + 15
                while polls.stat().st_size < target:
                    if time.monotonic() >= deadline:
                        raise TimeoutError("background polls stopped")
                    time.sleep(0.1)
                sample(pid, "idle")
            os.write(master, b"q")
            expect(master, b"\x1b[?1049l")
        except EOFError as error:
            _, status = os.waitpid(child, 0)
            raise SystemExit(f"child exit {os.waitstatus_to_exitcode(status)}: {error}")
        except BaseException:
            os.kill(child, signal.SIGKILL)
            os.waitpid(child, 0)
            raise
        else:
            _, status = os.waitpid(child, 0)
            if status:
                raise SystemExit(f"child exit {os.waitstatus_to_exitcode(status)}")
        finally:
            os.close(master)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/release/sheepdg"))
    parser.add_argument("--full-text", action="store_true")
    parser.add_argument("--cycles", type=int, default=1, help="repeat the exercise in one process")
    parser.add_argument("--sessions", type=int, default=128, help="synthetic history size")
    parser.add_argument("--idle-polls", type=int, default=0, help="wait for unchanged background polls")
    args = parser.parse_args()
    if args.idle_polls < 0:
        parser.error("--idle-polls must be nonnegative")
    if args.sessions < 1:
        parser.error("--sessions must be positive")
    if args.cycles < 1:
        parser.error("--cycles must be positive")
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="sheepdg-rss-") as tmp:
        measure(Path(tmp), args.binary.resolve(),
                Path("target/debug/examples/fixture-peer").resolve(), args.full_text, args.cycles, args.sessions, args.idle_polls)
