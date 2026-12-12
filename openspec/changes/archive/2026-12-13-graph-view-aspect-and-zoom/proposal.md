# Proposal: graph-view-aspect-and-zoom

## Why

Two complaints from the user about the graph view, 2026-12-12, verbatim:

> "we spread the graph completly from up to down. even when grouped and there is plenty of space it will stick to floor and upper."

> "selection in graph view should also zoom into the selected area."

Both are confirmed against the code, not inferred from the complaint:

1. **The arrangement is seeded without ever seeing the pane.** `src/layout.rs:8-13`
   places a node's *topological depth* on **x** and the within-layer order on **y**, and calls
   the result "a clean horizontal chain of aligned columns". The spacing is constant
   (`HORIZONTAL_SPACING = 80.0`, `VERTICAL_SPACING = 120.0`, `layout.rs:226-229`), and the
   sections seed wraps lanes at a **fixed world width** `SECTIONS_ROW_TARGET_W = 4000.0`
   (`layout.rs:275-281`, chosen for `fixtures/own_scale.ini` to reach aspect 1.09). Nothing
   in the seed consults the pane. So a patch whose nodes share few distinct depths arrives as
   one tall column of nodes hugging the top and bottom edges, while the horizontal band the
   pane actually has stays empty — exactly what the user sees. The pane rect *is* available
   at refit time (`App::live_graph_viewport`, `src/app.rs:3219-3231`) but only feeds the camera
   (`refit_viewport`, `app.rs:3233-3241`), never the solver.
2. **Selection has no camera action.** A marquee over the canvas already selects a set of nodes (`MarqueeSelection.nodes`, `src/gui/mod.rs:148-160`), and the surface retains that set between frames (`next_selection`, `gui/graph.rs:486`). What reaches the app is only the first enclosed node: `commit_window_marquee` (`handler.rs:3161`) maps it to `selected_circuit` and drops the rest. The camera can be fitted to a world rect already — the minimap region zoom does exactly that (`app.rs:1025-1033`: a drag frames the world rect under the marquee, `Esc` clears it) — but no key derives such a rect from the selection, and the selection set is not even available to the app to derive it from.

The cost is a graph view that is technically correct and habitually uncomfortable: the fit is
near-optimal for an arrangement nobody shaped to the pane, and inspecting a selected subgraph
is manual work.

## What Changes

- **Pane-aspect-aware arrangement.** The graph seed SHALL consume the live graph-pane aspect
  (width : height, from the same `pane_hit_rects` the camera fit uses) and SHALL choose the
  layout axis and the column/lane wrapping so the resulting world bounding box tracks that
  aspect instead of a hard-coded width. When the pane is wider than tall, a layer that stacks
  more nodes than the pane can hold vertically SHALL wrap into additional columns rather than
  grow the column. The constant `SECTIONS_ROW_TARGET_W` survives only as the headless/no-pane
  default.
- **Zoom to selection.** A new graph-pane action SHALL fit the camera to the bounding box of
  the current selection plus a configured margin, reusing the existing "fit camera to a world
  rect" path the minimap marquee already uses. The committed selection set SHALL reach `App`
  for this, since only its first node does today; the surface already keeps the full set. The
  action is instant, leaves the node positions alone, and SHALL be a silent no-op with an
  empty selection. `Esc` leaves the framed view, as it already leaves a marquee and a minimap
  region zoom.
- **Keybinding.** The new action needs one graph-pane key; `h` and `a` keep their current
  meanings (`h` cycles column → force → sections, `handler.rs:1452-1457`; `a` cycles the
  four arrangements, `app.rs:3260-3300`). The chosen key and its help entry are decided in
  `design.md`.

## Non-goals

- No change to the force solver's physics, iteration budget, or energy threshold; the seed
  changes, the relaxation does not.
- No animated camera transitions; the fit is instant, like every existing fit (arrange,
  minimap region zoom, `Shift+C` refit).
- No change to the minimap, the module (physical) view, the optimizer preview, or the GPU
  graph window (`gpu-graph-window` keeps its own path).
- No new persisted config key for the selection margin beyond what `design.md` records; no
  new layout *mode* — the four arrangements stay four.
- No speculative ability to zoom to an edge, a cluster label, or a section band: only the
  current node selection.

## Consumers of every new surface

- **Pane aspect as a solver input** — consumed by `layout::seed_positions` (and the sections
  seed) via the caller that already owns the pane rect, `App::apply_arrangement` /
  `rebuild_graph`. No second read of `pane_hit_rects` is introduced: the rect is fetched once
  and passed down, so the "ADR 35 single source" comment at `app.rs:3219-3223` still holds.
- **Wrapped-column seed** — consumed by the same `solve` entry point (`layout.rs:339`) and by
  `graph_group.rs`'s size/column helpers where they assume column pitch.
- **Selection-fit action** — consumed by the graph pane's key handler and by the help text;
  it calls the same camera-fit helper the minimap region zoom calls.

## Risks

- Changing the seed changes the arrangement expectations that are written as literals: the
  position assertions in `src/layout.rs`'s tests and the bounding-box guards in
  `tests/force_arrangement_invariants.rs`. This repository keeps no snapshot suite (no
  `insta`, no `.snap` files), so the churn is those assertions and it must be reviewed
  assertion by assertion, not re-baselined in one edit.
- Pinned anchors (`solve_graph_positions` carries pinned positions by `NodeId`, `ARCHITECTURE.md:232`)
  must keep meaning the same thing after an axis/wrapping change, or section reorders will
  scramble placements again — the defect `graph-arrange` was created to stop.
- A selection larger than the pane would zoom *out*; the fit must clamp to the existing minimum
  span behaviour the minimap marquee already defines (`gui/graph.rs:360-368`) rather than
  inventing a second rule.
