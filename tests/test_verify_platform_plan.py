"""Offline platform-plan fixtures, including conservative fallbacks."""
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import tempfile
from textwrap import dedent
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).resolve().parents[1] / "scripts/plan-verify-platforms.py"
SPEC = importlib.util.spec_from_file_location("plan_verify_platforms", SCRIPT)
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)
BASE, HEAD = "a" * 40, "b" * 40


class PlatformPlanTests(unittest.TestCase):
    def select(self, records, diff=b"-old\n+new\n", parent=BASE):
        with patch.object(MODULE, "git", side_effect=[parent.encode(), records, diff]):
            return MODULE.plan("pull_request", BASE, HEAD)[0]

    def test_portable_modification_and_docs_select_linux(self):
        self.assertEqual(
            self.select(b"M\0src/frontend/session_model.rs\0"), MODULE.PLATFORMS[:1]
        )
        self.assertEqual(self.select(b"A\0docs/example.md\0"), MODULE.PLATFORMS[:1])

    def test_native_unknown_and_build_changes_select_all(self):
        for path in (
            "examples/opentui-shell/src/main.rs", "src/bin/rejentt-tui/main.rs",
            "crates/rejentt-sandbox/src/lib.rs", "Cargo.lock",
            ".github/workflows/verify.yml", "scripts/plan-verify-platforms.py",
            "src/unknown.rs",
        ):
            with self.subTest(path=path):
                self.assertEqual(
                    self.select(("M\0" + path + "\0").encode()), MODULE.PLATFORMS
                )

    def test_mixed_change_and_native_markers_select_all(self):
        self.assertEqual(
            self.select(b"M\0src/frontend/session_model.rs\0M\0Cargo.toml\0"),
            MODULE.PLATFORMS,
        )
        for diff in (b"+#[cfg(windows)]\n", b"-use std::os::unix;\n", b"old mode 100644\n"):
            with self.subTest(diff=diff):
                self.assertEqual(
                    self.select(b"M\0src/frontend/session_model.rs\0", diff),
                    MODULE.PLATFORMS,
                )

    def test_direct_or_grouped_std_imports_select_all(self):
        records = b"M\0src/contracts/tool_call_id.rs\0"
        for name in ("os", "fs", "process", "env", "path"):
            for line in (f"use std::{name};", f"use std::{{io, {name}}};"):
                with self.subTest(line=line):
                    patch_text = f"+{line}\n".encode()
                    self.assertEqual(self.select(records, patch_text), MODULE.PLATFORMS)

        grouped = b"+use std :: {\n+    io,\n+    os::fd::AsRawFd,\n+};\n"
        self.assertEqual(self.select(records, grouped), MODULE.PLATFORMS)

    def test_missing_base_invalid_diff_or_new_source_select_all(self):
        for records in (b"", b"M\0bad", b"A\0src/frontend/session_model.rs\0",
                        b"T\0docs/example.md\0", b"M\0\xff\0"):
            self.assertEqual(self.select(records), MODULE.PLATFORMS)
        self.assertEqual(self.select(b"M\0README.md\0", parent=HEAD), MODULE.PLATFORMS)
        with patch.object(MODULE, "git", side_effect=subprocess.CalledProcessError(1, "git")):
            self.assertEqual(MODULE.plan("pull_request", BASE, HEAD)[0], MODULE.PLATFORMS)

    def test_main_and_manual_always_select_full(self):
        for event in ("push", "workflow_dispatch", "unknown"):
            self.assertEqual(MODULE.plan(event, "", "")[0], MODULE.PLATFORMS)


class WorkflowPauseTests(unittest.TestCase):
    # Exercise the actual planner shell step, rather than a second policy
    # implementation. No checkout, network, or GitHub credentials needed.
    def select(self, event, full="false", paused="true"):
        workflow = SCRIPT.parents[1] / ".github/workflows/verify.yml"
        source = workflow.read_text(encoding="utf-8")
        step = source.split("      - name: Select platform verification scope\n", 1)[1]
        shell = dedent(step.split("        run: |\n", 1)[1].split("  verify-platforms:\n", 1)[0])
        with tempfile.TemporaryDirectory() as tmp:
            out, summary = Path(tmp) / "out", Path(tmp) / "summary"
            env = {
                **os.environ,
                "GITHUB_EVENT_NAME": event,
                "MACOS_CI_PAUSED": paused,
                "FULL_PLATFORMS": full,
                "GITHUB_OUTPUT": str(out),
                "GITHUB_STEP_SUMMARY": str(summary),
                "RUNNER_TEMP": tmp,
                "BASE_SHA": "",
            }
            result = subprocess.run(["bash", "-c", shell], env=env, capture_output=True, text=True)
            if result.returncode:
                return result.returncode, {}, ""
            values = dict(line.split("=", 1) for line in out.read_text().splitlines())
            return result.returncode, values, summary.read_text()

    def test_normal_events_require_linux_and_windows_without_macos(self):
        for event in ("pull_request", "push", "workflow_dispatch"):
            with self.subTest(event=event):
                code, values, summary = self.select(event)
                self.assertEqual(code, 0)
                self.assertEqual(values["scope"], "macos-paused")
                self.assertEqual(
                    json.loads(values["matrix"])["include"],
                    [MODULE.PLATFORMS[0], MODULE.PLATFORMS[2]],
                )
                self.assertIn("NOT_RUN", summary)

    def test_only_manual_full_qualification_overrides_pause(self):
        code, values, _ = self.select("workflow_dispatch", full="true")
        self.assertEqual(code, 0)
        self.assertEqual(values["scope"], "full")
        self.assertEqual(json.loads(values["matrix"])["include"], MODULE.PLATFORMS)
        _, values, _ = self.select("pull_request", full="true")
        self.assertEqual(values["scope"], "macos-paused")

    def test_restore_and_invalid_policy(self):
        code, values, _ = self.select("pull_request", paused="false")
        self.assertEqual(code, 0)
        self.assertEqual(values["scope"], "full")  # missing base fails closed
        self.assertEqual(json.loads(values["matrix"])["include"], MODULE.PLATFORMS)
        code, values, _ = self.select("push", paused="invalid")
        self.assertNotEqual(code, 0)
        self.assertFalse(values)


if __name__ == "__main__":
    unittest.main()
