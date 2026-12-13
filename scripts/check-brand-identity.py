#!/usr/bin/env python3
"""Report retired first-party brand names without printing file contents."""

import argparse
import io
import json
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


class Scanner:
    def __init__(self):
        self.findings = []
        self.expanded = 0
        self.detector_archive_member = None
        self.detector_revision = None
        self.detector_blob = None

    def finding(self, path, position):
        # Structured output keeps arbitrary path characters unambiguous.
        self.findings.append({"path": path, **position})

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

    def match_metadata(self, data, label, location):
        # Report the field type and byte position, never its contents.
        if (match := PATTERNS.search(data)) is not None:
            self.finding(label, {"location": location, "offset": match.start()})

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

    def scan_pax(self, headers, label, scope):
        for key, value in sorted(headers.items()):
            # Do not place custom field names or values in diagnostics.
            self.match_metadata(key.encode("utf-8", "surrogateescape"), label, scope + " key")
            self.match_metadata(value.encode("utf-8", "surrogateescape"), label, scope + " value")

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
            self.scan(
                self.expand_gzip(data, label), label + "::<gzip>", depth + 1,
                source_archive=source_archive and depth == 0 and name.endswith((".tar.gz", ".tgz")),
            )
            return
        if name.endswith(".zip") or (data.startswith(b"PK") and zipfile.is_zipfile(io.BytesIO(data))):
            with zipfile.ZipFile(io.BytesIO(data)) as archive:
                self.match_metadata(archive.comment, label, "zip archive comment")
                for member in archive.infolist():
                    member_label = f"{label}::{member.filename}"
                    self.match_metadata(member.comment, member_label, "zip member comment")
                    self.scan_zip_extra(data, member, member_label)
                    self.match_path(member.filename, member_label)
                    if not member.is_dir():
                        with archive.open(member) as file:
                            self.scan(read_bounded(file), member_label, depth + 1)
            return
        if name.endswith((".tar", ".tar.gz::<gzip>", ".tgz::<gzip>")) or (
            data[257:262] == b"ustar"
        ):
            with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as archive:
                last_global = None
                for member in archive:
                    if archive.pax_headers != last_global:
                        self.scan_pax(archive.pax_headers, label, "tar global PAX")
                        last_global = archive.pax_headers.copy()
                    member_label = f"{label}::{member.name}"
                    self.match_path(member.name, member_label)
                    self.scan_pax(
                        {k: v for k, v in member.pax_headers.items()
                         if archive.pax_headers.get(k) != v},
                        member_label,
                        "tar member PAX",
                    )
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
                if archive.pax_headers != last_global:
                    self.scan_pax(archive.pax_headers, label, "tar global PAX")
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

    def scan_artifact(self, artifact):
        label = artifact.name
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
        for artifact in args.artifact:
            scanner.scan_artifact(artifact)
    except (OSError, EOFError, ValueError, RuntimeError, subprocess.CalledProcessError,
            tarfile.TarError, zipfile.BadZipFile, zlib.error) as error:
        print(f"Brand scan could not finish: {error}", file=sys.stderr)
        return 2
    for item in scanner.findings:
        print(json.dumps(item, sort_keys=True, ensure_ascii=True))
    return int(bool(scanner.findings))


if __name__ == "__main__":
    sys.exit(main())
