# Tasks: graph-view-aspect-and-zoom

Read `proposal.md`, `design.md` and the three spec deltas first. Every task with a test step
lands test-first (TDD, London: drive through `handle_event` and the solver's public entries;
mirror the existing `layout.rs` / `handler.rs` `#[cfg(test)]` style).

## Blocked

**2026-12-12, wave 1.** Tasks 1.1, 1.2 and 2.0 were spawned on `rusty-engineer.fast` and
`rusty-engineer.build` and every worker returned the same infrastructure error before doing any
work: `opencode-go/deepseek-v4.1-flash` has hit its monthly usage limit ("switch to a free
model, or turn on Extra Usage on the Go page"). No code was written and no commit was made, and
nothing under `src/` moved; the working tree still carries the unrelated `droid_tui-4fy`
documentation change (`Cargo.toml`, `DEPENDENCIES.md`, `ARCHITECTURE.md`, `DESIGN.md`, the
guardrails skill, two deleted `.opencode/plugins` files), which no wave task touches. Retrying
the same prompts cannot help while every tier in `.opencode/harness.user.json` resolves to that
model; the wave resumes once a tier points at a reachable model.

Tasks 1.1 and 2.1 were done in the lead session instead (both are documentation edits whose
inputs were already gathered: the exploration directory contents and the handler's key set).
Every remaining task needs a worker.

## 1. Pane aspect reaches the seed

- [x] 1.1 **Reconcile with the exploration before touching the seed.** Read
  `openspec/explorations/graph-view-layout-and-zoom.md` if the `droid_tui-ylc` dispatch has
  produced it. If it has not, record that in this change and list the assumptions the design
  carries instead (no measured aspect target, D2's tolerance band still unrecorded). If it
  contradicts `design.md` D1-D3, revise the design here before any code lands. Verify: the
  reconciliation paragraph names the exploration's date and the sentence that decided it, or
  states plainly that the exploration was still outstanding. <!-- agent: rusty-engineer.fast, depends_on: [], touches: [openspec/changes/graph-view-aspect-and-zoom/design.md] -->

- [x] 1.2 **Aspect parameter on the solver entry points.** Add the aspect input to
  `layout::solve`, `layout::solve_sections` and their seed helpers. `None` must reproduce
  today's output exactly. Verify: a test solves a representative fixture with `None` and
  asserts the positions equal a recorded literal taken before the change. <!-- agent: rusty-engineer.build, depends_on: [], touches: [src/layout.rs] -->

- [x] 1.3 **Derived sections row target.** Replace the fixed `SECTIONS_ROW_TARGET_W` consumer
  with a target derived from the aspect, keeping `4000.0` as the `None` fallback. Choose
  height-based or lane-count-based derivation against the 510-lane fixture's numbers and
  record the choice beside the constant. Verify: `fixtures/own_scale.ini` at the aspect
  recorded in `layout.rs:275-281` wraps in the same number of rows as today, asserted
  numerically. <!-- agent: rusty-engineer.build, depends_on: [1.2], touches: [src/layout.rs] -->

- [x] 1.4 **Wrapped-column seed for the layered (column) arrangement.** Wrap a layer that
  overflows the pane height into additional columns, preserving barycenter order and the
  left-to-right depth reading. Verify: a fixture whose nodes share few depths solves to a
  bounding box whose aspect falls inside the tolerance band for a wide pane and for a tall
  pane, asserted as two cases. <!-- agent: rusty-engineer.build, depends_on: [1.2], touches: [src/layout.rs] -->

- [x] 1.5 **Pass the aspect in from the one place that owns it.** The rebuild path
  (`rebuild_graph` / `apply_arrangement`) fetches `live_graph_viewport()` once and passes the
  aspect down. No second read of `pane_hit_rects` is added. Verify: a test asserts the solver
  receives `None` when no pane holds the graph, and the graph chain still has exactly one
  `pane_hit_rects` read serving both the camera fit and the solver. <!-- agent: rusty-engineer.build, depends_on: [1.2], touches: [src/app.rs] -->

- [x] 1.6 **Pinned anchors survive the axis and wrap change.** Verify: a section-reorder test
  pins a node and keeps its world position across `Column → Sections → Column`, with the other
  nodes still ordered. <!-- agent: horst-engineer.build, depends_on: [1.4], touches: [src/layout.rs] -->

## 2. Zoom to selection

- [x] 2.0 **Carry the committed selection into `App`.** The graph surface already retains the
  marquee set through `next_selection`, but only the first node reaches the app
  (`commit_window_marquee`). Publish the retained set in `WindowFrame`, resolve it to
  `NodeId`s against the frame's scene, store it on `App`, and clear it on rebuild, patch load
  and graph close exactly where `selected_circuit` is cleared. `commit_window_marquee` keeps
  naming the primary. Verify: a test drives a marquee over three nodes through the frame
  report and asserts the stored set, plus the clearing paths. <!-- agent: rusty-engineer.build, depends_on: [], touches: [src/gui/mod.rs, src/gui/graph.rs, src/app.rs, src/handler.rs] -->

- [x] 2.1 **Prove the keybinding does not collide.** Read `openspec/specs/keybinding/spec.md`
  and the graph-pane arms of `src/handler.rs`; enumerate the taken keys (`h`, `a`, `Shift+A`,
  `Shift+S`, `Shift+F`, `Shift+C`, `c`, `i`, `x`, `m`, `e`, `+`/`-`, arrows, `Esc`) and record
  the finding. `Char('Z')` is currently unused, so `Shift+Z` is the proposal; if that changes,
  pick the neighbour key and record why. Verify: the enumeration is written into `design.md`
  D5. <!-- agent: rusty-engineer.fast, depends_on: [], touches: [openspec/changes/graph-view-aspect-and-zoom/design.md] -->

- [x] 2.2 **Selection to world rect helper** in `app.rs`, derived from `node_world_sizes` plus
  the margin and clamped to the minimum span the minimap marquee already enforces. Verify: a
  unit test on a three-node selection asserts the rect, the margin, and the clamp at the
  floor. <!-- agent: rusty-engineer.build, depends_on: [2.0], touches: [src/app.rs] -->

- [x] 2.3 **Fit the camera through the existing world-rect path** (`fit_graph_camera` →
  `GraphCamera::fit_to_world_with_nodes`), the same helper the minimap region zoom uses. No
  animation. Verify: a handler-level test asserts the camera frames the selection rect for a
  fake pane, and that `Esc` afterwards restores the pre-action framing path. <!-- agent: rusty-engineer.build, depends_on: [2.1, 2.2], touches: [src/app.rs, src/handler.rs] -->

- [x] 2.4 **No-ops and non-interference.** Empty selection, graph pane without focus, and the
  `h` / `a` / `+` / `-` bindings behave exactly as before once the key exists. Verify: one
  test per case, plus the existing binding tests still green. <!-- agent: rusty-engineer.fast, depends_on: [2.3], touches: [src/handler.rs, src/app.rs] -->

- [x] 2.5 **Help entry.** Add the binding to the help surface. Verify: the help test asserts
  the new line and that the existing graph-pane entries are unchanged. <!-- agent: frontend-engineer, depends_on: [2.3], touches: [src/help.rs] -->

## Assertion review (3.1)

Walked every assertion the aspect seed moves. No expected value rewritten, no test
deleted or skipped (86 → 91 `#[test]`), existing literals only gained `None`. All
justified; nothing changed.

- `tests/force_arrangement_invariants.rs:101`, `tests/perf_gate.rs:199,240`: only
  `solve(..., None)` appended; `None` is the pre-change solver by construction.
- ~60 `None` appends in `layout.rs` tests (`.slot` `:5029`, anchors `:4026`,
  penetration `:5455`): old literals kept byte-for-byte; `rows == natural` ⇒
  `chunk == 0`, `column_start[l] == l`, `sections_row_target(None, _) ==
  SECTIONS_ROW_TARGET_W`, so `None` is identical by construction.
- Both `*_with_no_aspect_reproduces_pre_aspect_positions` tests (`:2791`, `:2823`):
  seed literals follow from the old formulas (`x = depth·80, y = order·120`; lane
  pitch 86/100) and match existing literals; solved values are exact, not a range.
- `sections_row_target_keeps_the_measured_wrap_count_...` (`:6444`): `rows_fixed == 18`
  pins today's grid, `rows_derived == rows_fixed` is the graph-arrange scenario at
  aspect 1.093 verbatim; the 5% band is the only tolerance and guards the derivation.
- `wrapped_layer_seed_tracks_...` (`:6475`): tall pane equal to the `None` seed (D1,
  exact); `columns.len() > 3` is directional but the old seed has 3, so it cannot pass
  unwrapped; the bbox band is the graph-arrange scenario (tall 0.111 vs floor 0.1).
- `pinned_anchor_survives_..._aspect_wrap` (`:6527`): `seed_wrapped[12] !=
  seed_fixed[12]` fails if lane 10 misses the wrap; `column_before[12] == anchor` and
  `sections[12] == seed_wrapped[12]` are exact (index pins hold their seed slot, not
  the carried world position); `lane_order` pins "no reorder". The `column_after ==
  column_before`/determinism asserts recompute identical inputs — redundant, not weaker.

Gates green: `cargo test --locked`, clippy `-D warnings`, `fmt --check`, `codehealth.py`.

## 3. Gates and documentation

- [x] 3.1 **Changed position assertions reviewed one by one.** This repository keeps no
  snapshots: the arrangement expectations live as literal positions and bounding-box guards in
  `src/layout.rs`'s tests and in `tests/force_arrangement_invariants.rs`. Walk every assertion
  the new seed moves, state per assertion why the new arrangement is the expected one, and do
  not re-baseline a set in one edit. Verify: no assertion changed without a recorded reason. <!-- agent: horst-engineer.build, depends_on: [1.4], touches: [src/layout.rs, tests/force_arrangement_invariants.rs] -->

- [x] 3.2 **Both heads agree.** `cargo test --locked` and
  `cargo run --release --locked --quiet -- --self-test fixtures/own_buttons.ini` both pass;
  the self-test is the one step that drives the real paint dispatch. Verify: both exit codes
  recorded. <!-- agent: horst-engineer.fast, depends_on: [2.5], touches: [] -->

- [x] 3.3 **Gates.** `cargo fmt --check`, `cargo clippy --all-targets --all-features --locked
  -- -D warnings`, `cargo test --locked`, `cargo build --release --locked`,
  `cargo test --release --test perf_gate --locked` and `python3 scripts/codehealth.py` stay
  green. Verify: exit codes recorded. <!-- agent: horst-engineer.fast, depends_on: [3.1, 3.2], touches: [] -->

- [x] 3.4 **Docs regenerated, not hand-edited.** `ARCHITECTURE.md` §graph chain and the
  guardrails are regenerated with the repo's `/make-*` skills, and every new constant's doc
  comment names its consumer. Verify: `git status` shows only generated text, and each new
  constant names where it is read. <!-- agent: devops-engineer.fast, depends_on: [3.3], touches: [ARCHITECTURE.md, .agents/skills/pc-guardrails-project/SKILL.md] -->

- [x] 3.5 **Validation.** `openspec validate graph-view-aspect-and-zoom --strict` passes.
  Verify: the validator output is quoted in the change. <!-- agent: devops-engineer.fast, depends_on: [3.4], touches: [] -->

## 4. Apply findings: the default never consumed the aspect

Sections 1-3 shipped into `solve` (force) and `solve_sections` only; `LayoutMode::Column`
dispatches to `solve_columns_pinned`, which takes no aspect. The user's config has no `[layout]`
table, so column was active and every aspect line was dead code at runtime — measured 591 × 60 920
(aspect 0.010) on `fixtures/own_scale.ini` against a 0.8 pane. Decision (user, 2026-12-12): make
the aspect-consuming arrangement the default (`design.md` D6/D7).

- [x] 4.1 **Sections is the out-of-box default.** `DEFAULT_LAYOUT_MODE = LayoutMode::Sections`
  and the unknown-value fallback uses that constant. Verify: `config::tests::
  layout_defaults_when_table_missing` asserts sections; `app::tests::
  default_layout_mode_is_sections_and_column_dispatches_after_load_patch` asserts the default and
  that the column arm still dispatches when selected. <!-- agent: rusty-engineer.build, depends_on: [], touches: [src/config.rs, src/app.rs] -->

- [x] 4.2 **The first frame adopts the pane aspect once.** `graph_aspect_pending` is recorded by
  every solve without an aspect; `App::adopt_pending_seed_aspect()` re-solves once when a pane
  rect exists, refits, and re-arms the settle; the window loop calls it before
  `begin_graph_settle`. Verify: `app::tests::
  out_of_box_default_adopts_the_live_pane_aspect_on_the_first_frame` walks the real out-of-box
  path and asserts the bbox tracks a 900 × 1100 pane, plus the one-shot property. <!-- agent: rusty-engineer.build, depends_on: [4.1], touches: [src/app.rs, src/main.rs] -->

- [x] 4.3 **Column-invariant fixtures pinned, not relaxed.** Every regression that asserts a
  column property (cluster containers, reserved-block non-overlap, pin-by-id, the `h`/`a`
  cycles) now sets `layout_mode = Column` explicitly instead of inheriting the default:
  `test_support::two_group_app`, `gui::graph::scene_app`, `regression::anchor_app`,
  `regression::anchor_graph`, and the five app/handler tests. Verify: those 20 previously red
  tests pass unchanged in their assertions; the only assertion rewritten is the settle test's
  exact float equality (sections positions are not grid-snapped), now a 1e-3 comparison with the
  reason recorded. <!-- agent: horst-engineer.build, depends_on: [4.1], touches: [src/test_support.rs, src/regression.rs, src/gui/graph.rs, src/handler.rs, src/app.rs] -->

- [x] 4.4 **Spec and design carry the supersession.** `graph-arrange` gains "The out-of-box
  arrangement consumes the pane aspect" and "The first frame adopts the pane aspect once";
  `signal-flow-graph`'s column requirement is MODIFIED to drop the default claim and keep all
  four of its scenarios; `design.md` records D6/D7 and the wide-pane limitation. Verify:
  `openspec validate graph-view-aspect-and-zoom --strict` → "Change 'graph-view-aspect-and-zoom'
  is valid". <!-- agent: devops-engineer.fast, depends_on: [4.2, 4.3], touches: [openspec/changes/graph-view-aspect-and-zoom/] -->

- [x] 4.5 **Gates.** `cargo test --locked`, `cargo fmt --check`, clippy `-D warnings`,
  `cargo build --release --locked`, the integration binaries and `python3 scripts/codehealth.py`
  stay green; `ARCHITECTURE.md` §1/§3.x/§5/§graph-solve, `DESIGN.md`'s Layout arrangement
  statement and the guardrails are regenerated with the repo's `/make-*` skills, never
  hand-edited. Verify: 1772 lib tests + 17/15/2/6 integration tests green, perf_gate green in
  release, `--self-test fixtures/own_buttons.ini` 6/6, codehealth 0 new debt. <!-- agent: horst-engineer.fast, depends_on: [4.4], touches: [ARCHITECTURE.md, DESIGN.md, .agents/skills/pc-guardrails-project/SKILL.md] -->

- [x] 4.6 **The screenshot harness mirrors the adoption.** `tools/screenshots` now calls
  `App::adopt_pending_seed_aspect()` before `gui::paint_frame` in its warmup, because a shot
  that skipped it rendered the headless fallback wrap (own_buttons: 1455 × 160, aspect 9.1) — a
  shape the app never shows. Assets re-blessed: `graph.png` and the sections shots change with
  the default flip; the module-UI shots were already stale before this change (assets last
  blessed at `61bf46e`, `src/gui/physical.rs` moved after it). Verify: `tools/screenshots/render.sh`
  passes 15/15 including the two hash-only scale shots. <!-- agent: frontend-engineer, depends_on: [4.2], touches: [tools/screenshots/src/main.rs, docs/assets/] -->

## 5. Follow-up `droid_tui-m0q`: the wide-pane overshoot

Measured after section 4: the sections bbox tracked the pane loosely and badly on wide panes
(own_scale: pane 1.6 → 2.86, 3.2 → 11.47; own_buttons: 2.25 and 9.09). With sections as the
default that is a flat landscape ribbon.

- [x] 5.1 **Row target chosen by measuring the packing.** `pack_lanes(lane_w, lane_h, target)`
  extracted with its bbox; `sections_row_target` packs 65 fixed log-spaced candidates
  (`2^(1/8)` from 250 to 64 000, const array) and takes the closest realized aspect in log
  space; `None` keeps `SECTIONS_ROW_TARGET_W` byte-identically. Verify:
  `sections_solved_bbox_tracks_the_pane_aspect` (own_scale at nine aspects, 10 % band, worst
  6.9 %; own_buttons at 3.2) and `sections_row_target_keeps_the_fixed_packing_without_a_pane`
  (fixed target for None/NaN/0/negative, exact `None` packing, determinism). <!-- agent: rusty-engineer.build, depends_on: [4.6], touches: [src/layout.rs] -->

- [x] 5.2 **One re-baseline, with its reason.** At the historical measurement aspect 1.093 the
  chosen packing is 19 rows at 1.184 (0.08) over the fixed target's 18 rows at 1.359 (0.22); the
  test keeps its name and asserts the closer-packing property, and the `graph-arrange` delta
  scenario is amended in the same edit. `pinned_anchor_survives_…_aspect_wrap`'s per-node x-sort
  probe became a per-row per-lane mean-x check because the pane-4.0 wrap moved (8+8+1). <!-- agent: rusty-engineer.build, depends_on: [5.1], touches: [src/layout.rs, openspec/changes/graph-view-aspect-and-zoom/specs/graph-arrange/spec.md] -->

- [x] 5.3 **Assets and derived docs follow.** Every non-`None` sections solve moves, so the
  graph-bearing screenshots are re-blessed, and `ARCHITECTURE.md`'s graph-solve paragraph plus
  the guardrails' "solver sees the pane" rule are regenerated to the measured-target story. <!-- agent: frontend-engineer, depends_on: [5.1], touches: [docs/assets/, ARCHITECTURE.md, .agents/skills/pc-guardrails-project/SKILL.md] -->
