# keybinding (delta)

## ADDED Requirements

### Requirement: Zoom-to-selection key in the graph pane

The graph pane SHALL bind exactly one key to the zoom-to-selection action, distinct from the
existing graph-pane bindings (`h` arrangement mode cycle, `a` arrangement cycle, `Shift+A`
arrange, `S` force sliders, `+`/`-` zoom presets, `Shift+C` refit, `Esc` cancel), and the
help surface SHALL list it beside them.

#### Scenario: The key frames the selection

- **WHEN** the graph pane holds focus with a non-empty node selection and the user presses the
  zoom-to-selection key
- **THEN** the camera frames the selection and no other graph-pane binding fires.

#### Scenario: The key is a no-op elsewhere

- **WHEN** the graph pane does not hold focus, or the selection is empty, and the key is
  pressed
- **THEN** no camera move occurs and no other pane reacts.

#### Scenario: Help lists the binding

- **WHEN** the user opens the help surface in the graph pane
- **THEN** the zoom-to-selection key is listed with its action, and the existing entries for
  `h`, `a`, `+`/`-`, `Shift+C` and `Esc` are unchanged.
