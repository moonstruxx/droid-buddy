# Proposal: graph-pointer-gestures

## Why

The graph canvas has three mouse gestures today: left-drag marquee-selects, middle-drag pans,
and the minimap takes a left click/drag for pan/region zoom. Two gaps the operator hits
constantly:

1. **No zoom-to-rectangle on the canvas.** The only "frame a region" paths are the minimap
   marquee and `Shift+Z` (frame an existing node selection), so an empty region of the graph
   cannot be framed with the mouse at all.
2. **No mouse pan without a middle button.** Laptops and trackpads have no middle click, and the
   arrow keys are the only alternative.

## What changes

- **Right-drag zooms to a rectangle.** Press anchors in window space, the drag paints a heavier
  accent frame, and the release fits the camera to the world rect under it through the same
  `GraphCamera::fit_to_world_with_nodes` the minimap region zoom and `Shift+Z` use, latching the
  fitted-zoom preset. A drag shorter than four points on either axis is consumed and does nothing
  (a right click never lurches the camera). A press on the minimap panel is refused: the map owns
  its own corner.
- **Ctrl+left-drag pans**, alongside middle-drag. Ctrl+primary must therefore not also marquee,
  select a node, open a group or drag a node, and it must not clear the committed selection
  (otherwise every mouse pan would drop the `Shift+Z` target).
- `Esc` cancels a rectangle in flight, like the minimap marquee.
- The help table's graph view lists `right-drag` (zoom to rectangle), `Ctrl+drag` and
  `middle-drag` (pan camera).

## Impact

- Input contract: `App::pointer_mods` (`PointerMods`) carries this frame's Ctrl/Command state and
  the secondary-button edges from `window_frame_from_input` to the handler; `App::graph_zoom_rect`
  holds the in-flight corners. `WindowFrame` is unchanged, so the hundred frame literals in tests
  stay valid.
- Behaviour contract: `openspec/specs/keybinding` gains the canvas pointer requirement; the
  existing minimap-drag requirement is unchanged.
- Out of scope: any gesture on the module UI pane (its own frame and its own middle-drag pan),
  touch/pen input, and changing the marquee's left-drag meaning.
