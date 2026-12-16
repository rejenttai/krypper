"""Offline platform-plan fixtures, including conservative fallbacks."""
import importlib.util
from pathlib import Path
import subprocess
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


if __name__ == "__main__":
    unittest.main()
