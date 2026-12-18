#!/usr/bin/env bash
# Qualify the isolated native renderer on Linux x86_64 without changing the
# default launcher, installing system packages, or invoking a provider.
set -euo pipefail

if [[ "$(uname -s)" != Linux || "$(uname -m)" != x86_64 ]]; then
  printf '%s\n' 'This qualification currently requires Linux x86_64.' >&2
  exit 1
fi

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
stage="$(mktemp -d)"
trap 'rm -rf -- "$stage"' EXIT
archive="$stage/opentui.zip"
version=0.9.18
digest=ccebd8979fd7c8eb1c24f106eb95265f2dfbab39e60dbcd4276f136d82c81e83

# Match the exact crate/native release. Never execute an installer script.
curl --fail --silent --show-error --location --proto '=https' \
  --connect-timeout 20 --max-time 120 --retry 2 \
  --output "$archive" \
  "https://github.com/anomalyco/opentui/releases/download/v$version/opentui-native-v$version-linux-x64.zip"
printf '%s  %s\n' "$digest" "$archive" | sha256sum --check --strict
unzip -q "$archive" -d "$stage/native"
mapfile -t headers < <(find "$stage/native" -type f -name opentui.h)
if [[ "${#headers[@]}" != 1 ]]; then
  printf '%s\n' 'Expected one native ABI header.' >&2
  exit 1
fi
export OPENTUI_LIB_DIR
OPENTUI_LIB_DIR="$(dirname -- "${headers[0]}")"
test -f "$OPENTUI_LIB_DIR/libopentui.a"
# The upstream build script checks the header against its generated ABI.
# Use a scratch workspace, not an untracked lockfile in the checkout.
mkdir -p "$stage/shell"
cp -R "$root/examples/opentui-shell/." "$stage/shell/"
manifest="$stage/shell/Cargo.toml"
# Keep both the runtime checkout and the isolated manifest unmodified.
ln -s "$root" "$stage/runtime"
sed -i 's|path = "../.."|path = "../runtime"|' "$manifest"
export CARGO_TARGET_DIR="$stage/target"
rustc --version
cargo --version
if [[ ! -f "$stage/shell/Cargo.lock" ]]; then
  # Initial qualification only. This is not reproducible release evidence.
  printf '%s\n' 'Resolving initial qualification lockfile; production adoption requires a reviewed committed lockfile.'
  cargo generate-lockfile --manifest-path "$manifest"
fi
cargo test --locked --manifest-path "$manifest" --features runtime-host
cargo build --locked --manifest-path "$manifest" --features runtime-host
binary="$CARGO_TARGET_DIR/debug/rejentt-opentui-shell"
test -x "$binary"
# The static renderer should not require a separate OpenTUI shared object.
if ldd "$binary" | grep -i 'libopentui'; then
  printf '%s\n' 'Unexpected OpenTUI shared-library dependency.' >&2
  exit 1
fi
# Build the same CLI, without the Ratatui feature, alongside the native shell.
# The ordinary installed launcher remains unchanged until bundle qualification.
cargo build --locked --manifest-path "$root/Cargo.toml" \
  --no-default-features --features opentui-launcher --bin rejentt
python3 "$root/scripts/smoke-opentui-entrypoint.py" "$CARGO_TARGET_DIR/debug/rejentt"
printf '%s\n' 'Linux native build, widget tests, linkage and bare-command PTY passed; platform packaging requires separate evidence.'
