# graph-arrange (delta)

## ADDED Requirements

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

#### Scenario: Sections wrapping derives its row target from the aspect

- **WHEN** the sections arrangement solves with a known pane aspect
- **THEN** the row width target is derived from that aspect, and at the aspect recorded for
  `fixtures/own_scale.ini` (510 lanes, measured 2732 × 2500) the derived target reproduces the
  same wrap count as the fixed 4000-unit target.

#### Scenario: No pane keeps today's seed

- **WHEN** a solve runs with no live graph pane (headless, or a test without published
  geometry)
- **THEN** the seed output equals the pre-change output and the fixed wrap target applies.

### Requirement: Arrangement shape is stable across resizes

The pane aspect SHALL be consumed at solve time only — patch load, `a`, the arrange button,
optimizer preview and `h` mode changes. A pane resize alone SHALL NOT re-solve the graph, and
SHALL NOT change the frozen positions the camera currently frames.

#### Scenario: Resizing the pane does not re-solve

- **WHEN** the user drags the pane divider so the graph pane becomes wider without pressing an
  arrangement key
- **THEN** the positions are unchanged and only the camera fit follows the new pane rect.

#### Scenario: The next arrangement action uses the new aspect

- **WHEN** the user presses `a` after that resize
- **THEN** the re-solve uses the new pane aspect and the status line still reports the applied
  arrangement.
