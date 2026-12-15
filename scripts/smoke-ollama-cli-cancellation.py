#!/usr/bin/env python3
"""Exercise the standalone CLI against an isolated synthetic Ollama endpoint."""

import argparse
from contextlib import contextmanager
import errno
import os
import pty
import http.server
import json
from pathlib import Path
import signal
import subprocess
import tempfile
import threading
import time


@contextmanager
def terminal_streams(redirect):
    master, slave = pty.openpty()
    try:
        yield master, [
            subprocess.PIPE if name == redirect else slave
            for name in ("stdin", "stdout", "stderr")
        ]
    finally:
        os.close(slave)
        os.close(master)


def check(binary, body_started=False, *, healthy=False, machine=False, redirect=None):
    ready = threading.Event()
    disconnected = threading.Event()
    requests = []

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            requests.append(self.path)
            assert request["model"] == "fixture"
            self.connection.settimeout(5)
            if healthy:
                time.sleep(0.4)
                response = json.dumps({"done": True, "message": {
                    "role": "assistant", "tool_calls": [{"function": {
                        "name": "complete_task", "arguments": {"result": "done"},
                    }}],
                }}).encode()
                self.send_response(200)
                self.send_header("Content-Length", str(len(response)))
                self.end_headers()
                self.wfile.write(response)
                return
            if body_started:
                self.connection.sendall(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n{\"message\":"
                )
            ready.set()
            if self.connection.recv(1) == b"":
                disconnected.set()

        def log_message(self, *_args):
            pass

    with http.server.ThreadingHTTPServer(("127.0.0.1", 11434), Handler) as server:
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            with tempfile.TemporaryDirectory() as temporary, terminal_streams(redirect) as terminal:
                workspace = Path(temporary)
                master, (stdin, stdout, stderr) = terminal
                with subprocess.Popen(
                    [str(binary), "task", "--no-config", "--provider", "ollama",
                     "--model", "fixture", "--workspace", temporary, "--goal", "Return done.",
                     "--max-actions", "2"] +
                    (["--json", "--task-start-event", "--task-outcome-events"] if machine else []),
                    stdin=stdin, stdout=stdout, stderr=stderr, text=True,
                    cwd=workspace, env={"HOME": temporary, "XDG_CONFIG_HOME": temporary},
                ) as child:
                    try:
                        if not healthy:
                            if not ready.wait(5):
                                raise AssertionError("fixture did not receive the model request")
                            child.send_signal(signal.SIGINT)
                        out, err = child.communicate(timeout=5)
                    finally:
                        if child.poll() is None:
                            child.kill()
                            child.communicate(timeout=5)
                    # These synthetic reports fit the PTY buffer; drain its
                    # available bytes without treating the still-open slave as EOF.
                    os.set_blocking(master, False)
                    recorded = bytearray()
                    while True:
                        try:
                            chunk = os.read(master, 8192)
                        except BlockingIOError:
                            break
                        except OSError as error:
                            if error.errno != errno.EIO:
                                raise
                            break
                        if not chunk:
                            break
                        recorded.extend(chunk)
                    out = (out or "") + recorded.decode()
                    assert requests == ["/api/chat"] and not any(workspace.iterdir())
                    if machine:
                        events = [json.loads(line) for line in out.splitlines() if line.startswith("{")]
                        assert [event["type"] for event in events] == ["turn_started"], events
                        assert child.returncode == -signal.SIGINT, (child.returncode, err)
                    elif healthy:
                        assert child.returncode == 0, (child.returncode, err)
                        assert "Task outcome: succeeded" in out, out
                    elif redirect:
                        assert child.returncode == -signal.SIGINT, (redirect, child.returncode, err)
                        assert "Task outcome:" not in out
                    else:
                        assert child.returncode == 130, (child.returncode, err)
                        assert out.count("Task outcome: cancelled by caller") == 1, out
                        assert "Task outcome: succeeded" not in out
                    if not healthy:
                        assert disconnected.wait(2), "model socket never closed"
        finally:
            server.shutdown()
            worker.join(5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    check(binary)
    check(binary, body_started=True)
    check(binary, healthy=True)
    check(binary, machine=True)
    for stream in ("stdin", "stdout", "stderr"):
        check(binary, redirect=stream)
    print("PASS: human cancellation during headers/body, healthy response, and unchanged machine interrupt")


if __name__ == "__main__":
    main()
