import contextlib
import gzip
import importlib.util
import io
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).parents[1] / "scripts" / "check-brand-identity.py"
SPEC = importlib.util.spec_from_file_location("brand_guard", SCRIPT)
GUARD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(GUARD)
NAME = GUARD.RETIRED.decode()


def run(*args):
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        status = GUARD.main([str(arg) for arg in args])
    return status, out.getvalue(), err.getvalue()


class BrandIdentityTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)

    def artifact(self, path):
        return run("--artifacts-only", "--artifact", path)

    def write(self, name, data):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def test_reports_each_matching_line_without_contents(self):
        data = f"secret {NAME.upper()} {NAME}\nclean\n{NAME}\n".encode()
        self.assertEqual(
            list(GUARD.match_content("file", data)),
            [{"path": "file", "line": 1}, {"path": "file", "line": 3}],
        )
        self.write("out/notes.txt", data)
        self.assertNotIn("secret", self.artifact(self.root / "out")[1])

    def test_reports_utf16_in_binary_data(self):
        for codec in ("utf-16-le", "utf-16-be"):
            with self.subTest(codec=codec):
                data = b"\0\0" + NAME.upper().encode(codec)
                self.assertEqual(len(list(GUARD.match_content("bin", data))), 1)

    def test_exempts_only_the_definition_in_the_detector(self):
        line = GUARD.DEFINITION + b"\n"
        self.assertEqual(list(GUARD.match_content(GUARD.SELF, line)), [])
        self.assertEqual(len(list(GUARD.match_content("other.py", line))), 1)
        self.assertEqual(len(list(GUARD.match_content(GUARD.SELF, line * 2))), 1)

    def test_scans_directory_paths_contents_and_links(self):
        self.write("out/clean.txt", b"Rejentt")
        self.assertEqual(self.artifact(self.root / "out")[0], 0)
        self.write(f"out/{NAME}/clean.txt", b"clean")
        (self.root / "out" / "link").symlink_to(NAME)
        status, out, _ = self.artifact(self.root / "out")
        self.assertEqual(status, 1)
        self.assertIn('"location": "path"', out)
        self.assertIn('"path": "link"', out)

    def test_scans_a_lone_gzip_file_in_a_directory(self):
        self.write("out/data.json.gz", gzip.compress(NAME.encode()))
        status, out, _ = self.artifact(self.root / "out")
        self.assertEqual(status, 1)
        self.assertIn("data.json.gz (decompressed)", out)

    def test_refuses_packed_artifacts(self):
        for suffix in GUARD.PACKED:
            with self.subTest(suffix=suffix):
                status, _, err = self.artifact(self.write("out" + suffix, b"clean"))
                self.assertEqual(status, 2)
                self.assertIn("staging directory", err)

    def test_missing_or_special_input_cannot_pass(self):
        self.assertEqual(self.artifact(self.root / "absent")[0], 2)
        if hasattr(os, "mkfifo"):
            (self.root / "out").mkdir()
            os.mkfifo(self.root / "out" / "pipe")
            self.assertEqual(self.artifact(self.root / "out")[0], 2)

    def test_scans_tracked_tree_including_gzip(self):
        def git(*args):
            subprocess.run(
                ["git", "-c", "user.name=t", "-c", "user.email=t@invalid",
                 "-c", "commit.gpgsign=false", *args],
                check=True, stdout=subprocess.DEVNULL,
            )

        previous = Path.cwd()
        os.chdir(self.root)
        self.addCleanup(os.chdir, previous)
        git("init", "-q")
        self.write("data.json.gz", gzip.compress(NAME.encode()))
        self.write("untracked.txt", NAME.encode())
        git("add", "data.json.gz")
        git("commit", "-qm", "fixture")
        status, out, _ = run()
        self.assertEqual(status, 1)
        self.assertIn("data.json.gz (decompressed)", out)
        self.assertNotIn("untracked", out)
        self.write("broken.gz", b"not gzip")
        git("add", "broken.gz")
        git("commit", "-qm", "broken")
        self.assertEqual(run()[0], 2)


if __name__ == "__main__":
    unittest.main()
