"""Exercise the actual release preflight entry point in isolated Git worktrees."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "preflight-dev-prerelease.py"
VERSION = "0.0.0-dev.10"


@unittest.skipUnless(shutil.which("git") and shutil.which("cargo"), "requires Git and Cargo")
class PreflightDevPrereleaseTests(unittest.TestCase):
    def git(self, *args):
        return subprocess.check_output(
            ["git", "-C", str(self.root), *args], text=True, stderr=subprocess.PIPE, env=self.env
        ).strip()

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        self.env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
        self.git("init", "-q")
        self.git("config", "user.name", "Fixture")
        self.git("config", "user.email", "fixture@example.invalid")
        self.git("config", "commit.gpgsign", "false")
        workspace = (
            '[workspace]\nmembers = ["crates/rejentt-sandbox"]\nresolver = "2"\n'
            f'[workspace.package]\nversion = "{VERSION}"\n'
            '[package]\nname = "rejentt"\nversion.workspace = true\nedition = "2021"\n'
        )
        sandbox = '[package]\nname = "rejentt-sandbox"\nversion.workspace = true\nedition = "2021"\n'
        for relative, contents in {
            "Cargo.toml": workspace,
            "src/lib.rs": "",
            "crates/rejentt-sandbox/Cargo.toml": sandbox,
            "crates/rejentt-sandbox/src/lib.rs": "",
        }.items():
            path = self.root / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(contents, encoding="utf-8")
        subprocess.run(
            ["cargo", "generate-lockfile", "--offline"], cwd=self.root, check=True,
            capture_output=True, env=self.env,
        )
        self.commit()
        self.head = self.git("rev-parse", "HEAD")

    def commit(self):
        self.git("add", "--all")
        self.git("commit", "-qm", "fixture")

    def preflight(self, version=VERSION, revision=None, cwd=None, env=None):
        return subprocess.run(
            [sys.executable, str(SCRIPT), "--version", version,
             "--revision", self.head if revision is None else revision],
            cwd=cwd or self.root, capture_output=True, text=True, env=self.env if env is None else env,
        )

    def assert_rejected(self, result, expected):
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertEqual(result.stdout, "")
        self.assertIn(expected, result.stderr)

    def test_reports_candidate_identity_without_creating_tag(self):
        self.git("checkout", "--detach", self.head)
        result = self.preflight()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout),
                         {"version": VERSION, "revision": self.head, "tag": f"v{VERSION}"})
        self.assertEqual(self.git("tag", "--list"), "")
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_invalid_versions(self):
        for version in ("0.0.0", "v0.0.0-dev.1", "00.0.0-dev.1", "0.0.0-dev.0",
                        "0.0.0-dev.01", "0.0.0-dev.1+local", "0.0.0-dev.1\n"):
            with self.subTest(version=version):
                self.assert_rejected(self.preflight(version=version), "--version must match")

    def test_rejects_mutable_or_abbreviated_revision(self):
        for revision in ("HEAD", self.head[:12], f"{self.head}^{{commit}}"):
            with self.subTest(revision=revision):
                self.assert_rejected(self.preflight(revision=revision), "full 40-character")

    def test_rejects_different_checkout_revision(self):
        self.assert_rejected(self.preflight(revision="1" * 40), "HEAD does not match")

    def test_rejects_different_prerelease_suffix(self):
        self.assert_rejected(self.preflight(version="0.0.0-dev.9"),
                             f"rejentt version is {VERSION}, not 0.0.0-dev.9")

    def test_rejects_untracked_and_modified_files(self):
        untracked = self.root / "untracked"
        untracked.touch()
        self.assert_rejected(self.preflight(), "modified or untracked")
        untracked.unlink()
        (self.root / "src/lib.rs").write_text("// modified\n", encoding="utf-8")
        self.assert_rejected(self.preflight(), "modified or untracked")

    def test_rejects_alternate_index_override(self):
        env = dict(self.env, GIT_INDEX_FILE=str(self.root / ".git" / "index"))
        self.assert_rejected(self.preflight(env=env), "unset Git repository overrides")

    def test_rejects_index_hints_that_suppress_tracked_checks(self):
        for option in ("assume-unchanged", "skip-worktree"):
            with self.subTest(option=option):
                self.git("update-index", f"--{option}", "src/lib.rs")
                try:
                    self.assert_rejected(self.preflight(), "skip-worktree or assume-unchanged")
                finally:
                    self.git("update-index", f"--no-{option}", "src/lib.rs")

    def test_requires_checkout_root(self):
        self.assert_rejected(self.preflight(cwd=self.root / "src"), "expected the checkout root")

    def test_rejects_disagreeing_sandbox_version(self):
        manifest = self.root / "crates/rejentt-sandbox/Cargo.toml"
        manifest.write_text(
            manifest.read_text(encoding="utf-8").replace('version.workspace = true', 'version = "0.0.0-dev.9"'),
            encoding="utf-8",
        )
        self.commit()
        self.assert_rejected(self.preflight(revision=self.git("rev-parse", "HEAD")),
                             f"rejentt-sandbox version is 0.0.0-dev.9, not {VERSION}")
