#!/usr/bin/python3
"""Measure sheepdg on Linux with a read-only host and a synthetic live shell.

Build with cargo build --release && cargo build --example fixture-peer.
Run scripts/measure-memory.py from the worktree. Use --full-text to also
build and query the index. Only bubblewrap, Python 3 and procfs are needed.
"""
import argparse
import collections
import json
import os
from pathlib import Path
import pty
import re
import select
import shutil
import signal
import sys
import tempfile
import termios
import time


def expect(fd, marker):
    deadline = time.monotonic() + 90
    pending = b""
    while marker not in pending:
        timeout = deadline - time.monotonic()
        if timeout <= 0 or not select.select([fd], [], [], timeout)[0]:
            raise TimeoutError(f"waiting for {marker!r}")
        pending = pending[-len(marker):] + os.read(fd, 65536)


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
    rollup = (proc / "smaps_rollup").read_text()
    rss = int(re.search(r"^Rss:\s+(\d+)", rollup, re.M)[1])
    print(f"{phase:12} {rss:8}", *(f"{totals[k]:8}" for k in
          ("heap", "anon", "binary", "libc", "other")), flush=True)


def measure(root, binary, peer, full_text):
    # Same ls/get protocol and framed connect peer as tests/launch.rs.
    hc = root / "hc"
    hc.write_text("""#!/bin/sh
case "$1" in
  ls) echo '{"terminals":[{"address":"t1","state":"live"}]}' ;;
  get) echo "$FIXTURE_TERMINAL" ;;
  connect) exec "$FIXTURE_PEER" connect ;;
  *) exit 2 ;;
esac
""")
    hc.chmod(0o700)
    home = Path.home()
    terminal = dict(address="t1", state="live", agent="bash",
                    cwd=str(home / "Projects/chat"), name="memory-fixture")
    env = dict(HOME=str(home), PATH=str(root), TERM="xterm-256color", TMPDIR=str(root),
               FIXTURE_TERMINAL=json.dumps(terminal), FIXTURE_PEER=str(peer),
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
            finally:
                os._exit(1)
        try:
            expect(master, b"Resize")
            info.seek(0)
            pid = json.load(info)["child-pid"]
            print("KiB               RSS     heap     anon   binary     libc    other")
            sample(pid, "startup")
            # Visit help, scroll, toggle the interactive filter, reload, then
            # observe the fake shell. Each marker comes from a completed draw.
            os.write(master, b"?")
            expect(master, b"Keyboard shortcuts")
            os.write(master, b"j?aaGrggj")
            expect(master, b"VIEW")
            sample(pid, "exercised")
            if full_text:
                os.write(master, b"kf/sheepdg\r?")
                expect(master, b"Keyboard shortcuts")
                sample(pid, "full-text")
                os.write(master, b"?")
            os.write(master, b"q")
            expect(master, b"\x1b[?1049l")
        finally:
            if sys.exc_info()[0] is not None:
                os.kill(child, signal.SIGKILL)
            _, status = os.waitpid(child, 0)
            os.close(master)
        if status:
            raise SystemExit(f"sheepdg exited with wait status {status}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/release/sheepdg"))
    parser.add_argument("--full-text", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="sheepdg-rss-") as tmp:
        measure(Path(tmp), args.binary.resolve(),
                Path("target/debug/examples/fixture-peer").resolve(), args.full_text)
