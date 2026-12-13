#!/usr/bin/env python3
"""Report retired first-party brand names without printing file contents."""

import argparse
from contextlib import contextmanager
import io
import json
import lzma
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import zipfile
import zlib


RETIRED = b"krypper"
SELF = "scripts/check-brand-identity.py"
DETECTOR_DEFINITION = b'RETIRED = b"' + RETIRED + b'"'
PATTERNS = re.compile(
    b"|".join(
        re.escape(RETIRED.decode("ascii").encode(codec))
        for codec in ("ascii", "utf-16-le", "utf-16-be")
    ),
    re.IGNORECASE,
)
MAX_MEMBER = 128 * 1024 * 1024
MAX_EXPANDED = 512 * 1024 * 1024
MAX_DEPTH = 4
MAX_FINDINGS = 10_000
MAX_DIAGNOSTIC_BYTES = 4 * 1024 * 1024
GZIP_MAGIC = b"\x1f\x8b"
GZIP_CHUNK = 64 * 1024


def git(*args):
    return subprocess.run(
        ["git", "--no-replace-objects", *args], check=True, stdout=subprocess.PIPE
    ).stdout


def read_bounded(file):
    data = file.read(MAX_MEMBER + 1)
    if len(data) > MAX_MEMBER:
        raise ValueError("file/member exceeds scan limit")
    return data


def render_finding(item):
    return json.dumps(item, sort_keys=True, ensure_ascii=True)


class Scanner:
    def __init__(self):
        self.findings = []
        self.diagnostic_bytes = 0
        self.source = {}
        self.archive_path = ()
        self.expanded = 0
        self.detector_archive_member = None
        self.detector_revision = None
        self.detector_blob = None

    @contextmanager
    def finding_source(self, **source):
        previous, self.source = self.source, source
        try:
            yield
        finally:
            self.source = previous

    @contextmanager
    def archive_member(self, archive_format, index, name=None):
        segment = {"format": archive_format}
        if index is not None:
            segment["index"] = index
        if name is not None:
            segment["name"] = name
        previous = self.archive_path
        self.archive_path = (*previous, segment)
        try:
            yield
        finally:
            self.archive_path = previous

    def finding(self, path, position):
        # Structured output keeps arbitrary path characters unambiguous.
        remaining = MAX_DIAGNOSTIC_BYTES - self.diagnostic_bytes
        if len(self.findings) >= MAX_FINDINGS or len(path) >= remaining:
            raise ValueError("diagnostic budget exceeded; split the scan inputs")
        finding = {"path": path, **self.source, **position}
        if self.archive_path:
            finding["archive_path"] = self.archive_path
        # JSON is ASCII-escaped; count its bytes and the output newline.
        size = len(render_finding(finding)) + 1
        if size > remaining:
            raise ValueError("diagnostic budget exceeded; split the scan inputs")
        self.findings.append(finding)
        self.diagnostic_bytes += size

    def match_path(self, path, label=None):
        if PATTERNS.search(path.encode("utf-8", "surrogateescape")):
            self.finding(label or path, {"location": "path"})

    def match_content(self, data, label, exempt_definition=False):
        definition_exempted = False
        binary = b"\0" in data
        line = 1
        previous_offset = 0
        reported_line = 0
        prefix_length = len(b'RETIRED = b"')
        for hit in PATTERNS.finditer(data):
            offset = hit.start()
            if exempt_definition and not definition_exempted and offset >= prefix_length:
                start = offset - prefix_length
                end = start + len(DETECTOR_DEFINITION)
                if (
                    (start == 0 or data[start - 1] == 10)
                    and data.startswith(DETECTOR_DEFINITION, start)
                    and (end == len(data) or data[end] == 10)
                ):
                    definition_exempted = True
                    continue
            if binary:
                self.finding(label, {"offset": offset})
                return
            # Count each interval once, rather than rescanning the prefix for every hit.
            line += data.count(b"\n", previous_offset, offset)
            previous_offset = offset
            if line != reported_line:
                reported_line = line
                self.finding(label, {"line": line})

    def match_metadata(self, data, label, location, *, tar_start=None):
        # Report the field type and byte position, never its contents.
        if (match := PATTERNS.search(data)) is not None:
            position = {"location": location, "offset": match.start()}
            if tar_start is not None:
                position["tar_offset"] = tar_start + match.start()
            self.finding(label, position)

    def scan_zip_extra(self, data, member, label):
        self.match_metadata(member.extra, label, "zip central extra")
        # The local header and central directory can carry different extras.
        offset = member.header_offset
        if offset < 0 or len(data) - offset < 30 or data[offset:offset + 4] != b"PK\x03\x04":
            raise ValueError(f"invalid zip local header: {label}")
        namesize = int.from_bytes(data[offset + 26:offset + 28], "little")
        extrasize = int.from_bytes(data[offset + 28:offset + 30], "little")
        start = offset + 30 + namesize
        end = start + extrasize
        if end > len(data):
            raise ValueError(f"truncated zip local header: {label}")
        local = memoryview(data)[start:end]
        if local != member.extra:
            self.match_metadata(local, label, "zip local extra")

    def tar_member_parser(self, data, label, stream):
        match_metadata = self.match_metadata
        raw = memoryview(data)

        def scan_header(buf):
            # Both stdlib parse paths have just read the physical 512-byte block.
            match_metadata(buf, label, "tar physical header",
                           tar_start=stream.tell() - tarfile.BLOCKSIZE)

        class PhysicalTarInfo(tarfile.TarInfo):
            @classmethod
            def frombuf(cls, buf, encoding, errors):
                member = super().frombuf(buf, encoding, errors)
                # Older tarfile versions parse through frombuf directly.
                if not hasattr(tarfile.TarInfo, "_frombuf"):
                    scan_header(buf)
                return member

            @classmethod
            def _frombuf(cls, buf, encoding, errors, **kwargs):
                member = super()._frombuf(buf, encoding, errors, **kwargs)
                # Newer tarfile versions parse physical headers here, before overrides.
                scan_header(buf)
                return member

            def scan_extension(self, archive, location):
                # r: over BytesIO keeps the parser offset in the original TAR bytes.
                start = archive.fileobj.tell()
                end = start + self.size
                if self.size < 0 or end > len(raw):
                    raise ValueError(f"invalid tar extension size: {label}")
                match_metadata(raw[start:end], label, location, tar_start=start)

            def _proc_pax(self, archive):
                # Observe each physical record before tarfile merges or replaces fields.
                scope = "global" if self.type == tarfile.XGLTYPE else "member"
                self.scan_extension(archive, f"tar {scope} PAX records")
                return super()._proc_pax(archive)

            def _proc_gnulong(self, archive):
                self.scan_extension(archive, "tar GNU long name or link")
                return super()._proc_gnulong(archive)

        return PhysicalTarInfo

    def scan_gzip_header(self, data, offset, label):
        if len(data) - offset < 10:
            raise EOFError(f"truncated gzip member header: {label}")
        if not data.startswith(GZIP_MAGIC, offset):
            raise ValueError(f"invalid gzip member header: {label}")
        flags = data[offset + 3]
        cursor = offset + 10
        if flags & 4:
            if len(data) - cursor < 2:
                raise ValueError(f"truncated gzip extra field: {label}")
            size = int.from_bytes(data[cursor:cursor + 2], "little")
            cursor += 2
            if len(data) - cursor < size:
                raise ValueError(f"truncated gzip extra field: {label}")
            self.match_metadata(data[cursor:cursor + size], label, "gzip extra")
            cursor += size
        for bit, field in ((8, "gzip filename"), (16, "gzip comment")):
            if flags & bit:
                end = data.find(b"\0", cursor)
                if end < 0:
                    raise ValueError(f"unterminated {field}: {label}")
                self.match_metadata(memoryview(data)[cursor:end], label, field)
                cursor = end + 1

    def expand_gzip(self, data, label):
        # A gzip stream can contain several members; validate and inspect each.
        expanded = bytearray()
        cursor = 0
        members = 0
        while cursor < len(data):
            members += 1
            with self.archive_member("gzip-member", members):
                self.scan_gzip_header(data, cursor, f"{label}::<gzip member {members}>")
            stream = zlib.decompressobj(16 + zlib.MAX_WBITS)
            while not stream.eof:
                chunk = data[cursor:cursor + GZIP_CHUNK]
                if not chunk:
                    raise EOFError(f"truncated gzip member: {label}")
                expanded.extend(stream.decompress(chunk, MAX_MEMBER + 1 - len(expanded)))
                if len(expanded) > MAX_MEMBER:
                    raise ValueError("file/member exceeds scan limit")
                cursor += len(chunk) - len(stream.unused_data)
            # gzip permits zero padding after a complete member.
            while cursor < len(data) and data[cursor] == 0:
                cursor += 1
        return bytes(expanded)

    def scan(self, data, label, depth=0, exempt_definition=False, source_archive=False):
        if depth > MAX_DEPTH:
            raise ValueError(f"archive nesting exceeds scan limit: {label}")
        self.expanded += len(data)
        if self.expanded > MAX_EXPANDED:
            raise ValueError("expanded scan exceeds budget; split artifact checks")
        name = label.lower()
        if name.endswith((".gz", ".tgz")) or data.startswith(GZIP_MAGIC):
            if not data.startswith(GZIP_MAGIC):
                raise ValueError(f"expected gzip archive: {label}")
            expanded = self.expand_gzip(data, label)
            with self.archive_member("gzip", None):
                self.scan(
                    expanded, label + "::<gzip>", depth + 1,
                    source_archive=(source_archive and depth == 0
                                    and name.endswith((".tar.gz", ".tgz"))),
                )
            return
        if name.endswith(".zip") or (data.startswith(b"PK") and zipfile.is_zipfile(io.BytesIO(data))):
            with zipfile.ZipFile(io.BytesIO(data)) as archive:
                self.match_metadata(archive.comment, label, "zip archive comment")
                for index, member in enumerate(archive.infolist(), 1):
                    with self.archive_member("zip", index, member.orig_filename):
                        member_label = f"{label}::{member.filename}"
                        self.match_metadata(member.comment, member_label, "zip member comment")
                        self.scan_zip_extra(data, member, member_label)
                        self.match_path(member.orig_filename, member_label)
                        # Opening every entry validates the local name, even for an empty directory.
                        with archive.open(member) as file:
                            payload = read_bounded(file)
                        if payload or not member.is_dir():
                            self.scan(payload, member_label, depth + 1)
            return
        if name.endswith((".tar", ".tar.gz::<gzip>", ".tgz::<gzip>")) or (
            data[257:262] == b"ustar"
        ):
            stream = io.BytesIO(data)
            with tarfile.open(
                fileobj=stream, mode="r:",
                tarinfo=self.tar_member_parser(data, label, stream),
            ) as archive:
                for index, member in enumerate(archive, 1):
                    with self.archive_member("tar", index, member.name):
                        member_label = f"{label}::{member.name}"
                        self.match_path(member.name, member_label)
                        if member.issym() or member.islnk():
                            self.match_path(member.linkname, member_label + " (link target)")
                        elif member.isfile():
                            with archive.extractfile(member) as file:
                                payload = read_bounded(file)
                                self.scan(
                                    payload,
                                    member_label,
                                    depth + 1,
                                    exempt_definition=(
                                        source_archive
                                        and archive.pax_headers.get("comment") == self.detector_revision
                                        and member.name == self.detector_archive_member
                                        and member.mode == 0o644
                                        and payload == self.detector_blob
                                    ),
                                )
                # tarfile can stop at an invalid subsequent header without raising.
                # Its logical end must land on two zero blocks and only zero padding.
                end = archive.offset
                if len(data) - end < 2 * tarfile.BLOCKSIZE or (
                    data.count(b"\0", end) != len(data) - end
                ):
                    raise ValueError(f"invalid tar end records: {label}")
            return
        self.match_content(data, label, exempt_definition)

    def scan_tree(self, revision):
        with self.finding_source(source="git"):
            self.scan_git_revision(revision)

    def scan_git_revision(self, revision):
        commit = git("rev-parse", "--verify", "--end-of-options", revision + "^{commit}")
        revision_sha = commit.decode().strip()
        self.detector_archive_member = self.detector_blob = self.detector_revision = None
        for record in git("ls-tree", "-r", "-z", "--full-tree", revision_sha).split(b"\0"):
            if not record:
                continue
            fields, path = record.split(b"\t", 1)
            mode, kind, oid = fields.split()
            path = path.decode("utf-8", "surrogateescape")
            self.match_path(path)
            if kind != b"blob":
                raise ValueError(f"cannot audit external tree entry: {path}")
            if int(git("cat-file", "-s", oid.decode())) > MAX_MEMBER:
                raise ValueError(f"tracked blob exceeds scan limit: {path}")
            payload = git("cat-file", "blob", oid.decode())
            detector = path == SELF and mode == b"100644"
            if detector:
                self.detector_archive_member = f"rejentt-{revision_sha}/{SELF}"
                self.detector_blob = payload
                self.detector_revision = revision_sha
            self.scan(payload, path, exempt_definition=detector)

    def scan_artifact(self, artifact, input_index=1):
        label = artifact.name
        with self.finding_source(source="artifact", artifact_index=input_index):
            self.match_path(label)
            with artifact.open("rb") as file:
                self.scan(read_bounded(file), label, source_archive=self.detector_blob is not None)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--revision", default="HEAD", help="scan this verified Git commit")
    parser.add_argument("--artifact", type=Path, action="append", default=[])
    parser.add_argument("--artifacts-only", action="store_true")
    args = parser.parse_args(argv)
    if args.artifacts_only and not args.artifact:
        parser.error("--artifacts-only requires at least one --artifact")
    scanner = Scanner()
    try:
        if not args.artifacts_only:
            scanner.scan_tree(args.revision)
        for index, artifact in enumerate(args.artifact, 1):
            scanner.scan_artifact(artifact, index)
    except (OSError, EOFError, ValueError, RuntimeError, subprocess.CalledProcessError,
            tarfile.TarError, zipfile.BadZipFile, lzma.LZMAError, zlib.error) as error:
        # Exception messages can contain paths from archives or CLI input.
        message = json.dumps(str(error), ensure_ascii=True)
        print(f"Brand scan could not finish: {message}", file=sys.stderr)
        return 2
    for item in scanner.findings:
        print(render_finding(item))
    return int(bool(scanner.findings))


if __name__ == "__main__":
    sys.exit(main())
