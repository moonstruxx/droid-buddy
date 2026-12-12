# Design: graph-view-aspect-and-zoom

## Context

The graph view is: model (`src/graph.rs`) → positions (`src/layout.rs`) → camera fit
(`App::fit_graph_camera` called with `App::refit_viewport()`, `src/app.rs:3278`) → paint
(`src/gui/graph.rs`). The pane rect reaches that chain only at the last step
(`live_graph_viewport`, `app.rs:3219-3231`). Two consequences, both observed in code:

- The seed never sees the pane, so its shape is a constant of the patch, not of the screen.
- A camera can already be fitted to an arbitrary **world rect** — the minimap region zoom
  does exactly that (`app.rs:1025-1030`) — but nothing derives such a rect from the node
  selection.

The exploration `droid_tui-ylc` (dispatched 2026-12-12T13:07Z) is measuring the same two
complaints from a live run. Its write-up (`openspec/explorations/graph-view-layout-and-zoom.md`)
was still outstanding when this plan was re-annotated, so this design is written from code and
does not depend on it; where the exploration later lands differently (a measured aspect target,
a different decision point), `tasks.md` task 1.1 is the one place to reconcile, and the
design's decisions D1-D3 are the part that would then need re-litigating.

**Reconciliation, 2026-12-12 (task 1.1).** `openspec/explorations/` holds one file,
`patch-diff-viewer.md`; the graph-view exploration has not produced a write-up yet. Nothing in
this design is therefore quoted from a measurement, and three assumptions stand in its place:
no aspect target was measured on a live pane (the band in D2 is a constant that task 1.4 has to
fix against the fixtures); the sections row target derivation is still open and gets decided in
1.3 against the 510-lane numbers rather than from an observation; and the complaint itself was
taken verbatim from the user on 2026-12-12 and confirmed against the code, not reproduced in a
run. If the exploration later contradicts D1-D3, this paragraph is where the correction starts.

## Decisions

### D1 — The pane aspect enters the solver as an explicit parameter, fetched once

`solve`/`solve_sections` (`layout.rs:339`, `:361`) gain an aspect input (pane width : height,
or `None` when no pane is laid out). The caller fetches it from `live_graph_viewport()` —
the already-documented single source (`app.rs:3219-3223`) — and passes it down; the solver
does not read app state and does not grow a terminal/gui dependency (the module stays pure,
`layout.rs:21-22`).

- `None` (headless, tests, no pane) keeps today's behaviour exactly, with
  `SECTIONS_ROW_TARGET_W` as the wrap target. That keeps the existing snapshot baseline
  meaningful and makes the new behaviour opt-in by geometry, not by a feature flag.
- **Alternative rejected:** reading the pane rect inside `layout.rs`. It would break the pure
  module boundary that makes the solver testable without rendering, and would duplicate the
  ADR 35 single source.

### D2 — Axis and wrapping follow the pane, with a measured target instead of a constant

When the aspect is known:

- **Column seed** (`seed_positions`): a layer whose stacked nodes exceed the height the pane
  can show at the current fit scale wraps into further columns, so the world bounding box's
  aspect stays within a band around the pane aspect (target: same order of magnitude, not
  exact — see D3). The layer ordering from the barycenter sweeps is preserved; wrapping adds
  columns in layer order, so the left→right reading of topological depth survives.
- **Sections seed**: `SECTIONS_ROW_TARGET_W` becomes a *derived* row target
  (`lane heights summed → row width for the given aspect`) with `4000.0` as the `None`
  fallback. The measured justification for the constant (`layout.rs:275-281`: 510 lanes →
  2732 × 2500) becomes the regression fixture for the derived value: at the aspect of that
  measurement the derived target must reproduce the same wrap count.
- The tolerance band is a recorded constant with its consumer named (the wrap decision in the
  seed), because a solver that chases the pane aspect exactly will oscillate between wrap
  counts as the pane resizes.

### D3 — The fit stays a fit; no re-solve on resize

The camera fit (`fit_graph_camera`) continues to frame the solved world box. This change does
**not** re-solve on every pane resize: the aspect is consumed at solve time (`a`, preview
rebuilds, patch load, `h` mode change), and a resize alone keeps the existing arrangement
until the next arrangement action. Anything else would re-solve during drag-resizes and fight
the frozen-position contract ("Re-solve triggers are exactly two", `layout.rs:5-6`).

- Consequence recorded honestly: after a pane resize the old arrangement may no longer match
  the new aspect. That is acceptable and consistent with today's behaviour; if it proves
  annoying the fix is a debounced rebuild as its own change.

### D4 — Zoom to selection reuses the existing world-rect camera fit

The action computes the selection's world bounding box from the nodes' world sizes
(`layout::node_world_sizes`) plus a margin, clamps the span to the minimum the minimap marquee
already enforces (`gui/graph.rs`: `MARQUEE_MIN_DRAG` and the region-fit clamp), and calls the
same camera-fit helper the minimap region zoom calls. No new camera model, no animation, no
second "fit to rect" implementation (DRY: one source of truth for "frame this world rect").

- **The set has to reach the app first.** The surface already retains the committed marquee
  selection between frames (`next_selection`, `gui/graph.rs:486`), but `commit_window_marquee`
  (`handler.rs:3161`) keeps only the first enclosed node as `selected_circuit`; the rest is
  discarded when the frame is dropped. Task 2.0 publishes the retained set in `WindowFrame`,
  resolves it to `NodeId`s and stores it on `App`, cleared wherever `selected_circuit` is
  cleared (rebuild, patch load, graph close). Framing "the selection" without that step would
  mean framing one node and calling it the selection.

- `Esc` leaves it, because `Esc` already drops a marquee and a minimap region zoom
  (`handler.rs:977-981`, `app.rs:1025-1030`). One escape semantics for every transient
  framing, not two.
- Empty selection: silent no-op with the existing "nothing to frame" status wording rather
  than a new message.
- Selection larger than the pane: the same clamp shrinks the effective margin first, then the
  fit zooms out; it never produces a rect smaller than the clamped minimum span.

### D5 — Keybinding: `Shift+Z`, verified against the keybinding spec before it lands

`+`/`-` already cycle zoom presets (`handler.rs:1569`, test
`graph_plus_cycles_zoom_presets_and_wraps`), `h`/`a` own the arrangement cycle, `Shift+C`
refits, `S` opens the force sliders, `Esc` cancels. `Shift+Z` is the proposal; task 2.1 must
prove no collision by reading `openspec/specs/keybinding/spec.md` and the handler's graph-pane
arm, and record the check. If it collides, the task picks the neighbour key and records why.
The design records the intent (a mnemonic `Z` for zoom, shifted so the unshifted key stays
free), not a hard commitment to the letter.

**Checked, 2026-12-12 (task 2.1).** `src/handler.rs` dispatches shifted letters as their
symbol, and the uppercase set it handles is `A`, `C`, `F`, `G`, `O`, `R`, `S`, `U`. The graph
pane consumes `h` (arrangement mode), `a` and `Shift+A` (arrangement cycle), `Shift+S` (force
sliders), `Shift+F` (dependency filter), `i` (isolate), `Shift+C`/`c` (refit and centre),
`+`/`-`/wheel (zoom), `x` (processing toggle), `m` (modifier latch), `e` (label editor), the
arrows and `Esc`. `Char('Z')` appears nowhere in the handler, so `Shift+Z` is free and the
proposal stands unchanged.

## Affected modules

| Module | Change |
|---|---|
| `src/layout.rs` | aspect parameter on the seed/solve entry points; derived row target; wrapped-column seed; tolerance constant |
| `src/app.rs` | pass the live pane aspect into the rebuild path; selection set; selection→world-rect helper; the selection-fit action |
| `src/handler.rs` | graph-pane key for D5; publish the committed selection; `Esc` unchanged |
| `src/gui/mod.rs`, `src/gui/graph.rs` | the committed selection set travels in `WindowFrame`; the world-rect camera fit and the minimum span are reused as-is |
| `src/help.rs` | the new binding's help line |
| `openspec/specs/graph-arrange`, `openspec/specs/signal-flow-graph`, `openspec/specs/keybinding` | deltas |
| `ARCHITECTURE.md` §around the graph chain (`:232`) | regenerate per the repo's `/make-*` rule, not hand-edited |

## Test strategy

TDD London at the public entries, per the repo's convention:

- **Seed aspect** — unit tests in `layout.rs` (`#[cfg(test)]`) on a fixture whose nodes share
  few depths: solve with a wide aspect and with a tall aspect, assert the world bounding box
  tracks each pane (wrapped columns appear, column count grows) and that `None` reproduces the
  current output byte-for-byte.
- **Sections row target** — the 510-lane fixture keeps its wrap count at the recorded aspect.
- **Selection fit** — through the handler entry (`handle_event`) with a fake pane rect: select
  two nodes, press the key, assert the camera frames their bbox plus margin; assert the
  empty-selection no-op; assert `Esc` restores the previous framing path.
- **No snapshots exist here.** The arrangement expectations are literals: position assertions
  in `layout.rs`'s tests, the bounding-box guards, and `tests/force_arrangement_invariants.rs`.
  Each one the new seed moves gets a stated reason of its own; re-baselining a set in one edit
  is not a verification.

## Apply-time decisions (2026-12-12, section 4 of `tasks.md`)

### D6 — The out-of-box default is the sections arrangement (supersedes graph-column-layout D5)

Implementation revealed that D1-D3's plumbing reaches only `solve` (force) and
`solve_sections`: `LayoutMode::Column` dispatches to `solve_columns_pinned`, which has no aspect
parameter and never consumes one (`app.rs` `solve_graph_positions`). The user's config carries
no `[layout]` table, so the column mode was the active one — the aspect work was dead code at
runtime. Measured on `fixtures/own_scale.ini` (511 nodes) through a throwaway probe:
column 591 × 60 920 (aspect **0.010**), force at pane aspect 0.8 → 1.018, sections at 0.8 →
0.685. The user chose (2026-12-12) to make the aspect-consuming arrangement the default rather
than widen the change into the column solver.

- `DEFAULT_LAYOUT_MODE = Sections` (`config.rs`); the unknown-value fallback uses the same
  constant. Column and force remain reachable via `a`, `h`, or `[layout] mode`.
- The live spec sentence "the column arrangement is the default"
  (`openspec/specs/signal-flow-graph/spec.md:593`) is amended by this change's delta and that
  amendment is the authority; `graph-column-layout` D5 is superseded on that point only.
- Consequence recorded honestly: the sections arrangement deliberately draws no banner-group
  container (spec "No cluster boxes drawn in sections mode"), so the out-of-box graph shows
  banner groups as density rather than as boxes. The column arrangement keeps the containers
  and every regression fixture that asserts them now pins `LayoutMode::Column` explicitly
  (`test_support::two_group_app`, `gui::graph::scene_app`, `regression::anchor_app`,
  `regression::anchor_graph`).

### D7 — One first-frame adoption of the pane aspect (amends D3)

A patch load and `open_graph` solve before any frame has published `pane_hit_rects`, so
`live_graph_viewport()` is `None` there and the seed takes the fixed fallback target — on the
sections default that is aspect 1.33 in an upright pane until the user presses an arrangement
key. That is the same "top-to-bottom" surprise this change exists to remove, one frame later.

- `build_and_solve_graph` records `graph_aspect_pending` when it solved without an aspect;
  the window loop calls `App::adopt_pending_seed_aspect()` before `begin_graph_settle` and the
  first frame that has a graph-pane rect re-solves once, refits, re-arms the settle, and clears
  the flag. The flag is one-shot, so D3's "a resize never re-solves" still holds.
- Verified by `app::tests::out_of_box_default_adopts_the_live_pane_aspect_on_the_first_frame`,
  which walks the real out-of-box path (fresh `App`, no `[layout]` table, real fixture) and
  asserts the adopted bounding box tracks an upright 900 × 1100 pane.

### D8 — The sections row target is chosen by measuring the packing

The closed form of task 1.3 (`aspect · (Σ lane_h + lanes · gap) / √lanes`) assumed a uniform
grid; the greedy packer's realized aspect grows roughly quadratically with that estimate, so a
wide pane received far too few rows. Measured before the fix: `fixtures/own_scale.ini` solved
to bbox aspect 2.86 at pane 1.6 and 11.47 at pane 3.2; `fixtures/own_buttons.ini` to 2.25 and
9.09. With sections as the default (D6) that is a flat ribbon on any landscape pane — the
transposed twin of the defect this change exists to remove, so it does not ship as a known
limitation (`droid_tui-m0q`).

- The packing walk is extracted into `pack_lanes(lane_w, lane_h, target) -> PackedLanes`, which
also reports the bounding box the packed grid claims.
- `sections_row_target` packs 65 fixed log-spaced candidates (`2^(1/8)` steps from 250 to
64 000, a const array — no RNG, no per-run allocation) and takes the packing whose bbox aspect
is closest to the pane aspect in log space; ties go to the larger target. `None` keeps
`SECTIONS_ROW_TARGET_W` and the exact pre-aspect packing.
- Re-baselined with its reason: at the historical measurement aspect 1.093 the chosen packing
is 19 rows at aspect 1.184 (log distance 0.08) instead of the fixed target's 18 rows at 1.359
(0.22). A target measured from the packing cannot also reproduce the old wrap count, so the
`sections_row_target_keeps_the_measured_wrap_count_at_the_recorded_aspect` test keeps its name
and asserts the closer-packing property, and the `graph-arrange` delta scenario is amended in
the same edit.
- Verified by `sections_solved_bbox_tracks_the_pane_aspect`: solved bbox within 10 % of the pane
aspect at 0.376, 0.548, 0.685, 0.8, 1.093, 1.326, 1.6, 2.253 and 3.2 (worst measured 6.9 % at
3.2, against 258 % before). Every non-`None` sections solve lands on new positions, so the
graph-bearing screenshot assets were re-blessed.

## Open questions carried into apply

1. The exploration `droid_tui-ylc` may name a different decision point (e.g. the pane aspect
   never reaching the seed at all, or the renderer's own clamping). Task 1.1 reconciles the
   design with its measurements before the seed work starts.
2. Whether the derived sections row target should be computed from lane *heights* or from the
   solved lane count per row — decided in task 1.3 against the 510-lane fixture's numbers.
