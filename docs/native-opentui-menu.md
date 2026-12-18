# Native OpenTUI menu (experimental)

The standalone menu is isolated from streaming/runtime changes. The provider
integration adds configured catalog-linked profiles to the existing built-in
model groups and directory. The existing CLI host remains the connection
and route authority. Unconfigured catalog entries are never usable routes.
OpenCode service entries are excluded from the presentation.

The shared command palette, composer-anchored slash completion, searchable
grouped provider/model lists, nested settings, and native layout and selection
tests belong to the native menu. Unsupported follow-up modes remain disabled.

The provider integration extends this baseline with shared catalog-linked
profile setup, full destination review, and exact host-issued connection
binding. It uses the existing authorized profile store and rechecks the
connection at selection and submission. No secret entry, live verification,
or unsupported cloud authentication is claimed. No duplicate provider
registry, credential store, or runtime is introduced.

OpenTUI Rust 0.9.18 remains the only renderer for this experimental shell.
Exact-head CI, terminal evidence, provider integration and independent
review are required before delivery. No release or live access is claimed.
