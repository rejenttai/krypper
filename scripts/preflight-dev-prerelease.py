"""Validate local version/revision inputs for dev pre-release preparation."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess


DEV_VERSION = re.compile(r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)-dev\.[1-9][0-9]*")
GIT_OVERRIDES = frozenset({
    "GIT_DIR", "GIT_COMMON_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES",
})
COMMIT = re.compile(r"[0-9a-f]{40}")
MANIFESTS = {
    "rejentt": Path("Cargo.toml"),
    "rejentt-sandbox": Path("crates/rejentt-sandbox/Cargo.toml"),
}


def checked_output(root, *command):
    try:
        return subprocess.run(
            command, cwd=root, capture_output=True, check=True, timeout=30
        ).stdout
    except FileNotFoundError:
        raise ValueError(f"{command[0]} is required on PATH") from None
    except subprocess.TimeoutExpired:
        raise ValueError(f"{command[0]} did not respond in 30 seconds") from None
    except subprocess.CalledProcessError:
        raise ValueError(f"{command[0]} {command[1]} failed in the checkout") from None


def validate_checkout(root, revision):
    if checked_output(root, "git", "--no-replace-objects", "rev-parse", "--show-prefix").strip():
        raise ValueError("expected the checkout root")
    head = checked_output(
        root, "git", "--no-replace-objects", "rev-parse", "--verify", "HEAD^{commit}",
    ).strip()
    if head != revision.encode("ascii"):
        raise ValueError("checkout HEAD does not match --revision")
    # Do not allow index hints to hide working-copy edits from status.
    tracked = checked_output(root, "git", "ls-files", "-v", "-z")
    if any(entry[:1] == b"S" or entry[:1].islower() for entry in tracked.split(b"\0")):
        raise ValueError("checkout uses skip-worktree or assume-unchanged; use a full clean checkout")
    if checked_output(
        root, "git", "--no-replace-objects", "--no-optional-locks", "-c", "core.fsmonitor=false",
        "status", "--porcelain=v1", "--untracked-files=all",
    ):
        raise ValueError("checkout has modified or untracked files; use a clean checkout")


def validate_versions(root, version):
    manifest = root / "Cargo.toml"
    metadata = json.loads(checked_output(
        root, "cargo", "metadata", "--format-version", "1", "--no-deps",
        "--offline", "--locked", "--manifest-path", str(manifest),
    ))
    if Path(metadata["workspace_root"]).resolve() != root:
        raise ValueError("Cargo workspace must match the checkout root")
    for name, relative in MANIFESTS.items():
        matches = [
            package for package in metadata["packages"]
            if package["name"] == name
            and Path(package["manifest_path"]).resolve() == root / relative
        ]
        if len(matches) != 1:
            raise ValueError(f"expected one workspace package named {name}")
        if matches[0]["version"] != version:
            raise ValueError(f"{name} version is {matches[0]['version']}, not {version}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True, help="explicit dev version, like 0.0.0-dev.1")
    parser.add_argument("--revision", required=True, help="full lowercase SHA of the selected commit")
    args = parser.parse_args()
    if not DEV_VERSION.fullmatch(args.version):
        parser.error("--version must match MAJOR.MINOR.PATCH-dev.N with positive N and no leading zeros")
    if not COMMIT.fullmatch(args.revision):
        parser.error("--revision must be a full 40-character lowercase Git commit SHA")

    if GIT_OVERRIDES.intersection(os.environ):
        parser.error("unset Git repository overrides before running this preflight")
    root = Path.cwd().resolve()
    try:
        validate_checkout(root, args.revision)
        validate_versions(root, args.version)
        validate_checkout(root, args.revision)
    except (ValueError, OSError, KeyError, TypeError) as error:
        parser.error(str(error))

    # This is an identity record, not evidence of review, built artifacts, or publication.
    print(json.dumps({
        "version": args.version,
        "revision": args.revision,
        "tag": f"v{args.version}",
    }, sort_keys=True))


if __name__ == "__main__":
    main()
