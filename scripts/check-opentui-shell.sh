#!/usr/bin/env bash
# Qualify an extracted candidate bundle without changing the default launcher,
# installing system packages, or invoking a provider.
set -euo pipefail

version=0.9.18
case "$(uname -s)/$(uname -m)" in
  Linux/x86_64)
    platform=linux-x64
    digest=ccebd8979fd7c8eb1c24f106eb95265f2dfbab39e60dbcd4276f136d82c81e83
    ;;
  Darwin/arm64)
    platform=darwin-arm64
    digest=e74bc1f841cfeca95b7ca42530afeee2160b811a597988c579c082b1adfed24d
    ;;
  *)
    printf '%s\n' 'This qualification supports Linux x86-64 and macOS ARM64.' >&2
    exit 1
    ;;
esac

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
stage="$(mktemp -d)"
trap 'rm -rf -- "$stage"' EXIT
archive="$stage/opentui.zip"

curl --fail --silent --show-error --location --proto '=https' \
  --connect-timeout 20 --max-time 120 --retry 2 \
  --output "$archive" \
  "https://github.com/anomalyco/opentui/releases/download/v$version/opentui-native-v$version-$platform.zip"
printf '%s  %s\n' "$digest" "$archive" | shasum -a 256 -c
unzip -q "$archive" -d "$stage/native"
export OPENTUI_LIB_DIR="$stage/native"
test -f "$OPENTUI_LIB_DIR/opentui.h"
test -f "$OPENTUI_LIB_DIR/libopentui.a"

export CARGO_TARGET_DIR="$stage/target"
manifest="$root/examples/opentui-shell/Cargo.toml"
rustc --version
cargo --version
cargo test --locked --manifest-path "$manifest" --features runtime-host
cargo build --locked --manifest-path "$manifest" --features runtime-host
binary="$CARGO_TARGET_DIR/debug/rejentt-opentui-shell"
test -x "$binary"
if [[ "$platform" == darwin-arm64 ]]; then
  linked="$(otool -L "$binary")"
else
  linked="$(ldd "$binary")"
fi
if grep -qi 'libopentui' <<<"$linked"; then
  printf '%s\n' 'Unexpected OpenTUI shared-library dependency.' >&2
  exit 1
fi

cargo build --locked --manifest-path "$root/Cargo.toml" \
  --no-default-features --features opentui-launcher --bin rejentt --bin rejentt-sandbox-runner
mkdir -p "$stage/bundle/notices/opentui" "$stage/extracted"
cp "$CARGO_TARGET_DIR/debug/rejentt" "$binary" \
  "$CARGO_TARGET_DIR/debug/rejentt-sandbox-runner" "$stage/bundle/"
mv "$stage/bundle/rejentt-opentui-shell" "$stage/bundle/rejentt-tui"
cp "$root/LICENSE" "$stage/bundle/"
# Retain the notices shipped with the verified native input in the candidate.
# This smoke does not authorize public distribution of the bundle.
(
  cd "$OPENTUI_LIB_DIR"
  cp LICENSE LICENSE-* AUTHORS-* PATENTS-* FFMPEG-SOURCE.md "$stage/bundle/notices/opentui/"
)
tar -czf "$stage/candidate.tar.gz" -C "$stage/bundle" .
tar -xzf "$stage/candidate.tar.gz" -C "$stage/extracted"
test -f "$stage/extracted/notices/opentui/LICENSE"
python3 "$root/scripts/smoke-opentui-entrypoint.py" "$stage/extracted/rejentt"
printf '%s\n' 'OpenTUI tests, static linkage and extracted candidate bundle PTY passed.'
