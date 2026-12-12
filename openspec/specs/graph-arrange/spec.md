# graph-arrange Specification

## Purpose

Manual control over signal-flow graph arrangement: one key that always produces a visible, fitted layout and cycles the available arrangement algorithms on repeat presses, plus a guarantee that optimizer-driven rebuilds never leave a stale camera behind. This capability exists because the automatic preview refit can silently skip and pin anchors can scramble across section reorders.

## Requirements

### Requirement: Arrange key applies current arrangement

The graph pane SHALL provide an `a` key that rebuilds the graph positions under the active arrangement and refits the camera to the live graph-pane rect, reporting the active arrangement in the status line.

#### Scenario: Pressing arrange visibly arranges

- **WHEN** the graph pane holds focus and the user presses `a`
- **THEN** the node positions are re-solved under the active arrangement and the camera frames the re-solved layout in the live pane.

#### Scenario: Arrange is a silent no-op without a graph

- **WHEN** no graph is built and the user presses `a` on the graph pane
- **THEN** nothing changes and no error is reported.

#### Scenario: Arrange applies sections mode

- **WHEN** sections mode is active and the user presses `a`
- **THEN** the graph re-solves under the sections-mode joint black-hole solver and the camera frames the re-solved layout in the live pane.

### Requirement: Repeat presses cycle arrangements

Repeated presses of `a` SHALL cycle the arrangement order `Column-Strict → Column-Barycenter → Force → Sections → Column-Strict …`, persisting the selection like the existing layout mode/ordering and rebuilding + refitting on every step.

#### Scenario: Cycling order

- **WHEN** the user presses `a` three times from `Column-Strict`
- **THEN** the arrangements applied are `Column-Strict`, `Column-Barycenter`, `Force`, and the fourth press returns to `Column-Strict`.

#### Scenario: Cycling order includes sections

- **WHEN** the user presses `a` four times from `Column-Strict`
- **THEN** the arrangements applied are `Column-Strict`, `Column-Barycenter`, `Force`, `Sections`, and the fifth press returns to `Column-Strict`.

### Requirement: Optimizer preview always refits

After every optimizer preview rebuild the camera SHALL frame the re-solved layout against the live graph-pane rect, never silently skipping when the last published canvas size is stale or `None`.

#### Scenario: Preview after pane reshuffle stays visible

- **WHEN** the optimizer opens (reshuffling panes) and the user previews a candidate
- **THEN** the graph re-solves and the camera fits the live pane, so the reorder is visible without further input.

### Requirement: Arrangement-aware force sliders

The `S` sliders panel SHALL be available in every arrangement that has forces, and SHALL show the knobs of the active arrangement in the same three-row panel geometry:

- **Force arrangement**: repulsion gain, cohesion, and cable force (the existing tension, shared with `Alt+[`/`Alt+]`), so the user can shape the repulsion strength and the cluster cohesion live.
- **Sections arrangement**: slice force, section force, and cable force — unchanged in labels, ranges, defaults and behaviour.

Each row SHALL show its label and numeric value, and dragging a row SHALL re-solve the layout immediately with the new value and repaint, as it does in the sections arrangement. The panel rect SHALL consume the pointer ahead of node drag, marquee, selection and the minimap, so dragging a slider never grabs a node.

The column arrangement has no forces; `S` SHALL NOT lay out a panel there, and the status line SHALL report that the arrangement has no tunable forces instead.

#### Scenario: Force arrangement shows its own knobs

- **WHEN** the force arrangement is active and the user presses `S`
- **THEN** the panel shows Repulsion, Cohesion and Cable rows with their current values
- **AND** dragging Repulsion or Cohesion re-solves the force layout live and repaints

#### Scenario: Cable row mirrors the tension keybinding

- **WHEN** the force arrangement is active and the user adjusts the Cable row
- **THEN** the value is the same tension `Alt+[`/`Alt+]` adjusts, and both stay in sync

#### Scenario: Sections rows are unchanged

- **WHEN** the sections arrangement is active and the user presses `S`
- **THEN** the panel shows Slice, Section and Cable with the same ranges, defaults and live re-solve behaviour as before

#### Scenario: Column arrangement reports no forces

- **WHEN** the column arrangement is active and the user presses `S`
- **THEN** no panel is laid out and the status line reports that the column arrangement has no tunable forces

#### Scenario: Arrange follows the active arrangement

- **WHEN** the user activates Arrange (the panel button or `Shift+A`) in the force arrangement
- **THEN** the force layout is re-solved from its seed with the current knobs, the camera frames the result, and the status line reports the force arrangement

#### Scenario: Arrange keeps annealing in sections mode

- **WHEN** the user activates Arrange in the sections arrangement
- **THEN** the joint solve re-runs from the current positions (anneal) and reports the sections arrangement, as before

### Requirement: Arrangement consumes the live pane aspect

The graph seed SHALL consume the live graph-pane aspect (width : height) whenever a graph pane
is laid out, and SHALL choose its layout axis and its column/lane wrapping so the solved world
bounding box tracks that aspect instead of a fixed world width.

With no pane laid out (headless run, tests, a layout that gives the graph no pane) the
behaviour SHALL stay as it is today: the fixed `SECTIONS_ROW_TARGET_W` wrap target and the
current seed output unchanged.

#### Scenario: A tall column wraps into columns on a wide pane

- **WHEN** a patch whose nodes share few topological depths is solved while the graph pane is
  wider than it is tall
- **THEN** layers whose stacking exceeds the pane's height wrap into additional columns, and
  the solved bounding box's aspect is within the recorded tolerance band of the pane's aspect
  instead of hugging the top and bottom edges with an empty horizontal band.

#### Scenario: A wide pane is not stretched when the patch is a chain

- **WHEN** the same chain-shaped patch is solved while the graph pane is taller than it is wide
- **THEN** the wrap target follows the tall aspect, so nodes spread down the pane rather than
  being folded into an artificially wide grid.

#### Scenario: Sections wrapping chooses its row target by measuring the packing

- **WHEN** the sections arrangement solves with a known pane aspect
- **THEN** the row width target is chosen by packing the lanes at each candidate target and taking
  the packing whose bounding-box aspect is closest to the pane aspect in log space
- **AND** at the aspect recorded for `fixtures/own_scale.ini` (510 lanes, measured
  2732 × 2500) the chosen packing is closer to that aspect than the fixed 4000-unit target's
  packing (19 rows at aspect 1.184 versus 18 rows at 1.359, re-baselined 2026-12-13 by
  `droid_tui-m0q`: a target measured from the packing cannot also keep the old wrap count).

#### Scenario: No pane keeps today's seed

- **WHEN** a solve runs with no live graph pane (headless, or a test without published
  geometry)
- **THEN** the seed output equals the pre-change output and the fixed wrap target applies.

### Requirement: The out-of-box arrangement consumes the pane aspect

The default arrangement SHALL be the one whose seed consumes the live pane aspect, so a fresh
install without a `[layout]` table produces a graph shaped by the pane rather than by a fixed
world width. The column and force arrangements SHALL stay reachable through the arrangement
controls.

#### Scenario: Fresh install opens a pane-shaped graph

- **WHEN** no `[layout]` table exists in the config and a patch is opened
- **THEN** the active arrangement is the sections arrangement and the solved bounding box
  tracks the live graph pane's aspect
- **AND** pressing `a` or `h` still reaches the column and force arrangements.

### Requirement: The first frame adopts the pane aspect once

A solve that runs before any pane rect has been published (patch load, graph open) SHALL use
the no-pane fallback, and the window loop SHALL re-solve exactly once as soon as a graph pane
rect exists, then refit the camera. That one adoption is the only solve a pane change may
trigger on its own.

#### Scenario: Loading a patch lands on the pane-shaped layout

- **WHEN** a patch is loaded and the first frame publishes the graph pane
- **THEN** the graph re-solves once with that pane's aspect and the camera frames the result,
  without the user pressing an arrangement key.

#### Scenario: Adoption does not repeat

- **WHEN** the pane is resized after the adoption
- **THEN** the adoption does not run again and the positions stay frozen until the next
  arrangement action.

### Requirement: Arrangement shape is stable across resizes

The pane aspect SHALL be consumed at solve time only — patch load, the first-frame adoption,
`a`, the arrange button, optimizer preview and `h` mode changes. A pane resize alone SHALL NOT
re-solve the graph, and SHALL NOT change the frozen positions the camera currently frames.

#### Scenario: Resizing the pane does not re-solve

- **WHEN** the user drags the pane divider so the graph pane becomes wider without pressing an
  arrangement key
- **THEN** the positions are unchanged and only the camera fit follows the new pane rect.

#### Scenario: The next arrangement action uses the new aspect

- **WHEN** the user presses `a` after that resize
- **THEN** the re-solve uses the new pane aspect and the status line still reports the applied
  arrangement.
