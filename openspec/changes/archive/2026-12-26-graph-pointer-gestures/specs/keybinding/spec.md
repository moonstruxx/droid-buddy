# keybinding (delta)

## ADDED Requirements

### Requirement: Canvas pointer gestures in the graph pane

The graph canvas SHALL bind three disjoint pointer drags: left-drag SHALL marquee-select; middle-drag and Ctrl+left-drag SHALL pan the camera; right-drag SHALL zoom the camera to the dragged rectangle through the existing world-rect fit, latching the fitted-zoom preset. `Esc` SHALL discard a rectangle in flight without closing the graph, and the help modal's graph table SHALL list all three drags.

#### Scenario: Right-drag frames a region

- **WHEN** the graph pane holds focus and the user presses the right button, drags a rectangle
  over part of the canvas and releases it
- **THEN** the camera frames the world rect under that rectangle, `+`/`-` step from the new
  framing, and the status line reports the framed world bounds
- **AND** no node is selected, moved or dragged by the gesture.

#### Scenario: A right click is a no-op

- **WHEN** the user presses and releases the right button without moving beyond four points on
  either axis
- **THEN** the camera does not move, nothing is selected, and no rectangle is painted.

#### Scenario: Ctrl+drag pans without touching the selection

- **WHEN** the user holds Ctrl and drags the left button across the canvas
- **THEN** the camera pans by the pointer delta
- **AND** no marquee starts, no node is selected, opened or grabbed, and a committed node
  selection survives so `Shift+Z` still frames it.

#### Scenario: A rectangle that starts on the minimap is refused

- **WHEN** the right-button press lands inside the minimap panel
- **THEN** no zoom rectangle starts and the pressed corner of the map is unaffected.

#### Scenario: Esc drops a rectangle

- **WHEN** the user presses `Esc` while a zoom rectangle is in flight
- **THEN** the rectangle is discarded, the camera is unchanged and the graph stays open.
