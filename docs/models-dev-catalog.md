# Offline model catalog

Rejentt uses [models.dev](https://models.dev) as its central, cross-provider model metadata source. The vendored snapshot in `snapshots/models-dev/api.json` keeps only fields used by `ModelSpec`, with its MIT license and provenance in `snapshots/models-dev/metadata.json`. `sha256` records the raw source bytes used for the last generation (currently the original API response); `trusted_input_sha256` identifies the pinned raw input in `upstream-api.json.gz`; `snapshot_sha256` and `generator_version` identify the slim artifact. The checked-in fixture is rendered from immutable `upstream_revision`; CI verifies its raw hash and regenerates the runtime snapshot offline. `src/catalog_data.rs` parses the bundled snapshot once per process. Consumers can borrow the shared `embedded_model_index()` for exact catalog-provider/model lookup without copying or reparsing model records. The existing owned `models()` and trusted-selector `lookup(provider, id)` keep their behavior. This index does not read the refreshed user cache, assign a protocol, or claim support for any API route.

The central catalog distinguishes Workers AI (`cloudflare-workers-ai`) from Cloudflare AI Gateway (`cloudflare-ai-gateway`). `rejentt models --provider cloudflare` selects Workers AI records. `rejentt models --provider cloudflare-ai-gateway` selects AI Gateway records and Workers AI records, because the unified Gateway API can route both. The output retains the upstream provider ID. Keep Workers AI model IDs in their full `@cf/...` form; third-party models keep their `author/model` IDs. Pass either unchanged with the matching `--provider` to `rejentt task`. AI Gateway calls send `cf-aig-gateway-id` and use `CLOUDFLARE_AI_GATEWAY_ID` or the default gateway ID `default`.

This central snapshot is advisory metadata and may lag Cloudflare's live catalog. Check Cloudflare's [Workers AI model catalog](https://developers.cloudflare.com/workers-ai/models/) for current models and lifecycle details. The account-specific [Model Search API](https://developers.cloudflare.com/api/resources/ai/subresources/models/methods/list/) requires a Cloudflare account and an API token with Workers AI access; it is not used by the offline CLI. A catalog entry does not guarantee that a particular account can run that model.

Model specs are **advisory metadata**, not an allowlist. An unknown model is not rejected by catalog lookup. Existing provider selection, user configuration and model overrides remain authoritative. A model appearing here does not imply that Rejentt has credentials, an adapter or permission to call it.

To validate or rewrite the normalized artifact used by the runtime:

    cargo run --locked --example generate_model_catalog
    cargo run --locked --example generate_model_catalog -- --check

To refresh the snapshot, select and review an immutable upstream revision, prepare its API JSON, and pass the raw file to the generator:

    # After preparing /tmp/models-dev-api.json from the selected upstream revision:
    gzip -n -c /tmp/models-dev-api.json > snapshots/models-dev/upstream-api.json.gz
    cargo run --locked --example generate_model_catalog -- --from-upstream /tmp/models-dev-api.json
    cargo run --locked --example generate_model_catalog -- --check

The `--from-upstream` mode emits the runtime snapshot and updates `metadata.json` with the SHA-256 of the supplied upstream bytes, generated snapshot hash, generator version, and provider/model counts. Provider count covers providers represented by models in the slim artifact. It does not fetch data itself. For an upstream refresh, replace the compressed fixture, generate the snapshot, set `upstream_revision` to the selected commit, update `retrieved_at`, preserve the upstream license notice, and review the generated diff. When input bytes change, generation clears the old revision pin so a stale revision cannot be retained accidentally. Increment the generator version when normalization rules or the record schema change. `--check-upstream <path>` verifies the pinned raw input hash, regenerates the slim snapshot, validates metadata consistency, and checks parity with the Rust runtime reader. `--check` verifies the embedded artifact hash, generator version, counts, and runtime parity. Writes use staged temporary files, synced contents, rename replacement, and post-write consistency checks. Display strings have terminal control characters removed; identifiers containing them are rejected.

Do not add implicit network syncing to normal Rejentt execution.

The catalog is not a provider allowlist. The CLI and provider router continue to accept caller-supplied model IDs that are absent from this snapshot.

## Explicit source adapters and cache

The Rust library exposes a catalog_sources module for callers that explicitly
refresh or import catalog data. ModelsDevSource normalizes the cross-provider
source; CloudflareWorkersAiSource adds Cloudflare-specific task, capability,
and deprecation metadata while preserving full @cf/... model IDs. Optional
prices are represented as USD per million input or output tokens. Missing
prices and features remain unknown.

Each contribution records its fixed source URL, adapter schema version, raw
SHA-256, retrieval time, license, and license URL. Models.dev records retain
the upstream MIT attribution. Cloudflare Workers AI records retain the
Cloudflare docs CC BY 4.0 attribution. Cloudflare's feed is not a versioned API;
unknown feed fields are ignored, while a changed required shape fails the
refresh and leaves the last-known-good cache in place. Provider metadata is
descriptive only: it cannot supply request endpoints, credentials, or routing
authority.

The explicit refresh_catalog and import_catalog_payload APIs validate source
size, HTTPS-only fixed URLs, bounded request time, record identity, schema
version, and checksums before replacing a cache file atomically. A failed
refresh returns the previous verified snapshot, including when it is stale;
callers can inspect the typed failure and age. Invalid imports do not replace
a valid cache. read_catalog_cache rejects noncanonical, corrupt, or unsupported
cache files. The cache is advisory data and is not consulted by
catalog_data::models(), task setup, or ordinary CLI execution. P9 owns the
future CLI presentation of explicit refresh and cache status.

The HTTP transport sends unauthenticated GET requests only to the adapters'
fixed HTTPS URLs, follows no redirects, and has no API-key or custom-header
surface. Tests inject a local transport fixture; routine tests do not contact
either upstream service.

## Catalog-selected custom connections

`rejentt providers` lists available catalog identities without connecting.
`rejentt models --provider ID` accepts an exact catalog provider ID as well as
existing built-in selectors. On Unix, `rejentt setup --add-profile ID` starts
from a catalog-only entry and asks for a new profile ID. Reviewed initial Chat Completions defaults cover Alibaba (Singapore and
Beijing), Baseten, Cerebras, Cohere, DeepInfra, DigitalOcean, Fireworks AI,
Meta, MiniMax, Moonshot AI, Together AI, Venice, Vercel AI Gateway and the
Z.AI Coding Plan route. Regional or workspace-specific endpoints may require
the existing manual profile flow; choose credentials for the exact approved
destination. Other catalog entries require a user-selected supported protocol
and endpoint. OpenCode Console, Zen and Go are excluded from the connection
directory and guided setup; the source catalog remains unchanged.
Azure, Bedrock and Vertex can use explicitly entered
resource, region or project Chat Completions URLs with respectively an API
key, Bedrock API key or current OAuth access token. Automatic Entra/ADC
refresh, AWS SigV4 and native Converse are not implemented by this flow.
BytePlus/Volcengine video, Deepgram transcription and TypeSafe AI System One
require specialist adapters; guided chat setup rejects those routes rather
than presenting them as supported. The upstream snapshot remains unchanged;
an advisory catalog row is not a connection. The original `--add-profile`
flow remains available.

The existing confirmation, endpoint validation, credential reference and
profile store still apply. Setup neither reads a key from the catalog nor
probes the provider. Select a model by exact ID using the saved profile and
configure its dedicated environment credential as prompted. These connections
use the existing generic adapter and remain final-response-only; tool and
streaming compatibility, cloud identity and subscription authentication need
separate evidence. No catalog entry confers runtime authority.

Connection references: [OpenCode provider configuration](https://opencode.ai/docs/providers/),
[Cerebras](https://inference-docs.cerebras.ai/api-reference/chat-completions),
[Fireworks](https://docs.fireworks.ai/api-reference/post-chatcompletions),
[Together](https://docs.together.ai/reference/chat-completions), and
[Moonshot](https://github.com/MoonshotAI/kimi-code/blob/main/docs/en/configuration/providers.md).

Additional route references: [Azure v1 authentication](https://learn.microsoft.com/en-us/azure/foundry/openai/how-to/model-router-apis),
[Bedrock Chat Completions](https://docs.aws.amazon.com/bedrock/latest/userguide/inference-chat-completions.html),
[Vertex OpenAI compatibility](https://docs.cloud.google.com/gemini/platform/models/start/openai).

Catalog setup keeps the strict version-1 profile file and its existing
16-profile and 64 KiB limits. A display label such as `Catalog v1: ID` alone
never links a manual profile. The private, adjacent
`provider-profiles.catalog-links-v1.json` contains only fingerprints of
confirmed profile bindings and opaque generations for new connections.
Changing the endpoint, protocol, label, credential
reference or ID invalidates the association; disabling and re-enabling the
same binding retains it. Older readers can still use the original profile file.
Missing or unreadable links leave manual selection available, but do not admit
a native catalog route. You can still disable profiles. If the links file is
damaged, restore its matching private backup before saving changes, or move it aside with setup stopped and
use fresh IDs to reconnect. Reset removes the links along with the profiles.

The native picker and submission path reject catalog-linked models explicitly
marked deprecated, without tool calling, or without text input or output.
Unknown attributes are not verification. The task uses the admitted profile
and credential snapshot, not another destination read later under the same ID.
An active native route is bound to the confirmed connection when selected.
If that connection changes, reselect the model before sending another turn.
Refreshing a key on the same connection does not require reselection. An
explicit environment key takes precedence over the saved store; a keyless
route does not need access to that store.
For Azure native connections, setup optionally maps one exact catalog
model to the resource's deployment name as entered. The picker uses the
catalog model's capabilities; the authorized request sends the deployment name.
The exact pair is reviewed with the endpoint before saving. Leaving it empty
retains catalog-name behavior. A changed mapping invalidates an open selection;
standalone CLI requests still accept the wire name explicitly. Deployment
discovery and cloud-management permissions are not used.
For Vertex Chat Completions, a Gemini catalog ID such as `gemini-3.5-flash`
remains unchanged in the picker and becomes `google/gemini-3.5-flash` on the
wire. This mapping does not apply to other connections.

### Native terminal connection browser (experimental OpenTUI host)

In the opt-in runtime-chat pilot, `/connect` opens a searchable offline
provider directory; `/models` (or `/model`) opens configured built-in and
catalog-linked profile model choices. The exact profile ID, model ID and host-issued connection binding are
preserved through selection into the normal task host. The picker rechecks
that binding before accepting a selection; changed connections require
reopening the picker and selecting the model again. Standard preset and
cloud onboarding derives the profile ID internally; a cloud destination and
explicit endpoint confirmation are still required where applicable. Existing
profiles or credentials are not overwritten. Credentials are configured
outside the pilot; the menu does not collect secrets. Configuration is not
live verification. Legacy manually created profiles without a catalog link
remain CLI-selectable and are not inferred into the picker.
