"""Exact native notices supplied by the pinned OpenTUI package."""

NATIVE_NOTICE_DIR = "notices/opentui"
NATIVE_NOTICE_FILES = {
    f"{NATIVE_NOTICE_DIR}/{name}"
    for name in (
        "AUTHORS-LIBWEBP", "FFMPEG-SOURCE.md", "LICENSE", "LICENSE-FFMPEG",
        "LICENSE-GDTOA", "LICENSE-GHOSTTY", "LICENSE-LCMS2", "LICENSE-LIBWEBP",
        "LICENSE-LLVM", "LICENSE-MINGW-W64", "LICENSE-STB", "LICENSE-WUFFS",
        "LICENSE-YOGA", "LICENSE-ZIG", "LICENSE-ZLIB", "PATENTS-LIBWEBP",
    )
}
