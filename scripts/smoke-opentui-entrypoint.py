#!/usr/bin/env python3
"""Exercise bare rejentt in a disposable native Unix PTY without a provider."""
import errno
import os
from pathlib import Path
import pty
import select
import signal
import subprocess
import sys
import tempfile
import termios
import time


def read_until(fd, data, marker, timeout=12):
    end = time.monotonic() + timeout
    while marker not in data and time.monotonic() < end:
        if not select.select([fd], [], [], max(0, end - time.monotonic()))[0]:
            break
        try:
            chunk = os.read(fd, 65536)
        except OSError as exc:
            if exc.errno != errno.EIO:  # Some Unix PTYs report EIO at EOF.
                raise
            break
        if not chunk:
            break
        data.extend(chunk)
        assert len(data) <= 2 * 1024 * 1024, "unexpected PTY output volume"
    assert marker in data, f"missing {marker!r}: {bytes(data[-1000:])!r}"


def main():
    binary = str(Path(sys.argv[1]).resolve(strict=True))
    with tempfile.TemporaryDirectory(prefix="rejentt-pty-") as workspace:
        env = {
            "PATH": "/usr/bin:/bin",
            "TERM": "xterm-256color",
            "COLORTERM": "truecolor",
            "LANG": "C.UTF-8",
            "HOME": workspace,
            "XDG_CONFIG_HOME": workspace,
        }
        result = subprocess.run(
            [binary, "--help"], cwd=workspace, env=env, capture_output=True, timeout=10
        )
        assert result.returncode == 0 and b"usage:" in result.stdout.lower()
        child, fd = pty.fork()
        if child == 0:
            os.chdir(workspace)
            termios.tcsetwinsize(0, (44, 140))
            os.execve(binary, [binary], env)
        data = bytearray()
        try:
            read_until(fd, data, b"\x1b[?1049h")
            read_until(fd, data, b"Ctrl+P")
            os.write(fd, b"OpenTUI draft")
            read_until(fd, data, b"OpenTUI draft")
            os.write(fd, b"\x03")
            read_until(fd, data, b"\x1b[?1049l")
            end = time.monotonic() + 5
            while time.monotonic() < end:
                pid, status = os.waitpid(child, os.WNOHANG)
                if pid:
                    child = None
                    assert os.waitstatus_to_exitcode(status) == 0
                    break
                time.sleep(0.05)
            assert child is None, "OpenTUI did not exit"
        finally:
            if child is not None:
                try:
                    os.kill(child, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                os.waitpid(child, 0)
            os.close(fd)
    print("PASS: bare rejentt opened OpenTUI, echoed a draft, and restored the terminal")


if __name__ == "__main__":
    main()
