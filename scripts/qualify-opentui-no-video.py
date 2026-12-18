#!/usr/bin/env python3
"""Produce native no-video evidence only; never install, distribute or approve a digest."""
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import tarfile
import tempfile
import zipfile

SOURCE = "56d37916b2f37f72271c2b557e18b9221ef5dabd"
SOURCE_SHA256 = "6adee6f3303ed61a967eef9e1774d6227c91fcbe9fe994c85f0236d4b5e16162"
VENDORED_ZIG_DEPS = "69281e20e77844d767d63052d2a7f4d729e18c656a4cca770deaef86463afeab"
HEADER = "3a394e63d1dc6a8faa2a92f37c4075ab56ac1e8a04fbcbab7cd9e6f5c44569bc"
ZIG_VERSION = "0.17.1"
# Official https://ziglang.org/download/index.json (0.17.1).
TARGETS = {
    ("Linux", "x86_64"): (
        "x86_64-linux", "x86_64-linux-gnu.2.17", "libopentui.a",
        "3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a",
    ),
    ("Darwin", "aarch64"): (
        "aarch64-macos", "aarch64-macos.13.0", "libopentui.a",
        "75f1bc7a1e9852f17ec9a0c1895f767c4ec56d46bc8a834920eece1d0359dd8d",
    ),
    ("Windows", "x86_64"): (
        "x86_64-windows", "x86_64-windows-gnu", "opentui-static.lib",
        "b03f477a1943673e02aca0f570e8030dffd536ce1f45cbc4d3326ec31159562e",
    ),
}
PROBE = r"""
#include "video-shim.h"
#include <stdio.h>
#include <string.h>

int main(void) {
    char error[128] = {0};
    otv_decoder *decoder = NULL;
    const otv_limits limits = {0};
    otv_info info = {0};
    int status = otv_open("no-video-fixture.mp4", &limits, &decoder, &info, error, sizeof error);
    if (status != OTV_ERROR || decoder != NULL ||
        strcmp(error, "video decoding is unavailable on this target") != 0) {
        return 1;
    }
    puts(error);
    return 0;
}
"""


def run(args, *, cwd=None, capture=False):
    return subprocess.run(
        [str(a) for a in args], cwd=cwd, check=True, text=True,
        stdout=subprocess.PIPE if capture else None,
        timeout=780,
    ).stdout


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def verify(path, expected):
    actual = digest(path)
    if actual != expected:
        raise ValueError(f"{path.name}: expected SHA-256 {expected}, got {actual}")


def download(url, destination, expected, *, attempts=3):
    for attempt in range(attempts):
        try:
            run([
                "curl", "--fail", "--silent", "--show-error", "--location",
                "--proto", "=https", "--proto-redir", "=https", "--continue-at", "-",
                "--connect-timeout", 20, "--max-time", 180, "--output", destination, url,
            ])
        except subprocess.CalledProcessError:
            if attempt == attempts - 1:
                raise
        else:
            verify(destination, expected)
            return


def check_members(listing):
    members = listing.splitlines()
    if not members:
        raise ValueError("empty or unreadable static archive")
    for name in members:
        if re.search(r"(^|[/\\])(?:ffmpeg|libavcodec|libavformat|libavutil|libswscale|libswresample)(?:[/\\.]|$)",
                     name, re.IGNORECASE):
            raise ValueError(f"unexpected FFmpeg member: {name}")


def prepare_shell(host):
    if host != "Windows":
        return "bash"
    # On hosted Windows, PATH can resolve bash.exe to the WSL launcher.
    git_bash = Path(os.environ["ProgramFiles"], "Git", "bin", "bash.exe")
    if not git_bash.is_file():
        raise FileNotFoundError("Git for Windows Bash is required to prepare Zig dependencies")
    return git_bash


def main():
    host = platform.system()
    arch = {"AMD64": "x86_64", "arm64": "aarch64"}.get(platform.machine(), platform.machine())
    zig_host, target, archive_name, zig_sha = TARGETS[host, arch]
    suffix = ".zip" if host == "Windows" else ".tar.xz"
    zig_file = f"zig-{zig_host}-{ZIG_VERSION}{suffix}"
    with tempfile.TemporaryDirectory(prefix="opentui-no-video-") as work:
        work = Path(work).resolve()
        source_tar = work / "source.tar.gz"
        download(
            f"https://codeload.github.com/anomalyco/opentui/tar.gz/{SOURCE}",
            source_tar, SOURCE_SHA256,
        )
        with tarfile.open(source_tar) as src:
            src.extractall(work, filter="data")
        upstream = work / f"opentui-{SOURCE}"
        native = upstream / "packages" / "native"
        verify(native / "src" / "vendor" / "zig-deps.tar.gz", VENDORED_ZIG_DEPS)
        if (upstream / ".zig-version").read_text().strip() != ZIG_VERSION:
            raise ValueError("upstream Zig version does not match the reviewed pin")
        zig_tar = work / zig_file
        # The Windows ZIP is about 100 MB. Keep the verified endpoint and digest;
        # allow more bounded resume attempts on slow Windows-hosted runners.
        download(
            f"https://ziglang.org/download/{ZIG_VERSION}/{zig_file}",
            zig_tar, zig_sha, attempts={"Windows": 6, "Linux": 5}.get(host, 3),
        )
        if host == "Windows":
            with zipfile.ZipFile(zig_tar) as package:
                package.extractall(work)
        else:
            with tarfile.open(zig_tar) as package:
                package.extractall(work, filter="data")
        zig = work / f"zig-{zig_host}-{ZIG_VERSION}" / ("zig.exe" if host == "Windows" else "zig")
        if run([zig, "version"], capture=True).strip() != ZIG_VERSION:
            raise ValueError("wrong Zig executable version")
        run([prepare_shell(host), "scripts/prepare-zig-deps.sh"], cwd=native)
        # Separate fresh caches, target and output for each runner.
        os.environ["ZIG_GLOBAL_CACHE_DIR"] = str(work / "zig-cache")
        sdk = []
        sdk_cc = []
        if host == "Darwin":
            sdkroot = run(["xcrun", "--sdk", "macosx", "--show-sdk-path"], capture=True).strip()
            if not sdkroot or not Path(sdkroot).is_dir():
                raise ValueError("no macOS SDK")
            sdk = [f"-Dmacos-sdk={sdkroot}"]
            sdk_cc = ["-isysroot", sdkroot]
        run([zig, "build", "-Dvideo=false", "-Doptimize=ReleaseFast",
             f"-Dlibrary-target={target}", *sdk, "-j4", "--summary", "failures"], cwd=native)
        output = native / "lib" / zig_host
        archive = output / archive_name
        header = output / "opentui.h"
        verify(header, HEADER)
        archiver = [zig, "ar"] if host == "Windows" else ["ar"]
        check_members(run([*archiver, "t", archive], capture=True))
        probe_c = work / "video-unavailable.c"
        probe_c.write_text(PROBE, encoding="utf-8")
        probe = work / ("video-unavailable.exe" if host == "Windows" else "video-unavailable")
        if host == "Windows":
            compiler = [zig, "cc", "-target", target]
            system_libs = []
        elif host == "Darwin":
            compiler = ["cc", "-arch", "arm64", *sdk_cc]
            system_libs = []
        else:
            compiler = ["cc"]
            system_libs = ["-lm", "-ldl", "-pthread"]
        run([*compiler, "-I", native / "src", probe_c, archive, *system_libs, "-o", probe])
        if run([probe], capture=True).strip() != "video decoding is unavailable on this target":
            raise ValueError("no-video probe did not return the expected diagnostic")
        print(json.dumps({
            "kind": "native-no-video-candidate", "source": SOURCE, "zig": ZIG_VERSION,
            "target": target, "archive_sha256": digest(archive), "header_sha256": digest(header),
            "archive_bytes": archive.stat().st_size, "video_unavailable_probe": "pass",
            "scope": "native probe only; no Rust, PTY, package, or distribution acceptance",
        }, sort_keys=True))


if __name__ == "__main__":
    main()
