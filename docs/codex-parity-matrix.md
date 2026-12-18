# Codex runtime parity matrix

This matrix compares the current Rejentt implementation with the Codex source
at commit [`68d847b07bcc38a7ca8cbf623f74bb0abefcf962`](https://github.com/openai/codex/tree/68d847b07bcc38a7ca8cbf623f74bb0abefcf962).
It is a delivery checklist, not a claim that the listed behavior is implemented
or verified in Rejentt. Only successful checks against the relevant native
boundary count as acceptance evidence.

| Area | Pinned Codex behavior to preserve | Rejentt state in this change | Required acceptance evidence |
| --- | --- | --- | --- |
| Runtime and session ownership | `codex-core` owns turns, tool dispatch, permissions, approvals, process lifecycle, cancellation and session events; frontends use that runtime. | Rejentt has Core, Brain, Harness and Tools boundaries, but the runtime migration and App Server integration are incomplete. | The same session, turn, tool, approval and cancellation contract runs through CLI, TUI and App Server without frontend-owned policy. |
| Approval versus sandbox | Approval policy is evaluated separately from the permission profile and its filesystem/network sandbox. An approval does not grant capabilities the profile does not include. | The legacy `full-access` permission preset is removed. `danger-full-access` is selected on the sandbox axis and still requires a trusted task confirmation; general shell execution remains connected only to the host path for that mode. | Compare allow, deny, request, stale approval and changed-request cases against the pinned source; prove approvals cannot widen OS policy. |
| `exec_command` contract | The core handler parses command, cwd, shell/login and supported environment, timeout, output and process-lifetime options, then submits work to the shared process manager. | The shared action and host supervisor cover the current synchronous command subset. Sandboxed dispatch, PTY/stdin, yield/resume and background process sessions are incomplete. | Differential schema and command tests plus end-to-end streaming, PTY, cancellation, resume and process-tree cleanup checks. |
| Default Linux sandbox | The default Linux path uses the Codex sandbox helper with Bubblewrap filesystem namespaces and its seccomp setup. Landlock is retained as a legacy compatibility mode. The helper does not require systemd or cgroup resource control to establish that default policy. | Rejentt's existing offline Cargo profile uses a fixed Bubblewrap/systemd/cgroup policy and Landlock controls. It is not yet a general Codex-compatible command profile. | Run actual read/write, path alias, network, syscall and child-process boundary tests through the default Bubblewrap backend without requiring systemd/cgroups or legacy Landlock. |
| Linux Bubblewrap distribution | Codex builds Bubblewrap into the Linux sandbox helper and verifies the extracted bundled executable before use, while retaining supported system-Bubblewrap selection. | Rejentt does not yet ship the Codex-derived bundled helper or its digest-checked extraction and host/backend selection behavior. | Build and inspect a distributable Rejentt artifact without Codex installed; execute the bundled backend and verify digest failures fail closed. |
| macOS sandbox | Codex launches through its Seatbelt profile and selected sandbox policy using the native macOS backend. | Rejentt reports the native sandbox unavailable; previous macOS CI verifies existing tests and packaging, not sandbox execution. | On a compatible macOS host, prove permitted workspace operations and denied outside-workspace and network operations through the Rejentt runtime, then compare the same cases with the pinned executable. |
| Windows sandbox | Codex's Windows backend uses the Windows sandbox implementation, including its process identity, filesystem ACL and network enforcement paths and provisioning support. | Rejentt's workspace backend remains unavailable. The new Job Object supervisor is only a `danger-full-access` process-cleanup slice; Windows sandboxing is not implemented. | On an already-authorized Windows test host, verify the OS identity, filesystem and network boundaries, setup/recovery behavior and the same cases against the pinned executable. Do not change host security policy to obtain this evidence. |
| Filesystem and network profile | The permission profile carries filesystem grants and network policy independently; backend selection translates the selected profile into native enforcement. | Rejentt currently exposes a fixed offline Cargo profile and limited workspace operations, not the general profile model. | Differential tests for read-only, workspace-write, custom roots, temporary paths, network enabled/restricted and failed backend setup. |
| Resource and process control | Codex process handling applies the selected command lifetime, output, timeout and cancellation behavior. The default Linux sandbox does not add mandatory cgroup CPU, memory or PID ceilings. | Rejentt's process contract has fixed wall/output bounds; the existing offline Cargo profile also requires cgroup controls. The new Windows supervisor is not yet verified on a Windows runner. | Verify each declared process bound and cleanup behavior, and show that sandbox setup does not require resource ceilings absent from the pinned policy. |
| Host compatibility and failure | Codex selects the supported backend for the host and reports setup or policy failures; a failed sandbox setup does not execute the command outside confinement. | Rejentt's current backend selection is Linux-specific for sandboxed execution; macOS/Windows return typed unavailable results. | Test supported kernels, nested/container restrictions, WSL where applicable, missing dependencies and setup failures. Every unavailable/setup-failed/skipped case remains a non-pass and no unconfined fallback runs. |
| Packaging, versions and licenses | Codex pins and distributes the native components needed by the selected backend under their applicable licenses. | Rejentt has not closed dependency, bundled-component, attribution or standalone-package review for the adapted backends. | Audit exact source and component versions, notices and licenses; build and run each Rejentt package on its target platform without installing Codex. |

## Source map

The comparison follows the pinned source paths for the shared `exec_command`
handler (`codex-rs/core/src/tools/handlers/unified_exec/`), sandbox manager and
platform launchers (`codex-rs/sandboxing/src/`), Linux helper and bundled
Bubblewrap (`codex-rs/linux-sandbox/src/`, `codex-rs/bwrap/`), Windows backend
(`codex-rs/windows-sandbox-rs/`), permission contracts
(`codex-rs/protocol/src/models.rs` and `permissions.rs`), and CLI/TUI/App Server
entry points. Rejentt adapts source into its own runtime; it does not depend on
the Codex runtime, CLI or App Server.

The adapted Windows process-tree lifecycle currently in
[`src/tools/process/host/windows.rs`](../src/tools/process/host/windows.rs)
uses a Windows Job Object and fails closed if it cannot assign and resume the
child. That code is not an OS filesystem or network sandbox and does not satisfy
the Windows row above.
