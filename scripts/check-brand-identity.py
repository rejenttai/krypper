#!/usr/bin/env python3
"""Report retired first-party brand names without printing file contents."""

import argparse
import gzip
import io
import json
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import zipfile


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

    def scan(self, data, label, depth=0, exempt_definition=False):
        if depth > MAX_DEPTH:
            raise ValueError(f"archive nesting exceeds scan limit: {label}")
        self.expanded += len(data)
        if self.expanded > MAX_EXPANDED:
            raise ValueError("expanded scan exceeds budget; split artifact checks")
        name = label.lower()
        if name.endswith((".gz", ".tgz")) or data.startswith(b"\x1f\x8b"):
            if not data.startswith(b"\x1f\x8b"):
                raise ValueError(f"expected gzip archive: {label}")
            with gzip.GzipFile(fileobj=io.BytesIO(data)) as archive:
                self.scan(read_bounded(archive), label + "::<gzip>", depth + 1)
            return
        if name.endswith(".zip") or (data.startswith(b"PK") and zipfile.is_zipfile(io.BytesIO(data))):
            with zipfile.ZipFile(io.BytesIO(data)) as archive:
                for member in archive.infolist():
                    member_label = f"{label}::{member.filename}"
                    self.match_path(member.filename, member_label)
                    if not member.is_dir():
                        with archive.open(member) as file:
                            self.scan(read_bounded(file), member_label, depth + 1)
            return
        if name.endswith((".tar", ".tar.gz::<gzip>", ".tgz::<gzip>")) or (
            data[257:262] == b"ustar"
        ):
            with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as archive:
                for member in archive:
                    member_label = f"{label}::{member.name}"
                    self.match_path(member.name, member_label)
                    if member.issym() or member.islnk():
                        self.match_path(member.linkname, member_label + " (link target)")
                    elif member.isfile():
                        with archive.extractfile(member) as file:
                            self.scan(
                                read_bounded(file),
                                member_label,
                                depth + 1,
                                exempt_definition=bool(re.fullmatch(
                                    r"rejentt-[0-9a-f]{40}/" + re.escape(SELF),
                                    member.name,
                                )),
                            )
            return
        self.match_content(data, label, exempt_definition)

    def scan_tree(self, revision):
        commit = git("rev-parse", "--verify", "--end-of-options", revision + "^{commit}")
        for record in git("ls-tree", "-r", "-z", "--full-tree", commit.decode().strip()).split(b"\0"):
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
            self.scan(
                git("cat-file", "blob", oid.decode()),
                path,
                exempt_definition=path == SELF and mode == b"100644",
            )

    def scan_artifact(self, artifact):
        label = artifact.name
        self.match_path(label)
        with artifact.open("rb") as file:
            self.scan(read_bounded(file), label)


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
            tarfile.TarError, zipfile.BadZipFile) as error:
        print(f"Brand scan could not finish: {error}", file=sys.stderr)
        return 2
    for item in scanner.findings:
        print(json.dumps(item, sort_keys=True, ensure_ascii=True))
    return int(bool(scanner.findings))


if __name__ == "__main__":
    sys.exit(main())
