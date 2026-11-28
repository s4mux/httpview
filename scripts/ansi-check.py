#!/usr/bin/env python3
"""Runs the TUI in a pty and reports what it actually wrote.

Two things the rendered-UI tests cannot see:

  * A 256-colour terminal must receive no 38;2 or 48;2 at all. ratatui's
    buffer happily stores a 24-bit colour the terminal cannot display, so only
    inspecting the bytes proves it was downsampled.
  * Whether a frame is drawn at all after the first one.

The master side is drained from a reader thread for the whole run. Draining
only at the end fills the pty buffer, the program blocks on write, and the
capture then shows a single frozen frame that looks exactly like a hung
worker thread. It is not; it is the harness.

Usage:
    python3 scripts/ansi-check.py <label> <ENV=VAL,...> <command...>

An empty value unsets the variable, which is how a terminal without
COLORTERM is reproduced.
"""

import fcntl
import os
import pty
import re
import struct
import subprocess
import sys
import termios
import threading
import time

ESCAPE = re.compile(r"\x1b\[[0-9;?]*[a-zA-Z]|\x1b[()][B0]")


def run(argv, env_overrides, rows=40, cols=130, settle=2.0, keys=b"q"):
    """Returns (exit code, bytes written, [(seconds, chunk), ...])."""
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))

    env = dict(os.environ)
    for key, value in env_overrides.items():
        if value is None:
            env.pop(key, None)
        else:
            env[key] = value

    proc = subprocess.Popen(
        argv, stdin=slave, stdout=slave, stderr=slave, env=env, close_fds=True
    )
    os.close(slave)

    frames = []
    started = time.time()

    def drain():
        while True:
            try:
                chunk = os.read(master, 1 << 16)
            except OSError:
                return
            if not chunk:
                return
            frames.append((time.time() - started, chunk))

    reader = threading.Thread(target=drain, daemon=True)
    reader.start()

    time.sleep(settle)
    if keys:
        os.write(master, keys)
    try:
        proc.wait(timeout=10)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=5)
    time.sleep(0.2)
    return proc.returncode, b"".join(c for _, c in frames), frames


def visible(data):
    """The printable text, with escape sequences removed."""
    return " ".join(p for p in ESCAPE.split(data.decode("utf-8", "replace")) if p.strip())


def main():
    label = sys.argv[1]
    overrides = {}
    for pair in sys.argv[2].split(","):
        if not pair:
            continue
        key, _, value = pair.partition("=")
        overrides[key] = value or None

    code, out, frames = run(sys.argv[3:], overrides)
    counts = {seq: out.count(seq.encode()) for seq in ("38;2;", "38;5;", "48;2;", "48;5;")}
    print(
        f"  {label:<30} exit={code} bytes={len(out):>6} frames={len(frames):>3}  "
        + "  ".join(f"{k}{v:>4}" for k, v in counts.items())
    )


if __name__ == "__main__":
    main()
