# Native sandbox backend migration

Status: proposed; not an implementation or platform-support claim.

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

This document records acceptance criteria for the draft only; implementation,
source attribution inventory and verification are not yet complete.
