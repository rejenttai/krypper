# Rejentt — Repository and code review guidance

Consult [DEVELOPMENT.md](DEVELOPMENT.md), [CONTRIBUTING.md](CONTRIBUTING.md), and relevant technical contracts. Review current behavior rather than assuming proposed features are implemented.

## Shared RejenttAI standards

This repository opts in to dynamic adoption of the shared [contributor principles](https://github.com/rejenttai/.github/blob/main/AGENTS.md), [repository standard](https://github.com/rejenttai/.github/blob/main/policies/REPOSITORY_STANDARD.md), and [delivery standard](https://github.com/rejenttai/.github/blob/main/policies/DELIVERY_STANDARD.md) from the trusted `rejenttai/.github` `main` branch under the central repository standard. This mode requires central authorization of dynamic adoption before this change is accepted. Before starting each work item, resolve central `main` to a full commit SHA and read all three documents and applicable references at that same SHA. Record the loaded policy SHA in existing authorized task or delivery evidence. Before pushing, publishing or accepting delivery, resolve central `main` again and reconcile any new snapshot with the work and evidence. If required guidance is unavailable or a material conflict remains, report the affected work as blocked and escalate; do not guess or silently use stale policy. Preserve stronger local safety and access requirements and existing delivery controls. Future reviewed central revisions of these three documents need no local reference-update PR. Governance automation adoption remains separately pinned; this declaration grants no permissions and adds no CI or approval gate.

Use descriptive public-safe branch names and inspect outgoing commits, PR metadata and verification outputs before publication. Keep private work identifiers, internal repository references and restricted evidence out of public artifacts; retain internal mappings only in authorized private systems. Follow the shared delivery standard for handling accidental disclosures.

## Code review guidelines

Apply to changed source, runtime, interfaces, tests, dependencies, documentation, build configuration and release artifacts.

### Shared review standard

- Prioritize consequential, introduced, actionable defects. Inspect affected callers, contracts, tests and surrounding context. Report a concrete failure scenario, location, violated contract and impact; suggest a focused correction.
- Use P0 for critical widespread harm, P1 for high-impact defects, P2 for material but limited defects, and P3 for minor actionable defects. Prioritize P0/P1; report lower priorities only when useful and supported. Avoid cosmetic preferences, duplicates, speculation and unrelated pre-existing issues.
- Distinguish missing or unknown evidence from demonstrated failure or success. Do not claim tests ran unless observed; do not treat review completion as approval, proof of correctness or permission to merge.
- Respect documented, authorized exceptions. Review guidance does not create new merge gates, approvals, execution permissions or scheduling rules. Existing authorization, required CI and repository protections remain authoritative.
- Protect credentials, user data and non-public material in findings. Owner-authorized agents and review services may access material within their granted scope for their assigned work; do not publish restricted information or transfer it to unauthorized destinations. Public product code, technical documentation and permitted technical provenance may be published normally.
- Preserve applicable third-party licenses and required attribution.

### Product-specific review rules

- **Correctness and reliability:** Flag introduced bugs, regressions, invalid state transitions, races, resource leaks and incorrect error handling. Check cancellation, interruption, retries, recovery and partial failures where affected; never silently convert failed or unknown outcomes to success.
- **Architecture:** Preserve Core, Brain, Harness, Tools and interface responsibilities, provider-independent contracts and existing state ownership. Flag competing runtimes, duplicate implementations, circular dependencies and alternative permission authorities. Extend suitable existing components rather than creating parallel ones.
- **Security:** Flag authorization bypass, privilege escalation, workspace escapes, unsafe paths, sandbox weaknesses, unapproved effects, sensitive logging, credential exposure and unintended transfers. Enforce authority locally at effect boundaries; models, skills, plugins, hooks and untrusted inputs must not elevate it. Fail closed where required controls cannot be established. Distinguish explicitly authorized, documented Full Access from a sandbox escape; flag bypasses of its required confirmation or scope.
- **Platform compatibility:** Review Linux, macOS and Windows against their actual current contracts. Preserve typed unavailable outcomes where support is absent; flag unconfined fallbacks. Compilation alone is not runtime verification. Require relevant evidence for changed platform-support claims.
- **Maintainability:** Flag oversized or complex files when mixed responsibilities, coupling or navigation materially harms maintainability. Prefer cohesive modules, focused functions, clear ownership, narrow interfaces and meaningful comments. Avoid duplicate logic, speculative abstractions and unrelated refactoring. Preserve compatibility facades where needed; no arbitrary line-count limits.
- **Verification:** Flag missing or weakened tests for consequential changes, including relevant normal, denial, failure, cancellation, recovery and regression paths. Separate offline fixtures, mocks, host-level sandbox tests, live providers and platform evidence. Skipped, ignored, stale, unrelated and unexecuted checks are not passes. Required CI and independent review must apply to the relevant PR head.
- **Version and release integrity:** Flag unintended inconsistencies among Cargo manifests, lockfiles, package metadata, CLI version output, changelogs and release artifacts. Check dependency compatibility, security, licensing and reproducibility; preserve the declared MSRV. Do not require a version bump on every PR absent existing policy.
- **Documentation:** Flag material mismatches with implemented behavior and unsupported claims of readiness, safety, compatibility or completeness. Distinguish implemented, experimental, unavailable and proposed capabilities.

Review changes proportionately to risk; do not expand the PR scope or expose non-public material in public artifacts.

### Deep, evidence-based review procedure

- Establish the exact base/head and scope. Inspect the whole diff and trace affected callers, state transitions, dependencies, contracts and relevant unchanged code; review all material paths, not just changed lines or failing CI. Apply depth proportionately to risk.
- For consequential changes, explicitly consider normal and boundary inputs, invalid/untrusted inputs, authorization denials, partial failures, retries, cancellation, concurrent operations, resource lifetime and upgrade/recovery paths as applicable. Check cross-platform and downstream compatibility; seek counterexamples to assumptions.
- Challenge test quality: check that fixtures actually reach the intended branch, assertions fail if the protection is removed, and mocks do not conceal real integration failures. Identify missing regression coverage. Verify claims against the exact revision; record material untested paths or unavailable evidence without inventing results.
- Examine performance and maintainability where a concrete regression or future failure mechanism is supported. Do not impose arbitrary resource limits or prefer smaller code at the expense of useful behavior.
- Report each distinct introduced, actionable finding, including substantiated P2/P3 defects, with severity, confidence/uncertainty, precise changed-line location when possible, causal mechanism, trigger, impact, focused remediation and regression test. Avoid duplicate comments, style-only noise and hypothetical defects without a credible path. Separate confirmed defects from questions and limitations; do not imply a clean review proves correctness.
- Review independently of the implementing agent's summary. In review-only tasks do not modify code, change permissions, merge or deploy. Use existing authorized checks and tools; no new approval or merge gate is created. If the review interface supports a summary, state the reviewed revision, material scope and verification limits; otherwise use its native finding format.

### Additional Product review focus

- Follow the affected runtime path from CLI/TUI/App Server input through Core, Brain, Harness, Tools and actual effect boundaries. Check provider/streaming events, session/checkpoint compatibility, cancellation, backpressure and typed error propagation when relevant.
- For migrations, inspect actual old and new storage/credential/permission contracts, conflict handling, concurrent upgrade and rollback/retry behavior. Check sandbox runner identity, lease/recovery records and fail-closed controls; never accept weakened validation or data loss as a rebranding fix.
- Verify build/installer/release references, MSRV and relevant native platform behavior; preserve existing support limitations and license obligations.
