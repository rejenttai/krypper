# OpenTUI entry point qualification

The Rust OpenTUI shell remains separate from the default bundle. The
`interactive-host` feature exposes the same existing session, model and
approval adapter without enabling Ratatui. The existing `tui` feature still
includes that host and the current renderer.

On Linux x86-64 and macOS ARM64, `scripts/check-opentui-shell.sh` pairs a CLI built with
`--no-default-features --features opentui-launcher` with the matched
`rejentt-opentui-shell` binary. Run bare `rejentt` from the workspace in an
interactive terminal. The launcher executes only its installed sibling,
starts the runtime-backed chat, and errors if that sibling is unavailable;
it does not search PATH. Explicit commands and noninteractive input still
go to the CLI. The qualification script smoke-tests the actual extracted candidate with the upstream native notices present. Neither the normal bundle nor the default build is switched.

Before removing the existing renderer, qualify the installed bundle and
terminal behavior on the supported platforms. Include existing read-only
viewers/checkpoint workflows or document their compatible replacement,
terminal restoration, actual provider and approval flows, and headless CLI
and App Server regression checks. Do not count a build-only check or an
isolated terminal run as complete parity.
