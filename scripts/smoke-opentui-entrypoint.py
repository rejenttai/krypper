#!/usr/bin/env python3
"""Exercise bare rejentt in a disposable native Unix PTY without a provider."""
from contextlib import contextmanager
import errno
import json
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


@contextmanager
def native_terminal(binary, args, workspace, env, inherited=()):
    child, fd = pty.fork()
    if child == 0:
        try:
            os.chdir(workspace)
            termios.tcsetwinsize(0, (44, 140))
            for descriptor in inherited:
                os.set_inheritable(descriptor, True)
            os.execve(binary, [binary, *args], env)
        finally:
            os._exit(127)
    try:
        yield fd
        end = time.monotonic() + 5
        while time.monotonic() < end:
            pid, status = os.waitpid(child, os.WNOHANG)
            if pid:
                child = None
                assert os.waitstatus_to_exitcode(status) == 0
                return
            time.sleep(0.05)
        raise AssertionError("OpenTUI did not exit")
    finally:
        if child is not None:
            try:
                os.kill(child, signal.SIGKILL)
            except ProcessLookupError:
                pass
            os.waitpid(child, 0)
        os.close(fd)


def smoke_viewers(binary, workspace, env):
    no_checkpoint = subprocess.run(
        [binary, "--inspect-checkpoint", "missing.json"],
        cwd=workspace, env=env, capture_output=True, timeout=10,
    )
    assert no_checkpoint.returncode != 0 and not no_checkpoint.stdout
    assert b"read a bounded regular checkpoint" in no_checkpoint.stderr
    assert b"\x1b" not in no_checkpoint.stderr

    event = (json.dumps({
        "version": 1, "sequence": 1, "type": "text_delta",
        "item_id": "example", "text": "Recorded viewer fixture\n```diff\n- old\n+ new\n```\n",
    }) + "\n").encode()
    capture = Path(workspace) / "capture.jsonl"
    capture.write_bytes(event)
    with capture.open("rb") as source:
        args = ["--take-terminal", "--view-events-fd", str(source.fileno())]
        with native_terminal(binary, args, workspace, env, (source.fileno(),)) as fd:
            data = bytearray()
            read_until(fd, data, b"Recorded events (read-only)")
            read_until(fd, data, b"Recorded viewer fixture")
            os.write(fd, b"d")
            read_until(fd, data, b"[Diff hidden]")
            os.write(fd, b"\x1b")
            read_until(fd, data, b"\x1b[?1049l")
        assert source.tell() == 0
    assert capture.read_bytes() == event

    event_in, event_out = os.pipe()
    ready_in, ready_out = os.pipe()
    try:
        os.set_blocking(event_in, False)
        os.set_blocking(ready_out, False)
        args = ["--take-terminal", "--follow-events-fd", str(event_in),
                "--ready-fd", str(ready_out)]
        with native_terminal(binary, args, workspace, env, (event_in, ready_out)) as fd:
            data = bytearray()
            read_until(fd, data, b"Live events (read-only)")
            assert select.select([ready_in], [], [], 5)[0] and os.read(ready_in, 1) == b"R"
            live_event = event.replace(b"Recorded viewer fixture", b"Live viewer fixture")
            os.write(event_out, live_event)
            os.close(event_out)
            event_out = None
            read_until(fd, data, b"Live viewer fixture")
            os.write(fd, b"\x1b")
            read_until(fd, data, b"\x1b[?1049l")
    finally:
        for descriptor in (event_in, event_out, ready_in, ready_out):
            if descriptor is not None:
                os.close(descriptor)
    print("PASS: recorded/live OpenTUI viewers, caller readiness and restoration")


def smoke_local_read(binary, workspace, env):
    path = Path(workspace) / "fixture.txt"
    secret = b"local-read-fixture-not-for-display"
    path.write_bytes(secret)
    with native_terminal(binary, ["--take-terminal", "--read-local", workspace], workspace, env) as fd:
        data = bytearray()
        read_until(fd, data, b"Local read (read-only)")
        os.write(fd, b"fixture.txt\r")
        # The incremental renderer may reuse the initial "Read" cells.
        read_until(fd, data, b" completed")
        read_until(fd, data, b"[File read]")
        assert secret not in data
        os.write(fd, b"\x1b")
        read_until(fd, data, b"\x1b[?1049l")
    assert path.read_bytes() == secret
    print("PASS: local read via native OpenTUI, no file mutation or content disclosure")


def smoke_companion(binary, workspace, env):
    companion = str(Path(binary).with_name("rejentt-tui"))
    with native_terminal(companion, ["--take-terminal"], workspace, env) as fd:
        data = bytearray()
        read_until(fd, data, b"Scripted preview")
        os.write(fd, b"test preview\r")
        read_until(fd, data, b"Offline fixture")
        read_until(fd, data, b"No model or tool was called.")
        os.write(fd, b"\x1b")
        read_until(fd, data, b"\x1b[?1049l")
    with native_terminal(companion, ["--take-terminal", "--pick-model"], workspace, env) as fd:
        data = bytearray()
        read_until(fd, data, b"Search models")
        os.write(fd, b"\x1b")
        read_until(fd, data, b"\x1b[?1049l")
    with native_terminal(companion, ["--take-terminal", "--chat", workspace], workspace, env) as fd:
        data = bytearray()
        read_until(fd, data, b"Ctrl+P")
        os.write(fd, b"\x03")
        read_until(fd, data, b"\x1b[?1049l")
    print("PASS: standalone OpenTUI preview, model picker, and explicit workspace chat")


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
        with native_terminal(binary, [], workspace, env) as fd:
            data = bytearray()
            read_until(fd, data, b"\x1b[?1049h")
            read_until(fd, data, b"Ctrl+P")
            os.write(fd, b"OpenTUI draft")
            read_until(fd, data, b"OpenTUI draft")
            os.write(fd, b"\x03")
            read_until(fd, data, b"\x1b[?1049l")
        smoke_viewers(binary, workspace, env)
        smoke_local_read(binary, workspace, env)
        smoke_companion(binary, workspace, env)
    print("PASS: bare rejentt opened OpenTUI, echoed a draft, and restored the terminal")


if __name__ == "__main__":
    main()
