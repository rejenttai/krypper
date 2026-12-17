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

## Local chat lifetime and checkpoints

The host now has an opt-in `ChatSession` owner around the existing Core
`TaskSession`. The user-facing Thread ID is the existing Core session UUID.
There is no second public chat identifier or primary Task ID. The initial
pending Core task binds the workspace; the first accepted submission names
that task and supplies a bounded title derived from its first nonempty line.
Later submissions keep the Thread ID while using actual new Core tasks when
previous tasks are terminal. Task IDs and Turn IDs remain execution identities.
Do not reopen terminal Core tasks to simulate chat continuity.

The host can save and resume validated private lifecycle checkpoints by
Thread ID in the ordinary user's `sessions` directory. A nonblocking
per-session lock prevents two live writers. No expiration or automatic
deletion is added. Explicit workspace restoration rebinds later tasks to
the validated directory. Saving while a turn is running is rejected by the
existing codec; exceeding its 1 MiB limit is an error, not history pruning.
A completed result and checkpoint write failure are separately reported.

The opt-in `run_chat_session_message_events` entrypoint borrows the retained
Core session instead of creating one per message. Legacy entrypoints are
unchanged. Model conversation replay, semantic model-generated titles,
long-history persistence beyond the current checkpoint limit, in-flight
recovery, session listing, `/new`, `/resume`, provider binding integration,
and model-aware auto compaction remain integration work. A lifecycle checkpoint
is not full conversation context. The native UI must not advertise those
capabilities yet.
