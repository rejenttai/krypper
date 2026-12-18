# Security Policy

This is Rejentt's product-specific security policy and security review
baseline. It complements the shared RejenttAI contributor, repository and
delivery standards adopted in [AGENTS.md](AGENTS.md#shared-rejenttai-standards).
Follow that adoption procedure when developing or reviewing changes. The
central standards remain authoritative; preserve stronger local safety
requirements and escalate material conflicts to the authorized maintainer.

This document states requirements, not certification or proof that every
control is implemented. Check current behavior and platform limitations in
[DEVELOPMENT.md](DEVELOPMENT.md) and the relevant product contracts.

## Reporting a vulnerability

Report suspected vulnerabilities privately. Do not open a public issue,
pull request or review comment that reveals an exploitable problem, secrets
or private reproduction material.

Use [GitHub private vulnerability reporting](https://github.com/rejenttai/rejentt/security/advisories/new)
(the repository's Security tab, then Report a vulnerability). If the private
reporting option is unavailable, request a secure reporting channel from
the maintainers without disclosing the vulnerability publicly.

Include the affected version or commit, environment, affected boundary,
observed and expected behavior, impact and minimal safe reproduction.
Redact credentials and personal data; use synthetic evidence where possible.
Do not access other users' data or systems without authorization.

Maintainers acknowledge reports, assess severity and affected versions,
coordinate remediation, verify the fix and agree on disclosure timing with
the reporter. Allow reasonable time for remediation before publishing
details. Do not publish secrets, private data or unnecessary exploit details
even after disclosure. For suspected exposure, contain the affected access,
revoke or rotate affected credentials, assess scope and retain sanitized
evidence through authorized channels. No fixed response or fix SLA is promised.

## Supported versions

Rejentt has no maintained stable release line yet. Security fixes are made
on the `main` branch only. Development snapshots and pre-releases are
experimental and are not separately maintained or promised backports.
Users should move to a reviewed revision containing the applicable fix.
A merge alone is not a release, deployment or security certification.

## Product security requirements

Apply these requirements to the affected path, including source, interfaces,
configuration, tests, dependencies, CI and release artifacts.

| Area | Required behavior and review focus |
| --- | --- |
| Authority and agent permissions | Enforce least privilege through the existing host/runtime authority at the actual effect boundary. Validate identity, scope, task/turn binding, current permission policy and required approval; reject stale, replayed or broadened authority. Model output, frontend state and descriptive tool metadata cannot grant permissions. Preserve explicitly authorized execution modes and their actual contracts. |
| Untrusted input and prompt injection | Treat repository content, retrieved documents, provider output, tool results, MCP messages, skills, plugins and hooks as untrusted inputs, not authority. Validate structured requests and prevent instructions in data from bypassing permissions, changing trusted policy, exposing secrets or triggering unauthorized effects. Apply controls outside the model; do not claim complete prompt-injection prevention. |
| Workspace and filesystem | Enforce authorized workspace boundaries for confined operations. Review traversal, symlinks, path aliases, file identity, races, unsafe file types, atomic writes and unintended reads or mutations. |
| Processes and sandbox | Preserve validated command/argument, environment, filesystem, network and resource boundaries for the selected execution mode. Fail closed when required confinement or supervision is unavailable. Check child cleanup, cancellation and recovery. Explicitly authorized Full Access is not sandboxed; do not misrepresent it or bypass its required confirmation and scope. |
| Credentials, privacy and network | Keep API keys, tokens, private prompts and user data within authorized storage and destinations. Validate provider endpoints, transport, redirects and headers as applicable; prevent unintended egress or credential forwarding. Check logs, errors, streaming events, telemetry, history, checkpoints, tests and artifacts for unintended exposure. |
| Extensions and integrations | Validate host registration, capability grants, schemas, approvals, transport messages and subprocess lifecycle for tools, MCP, extensions and other integrations. Do not let external content install handlers or broaden authority. |
| Sessions, frontends and state | Preserve authoritative runtime ownership and identity across CLI, TUI and App Server boundaries. Check cross-session isolation, stale events or approvals, cancellation, persistence, migration, resume and recovery; prevent unintended effect replay or data disclosure. |
| Supply chain and delivery | Review dependency origin, locked versions, advisories, licenses, build scripts, vendored changes, CI action pins, workflow permissions, untrusted CI inputs and release artifact provenance/integrity. Do not weaken existing checks or hide advisories; document any authorized exception and its rationale. |

Requirements apply to implemented capabilities and relevant changes to
proposed capabilities; they do not authorize new features, permissions or
execution modes. Unsupported controls must remain explicitly unavailable
rather than falling back to an unconfined operation.

Relevant technical contracts:

- [Process execution safety](docs/process-execution-safety.md) and
  [offline Cargo profile](docs/offline-cargo-profile.md).
- [Extension and MCP safety](docs/extension-bridge-safety.md).
- [Provider architecture](docs/provider-architecture-contract.md).
- [Headless frontend boundary](docs/headless-frontend-boundary.md) and
  [runtime turn control](docs/runtime-turn-control.md).
- [Real sandbox fixtures](docs/real-sandbox-fixtures.md).

## Security review standard

Human and automated reviewers must apply this policy together with
[AGENTS.md](AGENTS.md#code-review-guidelines) and the adopted central
delivery standard. Review the exact base/head and trace changed behavior
through affected callers and actual authorization/effect boundaries.
Consider abuse cases, denial paths, invalid input, cancellation, races,
recovery and regressions proportionately to risk.

Report introduced, actionable security defects using the existing P0–P3
severity scale (P0 critical widespread harm, P1 high impact, P2 material
limited impact, P3 minor actionable). Base severity on demonstrated or
credible impact, exploit prerequisites, exposure and affected scope, not
the presence of a keyword or scanner result alone. Include the affected
location, violated contract, causal scenario, impact, focused remediation
and relevant regression coverage. Distinguish confirmed findings from
uncertainty and missing evidence. Escalate pre-existing suspected
vulnerabilities privately rather than attributing them to an unrelated PR.

Use an authorized private channel for sensitive findings; public reviews
may state that confidential security concerns need maintainer resolution
without revealing exploit details or restricted evidence.

For consequential security changes, inspect relevant positive and negative
tests and confirm the protection is exercised at its real boundary.
Distinguish mocks and offline fixtures from live provider, native platform
and host-level sandbox evidence. Record the reviewed revision, checks
actually observed, material coverage gaps and residual risk. Use existing
delivery evidence statuses; unavailable, skipped or unexecuted checks are
not passes. A clean scan or review is not proof of security.

Resolve material findings or obtain documented, authorized risk acceptance
where permitted under the existing delivery standard. Never bypass enforced
checks, access boundaries or branch protection. This policy adds no new
merge gate, reviewer service, approval authority or governance automation.

## Existing security verification

Use the existing repository controls and inspect their actual results for
the applicable revision:

- [Audit workflow](.github/workflows/audit.yml) and [cargo-deny policy](deny.toml)
  for Rust advisories, dependency sources and licenses.
- [CodeQL workflow](.github/workflows/codeql.yml) for configured static
  analysis.
- [Dependabot configuration](.github/dependabot.yml) for scheduled Cargo and
  GitHub Actions dependency updates.
- Relevant verification workflows and regression tests described in
  [CONTRIBUTING.md](CONTRIBUTING.md) and [DEVELOPMENT.md](DEVELOPMENT.md).

Workflow definitions alone do not establish successful execution, enabled
repository settings, complete coverage or the absence of vulnerabilities.
