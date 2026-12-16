# Terminal interface design proposal

Status: proposed replacement presentation, not implemented. The composer appearance is the agreed design; the full-screen arrangement below is a candidate for review, not an assertion of approval or a description of the current executable. See [current TUI behavior and supported platforms](tui-spike.md) for actual capabilities.

## Screen structure

- Default: one conversation column, full available width. No startup logo, slogan, product banner, decorative header, permanent sidebar, or enclosing frame around the transcript. Working-directory information remains discoverable in existing commands or a compact contextual display if needed.
- Transcript occupies remaining rows; scrollback retains reading position until follow-tail is restored. User, assistant, authoritative activity, errors and results have distinct text roles, not merely different colors.
- An optional one-row activity and token-usage region precedes the composer; omit unavailable or idle information rather than filling it with simulated events.
- One persistent composer anchored at the bottom of the viewport, with its keyboard hints and context occupancy underneath. The main column expands when contextual content is absent.
- Additional task/agent detail may appear as transient inline content or an on-demand view; no permanent second column is required by this proposal. The final side-pane geometry and component visuals are outside the approved composer scope.
- Menus open centered in the visible viewport, not relative to the input box. Modal focus must not overwrite the draft or scroll anchor.

## Terminal-cell wireframes

The following are original static design fixtures, not terminal captures. All examples use fictional model names, synthetic text and illustrative metadata, not evidence of available modes, live usage or supported shortcuts. Trailing spaces are omitted in Markdown. The blank upper region in the first example represents available transcript space, not an instruction to reserve fixed blank rows.

### Empty chat, 80 columns × 24 rows

```text



















┌──────────────────────────────────────────────────────────────────────────────┐
│ ❯ █                                                                          │
│                                                                              │
└ Build ─────────────────────────────────────── example-model · Provider · Ask ┘
/ commands                                                           18% context
```

### Active chat, 80 columns × 24 rows

```text
❯ Analyze the project.

• The project separates its runtime and terminal interface.

  The existing application boundary remains unchanged.

  Next, verify the editor and its responsive layout.











◌ Working                                  Input 1.2K · Output 340 · Total 1.54K
┌──────────────────────────────────────────────────────────────────────────────┐
│ ❯ Check the configuration.█                                                  │
│                                                                              │
└ Build ─────────────────────────────────────── example-model · Provider · Ask ┘
/ commands                                                           18% context
```

### Compact chat, 36 columns × 12 rows

```text
❯ Check the configuration.

• Inspecting the project.




┌──────────────────────────────────┐
│ ❯ Review the next step.█         │
│                                  │
└ Build ────────────────────── Ask ┘
/model                   18% context
```

At compact widths, show the effective permission without overlap, and make the complete active route available via the existing model details or selection path before submission. If an identity cannot fit, do not display a clipped identifier as if it were complete. The compact presentation may move secondary labels to a detail row or view; do not hide required information to force a particular width.

## Composer

One thin square-corner border, using the terminal's background. The non-editable prompt glyph `❯` precedes the editable draft; continuation rows align with the text start. The caret is the actual editor caret. Grow with visual rows, bound height by the terminal and scroll internally when needed. On the bottom border, show work mode left and active model, provider, effective permission right; fill unused cells with the border. Beneath it show supported key hints left and occupied context percentage right. Do not duplicate context in the activity row.

Render only implemented modes and shortcuts. Missing route, unavailable usage, unknown permission and unknown context have explicit truthful states; no invented defaults. Preserve the runtime's existing authority and validation. A mode selection must not change permission or submit the draft. The editor must retain draft, cursor, focus and transcript anchor across a menu or model change.

## Component boundaries

| Surface | Responsibility |
| --- | --- |
| Layout | Allocate transcript, optional activity, bounded editor and hints using native terminal cells. |
| Transcript | Render real user/assistant and runtime events; preserve reading position, order and final text. |
| Composer | Project editor state and actual route, mode and permission. Emit existing typed input commands only. |
| Activity and usage | Project authoritative task status, input/output/total counters and context occupancy; no UI polling or invented usage. |
| Modal | Native centered overlay, search/navigation and reversible focus; existing action-specific authority. |
| Theme | Reuse one semantic theme and accessible non-color status labels. |

Use qualified OpenTUI Rust/native renderer primitives for the replacement only after build, ABI, native library distribution, Rust MSRV and platform compatibility are established. Existing Ratatui remains an operational baseline and rollback path; this proposal does not change its source, Cargo dependencies or packaging. Keep streaming, editor and permission contracts independent of renderer choice; do not create a competing task runtime, authorization path or session store. Headless commands and installed entry point behavior remain unchanged.

## Implementation and verification

1. Qualify the candidate renderer and record exact revisions, licensing, dependency and native platform evidence; retain the baseline if qualification fails.
2. Implement shell and editor using supported native primitives. Confirm the candidate full-screen layout before locking its visual design. The composer is the initial approved appearance.
3. Integrate the real transcript, activity, usage and menus incrementally; do not simulate production capabilities. Keep one shared editor and modal implementation per active renderer.
4. Compare streaming with the established reference behavior for partial text/markup, burst handling, wrap, scrolling, cancellation and final exact output. Compare opened menu placement and focus behavior with the centered-overlay reference. Other appearance is evaluated against Rejentt's own design, not a whole-screen copy.
5. Verify actual terminal captures at declared dimensions, empty and active drafts, multiline/paste, long identifiers, Thai/Unicode, resize, narrow heights, focus restoration and keyboard-only operation. Exercise existing installed Linux/macOS paths and supported Windows regression paths without claiming unsupported native capabilities.
6. Record exact-head CI, independent review, and real terminal evidence before replacing the existing renderer. Preserve rollback and never require a new runtime or unnecessary dependency merely to display the interface.

This is a design-only change. No feature or platform support claim follows from the wireframes.
