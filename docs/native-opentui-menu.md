# Native OpenTUI menu (experimental)

Parts of Rejentt’s terminal UI are inspired by [OpenCode](https://github.com/anomalyco/opencode).

This menu is isolated from provider expansion and the streaming/runtime changes.
The standalone host uses the configured built-in model groups and provider
directory already present on main. The existing CLI remains the authority for
connection setup; catalog-only entries are descriptive, never usable routes.
OpenCode service entries are excluded from the presentation.

The shared command palette, composer-anchored slash completion, searchable
grouped provider/model lists, nested settings, and native layout and selection
tests belong here. Exact model selection is rechecked against the host's
configured built-in routes. Unsupported follow-up modes remain disabled.

The original stacked implementation with catalog-linked profile setup and
connection-binding selection is preserved at the prior menu revision. That
integration must be reconciled after the provider API is available on main.
No duplicate provider registry, credential store, or runtime is introduced.

OpenTUI Rust 0.9.18 remains the only renderer for this experimental shell.
Exact-head CI, terminal evidence, provider integration and independent
review are required before delivery. No release or live access is claimed.

Search prompts identify the active menu without a duplicated title. Highlighting
a row shows one short blue explanation beside its name, with no repeated
explanation below the list. Hidden descriptions still match searches.
Setting values and required permission disclosures are not explanations. Only selection applies a change. Back returns to the previous list, query and highlight.
Committed modes, permissions and reasoning choices are marked separately from
the highlight; configured model metadata is catalog information, not live
verification. Workspace permissions and provider capabilities remain owned by
the existing Runtime/host. The Full Access disclosure is shown only when Full
Access is highlighted and must fit before that choice can be applied.
