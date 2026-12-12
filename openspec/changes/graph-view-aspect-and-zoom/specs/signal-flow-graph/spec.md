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
- **THEN** the transient framing is dropped the same way a minimap region zoom is dropped, and
  the graph view is usable again with no selection change.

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
