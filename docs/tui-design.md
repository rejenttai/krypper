# Terminal interface design proposal

Status: replacement presentation design, not implemented. The bordered composer and single-column arrangement below are the selected visual direction. Fine styling, responsive thresholds and optional interaction details remain candidates to validate with native terminal captures; this document does not describe the current executable. See [current TUI behavior and supported platforms](tui-spike.md) for actual capabilities.

## Screen structure

The main viewport uses one conversation column. Its horizontal bands, from top to bottom, are:

| Region | Placement and presentation |
| --- | --- |
| Workspace/context header | One compact row; current workspace path left, occupied context / actual context capacity right when both are known. No logo, slogan, welcome banner or product name banner. |
| Transcript | Remaining available rows; no surrounding border. User turns use a restrained contrasting background across the content width, prompt marker and aligned wrapped text; a real timestamp may sit at the right when space permits. |
| Assistant content | Unboxed text on the terminal canvas with readable paragraphs, headings, lists, inline emphasis, code and diffs. Use short separators only between appropriate content sections. Optional real message timestamp follows the same alignment. |
| Turn activity | Compact inline state or elapsed thinking duration only when authoritative runtime evidence exists; do not infer private reasoning, tool actions or timing from prose. |
| Reading position | Subtle scroll indicator along the right edge and a return-to-latest marker when history is not at the live tail, only where the qualified renderer supports them. Do not change the reading anchor when new events arrive. |
| Live status | Above the composer: actual current state and elapsed time left; input/output/total token usage right when available. Cancellation hint only when action is supported. Hide the idle activity row if it contains no useful information. |
| Composer | Bottom anchored; preserve the agreed thin square border, prompt/caret, mode label left and model/provider/permission right. |
| Footer | Supported keyboard hints left; occupied context percentage right, derived from the same context sample as the header. |

Use one consistent horizontal inset for the transcript and composer, with internal text alignment and compact vertical spacing. The submitted user-message band and editable composer are visually distinct. Theme colors are semantic and adapt to terminal capabilities; use a readable role marker when background contrast is unavailable. No permanent sidebar; additional agent/task details can be shown inline or on demand. Center opened menus in the visible viewport and preserve focus, draft and reading position.

The OS title bar, window controls, desktop wallpaper, and thin accent line in a desktop screenshot are not product TUI components and must not be imitated as terminal chrome. Do not copy source, assets, exact palette, or runtime behavior from a visual reference. Use independently composed native widgets.

## Terminal-cell wireframes

The following are original static design fixtures, not terminal captures. All examples use fictional model names, synthetic text and illustrative metadata, not evidence of available modes, live usage or supported shortcuts. Trailing spaces are omitted in Markdown. The blank upper region in the first example represents available transcript space, not an instruction to reserve fixed blank rows.

### Empty chat, 80 columns × 24 rows

```text
~/workspace                                                          9.5K / 500K


















┌──────────────────────────────────────────────────────────────────────────────┐
│ ❯ █                                                                          │
│                                                                              │
└ Build ─────────────────────────────────────── example-model · Provider · Ask ┘
/ commands                                                          1.9% context
```

### Active chat, 80 columns × 24 rows

```text
~/workspace                                                          9.5K / 500K

  ❯ Analyze the project.                                               8:19 AM

  ◇ Thought for 2s
  Project overview                                                     8:19 AM

  The runtime and terminal interface remain separate.

  Next steps
  • Verify the editor.
  • Check the responsive layout.






◌ Responding… 15s                             Input 9K · Output 500 · Total 9.5K
┌──────────────────────────────────────────────────────────────────────────────┐
│ ❯ █                                                                          │
│                                                                              │
└ Build ─────────────────────────────────────── example-model · Provider · Ask ┘
/ commands · cancel                                                 1.9% context
```

The plain-text fixture cannot encode background contrast or heading color. The user turn is a single softly tinted band, while the assistant text remains unboxed. Timestamps, elapsed time and token values are synthetic examples. The header numerator represents current occupied context, not accumulated usage; the equal illustrative turn total is incidental.

### Compact chat, 36 columns × 12 rows

```text
~/workspace              9.5K / 500K
❯ Check the configuration.
  Inspecting the project.



◌ Working
┌──────────────────────────────────┐
│ ❯ Review the next step.█         │
│                                  │
└ Build ────────────────────── Ask ┘
/model                  1.9% context
```

At compact widths, show the effective permission without overlap, and make the complete active route available via the existing model details or selection path before submission. If an identity cannot fit, do not display a clipped identifier as if it were complete. The compact presentation may move secondary labels to a detail row or view; do not hide required information to force a particular width.

## Composer

One thin square-corner border, using the terminal's background. The non-editable prompt glyph `❯` precedes the editable draft; continuation rows align with the text start. The caret is the actual editor caret. Grow with visual rows, bound height by the terminal and scroll internally when needed. On the bottom border, show work mode left and active model, provider, effective permission right; fill unused cells with the border. Beneath it show supported key hints left and occupied context percentage right. The header shows occupied context / capacity where known, and the footer shows the corresponding percentage; the activity row uses separately scoped turn usage. Do not duplicate the percentage in the activity row or compute it from cumulative usage.

Render only implemented modes and shortcuts. Missing route, unavailable usage, unknown permission and unknown context have explicit truthful states; no invented defaults. Preserve the runtime's existing authority and validation. A mode selection must not change permission or submit the draft. The editor must retain draft, cursor, focus and transcript anchor across a menu or model change.

## Component boundaries

| Surface | Responsibility |
| --- | --- |
| Layout | Allocate the compact workspace/context header, transcript, optional activity, bounded editor and hints using native terminal cells. |
| Transcript | Render contrasting user bands, unboxed assistant text, actual timestamps and runtime events; preserve reading position, order and final text. |
| Composer | Project editor state and actual route, mode and permission. Emit existing typed input commands only. |
| Activity and usage | Project authoritative task status, measured durations, scoped input/output/total counters and occupied context/capacity/percentage; no UI polling or invented usage. |
| Modal | Native centered overlay, search/navigation and reversible focus; existing action-specific authority. |
| Theme | Reuse one semantic theme and accessible non-color status labels. |

Use qualified OpenTUI Rust/native renderer primitives for the replacement only after build, ABI, native library distribution, Rust MSRV and platform compatibility are established. Existing Ratatui remains an operational baseline and rollback path; this proposal does not change its source, Cargo dependencies or packaging. Keep streaming, editor and permission contracts independent of renderer choice; do not create a competing task runtime, authorization path or session store. Headless commands and installed entry point behavior remain unchanged.

## Implementation and verification

1. Qualify the candidate renderer and record exact revisions, licensing, dependency and native platform evidence; retain the baseline if qualification fails.
2. Implement the selected single-column shell and agreed composer with supported native primitives. Verify the workspace/header, message bands, status region, border and footer in real terminal captures; tune cell spacing, contrast and narrow fallback against those captures.
3. Integrate the real transcript, activity, usage and menus incrementally; do not simulate production capabilities. Keep one shared editor and modal implementation per active renderer.
4. Compare streaming with the established reference behavior for partial text/markup, burst handling, wrap, scrolling, cancellation and final exact output. Compare opened menu placement and focus behavior with the centered-overlay reference. Other appearance is evaluated against Rejentt's own design, not a whole-screen copy.
5. Verify actual terminal captures at declared dimensions, empty and active drafts, multiline/paste, long identifiers and paths, Thai/Unicode, resize, narrow heights, timestamp omission, missing usage/context/timing, light/monochrome themes, reading-position indicator, focus restoration and keyboard-only operation. Exercise existing installed Linux/macOS paths and supported Windows regression paths without claiming unsupported native capabilities.
6. Record exact-head CI, independent review, and real terminal evidence before replacing the existing renderer. Preserve rollback and never require a new runtime or unnecessary dependency merely to display the interface.

This is a design-only change. No feature or platform support claim follows from the wireframes.
