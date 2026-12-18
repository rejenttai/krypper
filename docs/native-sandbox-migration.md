# Native sandbox backend migration

Status: partial source review recorded; implementation and platform support are not complete.

## Objective

Adopt and adapt established native sandbox source within the existing Rust
workspace crate `crates/rejentt-sandbox`, maintaining the adapted implementation
independently. Deliver one cohesive migration. The product must remain standalone
without another agent CLI, model account, API or mandatory upstream synchronization.
The existing backend remains authoritative until replacement behavior and security
are verified. Abandoning this proposal must leave existing execution unchanged.

## Contract

- Preserve Tools authorization, task/turn/workspace binding, host-owned policy,
  validated execution contracts, typed outcomes and isolation evidence.
- Keep a single shared sandbox interface; no second runtime, dispatcher or grant
  authority. Adapt actual source, not a speculative recreation of mechanisms.
- Inventory pinned source, dependency closure, platform helpers, unsafe assumptions
  and applicable licenses before adoption. Retain required copyright, notices,
  modification notices and corresponding-source distribution obligations.
- Support compatible system and bundled helpers and native OS mechanisms.
  Negotiate host capabilities against the selected policy. Missing required
  controls must fail closed before payload execution, never fall back to
  unrestricted host execution.
- Preserve resource budgets, bounded output, cancellation, process-tree
  supervision, cleanup/recovery holds and existing execution profiles.
  Explicitly authorized Full Access remains separate.
- Retain existing enforcement and regression tests until equivalent or stronger
  replacement behavior has been demonstrated. No permanent duplicate backend.

## Acceptance

| Area | Required evidence |
| --- | --- |
| Host flexibility | Matched reference scenarios for capability detection, backend selection, initialization, helper version compatibility, system/bundled helper paths and typed failures. |
| Linux | Native allowed and denied filesystem, network/IPC, syscall and descendant effects with the required controls and resource supervision. |
| macOS | Native allowed and denied effects, policy/path handling, child inheritance, network restrictions, cancellation and cleanup. |
| Windows | Native allowed and denied effects, path alias handling, process lifetime, network restrictions, helper trust and cleanup. |
| Existing profiles | Regression coverage for authorization, workspace boundaries, network policy, resource ceilings, cancellation and recovery. |
| Distribution | Standalone installation, runner identity, locked dependencies, MSRV, licensing, packaging, binary footprint and startup/resource regressions. |

Compare behavior against a pinned reference revision on equivalent hosts and
policies; record matched, better, mismatched, partial and unavailable cases.
Retain stronger existing security requirements. Source inspection, compilation,
an ignored test, or a test that returns success after unavailable/setup failure
does not establish runtime confinement. Strict host fixtures must require actual
payload execution, expected permitted/denied effects, applied controls and cleanup.
Do not change host security settings merely to make tests pass.

Require exact-head CI, independent review and actual native verification before
accepting migration. Document actual commands, environments, outcomes and
limitations. Use manual full-platform qualification where required by existing
policy. No release, version bump or host-privilege changes are implied.

## Full execution behavior parity

The acceptance baseline is the actual applicable behavior of the pinned
reference, including permission, approval, resource and process execution,
not merely the isolation backend. Match defaults, configuration semantics
and observable outcomes using the relevant source and compatible dependency
versions. Maintain the adapted implementation independently.

- Separate approval policy from isolation policy. Match untrusted,
  on-request, granular and never approval semantics, rules, scoped additional
  permissions and authorized escalation/retry. Never-ask is not full access.
- Match read-only, workspace-write, explicitly authorized full access and
  external-sandbox scenarios, writable roots, protected paths, filesystem
  and network policy, general shell/direct argv and interactive/background
  process sessions through one trusted effect boundary.
- Match reference timeouts, output buffering/truncation, yield/resume,
  session limits, cancellation and process-tree cleanup. Do not impose
  extra mandatory fixed command profiles, CPU/RAM/PID ceilings, systemd or
  cgroup prerequisites on the reference-compatible path solely because the
  previous implementation required them.
- Keep explicitly selected stricter resource and supervision controls as
  separate host-owned policy where applicable. Never silently remove required
  controls, weaken existing authorized policy, or fall back to unrestricted
  execution. Surface conflicts with mandatory security contracts for an explicit
  decision; a conflicting or unavailable scenario is not parity.
- Verify native host compatibility and helper selection, approval defaults,
  permission changes, allowed and denied effects, interactive and long-running
  commands, resource exhaustion, failure, cancellation and recovery on
  equivalent hosts. Classify every mismatch or missing observation; no
  source-only or compile-only parity claims.

The acceptance criteria remain normative. The source review below is partial;
implementation, dependency closure, source attribution and runtime verification
are not complete.

## Full execution parity

Match the applicable observable behavior of the pinned reference 1:1 across the complete execution path, not merely backend primitives. Adopt and adapt relevant source and compatible pinned dependency versions, then maintain independently.

- Separate approval policy from sandbox policy. Match untrusted, on-request, granular and never approval behavior, command rules, scoped permission requests, approved escalation and retry; never equate no approval prompts with unrestricted access.
- Match read-only, workspace-write, full-access and external-sandbox semantics, writable roots, protected paths, filesystem and network permissions, general shell/direct argv execution, interactive PTY, background sessions and cancellation. Preserve one trusted authorization boundary.
- Match resource and process semantics: configurable execution timeouts, output buffering/truncation, yield/resume, session limits, termination and cleanup. Do not impose extra mandatory fixed command profiles, CPU/RAM/PID ceilings, systemd or cgroup prerequisites on the parity path solely because the previous implementation used them. Preserve explicitly selected stricter controls where applicable. If an existing mandatory safety requirement conflicts with reference behavior, identify the conflict for maintainer resolution; do not silently weaken required controls or claim parity.
- Match native host selection, supported helper versions and platform prerequisites. Verify actual positive, denial, failure, cancellation, resource and recovery outcomes against the pinned reference on comparable native hosts. Any unverified or mismatched scenario remains open.
- Keep the existing backend until replacement acceptance; no automatic unrestricted fallback, host security changes or release. Complete the cohesive implementation in this draft.

## Pinned source review

The pinned technical reference is OpenAI Codex commit
[`68d847b07bcc38a7ca8cbf623f74bb0abefcf962`](https://github.com/openai/codex/tree/68d847b07bcc38a7ca8cbf623f74bb0abefcf962).
The review was limited to source and dependency inspection; no Codex runtime or
CLI is needed by Rejentt, and no Codex source has been copied into this change.
At this PR base, the existing single dispatcher selects the Linux backend and
returns the typed unavailable outcome on other operating systems; no native
macOS or Windows backend is present.

| Platform | Codex source inspected | Integration finding |
| --- | --- | --- |
| Linux | `codex-rs/sandboxing`, `codex-rs/linux-sandbox` | The manager transforms Codex permission and network types and launches a separate helper. The helper includes its own mounts, namespace setup, syscall policy, proxy stack and bundled Bubblewrap sealing. It is not a standalone library. Rejentt already has one Bubblewrap dispatcher with directory-handle mounts, fixed execution contracts, seccomp/Landlock, cgroup supervision and recovery; replacing it without matched runtime evidence would discard existing controls. |
| macOS | `codex-rs/sandboxing/src/seatbelt.rs` and the adjacent SBPL policies | Seatbelt policy generation consumes Codex filesystem/network policy types and managed-proxy state. Rejentt's current profiles and captured directory descriptors are a different authority contract. Copying only the `sandbox-exec` command adapter would not preserve path identity, network policy or Rejentt resource and lifecycle controls. |
| Windows | `codex-rs/mxc-sandbox`, `codex-rs/windows-sandbox-rs` | The source includes a large Windows helper library, setup/provisioning code, account and ACL management, service/elevated execution paths, process and network controls, and an MXC SDK dependency. It is not a self-contained restricted-token adapter. Its setup and host-side effects need a separate authority and lifecycle design before Product integration. |

The Codex repository is Apache-2.0. The pinned Windows dependency is
`mxc-sdk` from Microsoft MXC commit
[`d666552e8d88074f337ac522973341221f5f15cb`](https://github.com/microsoft/mxc/tree/d666552e8d88074f337ac522973341221f5f15cb),
whose `LICENSE.md` at that commit is MIT. Any future source adoption still
needs a complete transitive license and notice inventory, retained copyright
and modification notices, and any required corresponding-source packaging.
The inspected `codex-sandboxing` and `codex-linux-sandbox` manifests also depend
on multiple Codex-internal crates; the Windows source imports Codex process,
PTY, path and telemetry crates. Dependency closure and standalone packaging
have therefore not been established.

## Verification recorded

- REA statically inspected the host Bubblewrap executable and its ELF hardening
  and dependency metadata. REA reported that function-level inspection providers
  were unavailable, so this does not establish Bubblewrap runtime behavior or
  Rejentt sandbox confinement.
- A trusted Bubblewrap namespace preflight inside a transient, bounded systemd
  service failed while configuring isolated loopback with
  `RTM_NEWADDR: Operation not permitted`. No persistent Host security setting
  was changed. The transient services were collected and no service remained.
- No sandbox implementation or ignored real-host fixture was run as part of
  this source review. Exact-head Verify jobs do not enable
  `REJENTT_REAL_SANDBOX`, so their build and test results cannot be treated as
  host confinement evidence or a Codex behavior comparison.
- `docs/real-sandbox-fixtures.md` states that required CI does not provision
  Bubblewrap, a delegated cgroup v2 subtree or a user systemd manager. The
  manual `full_platforms` Verify workflow does not opt into those ignored host
  fixtures, so its platform jobs cannot substitute for real confinement tests.

The migration remains incomplete. The next implementation must adapt actual
source into the existing dispatcher, preserve Rejentt's authority and execution
contracts, close dependency and licensing obligations, and provide passing
native security-boundary and lifecycle evidence on Linux, macOS and Windows.
No unsupported-platform result, setup failure, skipped fixture, static source
inspection or compile-only result may satisfy those runtime acceptance gates.
