"""Tests for deterministic, read-only brand inventory and artifact inspection."""

import gzip
import importlib.util
import io
import tarfile
import unittest
import zipfile
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location(
    "brand_identity", ROOT / "scripts/check-brand-identity.py"
)
GUARD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(GUARD)


class BrandIdentityTests(unittest.TestCase):
    def test_concatenated_case_variants_on_text_lines_not_canonical(self):
        scanner = GUARD.Scanner()
        scanner.scan(b"Rejentt\n" + GUARD.RETIRED.upper() + b"X\n", "file")
        self.assertEqual(scanner.findings, [{"path": "file", "line": 2}])

    def test_utf16_and_path(self):
        scanner = GUARD.Scanner()
        scanner.match_path("one/" + GUARD.RETIRED.decode() + "-output")
        payload = b"\0" + GUARD.RETIRED.decode().upper().encode("utf-16-be")
        scanner.scan(payload, "binary")
        self.assertEqual(scanner.findings[-1], {"path": "binary", "offset": 1})
        self.assertEqual(scanner.findings[0]["location"], "path")

    def test_definition_only_and_only_once(self):
        scanner = GUARD.Scanner()
        entry = GUARD.DETECTOR_DEFINITION
        scanner.scan(entry + b"\n" + entry, GUARD.SELF, exempt_definition=True)
        self.assertEqual(scanner.findings, [{"path": GUARD.SELF, "line": 2}])

    def test_reports_distinct_text_lines_in_order(self):
        scanner = GUARD.Scanner()
        marker = GUARD.RETIRED
        data = b"header\n" + marker + b" " + marker + b"\n\n"
        data += GUARD.DETECTOR_DEFINITION + b"\n" + marker
        scanner.scan(data, GUARD.SELF, exempt_definition=True)
        self.assertEqual(
            scanner.findings,
            [{"path": GUARD.SELF, "line": 2}, {"path": GUARD.SELF, "line": 5}],
        )

    def test_definition_embedded_in_longer_line_is_not_exempt(self):
        scanner = GUARD.Scanner()
        entry = GUARD.DETECTOR_DEFINITION
        scanner.scan(b"x" + entry + b"\n" + entry + b" # comment\n" + entry,
                     GUARD.SELF, exempt_definition=True)
        self.assertEqual(
            scanner.findings,
            [{"path": GUARD.SELF, "line": 1}, {"path": GUARD.SELF, "line": 2}],
        )

    def test_zip_with_nested_gzip(self):
        output = io.BytesIO()
        with zipfile.ZipFile(output, "w") as archive:
            archive.writestr("text.gz", gzip.compress(GUARD.RETIRED))
        scanner = GUARD.Scanner()
        scanner.scan(output.getvalue(), "install.zip")
        self.assertEqual(
            scanner.findings, [{"path": "install.zip::text.gz::<gzip>", "line": 1}]
        )

    def test_gzip_tar_scans_file_and_link_target_without_extraction(self):
        output = io.BytesIO()
        with tarfile.open(fileobj=output, mode="w:gz", format=tarfile.USTAR_FORMAT) as archive:
            member = tarfile.TarInfo("thing")
            member.size = len(GUARD.RETIRED)
            archive.addfile(member, io.BytesIO(GUARD.RETIRED))
            link = tarfile.TarInfo("alias")
            link.type = tarfile.SYMTYPE
            link.linkname = GUARD.RETIRED.decode()
            archive.addfile(link)
        scanner = GUARD.Scanner()
        scanner.scan(output.getvalue(), "bundle.tar.gz")
        self.assertEqual(len(scanner.findings), 2)
        self.assertEqual(scanner.findings[1]["location"], "path")

    def test_source_archive_allows_only_own_definition(self):
        prefix = "rejentt-" + "a" * 40
        output = io.BytesIO()
        with tarfile.open(fileobj=output, mode="w", format=tarfile.USTAR_FORMAT) as archive:
            for path in (f"{prefix}/{GUARD.SELF}", f"{prefix}/another.py"):
                member = tarfile.TarInfo(path)
                member.size = len(GUARD.DETECTOR_DEFINITION)
                archive.addfile(member, io.BytesIO(GUARD.DETECTOR_DEFINITION))
        scanner = GUARD.Scanner()
        scanner.scan(output.getvalue(), "source.tar")
        self.assertEqual(
            scanner.findings, [{"path": f"source.tar::{prefix}/another.py", "line": 1}]
        )

    def test_fails_closed_on_unreadable_archive(self):
        scanner = GUARD.Scanner()
        with self.assertRaises((OSError, EOFError)):
            scanner.scan(b"\x1f\x8b" + b"invalid", "broken.gz")
        with self.assertRaises(zipfile.BadZipFile):
            scanner.scan(b"not an archive", "broken.zip")
        with self.assertRaises(tarfile.TarError):
            scanner.scan(gzip.compress(b"not a tar"), "broken.tar.gz")
        with self.assertRaises(ValueError):
            scanner.scan(b"not an archive", "fake.gz")


if __name__ == "__main__":
    unittest.main()
