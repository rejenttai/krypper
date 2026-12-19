"""Collect a narrow, source-mapped witness from a Linux GNU ld build.

Use the map emitted while linking the exact (unstripped) shipped renderer.
This does not prove attribution closure and does not remove any notices.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import platform

SOURCE = "56d37916b2f37f72271c2b557e18b9221ef5dabd"
# Pinned OpenTUI build.zig compiles these upstream C translation units.
WITNESSES = {
    "YGNodeNewWithConfig": ("LICENSE-YOGA", "YGNode.o", "zig-deps/yoga/yoga/YGNode.cpp"),
    "YGNodeFree": ("LICENSE-YOGA", "YGNode.o", "zig-deps/yoga/yoga/YGNode.cpp"),
    "WebPGetInfo": ("LICENSE-LIBWEBP", "webp_dec.o", "src/vendor/libwebp/src/dec/webp_dec.c"),
    "cmsOpenProfileFromMem": ("LICENSE-LCMS2", "cmsio0.o", "src/vendor/lcms2/src/cmsio0.c"),
}
ROW = re.compile(r"^\s+(?:\.\S+\s+)?(0x[\da-f]+)\s+(0x[\da-f]+)(?:\s+(.+))?\s*$")
LABEL = re.compile(r"^\s+(0x[\da-f]+)\s+(\w+)\s*$")


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def member_bytes(archive, name):
    entries = subprocess.check_output(["ar", "t", str(archive)], text=True).splitlines()
    if entries.count(name) != 1:
        return None
    return subprocess.check_output(["ar", "p", str(archive), name])


def inspect(link_map, archive, binary, *, link_cwd):
    # GNU ld lists discarded inputs before the output map. Never use those
    # sections or the archive extraction list as final participation evidence.
    _, match, output = link_map.read_text().partition("Linker script and memory map\n")
    if not match:
        raise ValueError("expected a GNU ld link map")
    result = []
    diagnostics = {symbol: {"unique_final_text_definition": False, "map_labels": 0,
                            "retained_ranges": 0, "source_member_names": [],
                            "matching_archive_members": 0}
                   for symbol in WITNESSES}
    symbols = {}
    for line in subprocess.check_output(["nm", "--defined-only", str(binary)], text=True).splitlines():
        fields = line.split()
        if len(fields) == 3 and fields[1] in ("T", "t"):
            symbols.setdefault(fields[2], []).append(int(fields[0], 16))
    for symbol, record in diagnostics.items():
        record["unique_final_text_definition"] = len(symbols.get(symbol, ())) == 1
    member = None
    for line in output.splitlines():
        row = ROW.fullmatch(line)
        if row:
            start, size = (int(x, 16) for x in row.groups()[:2])
            origin = row.group(3) or ""
            member = re.fullmatch(r"(.+)\(([^()]+)\)", origin)
            continue
        label = LABEL.fullmatch(line)
        if label:
            raw_address, symbol = label.groups()
            address = int(raw_address, 16)
            if symbol not in WITNESSES:
                continue
            metrics = diagnostics[symbol]
            metrics["map_labels"] += 1
            if not member or not start <= address < start + size:
                continue
            metrics["retained_ranges"] += 1
            notice, obj, upstream = WITNESSES[symbol]
            # Require an exact member and the actual archive used for linking.
            linked_archive = (link_cwd / member[1]).resolve()
            # Allow only known compiler suffix variants for the exact reviewed
            # translation unit; keep arbitrary runner paths out of diagnostics.
            short = Path(upstream).name
            allowed_members = {obj, short + ".o"}
            if member[2] not in allowed_members:
                continue
            obj = member[2]
            if obj not in metrics["source_member_names"]:
                metrics["source_member_names"].append(obj)
            original_object = member_bytes(archive, obj)
            if not original_object:
                continue
            if linked_archive != archive.resolve():
                if not re.fullmatch(r"librejentt_opentui_sys_no_video-[0-9a-f]+\.rlib|libopentui_sys-[0-9a-f]+\.rlib",
                                    linked_archive.name) or member_bytes(linked_archive, obj) != original_object:
                    continue
            metrics["matching_archive_members"] += 1
            if symbols.get(symbol) != [address]:
                continue
            result.append({"notice": notice, "defined_text_symbol": symbol, "address": raw_address,
                           "archive_member": obj, "linked_archive_sha256": digest(linked_archive),
                           "member_sha256": hashlib.sha256(original_object).hexdigest(), "upstream": "packages/native/" + upstream})
        elif line.strip() and not line.startswith(" "):
            member = None
    return {"source_commit": SOURCE, "target": "x86_64-unknown-linux-gnu",
            "scope": "positive witnesses only; absent evidence does not mean absent linkage",
            "binary_sha256": digest(binary), "archive_sha256": digest(archive),
            "link_map_sha256": digest(link_map), "witnesses": result,
            "symbol_diagnostics": diagnostics}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for argument in ("link-map", "archive", "binary", "link-cwd"):
        parser.add_argument("--" + argument, type=Path, required=True)
    parser.add_argument("--packaged-binary", type=Path, required=True)
    args = parser.parse_args()
    host = platform.system()
    if host == "Linux" and platform.machine() == "x86_64":
        report = inspect(args.link_map, args.archive, args.binary, link_cwd=args.link_cwd)
    elif host in ("Darwin", "Windows"):
        # Retain checksums and line count, never raw native paths, and make no
        # mapping claims until ld64/MSVC output has a validated parser.
        candidates = {name: 0 for name in WITNESSES}
        line_count = 0
        with args.link_map.open(encoding="utf-8", errors="replace") as stream:
            for line in stream:
                line_count += 1
                for name in candidates:
                    if re.search(r"(?<![A-Za-z0-9])_?" + re.escape(name) + r"(?![A-Za-z0-9_])", line):
                        candidates[name] += 1
        if not line_count:
            raise ValueError("empty native linker map")
        report = {"source_commit": SOURCE,
                  "target": {"Darwin": "aarch64-apple-darwin", "Windows": "x86_64-pc-windows-msvc"}[host],
                  "scope": "map captured; attribution mapping not verified",
                  "link_map_sha256": digest(args.link_map), "link_map_lines": line_count,
                  "unclassified_symbol_mentions": candidates,
                  "binary_sha256": digest(args.binary), "archive_sha256": digest(args.archive),
                  "witnesses": []}
    else:
        raise ValueError("unqualified native evidence host")
    report["packaged_binary_sha256"] = digest(args.packaged_binary)
    print(json.dumps(report, indent=2, sort_keys=True))

