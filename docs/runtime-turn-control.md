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
existing lifecycle validator. The legacy transport checkpoint retains its
1 MiB bound; private chat snapshots use individually bounded task records
and can exceed that aggregate size without pruning history.
A completed result and checkpoint write failure are separately reported.

The opt-in `run_chat_session_message_events` entrypoint borrows the retained
Core session instead of creating one per message. Legacy entrypoints are
unchanged. Model conversation replay, semantic model-generated titles,
in-flight
recovery, session listing, `/new`, `/resume`, provider binding integration,
and model-aware auto compaction remain integration work. A lifecycle checkpoint
is not full conversation context. The native UI must not advertise those
capabilities yet.

## Bounded context projection and session listing

The retained chat entrypoint now projects completed Core tasks into explicit
user / assistant / outcome exchanges for the existing provider decision path.
The canonical successful final reply is used, never a partial streaming
preview. The latest user message remains the actual task goal in Core. The
projection reads the exact selected built-in model's catalog context window
and output allowance when both exist, with a conservative byte budget and
an explicitly unknown fallback otherwise. It reserves most input capacity
for the existing decision prompt and tool observations. This is an estimate,
not exact provider token accounting.

When necessary it keeps the first exchange and newest contiguous suffix and
reports the number omitted from model input. No persisted history is removed.
Oversized protected exchanges use explicitly marked excerpts within the same
budget; complete source history remains unchanged. This is bounded history
projection, not semantic summary compaction: preservation of all
important middle-turn information, provider-native role messages, and
measured token-aware compaction still require integration.

The read-only session listing returns validated Thread IDs, first-message
titles and modification times for the selected workspace, newest first, and
reports skipped snapshots. The resume path still acquires its own exclusive
writer lock. The native Switch Session UI must consume this listing instead
of inventing another store. UI wiring and live-provider evidence remain
pending.

## Model-generated thread titles

The existing built-in provider adapters support a separate bounded, tool-free
metadata request through the Brain thread-title module. Only after the frontend accepts the initial `TurnStarted` event does the first
submission start one worker using its original selected provider/model. The
worker returns only an identity-correlated title suggestion; the owning host
polls it and persists the result in a private title sidecar for the same
Thread ID. Session listing and resume read that title, with the existing
first-message fallback if it is absent. Invalid, failed or late results
cannot replace an already generated title. No agent task or turn is created,
no tools are advertised, and the main stream does not wait for title output.

This is an opt-in host integration; the native menu still must retain and
poll the job and apply the result to the originating chat. A failed initial event delivery restores the prior private
chat state and never turns an unadmitted draft into model history. Retained
conversation input requires the original provider connection; a different or
unverifiable connection is refused before any model request. The private
connection binding is an opaque per-thread verifier, not a credential export.
Provider-specific structured-output support and live provider tests remain
outstanding. There is no
extra runtime dependency or hard-coded provider/model preference.

## Review corrections: retained-host recovery and replay budget

A retained read-only invocation that fails after admission finalizes only its
own incomplete Core task and turns, then saves the quiescent state. Already
terminal outcomes and recorded activity remain unchanged; no action is
replayed. Failure before admission does not mutate an existing unfinished
task. Recovery errors are distinguished from the original execution failure.

The first message is now checked against the estimated replay budget before
admission, including JSON encoding and reserve for a later reply. If a
provider returns a protected exchange that exceeds the budget, the full
history remains intact and the projector can continue with explicitly
incomplete excerpts. A current message that itself cannot fit is rejected.
This is a conservative recovery path, not semantic compaction. Focused
tests cover rejection, bounded replay and resuming after a failed admission.

A refused initial event now rolls back only the newly admitted, unexecuted
task in memory. It neither restores a checkpoint nor reopens workspace
descriptors for earlier tasks, and preserves the live history epoch. The
legacy 1 MiB transport checkpoint limit does not govern private chat
snapshots. Connection
continuity remains enforced, including model-specific router bindings.

## Admission-bound title requests

The first admitted message starts the optional title worker with a prepared
request from the actual resolved provider adapter. The worker does not reload
credentials or profiles, does not consume a task decision, and never writes
session files. Its result remains tied to the originating thread and first
task. A manual title stored by the owning host takes precedence over a late
automatic title. Dropping a title job fences its output; it does not guarantee
interruption of an already blocking HTTP request. The host retains the
first-message fallback if the request fails. Native UI polling and rename
commands still require integration.

## Private long-history snapshots

A private chat snapshot uses a versioned header with the expected task count
followed by one JSON record per task, written through the existing atomic
private-file replacement and session lock. Each encoded record is limited to
16 MiB, but the file has no aggregate 1 MiB cap. Legacy JSON checkpoints
still restore through the original size-limited API. Both formats use the same
lifecycle, identity and workspace checks; permissions and grants are never
restored. Truncated and trailing records are rejected. This still rewrites
the snapshot at quiescent boundaries and restores the session into memory;
append-only history, crash recovery during active work and semantic compaction
remain separate integration work.

## Semantic pre-turn compaction

When the retained host's conservative model-specific context projection would
omit or excerpt history, the already verified connection performs bounded,
tool-free summary requests using its existing protocol adapter. Historical
messages and previous summaries are data, never authority. A rolling summary
covers an exact prefix of completed exchanges; the recent contiguous suffix
and current user message remain intact when they fit. Oversized exchanges
are processed in UTF-8-safe fragments rather than silently truncated. The
private summary sidecar records the covered count and SHA-256 digest of the
exact prefix; stale or malformed caches are regenerated. The canonical Core
history remains unchanged and resume can reuse a matching summary. Automatic
summary failure uses the already validated, explicitly marked bounded projection
when it fits; omitted or excerpted entries are never reported as summarized.
Cancellation still stops the admitted turn. The per-attempt limit is 64 requests;
a prefix that cannot fit even before framing is rejected before any summary call.
Summary-cache persistence is best effort; it is not the authoritative history.

This is pre-turn local orchestration, not provider-native context compaction.
The pre-turn trigger uses conservative estimated input budgets, not measured total
request tokens. Exact token accounting, remote native compaction, UI status,
profile/stream integration and live model qualification remain outstanding. No new provider or dependency is introduced.

## Shared context management and active turns

The existing model-context contract owns the provider-neutral model budget,
semantic prefix projection and rolling-summary validation. The retained host
uses that same policy for completed conversation exchanges. The task turn
driver holds Harness active-context state and invokes the existing
ModelDecisionSource only for summary and decision requests. Before a
subsequent model decision, the model-facing view can summarize older evidence
and preserve a recent contiguous suffix. Original observations remain in the
Harness; summaries do not replace lifecycle state, tool permissions, or evidence
used by verification. Provider-reported prompt tokens, where available, inform
later decisions together with a conservative estimate of newly added evidence.
The known-window threshold is 90% of input capacity after reserving output;
unknown windows retain the explicit conservative estimate. No cumulative cost
or cached-token double counting is used. The existing correlated ContextCompacted
phase is emitted when compaction has actually generated a summary. On active
summary failure, the existing typed observation projection may continue only if
it fits the same allowance without dropping observation structure. It does not
emit a semantic-success phase or automatically retry summarization in that turn.

This is enabled for the experimental retained-chat route only. Other task modes
and automatic fallback retain their current behavior. Exact full-request token
counting, provider-native remote compaction, durable active-turn checkpointing,
renderer-specific progress handling and live provider qualification remain
separate acceptance gaps. No additional runtime, dependency or tool authority.

## Existing Harness ownership and headless hosts

The shared budget and semantic projection extend `src/contracts/model_context/semantic.rs`;
turn-local compaction state extends `src/harness/context/semantic.rs`. The
existing Brain adapter transports tool-free summary requests. The existing
session host and task runner validate the pinned connection and perform
pre-turn compaction only after admission. The headless submission API remains
`rejentt::cli::run_chat_session_message_events`; legacy TUI type names remain
compatibility exports. No separate runtime module, engine or dependency is
introduced. Token sampling does not depend on UI event subscription. Original
history and verified evidence stay in Core and Harness respectively. Existing
permissions and fallback authority are unchanged.

### Native isolated session follow-up

The optional native shell can stage one next request through the session-host
handoff. Enter or Tab during an active request queues it; Alt+Up restores it for
editing without overwriting a newer draft. Escape holds pending dispatch even
when the completed parent can no longer be cancelled. Only a correlated,
successful parent completion with intact delivery can dispatch on the same
selected route, using the ordinary host entry point. A spawned worker is not
admission: retain the text until a start is observed, hold confirmed rejects for
editing and label an unconfirmed start without automatically replaying it.
This does not enable steering or provider-native conversation memory.
