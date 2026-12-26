# Tasks: graph-pointer-gestures

Applied in one lead session (`/plan-quick` → `/plan-apply`, simple mode). Each task lands with
its test; the gates run once at the end.

## 1. Input contract

- [x] 1.1 **Carry the pointer modifiers and secondary-button edges to the handler.** New
  `app::PointerMods { ctrl, secondary_pressed, secondary_down, secondary_released }` on `App`;
  `window_frame_from_input` derives `ctrl` from `i.modifiers.ctrl || i.modifiers.command` and the
  three secondary edges from egui's pointer state, and returns them beside the unchanged
  `WindowFrame` (so the hundred frame literals in tests stay valid). Verify:
  `gui::tests::ctrl_primary_drag_reports_a_pan_and_suppresses_the_marquee` drives real
  `RawInput` events (`ModifiersChanged` + `PointerButton` + `PointerMoved`) and asserts the pan
  delta, the carried `ctrl`, and no marquee.
- [x] 1.2 **Ctrl+primary is the pan channel.** `pan_delta` is now middle-down OR ctrl+primary-down.
  Verify: the same test asserts a nonzero delta for the ctrl drag and zero for a plain left drag.

## 2. Ctrl+drag must not select, grab or clear

- [x] 2.1 **Gate the primary-button paths on `!ctrl`** in `handle_graph_window_frame`
  (`handle_window_press`, `apply_window_drag`). Verify:
  `handler::tests::graph_window_ctrl_primary_drag_pans_without_selecting_or_grabbing` (camera pans
  by the delta, `graph_drag` stays `None`, nothing is selected).
- [x] 2.2 **The marquee and the selection commit ignore the pan press.**
  `graph::frame_marquee` returns `None` while ctrl is held, and `graph::next_selection` keeps the
  previous set across a ctrl press. Verify: 1.1's test for the marquee, and
  `next_selection_commits_marquee_and_clears_on_plain_press` gained the ctrl case.

## 3. Zoom to rectangle

- [x] 3.1 **State and handlers.** `App::graph_zoom_rect` (window-space corners) with
  `apply_zoom_rect_press` / `apply_zoom_rect_drag` / `release_zoom_rect` in `src/handler.rs`; the
  release fits through `GraphCamera::fit_to_world_with_nodes`, latches `GRAPH_ZOOM_FIT_INDEX` and
  reports the framed world bounds. Cleared on release (even with the camera gone), `Esc`, graph
  close, `close_view_state` and every rebuild/patch-load reset. Verify:
  `handler::tests::graph_window_right_drag_zooms_to_the_rectangle` — run with the pane at origin
  `(120, 60)` so a missing `- origin` cannot pass; asserts anchor, tracking, the exact fitted
  camera, the preset latch and the status line.
- [x] 3.2 **The minimap corner wins.** The rectangle press is claimed on the `secondary_pressed`
  frame and refused inside `graph_minimap_panel_egui`. Verify:
  `handler::tests::graph_window_right_press_on_the_minimap_starts_no_rectangle`.
- [x] 3.3 **Paint the rectangle.** `paint_polish` draws the in-flight corners as a filled accent
  frame with a heavier stroke than the selection marquee (the release changes the camera rather
  than selecting).

## 4. Documentation and gates

- [x] 4.1 **Help table.** The graph view lists `right-drag` (zoom to dragged rectangle), `Ctrl+drag`
  and `middle-drag` (pan camera). Verify: `help_parity_keys_dispatch_through_the_handler` still
  green and the table read by eye.
- [x] 4.2 **Spec delta.** `openspec/changes/graph-pointer-gestures/specs/keybinding/spec.md` adds
  the canvas pointer requirement with a scenario per gesture, including the Esc and minimap cases.
- [x] 4.3 **Gates.** `cargo test --locked`, `cargo clippy --all-targets --all-features --locked --
  -D warnings`, `cargo fmt --check`, `cargo build --release --locked`,
  `cargo test --release --test perf_gate --locked`, `python3 scripts/codehealth.py`,
  `openspec validate graph-pointer-gestures --strict`.
