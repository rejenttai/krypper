#!/usr/bin/env python3
"""Report retired first-party brand names without printing file contents.

Scope: catch names left behind by accident in the tracked tree and in unpacked
build output. Scan a staging directory before it is packaged; packed archives
are refused rather than inspected. Deliberate concealment, hand-crafted files
and archive metadata are out of scope.

Exit status: 0 clean, 1 findings, 2 the scan could not finish.
"""

import argparse
import gzip
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import zlib


RETIRED = b"krypper"
SELF = "scripts/check-brand-identity.py"
DEFINITION = b'RETIRED = b"' + RETIRED + b'"'
PATTERN = re.compile(
    b"|".join(
        re.escape(RETIRED.decode().encode(codec))
        for codec in ("ascii", "utf-16-le", "utf-16-be")
    ),
    re.IGNORECASE,
)
PACKED = (".tar.gz", ".tgz", ".zip", ".tar", ".xz", ".bz2", ".zst")


def git(*args):
    return subprocess.run(
        ["git", "--no-replace-objects", *args], check=True, stdout=subprocess.PIPE
    ).stdout


def match_path(path):
    if PATTERN.search(os.fsencode(path)):
        yield {"path": path, "location": "path"}


def match_content(path, data):
    # Only the detector's own definition line may spell the retired name.
    if path == SELF or path.endswith("/" + SELF):
        data = re.sub(rb"(?m)^" + re.escape(DEFINITION) + rb"$", b"", data, count=1)
    if b"\0" in data:
        if hit := PATTERN.search(data):
            yield {"path": path, "offset": hit.start()}
        return
    for number, line in enumerate(data.split(b"\n"), 1):
        if PATTERN.search(line):
            yield {"path": path, "line": number}


def scan_file(path, data):
    # A lone .gz file is source input, so scan what it holds as well.
    if path.lower().endswith(".gz"):
        yield from match_content(path + " (decompressed)", gzip.decompress(data))
    yield from match_content(path, data)


def scan_tree(revision):
    records = git("ls-tree", "-r", "-z", "--full-tree", revision).split(b"\0")
    for record in filter(None, records):
        fields, raw_path = record.split(b"\t", 1)
        _, kind, oid = fields.split()
        path = os.fsdecode(raw_path)
        if kind != b"blob":
            raise ValueError(f"cannot scan external tree entry: {path}")
        yield from match_path(path)
        yield from scan_file(path, git("cat-file", "blob", oid.decode()))


def fail(error):
    raise error


def artifact_files(root):
    if not root.is_dir():
        yield root.name, root
        return
    for parent, directories, files in os.walk(root, onerror=fail):
        directories.sort()
        links = [name for name in directories if Path(parent, name).is_symlink()]
        for name in sorted(files + links):
            file = Path(parent, name)
            yield file.relative_to(root).as_posix(), file


def scan_artifact(root):
    for path, file in artifact_files(root):
        yield from match_path(path)
        if file.is_symlink():
            yield from match_content(path, os.fsencode(os.readlink(file)))
        elif path.lower().endswith(PACKED):
            raise ValueError(f"scan the unpacked staging directory, not: {path}")
        elif file.is_file():
            yield from scan_file(path, file.read_bytes())
        else:
            raise ValueError(f"not a regular file: {path}")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--revision", default="HEAD", help="Git commit to scan")
    parser.add_argument(
        "--artifact", type=Path, action="append", default=[],
        help="unpacked build output: a file or staging directory",
    )
    parser.add_argument("--artifacts-only", action="store_true")
    args = parser.parse_args(argv)
    if args.artifacts_only and not args.artifact:
        parser.error("--artifacts-only requires at least one --artifact")
    findings = []
    try:
        if not args.artifacts_only:
            findings += scan_tree(args.revision)
        for artifact in args.artifact:
            findings += scan_artifact(artifact)
    except (OSError, EOFError, ValueError, subprocess.CalledProcessError, zlib.error) as error:
        print(f"Brand scan could not finish: {json.dumps(str(error))}", file=sys.stderr)
        return 2
    for finding in findings:
        # JSON keeps unusual path characters unambiguous.
        print(json.dumps(finding, sort_keys=True))
    return int(bool(findings))


if __name__ == "__main__":
    sys.exit(main())
