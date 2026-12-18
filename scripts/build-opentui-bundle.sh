#!/usr/bin/env bash
# Build the ordinary CLI and native terminal companion with pinned static OpenTUI.
set -euo pipefail
if [[ $# != 2 || ( "$2" != debug && "$2" != release ) ]]; then
  echo 'Usage: build-opentui-bundle.sh NEW_OUTPUT_DIR debug|release' >&2
  exit 2
fi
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
    echo 'OpenTUI bundle inputs are pinned for Linux x86-64 and macOS ARM64.' >&2
    exit 1
    ;;
esac

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
out="$1"
profile="$2"
if [[ -e "$out" || -L "$out" ]]; then
  echo 'Choose a new output directory.' >&2
  exit 2
fi
stage="$(mktemp -d)"
trap 'rm -rf -- "$stage"' EXIT
archive="$stage/opentui.zip"
if [[ -n "${REJENTT_OPENTUI_ARCHIVE:-}" ]]; then
  cp -- "$REJENTT_OPENTUI_ARCHIVE" "$archive"
else
  curl --fail --silent --show-error --location --proto '=https' \
  --connect-timeout 20 --max-time 120 --retry 2 --output "$archive" \
  "https://github.com/anomalyco/opentui/releases/download/v$version/opentui-native-v$version-$platform.zip"
fi
printf '%s  %s\n' "$digest" "$archive" | shasum -a 256 -c
unzip -q "$archive" -d "$stage/native"
export OPENTUI_LIB_DIR="$stage/native"
test -f "$OPENTUI_LIB_DIR/opentui.h"
test -f "$OPENTUI_LIB_DIR/libopentui.a"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target}"
CARGO_TARGET_DIR="$(mkdir -p -- "$CARGO_TARGET_DIR" && cd -- "$CARGO_TARGET_DIR" && pwd -P)"
manifest="$root/examples/opentui-shell/Cargo.toml"
# Do not allow the compatibility renderer to slip into either packaged executable.
for graph in renderer cli; do
  if [[ "$graph" == renderer ]]; then
    graph_manifest="$manifest"
    feature=runtime-host
  else
    graph_manifest="$root/Cargo.toml"
    feature=opentui-launcher
  fi
  packages="$(cargo tree --locked --manifest-path "$graph_manifest"     --no-default-features --features "$feature" -e normal --prefix none --format '{p}')"
  if grep -Eq '^(ratatui(-[^ ]+)?|crossterm) v' <<<"$packages"; then
    echo "Unexpected compatibility renderer in the $graph dependency graph." >&2
    exit 1
  fi
done
# macOS ships Bash 3.2, which treats an empty array as unbound under set -u.
cargo_profile=release
if [[ "$profile" == debug ]]; then
  cargo_profile=dev
  cargo test --locked --manifest-path "$manifest" --features runtime-host
fi
cargo build --locked --manifest-path "$manifest" --features runtime-host --profile "$cargo_profile"
cargo build --locked --manifest-path "$root/Cargo.toml" \
  --no-default-features --features opentui-launcher --bin rejentt --bin rejentt-sandbox-runner --profile "$cargo_profile"
if [[ "$profile" == debug ]]; then
  REJENTT_TEST_PAIRED_CLI="$CARGO_TARGET_DIR/debug/rejentt" \
    cargo test --locked --manifest-path "$manifest" --features runtime-host --test checkpoint -- --ignored
fi
if [[ "$platform" == darwin-arm64 ]]; then
  linked="$(otool -L "$CARGO_TARGET_DIR/$profile/rejentt-opentui-shell")"
else
  linked="$(ldd "$CARGO_TARGET_DIR/$profile/rejentt-opentui-shell")"
fi
if grep -qi 'libopentui' <<<"$linked"; then
  echo 'Unexpected OpenTUI shared-library dependency.' >&2
  exit 1
fi
mkdir -- "$out"
mkdir -p "$out/notices/opentui"
cp "$CARGO_TARGET_DIR/$profile/rejentt-opentui-shell" "$out/rejentt-tui"
cp "$CARGO_TARGET_DIR/$profile/rejentt" "$CARGO_TARGET_DIR/$profile/rejentt-sandbox-runner" "$out/"
cp "$OPENTUI_LIB_DIR"/{LICENSE,LICENSE-*,AUTHORS-*,PATENTS-*,FFMPEG-SOURCE.md} "$out/notices/opentui/"
if [[ "$platform" == darwin-arm64 ]]; then
  for binary in rejentt rejentt-tui rejentt-sandbox-runner; do
    strip -S "$out/$binary"
    # Apple silicon requires the signature to cover the stripped executable.
    codesign --force --sign - "$out/$binary"
    codesign --verify "$out/$binary"
  done
else
  strip --strip-debug "$out/rejentt" "$out/rejentt-tui" "$out/rejentt-sandbox-runner"
fi
