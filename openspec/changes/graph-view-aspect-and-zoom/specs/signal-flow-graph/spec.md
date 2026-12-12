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
