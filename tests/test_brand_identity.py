"""Tests for deterministic, read-only brand inventory and artifact inspection."""

import contextlib
import gzip
import importlib.util
import io
import json
import lzma
import warnings
import tarfile
import tempfile
import unittest
import zipfile
from unittest.mock import patch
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
            scanner.findings, [{"path": "install.zip::text.gz::<gzip>", "line": 1,
                                "archive_path": ({"format": "zip", "index": 1, "name": "text.gz"},
                                                 {"format": "gzip"})}]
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
        self.assertEqual(len(scanner.findings), 3)
        self.assertEqual(scanner.findings[-1]["location"], "path")

    def test_source_archive_requires_exact_detector_bytes(self):
        prefix = "rejentt-" + "a" * 40
        output = io.BytesIO()
        with tarfile.open(fileobj=output, mode="w", format=tarfile.PAX_FORMAT,
                          pax_headers={"comment": "a" * 40}) as archive:
            for path in (f"{prefix}/{GUARD.SELF}", f"{prefix}/another.py"):
                member = tarfile.TarInfo(path)
                member.size = len(GUARD.DETECTOR_DEFINITION)
                archive.addfile(member, io.BytesIO(GUARD.DETECTOR_DEFINITION))
        scanner = GUARD.Scanner()
        scanner.scan(output.getvalue(), "source.tar", source_archive=True)
        self.assertEqual(len(scanner.findings), 2)
        scanner = GUARD.Scanner()
        with patch.object(GUARD, "git", side_effect=[
            b"a" * 40 + b"\n",
            b"100644 blob oid\t" + GUARD.SELF.encode() + b"\0",
            b"100", GUARD.DETECTOR_DEFINITION,
        ]):
            scanner.scan_tree("HEAD")
        scanner.scan(output.getvalue(), "source.tar", source_archive=True)
        self.assertEqual(
            scanner.findings, [{"path": f"source.tar::{prefix}/another.py", "line": 1,
                               "archive_path": ({"format": "tar", "index": 2,
                                                 "name": f"{prefix}/another.py"},)}]
        )
        scanner.detector_blob += b"\n"
        scanner.findings.clear()
        scanner.scan(output.getvalue(), "source.tar", source_archive=True)
        self.assertEqual(len(scanner.findings), 2)

    def run_artifact(self, data, name):
        with tempfile.TemporaryDirectory() as directory:
            artifact = Path(directory) / name
            artifact.write_bytes(data)
            stdout, stderr = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
                code = GUARD.main(["--artifacts-only", "--artifact", str(artifact)])
        return code, stdout.getvalue(), stderr.getvalue()

    def test_finding_count_boundary_and_incomplete_output(self):
        marker = GUARD.RETIRED + b"\n"
        with patch.object(GUARD, "MAX_FINDINGS", 2):
            code, stdout, stderr = self.run_artifact(marker * 2, "sample.txt")
            self.assertEqual((code, len(stdout.splitlines()), stderr), (1, 2, ""))
            code, stdout, stderr = self.run_artifact(marker * 3, "sample.txt")
            self.assertEqual((code, stdout), (2, ""))
            self.assertIn("diagnostic budget exceeded", stderr)

    def test_finding_byte_budget_counts_escapes_across_inputs(self):
        label = "unicode-\u0e01"
        size = len(GUARD.render_finding({"path": label, "line": 1})) + 1
        with patch.object(GUARD, "MAX_DIAGNOSTIC_BYTES", size):
            scanner = GUARD.Scanner()
            scanner.scan(GUARD.RETIRED, label)
            self.assertEqual(scanner.diagnostic_bytes, size)
            with self.assertRaisesRegex(ValueError, "diagnostic budget exceeded"):
                scanner.scan(GUARD.RETIRED, "another")
        with patch.object(GUARD, "MAX_DIAGNOSTIC_BYTES", size - 1):
            scanner = GUARD.Scanner()
            with self.assertRaisesRegex(ValueError, "diagnostic budget exceeded"):
                scanner.scan(GUARD.RETIRED, label)
            self.assertEqual(scanner.findings, [])

    def test_gzip_scans_metadata_of_each_member(self):
        output = io.BytesIO()
        output.write(gzip.compress(b"first"))
        output.write(b"\0\0")
        with gzip.GzipFile(filename=GUARD.RETIRED.decode() + "-sample", mode="wb",
                           fileobj=output) as archive:
            archive.write(b"second")
        code, stdout, stderr = self.run_artifact(output.getvalue(), "bundle.gz")
        self.assertEqual(code, 1)
        self.assertIn("gzip member 2", stdout)
        self.assertIn("gzip filename", stdout)
        self.assertNotIn(GUARD.RETIRED.decode(), stdout + stderr)

    def test_gzip_metadata_comment_and_combined_expansion_limit(self):
        clean = gzip.compress(b"abc")
        metadata = clean[:3] + bytes([clean[3] | 16]) + clean[4:10]
        data = metadata + GUARD.RETIRED + b"\0" + clean[10:]
        code, stdout, stderr = self.run_artifact(data, "sample.gz")
        self.assertEqual(code, 1)
        self.assertIn("gzip comment", stdout)
        self.assertNotIn(GUARD.RETIRED.decode(), stdout + stderr)
        with patch.object(GUARD, "MAX_MEMBER", 5):
            with self.assertRaisesRegex(ValueError, "exceeds scan limit"):
                GUARD.Scanner().expand_gzip(clean + clean, "sample.gz")

    def test_zip_scans_nonempty_directory_entries(self):
        output = io.BytesIO()
        with zipfile.ZipFile(output, "w") as archive:
            archive.writestr("clean/", b"")
        self.assertEqual(self.run_artifact(output.getvalue(), "bundle.zip")[0], 0)
        output = io.BytesIO()
        with zipfile.ZipFile(output, "w") as archive:
            archive.writestr("clean/", GUARD.RETIRED)
        code, stdout, stderr = self.run_artifact(output.getvalue(), "bundle.zip")
        self.assertEqual((code, stderr), (1, ""))
        self.assertIn("bundle.zip::clean/", stdout)

    def test_zip_checks_original_filename_before_standard_library_truncation(self):
        output = io.BytesIO()
        fixture_name = b"clean.txt_" + GUARD.RETIRED
        with zipfile.ZipFile(output, "w") as archive:
            archive.writestr(fixture_name.decode(), b"clean")
        data = output.getvalue()
        self.assertEqual(data.count(fixture_name), 2)
        data = data.replace(fixture_name, b"clean.txt\x00" + GUARD.RETIRED)
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            self.assertEqual(archive.infolist()[0].filename, "clean.txt")
        code, stdout, stderr = self.run_artifact(data, "bundle.zip")
        self.assertEqual((code, stderr), (1, ""))
        self.assertIn("bundle.zip::clean.txt", stdout)

    def test_artifact_diagnostics_distinguish_identical_basenames(self):
        with tempfile.TemporaryDirectory() as directory:
            files = [Path(directory) / part / "bundle.txt" for part in ("a", "b")]
            for file in files:
                file.parent.mkdir()
                file.write_bytes(GUARD.RETIRED)
            stdout, stderr = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
                code = GUARD.main(["--artifacts-only", "--artifact", str(files[0]),
                                   "--artifact", str(files[1])])
        self.assertEqual((code, stderr.getvalue()), (1, ""))
        findings = [json.loads(line) for line in stdout.getvalue().splitlines()]
        self.assertEqual([item.get("artifact_index") for item in findings], [1, 2])
        self.assertTrue(all(item.get("source") == "artifact" and item["path"] == "bundle.txt"
                            for item in findings))
        self.assertNotIn(directory, stdout.getvalue())

    def test_combined_findings_identify_git_and_artifact_sources(self):
        with tempfile.TemporaryDirectory() as directory:
            artifact = Path(directory) / "bundle.txt"
            artifact.write_bytes(GUARD.RETIRED)
            stdout, stderr = io.StringIO(), io.StringIO()
            with patch.object(GUARD, "git", side_effect=[
                b"a" * 40 + b"\n", b"100644 blob oid\tbundle.txt\x00",
                str(len(GUARD.RETIRED)).encode(), GUARD.RETIRED,
            ]), contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
                code = GUARD.main(["--artifact", str(artifact)])
        self.assertEqual((code, stderr.getvalue()), (1, ""))
        findings = [json.loads(line) for line in stdout.getvalue().splitlines()]
        self.assertEqual(findings, [
            {"path": "bundle.txt", "line": 1, "source": "git"},
            {"path": "bundle.txt", "line": 1, "source": "artifact", "artifact_index": 1},
        ])

    def test_empty_zip_directories_are_opened_for_local_validation(self):
        output = io.BytesIO()
        with zipfile.ZipFile(output, "w") as archive:
            archive.writestr("empty/", b"")
        self.assertEqual(self.run_artifact(output.getvalue(), "bundle.zip")[0], 0)
        with patch.object(zipfile.ZipFile, "open",
                          side_effect=zipfile.BadZipFile("local entry check failed")) as open_member:
            code, stdout, stderr = self.run_artifact(output.getvalue(), "bundle.zip")
        open_member.assert_called_once()
        self.assertEqual((code, stdout), (2, ""))
        self.assertIn("local entry check failed", stderr)

    def test_zip_reports_distinct_segments_for_duplicate_and_nested_names(self):
        inner = io.BytesIO()
        with zipfile.ZipFile(inner, "w") as archive:
            archive.writestr("child.txt", GUARD.RETIRED)
        output = io.BytesIO()
        with zipfile.ZipFile(output, "w") as archive:
            archive.writestr("inner.zip", inner.getvalue())
            archive.writestr("inner.zip::child.txt", GUARD.RETIRED)
            with warnings.catch_warnings():
                warnings.simplefilter("ignore", UserWarning)
                archive.writestr("inner.zip::child.txt", GUARD.RETIRED)
        code, stdout, stderr = self.run_artifact(output.getvalue(), "bundle.zip")
        self.assertEqual((code, stderr), (1, ""))
        findings = [json.loads(line) for line in stdout.splitlines()]
        self.assertEqual(len({entry["path"] for entry in findings}), 1)
        self.assertEqual([f.get("archive_path") for f in findings], [
            [{"format": "zip", "index": 1, "name": "inner.zip"},
             {"format": "zip", "index": 1, "name": "child.txt"}],
            [{"format": "zip", "index": 2, "name": "inner.zip::child.txt"}],
            [{"format": "zip", "index": 3, "name": "inner.zip::child.txt"}],
        ])

    def test_zip_lzma_read_error_is_an_incomplete_scan(self):
        output = io.BytesIO()
        with zipfile.ZipFile(output, "w", compression=zipfile.ZIP_LZMA) as archive:
            archive.writestr("empty/", b"")
        self.assertEqual(self.run_artifact(output.getvalue(), "bundle.zip"), (0, "", ""))
        with patch.object(zipfile.ZipExtFile, "read",
                          side_effect=lzma.LZMAError("invalid compression options")):
            code, stdout, stderr = self.run_artifact(output.getvalue(), "bundle.zip")
        self.assertEqual((code, stdout), (2, ""))
        self.assertIn("Brand scan could not finish", stderr)

    def test_scan_error_diagnostics_are_single_line_and_escaped(self):
        with patch.object(GUARD.Scanner, "scan_artifact",
                          side_effect=ValueError("archive\nmember\tmetadata")):
            code, stdout, stderr = self.run_artifact(b"", "bundle.zip")
        self.assertEqual((code, stdout), (2, ""))
        self.assertEqual(len(stderr.splitlines()), 1)
        self.assertIn(r"archive\nmember\tmetadata", stderr)

    def test_zip_scans_archive_and_member_comments(self):
        output = io.BytesIO()
        with zipfile.ZipFile(output, "w") as archive:
            archive.comment = GUARD.RETIRED
            item = zipfile.ZipInfo("clean.txt")
            item.comment = GUARD.RETIRED
            archive.writestr(item, b"clean")
        code, stdout, stderr = self.run_artifact(output.getvalue(), "bundle.zip")
        self.assertEqual(code, 1)
        self.assertIn("zip archive comment", stdout)
        self.assertIn("zip member comment", stdout)
        self.assertNotIn(GUARD.RETIRED.decode(), stdout + stderr)

    def test_zip_scans_central_and_distinct_local_extra_fields(self):
        output = io.BytesIO()
        marker = GUARD.RETIRED
        item = zipfile.ZipInfo("clean.txt")
        item.extra = b"\xfe\xca" + len(marker).to_bytes(2, "little") + marker
        with zipfile.ZipFile(output, "w") as archive:
            archive.writestr(item, b"clean")
        data = output.getvalue()
        code, stdout, stderr = self.run_artifact(data, "extras.zip")
        self.assertEqual(code, 1)
        self.assertIn("zip central extra", stdout)
        self.assertNotIn(marker.decode(), stdout + stderr)
        central = data.index(b"PK\x01\x02")
        data = data[:central] + data[central:].replace(marker, b"x" * len(marker), 1)
        code, stdout, stderr = self.run_artifact(data, "extras.zip")
        self.assertEqual(code, 1)
        self.assertIn("zip local extra", stdout)
        self.assertNotIn(marker.decode(), stdout + stderr)

    def test_tar_scans_global_and_member_pax_without_values_in_result(self):
        output = io.BytesIO()
        marker = GUARD.RETIRED.decode()
        with tarfile.open(fileobj=output, mode="w", format=tarfile.PAX_FORMAT,
                          pax_headers={"comment": marker}) as archive:
            item = tarfile.TarInfo("clean.txt")
            item.pax_headers = {marker + ".field": "clean", "other": marker}
            item.size = 1
            archive.addfile(item, io.BytesIO(b"x"))
        code, stdout, stderr = self.run_artifact(output.getvalue(), "pax.tar")
        self.assertEqual(code, 1)
        for label in ("tar global PAX records", "tar member PAX records"):
            self.assertIn(label, stdout)
        self.assertNotIn(marker, stdout + stderr)

    def test_tar_scans_physical_global_records_before_last_value_wins(self):
        output = io.BytesIO()
        marker = GUARD.RETIRED.decode()
        with tarfile.open(fileobj=output, mode="w", format=tarfile.PAX_FORMAT,
                          pax_headers={"comment": "current"}) as archive:
            archive.addfile(tarfile.TarInfo("clean.txt"))
        archive = output.getvalue()
        self.assertEqual(self.run_artifact(archive, "pax.tar")[0], 0)
        earlier = tarfile.TarInfo.create_pax_global_header({"comment": marker})
        code, stdout, stderr = self.run_artifact(earlier + archive, "pax.tar")
        self.assertEqual(code, 1)
        self.assertEqual(stdout.count("tar global PAX records"), 1)
        self.assertNotIn(marker, stdout + stderr)

    def test_tar_scans_physical_header_before_pax_renames_member_and_link(self):
        output = io.BytesIO()
        marker = GUARD.RETIRED.decode()
        with tarfile.open(fileobj=output, mode="w", format=tarfile.PAX_FORMAT) as archive:
            item = tarfile.TarInfo(marker + ".txt")
            item.pax_headers = {"path": "clean.txt"}
            archive.addfile(item)
            link = tarfile.TarInfo("alias")
            link.type = tarfile.SYMTYPE
            link.linkname = marker + ".txt"
            link.pax_headers = {"linkpath": "clean.txt"}
            archive.addfile(link)
        data = output.getvalue()
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as archive:
            item, link = archive.getmembers()
            self.assertEqual((item.name, link.linkname), ("clean.txt", "clean.txt"))
        code, stdout, stderr = self.run_artifact(data, "pax.tar")
        self.assertEqual(code, 1)
        self.assertEqual(stdout.count("tar physical header"), 2)
        self.assertNotIn(marker, stdout + stderr)

    def test_tar_scans_physical_ownership_fields_and_gnu_long_name(self):
        output = io.BytesIO()
        marker = GUARD.RETIRED.decode()
        with tarfile.open(fileobj=output, mode="w", format=tarfile.GNU_FORMAT) as archive:
            item = tarfile.TarInfo("x" * 110 + marker)
            item.uname = marker
            archive.addfile(item)
        code, stdout, stderr = self.run_artifact(output.getvalue(), "gnu.tar")
        self.assertEqual(code, 1)
        self.assertIn("tar physical header", stdout)
        self.assertIn("tar GNU long name or link", stdout)
        self.assertEqual(stderr, "")

    def test_tar_metadata_byte_offsets_locate_distinct_physical_records(self):
        marker = GUARD.RETIRED.decode()
        for format, scope in ((tarfile.USTAR_FORMAT, "tar physical header"),
                              (tarfile.PAX_FORMAT, "tar member PAX records"),
                              (tarfile.GNU_FORMAT, "tar GNU long name or link")):
            with self.subTest(format=format):
                output = io.BytesIO()
                with tarfile.open(fileobj=output, mode="w", format=format) as archive:
                    for name in ("first.txt", "second.txt"):
                        item = tarfile.TarInfo(name)
                        if format == tarfile.USTAR_FORMAT:
                            item.uname = marker
                        elif format == tarfile.PAX_FORMAT:
                            item.pax_headers = {"comment": marker}
                        else:
                            item.name = "x" * 109 + name + marker
                        archive.addfile(item)
                data = output.getvalue()
                code, stdout, stderr = self.run_artifact(data, "bundle.tar")
                self.assertEqual((code, stderr), (1, ""))
                findings = [json.loads(line) for line in stdout.splitlines()]
                offsets = [item.get("tar_offset") for item in findings
                           if item.get("location") == scope]
                first = data.index(GUARD.RETIRED)
                second = data.index(GUARD.RETIRED, first + len(GUARD.RETIRED))
                self.assertEqual(offsets, [first, second])

    def test_corrupt_gzip_payload_is_scan_error_not_finding(self):
        data = bytearray(gzip.compress(b"clean"))
        data[10] = 0xff
        code, stdout, stderr = self.run_artifact(data, "broken.gz")
        self.assertEqual(code, 2)
        self.assertEqual(stdout, "")
        self.assertIn("Brand scan could not finish", stderr)

    def test_tar_requires_complete_archive_after_first_member(self):
        output = io.BytesIO()
        with tarfile.open(fileobj=output, mode="w", format=tarfile.USTAR_FORMAT) as archive:
            for name in ("first.txt", "second.txt"):
                member = tarfile.TarInfo(name)
                member.size = 1
                archive.addfile(member, io.BytesIO(b"x"))
        data = output.getvalue()
        self.assertEqual(self.run_artifact(data, "clean.tar")[0], 0)
        second = 2 * tarfile.BLOCKSIZE
        corrupt = bytearray(data)
        corrupt[second + 148:second + 156] = b"1234567\0"
        for damaged in (corrupt, data[:second + tarfile.BLOCKSIZE],
                        data[:5 * tarfile.BLOCKSIZE], data + b"trailing junk"):
            with self.subTest(length=len(damaged)):
                code, stdout, stderr = self.run_artifact(damaged, "broken.tar")
                self.assertEqual(code, 2)
                self.assertEqual(stdout, "")
                self.assertIn("Brand scan could not finish", stderr)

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
