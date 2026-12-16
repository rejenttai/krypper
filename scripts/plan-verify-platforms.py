"""Conservative PR-only platform selection; main and unknown changes use all OSes."""
import json
import os
import re
import subprocess

PLATFORMS = [
    {"os": "ubuntu-latest", "run_catalog": True},
    {"os": "macos-15", "run_catalog": False},
    {"os": "windows-latest", "run_catalog": False},
]

# Explicitly reviewed renderer-neutral data/serialization modules only.
# New modules, native paths, dependency/build/CI changes default to all OSes.
PORTABLE = {
    "src/contracts/sse.rs",
    "src/contracts/tool_call_id.rs",
    "src/frontend/configured_models.rs",
    "src/frontend/session_model.rs",
    "src/frontend/provider_directory.rs",
    "src/frontend/provider_directory/metadata.rs",
    "src/routing.rs",
    "src/routing/tests.rs",
    "src/streaming/reader.rs",
    "src/streaming/provider.rs",
}
NATIVE = re.compile(
    r"\b(?:cfg|cfg_attr|target_\w+|unix|windows|macos|linux|"
    r"unsafe|extern|libc|ffi|std\s*::\s*(?:os|fs|process|env|path)|"
    r"include(?:_bytes|_str)?|link|PathBuf|OsStr|OsString|Command)\b"
    # A grouped std import can hide a native name, including on another line.
    r"|\bstd\s*::\s*\{",
    re.IGNORECASE,
)


def git(*args):
    return subprocess.check_output(["git", *args], stderr=subprocess.DEVNULL)


def plan(event, base, head):
    if event != "pull_request":
        return PLATFORMS, "full: non-PR verification"
    if not all(re.fullmatch(r"[0-9a-f]{40}", sha) for sha in (base, head)):
        return PLATFORMS, "full: invalid revision"
    try:
        # The checked-out synthetic merge must have the event base as parent 1.
        if git("rev-parse", head + "^1").decode().strip() != base:
            return PLATFORMS, "full: base mismatch"
        records = git("diff", "--name-status", "-z", "--no-renames", base, head)
        fields = records.decode("utf-8").split("\0")
        if fields[-1] != "" or len(fields) < 3 or len(fields) % 2 != 1:
            return PLATFORMS, "full: empty or ambiguous diff"
        for status, path in zip(fields[0:-1:2], fields[1:-1:2]):
            if status not in {"A", "M", "D"}:
                return PLATFORMS, "full: unknown change kind"
            if path.endswith(".md") and (path.startswith("docs/") or path == "README.md"):
                continue
            if status != "M" or path not in PORTABLE:
                return PLATFORMS, "full: change outside portable allowlist"
            patch = git(
                "diff", "--no-ext-diff", "--no-textconv", "--unified=0",
                base, head, "--", path,
            ).decode("utf-8")
            if "old mode " in patch or "new mode " in patch or "Binary files " in patch:
                return PLATFORMS, "full: non-text or mode change"
            changed = "\n".join(
                line[1:] for line in patch.splitlines()
                if line.startswith(("+", "-")) and not line.startswith(("+++", "---"))
            )
            if not changed or NATIVE.search(changed):
                return PLATFORMS, "full: native or ambiguous source change"
        return PLATFORMS[:1], "linux-only: reviewed portable paths or documentation"
    except (OSError, subprocess.SubprocessError, UnicodeError):
        return PLATFORMS, "full: unable to establish change scope"


def main():
    matrix, reason = plan(
        os.environ.get("GITHUB_EVENT_NAME", ""),
        os.environ.get("BASE_SHA", ""),
        os.environ.get("GITHUB_SHA", ""),
    )
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        print("matrix=" + json.dumps({"include": matrix}, separators=(",", ":")), file=output)
        print("scope=" + ("full" if len(matrix) == 3 else "linux-only"), file=output)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
        print("### Platform selection: " + reason, file=summary)
        print("Selected: " + ", ".join(row["os"] for row in matrix), file=summary)
        if len(matrix) == 1:
            print("macOS and Windows: not scheduled for this PR; not tested.", file=summary)


if __name__ == "__main__":
    main()
