# signal-flow-graph (delta)

## ADDED Requirements

### Requirement: Zoom to selection

The graph pane SHALL provide an action that fits the camera to the world bounding box of the
current node selection plus a configured margin. The action SHALL be instant (no animated
transition) and SHALL NOT alter node positions.

It SHALL reuse the existing "fit the camera to a world rect" path rather than introduce a
second framing implementation.

#### Scenario: Selecting nodes and framing them

- **WHEN** the user has two or more nodes selected in the graph pane and invokes the
  zoom-to-selection action
- **THEN** the camera frames exactly the selection's bounding box plus the margin, at a zoom
  that fills the live graph pane.

#### Scenario: Leaving the framed view

- **WHEN** the user presses `Esc` after a zoom-to-selection
- **THEN** there is no framing state to drop, because the action stores none: `Esc` keeps its pane
  meaning (a marquee in flight is cancelled first, otherwise the focused view closes), the
  selection does not change, and reopening the graph lands on the normal first-frame fit
- **AND** `Shift+C` is the in-place way back to the whole-graph fit, as it always was

<!-- Reconciled 2026-12-12 during implementation: the minimap region zoom stores no pre-action
camera either, so "dropped the same way" means "no second escape semantics", not "a camera is
restored". Adding a marker or an Esc branch would have given the graph pane two meanings for one
key, which design D4 rejects. -->.

#### Scenario: Empty selection is a silent no-op

- **WHEN** nothing is selected and the action is invoked
- **THEN** nothing changes, no camera move happens, and no error is reported.

#### Scenario: Positions are not touched

- **WHEN** zoom-to-selection runs
- **THEN** node positions, pinned anchors and the active arrangement are unchanged; only the
  camera moves.

### Requirement: Zoom-to-selection clamps to the existing minimum span

The framed rect SHALL clamp to the same minimum span the minimap region zoom enforces, and no
second clamp rule SHALL be introduced.

#### Scenario: A selection wider than the pane zooms out

- **WHEN** the selected nodes' bounding box plus margin exceeds the pane on either axis
- **THEN** the camera zooms out to frame it, clamped at the minimum span, without inventing a
  second clamp rule.

## MODIFIED Requirements

### Requirement: Column layout arrangement

The column arrangement SHALL place each node by dense-normalized topological depth (capped
Bellman-Ford): column blocks sized by their widest member, left to right, members centered on
their block, stacked on vertical slots so no two nodes overlap, all coordinates grid-snapped.
Controllers and input jacks SHALL occupy the fixed left outer column, output jacks the fixed
right. The arrangement SHALL be deterministic: same patch, same machine, same layout.

<!-- graph-view-aspect-and-zoom 1.7 supersedes graph-column-layout D5's "column is the default":
the out-of-box default is the sections arrangement, because it is the arrangement whose seed
consumes the live pane aspect. Column keeps every property here except being the default; the
user reaches it through `a`/`h` or `[layout] mode = "column"`. -->

#### Scenario: Nodes arrange into non-overlapping columns

- **WHEN** a patch with 60 circuits is loaded and the graph view opens
- **THEN** nodes arrange into dense-normalized columns aligned left to right, no two nodes in a column overlap, and coordinates sit on the layout grid.

#### Scenario: Column layout is deterministic

- **WHEN** the same patch is loaded twice on the same machine
- **THEN** both runs produce identical node positions.

#### Scenario: Controller and jack nodes sit outside the circuit columns

- **WHEN** the graph view opens on the column arrangement
- **THEN** controller, input-jack, and output-jack nodes render in fixed outer columns with the circuit columns between them.

#### Scenario: Force layout reachable by toggle

- **WHEN** the user toggles from the column arrangement to the force arrangement
- **THEN** the graph re-solves with the force-directed layout and the choice persists for the session.
