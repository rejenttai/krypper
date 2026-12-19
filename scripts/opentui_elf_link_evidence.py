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
# Pinned OpenTUI build.zig compiles these native translation units.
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


def archive_text_definitions(archive):
    """Index GNU nm definitions without assuming generated member names."""
    records = {}
    output = subprocess.check_output(
        ["nm", "-A", "--defined-only", str(archive)], text=True, stderr=subprocess.DEVNULL
    )
    prefix = f"{archive}:"
    for line in output.splitlines():
        if line.startswith(prefix):
            member, separator, fields = line[len(prefix):].rpartition(":")
            columns = fields.split()
            if separator and len(columns) == 3 and columns[1] in {"T", "t"} and columns[2] in WITNESSES:
                records.setdefault(columns[2], []).append(member)
    return records


def inspect(link_map, archive, binary, *, link_cwd):
    # GNU ld lists discarded inputs before the output map. Never use those
    # sections or the archive extraction list as final participation evidence.
    _, match, output = link_map.read_text().partition("Linker script and memory map\n")
    if not match:
        raise ValueError("expected a GNU ld link map")
    result = []
    pinned_definitions = archive_text_definitions(archive)
    linked_definitions = {archive.resolve(): pinned_definitions}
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
            linked_archive = (link_cwd / member[1]).resolve()
            mapped_member = member[2]
            # Require a unique definition in the pinned native archive and
            # in the exact linked archive, then compare defining object bytes.
            pinned_members = pinned_definitions.get(symbol, [])
            if len(pinned_members) != 1:
                continue
            pinned_member = pinned_members[0]
            if linked_archive != archive.resolve():
                if not re.fullmatch(r"librejentt_opentui_sys_no_video-[0-9a-f]+\.rlib|libopentui_sys-[0-9a-f]+\.rlib",
                                    linked_archive.name) or not linked_archive.is_file():
                    continue
                if linked_archive not in linked_definitions:
                    linked_definitions[linked_archive] = archive_text_definitions(linked_archive)
            if linked_definitions[linked_archive].get(symbol) != [mapped_member]:
                continue
            original_object = member_bytes(archive, pinned_member)
            if not original_object:
                continue
            if linked_archive != archive.resolve() and member_bytes(linked_archive, mapped_member) != original_object:
                continue
            # Do not expose arbitrary generated basenames or runner paths.
            standard = {obj, Path(upstream).name + ".o"}
            report_member = pinned_member if pinned_member in standard else "generated-name"
            if report_member not in metrics["source_member_names"]:
                metrics["source_member_names"].append(report_member)
            metrics["matching_archive_members"] += 1
            if symbols.get(symbol) != [address]:
                continue
            result.append({"notice": notice, "defined_text_symbol": symbol, "address": raw_address,
                           "archive_member": report_member, "linked_archive_sha256": digest(linked_archive),
                           "member_sha256": hashlib.sha256(original_object).hexdigest(), "upstream": "packages/native/" + upstream})
        elif line.strip() and not line.startswith(" "):
            member = None
    return {"source_commit": SOURCE, "target": "x86_64-unknown-linux-gnu",
            "scope": "positive witnesses only; absent evidence does not mean absent linkage",
            "binary_sha256": digest(binary), "archive_sha256": digest(archive),
            "link_map_sha256": digest(link_map), "witnesses": result,
            "symbol_diagnostics": diagnostics}


def darwin_live_rows(text):
    """Read only Apple-style ld64 object, section and live symbol rows."""
    if "# Arch: arm64" not in text.splitlines():
        raise ValueError("not an ARM64 ld64 map")
    table = None
    seen = set()
    objects, code, live = {}, [], []
    for raw in text.splitlines():
        line = raw.strip()
        if line in {"# Object files:", "# Sections:", "# Symbols:"}:
            if line in seen:
                raise ValueError("duplicate ld64 map table")
            table = line
            seen.add(line)
        elif line.startswith("# Dead Stripped Symbols:"):
            break
        elif table == "# Object files:":
            row = re.fullmatch(r"\[\s*(\d+)\]\s+(.+)\(([^()]+)\)", line)
            if row:
                index, archive, member = row.groups()
                if int(index) in objects:
                    raise ValueError("ambiguous ld64 map member")
                objects[int(index)] = (archive, member)
        elif table == "# Sections:":
            fields = line.split()
            if len(fields) == 4 and fields[2:] == ["__TEXT", "__text"]:
                start, size = (int(value, 16) for value in fields[:2])
                code.append((start, start + size))
        elif table == "# Symbols:":
            row = re.fullmatch(r"(0x[\da-fA-F]+)\s+(0x[\da-fA-F]+)\s+\[\s*(\d+)\]\s+(_\w+)", line)
            if row:
                address, size, index, symbol = row.groups()
                live.append((int(address, 16), int(size, 16), int(index), symbol))
    if seen != {"# Object files:", "# Sections:", "# Symbols:"} or not code:
        raise ValueError("missing ld64 map tables")
    return [(address, symbol, objects[index])
            for address, size, index, symbol in live
            if size > 0 and index in objects and
            any(start <= address and address + size <= end for start, end in code)]


def inspect_darwin(link_map, archive, binary, *, link_cwd):
    definitions = {}
    for line in subprocess.check_output(["nm", "-P", str(binary)], text=True).splitlines():
        fields = line.split()
        if len(fields) >= 3 and fields[1] in {"T", "t"}:
            definitions.setdefault(fields[0], []).append(int(fields[2], 16))
    witnesses = []
    for address, symbol, (origin, obj) in darwin_live_rows(link_map.read_text()):
        if symbol[1:] not in WITNESSES or definitions.get(symbol) != [address]:
            continue
        notice, expected, upstream = WITNESSES[symbol[1:]]
        if obj not in {expected, Path(upstream).name + ".o"}:
            continue
        native = member_bytes(archive, obj)
        if not native:
            continue
        linked = (link_cwd / origin).resolve()
        if linked != archive.resolve():
            if not re.fullmatch(r"librejentt_opentui_sys_no_video-[0-9a-f]+\.rlib", linked.name):
                continue
            if not linked.is_file() or member_bytes(linked, obj) != native:
                continue
        witnesses.append({"notice": notice, "defined_text_symbol": symbol[1:], "address": hex(address),
                          "archive_member": obj, "linked_archive_sha256": digest(linked),
                          "member_sha256": hashlib.sha256(native).hexdigest(),
                          "upstream": "packages/native/" + upstream})
    return {"source_commit": SOURCE, "target": "aarch64-apple-darwin",
            "scope": "positive witnesses only; absent evidence does not mean absent linkage",
            "link_map_sha256": digest(link_map), "binary_sha256": digest(binary),
            "archive_sha256": digest(archive), "witnesses": witnesses}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for argument in ("link-map", "archive", "binary", "link-cwd"):
        parser.add_argument("--" + argument, type=Path, required=True)
    parser.add_argument("--packaged-binary", type=Path, required=True)
    parser.add_argument("--experimental-darwin-witnesses", action="store_true")
    args = parser.parse_args()
    host = platform.system()
    if host == "Linux" and platform.machine() == "x86_64":
        report = inspect(args.link_map, args.archive, args.binary, link_cwd=args.link_cwd)
    elif host == "Darwin" and platform.machine() == "arm64" and args.experimental_darwin_witnesses:
        report = inspect_darwin(args.link_map, args.archive, args.binary, link_cwd=args.link_cwd)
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
    if report["packaged_binary_sha256"] != report["binary_sha256"]:
        raise ValueError("packaged executable differs from linker output")
    print(json.dumps(report, indent=2, sort_keys=True))
