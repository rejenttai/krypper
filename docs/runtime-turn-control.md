# Runtime turn control (experimental contract)

This change introduces a bounded, in-process follow-up mailbox in the existing
renderer-neutral frontend boundary. It is not another agent runtime.

The host owns the receiver and supplies the actual session, task and turn
identity. A frontend can submit, edit or remove pending messages. Admission
returns an identifier, not a claim that a provider applied the instruction.
Steering is consumed only by a host at an explicit decision boundary; queued
messages remain separate and are returned to the host when it closes the
mailbox. No queue entry starts a task by itself. Pending inputs are ephemeral,
bounded and never serialized to task history or checkpoints by the mailbox.

## Integration acceptance (not implemented by this foundation)

- Wire the receiver to the existing task execution loop and reject unsupported
  modes. Consume steering before the next model decision, acknowledge actual
  delivery, and report unapplied input if the turn finishes first.
- Preserve the same authorized session, provider connection binding, workspace,
  action budget and permission gate. Never turn late steering into a new task
  or dispatch stale queued input against a changed route.
- Queue follow-ups in order; admit the next turn only after the host confirms
  the preceding result and validates the route. Hold input on failure, pause,
  cancellation, incomplete delivery or lost connection. Explicitly reconcile
  retained messages before retrying.
- Integrate the existing native streaming and menu branches (#1012 and #1014)
  using one authoritative owner. Remove the temporary frontend-only queue
  when host ownership is ready. Persist only the interaction preference through
  the existing settings boundary; do not persist private message content.
- Add correlated metadata-only receipts/events and integration tests for
  cancellation races, stale identities, provider errors, backpressure and
  same-session context. Do not negotiate or advertise a live capability until
  its consumer is wired and verified.

No new dependency, provider, permission, renderer, storage format or release
is introduced.
