# Signal-Flow Graph Specification

## Purpose

A signal-flow node-graph view of DROID patches: circuits as nodes, virtual cables as edges, ComfyUI-style rendering, force-directed convergence layout, and interaction (view-switch, node drag, topology validation).

## Requirements

### Requirement: Virtual-cable extraction

The system SHALL extract virtual cables from parsed circuit sections, using the embedded DROID schema to decide which parameters produce cables and which consume them:

- A parameter whose key resolves to a catalog output parameter of its circuit creates a cable source when its value is a bare `_NAME` (nothing else).
- A parameter whose key resolves to a catalog input parameter never creates a source; any `_NAME` in its value is a sink reference.
- A parameter whose value references a `_NAME` (bare or inside an arithmetic expression) registers a cable sink, including an output parameter whose value is an expression that reads another cable.
- For a circuit or parameter absent from the catalog, a parameter keyed `output` with a bare `_NAME` value creates a cable source (the prior convention).
- Cables in comment lines (`# output = _X`) are ignored.
- A cable source may fan out to any number of sinks (1 → n topology is valid); `n → 1` is invalid and shall be flagged.

#### Scenario: Cable creation from output param
- **WHEN** a circuit section contains `output = _PULSARCLOCK` and the circuit's catalog marks `output` as an output parameter
- **THEN** a cable source `_PULSARCLOCK` is registered with this circuit as the origin.

#### Scenario: Cable consumption from input param
- **WHEN** a circuit section contains `input = _PULSARCLOCK` (or `frequency = _PULSARCLOCK * 2 - _BASE`)
- **THEN** the cable sink `_PULSARCLOCK` is registered, linking to the source circuit.

#### Scenario: Cable creation from nonstandard output param
- **WHEN** a circuit's catalog output parameter is named `pulse` (not `output`) and the section contains `pulse = _CLK`
- **THEN** a cable source `_CLK` is registered with this circuit as the origin.

#### Scenario: Output expression is a sink
- **WHEN** a circuit's catalog output parameter holds an expression that reads another cable, for example `output = _BASE * 2`
- **THEN** `_BASE` is registered as a sink, not a source.

#### Scenario: Unknown circuit keeps the output convention
- **WHEN** a circuit absent from the catalog contains `output = _X`
- **THEN** `_X` is registered as a source, as before this change.

#### Scenario: Invalid topology n → 1 flagged
- **WHEN** multiple circuits drive `input = _SINGLE_CLOCK` and no circuit outputs `_SINGLE_CLOCK`
- **THEN** the graph highlights an invalid `n → 1` topology error state.

### Requirement: Banner-range grouping

Comment banners (`# ---- Name ----`) own a range of circuits from themselves to the next banner or end of file. The graph renders each such range as a cluster container with the banner name as the cluster label. Cluster members SHALL cohere through an internal cohesion force and render inside an enclosing rectangle, so clusters are content containers rather than stiff layout stripes.

#### Scenario: Banner groups circuits

- **WHEN** a patch has `# ---- Pulsar clock ----` followed by `[clock32in]`, `[threeCV1]`, and later `# ---- Steady clock ----` with `[osc1]`
- **THEN** the graph renders two cluster containers labeled "Pulsar clock" and "Steady clock", each owning its circuits.

#### Scenario: Cluster members cohere in enclosing rectangles

- **WHEN** the graph renders a banner group's circuits
- **THEN** they are drawn inside an enclosing rectangle and cohere together rather than being stretched into a vertical stripe.

### Requirement: Convergence-based layout

The force-directed layout SHALL bias the layout toward a single dominant left→right axis: initial positions seed by topological layer (x from the layer index, y from the within-layer order) and the solver converges to a horizontal chain. The layer index used for the seed SHALL be the **dense-normalized rank** of the node's topological depth, not the raw depth value, so that the seed's horizontal extent is bounded by the number of distinct layers and stays within the integrator's travel budget even when the graph is cyclic. Cable spring force SHALL dominate the repulsion force so connected circuits cohere into a readable flow. The solver SHALL run bounded iterations until total kinetic energy falls below a threshold, then freeze positions. The solver SHALL be re-invoked only on patch load or when the user drags a node; no continuous tick or drift occurs. Pinned nodes (including the tip, the first circuit in `.ini` order) SHALL act as fixed anchors the solver never moves. This arrangement SHALL be the non-default option, reachable by the layout toggle; the column arrangement is the default.

The dense-normalized layer index SHALL be derived deterministically by sorting and deduplicating the depth values, so layout determinism is preserved: same patch + same machine + same knob tuple → identical positions. The seed of a graph whose depth values already form a contiguous `0..N-1` sequence SHALL be identical to the previous behaviour.

Repulsion SHALL be **size-aware**: a node body is its `(estimated width, NODE_WORLD_H)` extent — the same extent the renderer draws and hit-tests — and two bodies whose centre distance is below their required separation `(extent_i + extent_j) / 2` SHALL repel with a bounded linear penetration ramp that reaches the maximum per-component displacement inside one repulsion radius, while pairs beyond their required separation SHALL keep the retained inverse-square falloff up to its own radius. The repulsion neighbour grid SHALL be sized so that any pair within required separation is considered, and the repulsion magnitude SHALL scale with the repulsion knob.

**Non-overlap SHALL be a post-condition** of every solver path that produces positions: the force solve, the drag re-settle, and the column arrangement's pinned placement. The pass SHALL correct an intersecting pair by moving both bodies unless one is immovable — a pinned node, or a node outside a drag's re-settle neighbourhood — in which case the movable partner takes the whole correction. After the post-condition no two bodies SHALL intersect **unless an active body is caged between immovable bodies**: a body whose separation from every other body along both axes is blocked by pinned or out-of-neighbourhood neighbours keeps its intersection no matter how many passes run (measured on the 511-body anchor: six such pairs survive 8192 sweeps, so the residue is a geometric cage, not a pass budget). That exception is deliberately bounded to user-fixed and out-of-neighbourhood bodies — the solver's own layouts and every fully-movable pair are clear. Pinned nodes SHALL be honored exactly unless two pinned bodies themselves intersect, in which case the no-overlap invariant takes precedence and the intersecting bodies are separated.

The solver SHALL take its physics as an explicit knob tuple (cable tension, slice force, section force, repulsion gain, cohesion), with documented defaults reproducing the previous sections and column behaviour. Cohesion SHALL scale with the cohesion knob.

#### Scenario: Layout converges and freezes

- **WHEN** a patch with 60 circuits is loaded, the graph view opens, and the force arrangement is active
- **THEN** the layout runs for a bounded number of iterations until energy < threshold, then freezes; positions do not change on subsequent redraws unless the patch reloads or a node is dragged.

#### Scenario: Re-solve on node drag

- **WHEN** the user drags a node in the graph view while the force arrangement is active
- **THEN** the solver re-invokes (damped, local re-settle) from the new position; other nodes settle quickly without a full global re-run, and pinned nodes stay put.

#### Scenario: Layout converges to a horizontal chain

- **WHEN** a patch with 60 circuits is loaded and the graph view opens on a wide terminal with the force arrangement active
- **THEN** the layout converges along a single left→right axis and fills the canvas width, rather than stacking vertically.

#### Scenario: Cable springs pull circuits together

- **WHEN** two circuits are connected by a cable in the force arrangement
- **THEN** they sit nearer each other than unconnected circuits, so edges read as springs.

#### Scenario: Tip stays anchored

- **WHEN** the graph converges in the force arrangement
- **THEN** the first circuit (`.ini` order) remains at the left and does not drift during the solve or on subsequent redraws.

#### Scenario: Cyclic patch seeds within the integrator's reach

- **WHEN** a deeply cyclic patch (feedback cables making the raw topological depth far exceed the node count) is arranged with the force solver
- **THEN** the seed's horizontal extent is bounded by `(distinct layer count − 1) × HORIZONTAL_SPACING`
- **AND** the solved layout's bounding box stays proportional to patch size instead of exploding with the cycle length

#### Scenario: Contiguous-depth seed is unchanged

- **WHEN** a graph's topological depth values already form a contiguous sequence starting at 0
- **THEN** the dense-normalized rank equals the raw depth for every node
- **AND** the seed positions are byte-identical to the previous behaviour

#### Scenario: Force-mode determinism holds

- **WHEN** the same patch is solved twice in force mode with the same knob tuple
- **THEN** both solves return identical positions

#### Scenario: No overlapping bodies in the force arrangement

- **WHEN** any patch is solved with the force arrangement, including patches whose circuit titles make node bodies wider than the repulsion radius
- **THEN** no two node bodies overlap: for every pair, the horizontal or the vertical centre distance is at least half the sum of the corresponding body extents

#### Scenario: Drag re-settle leaves no overlapping bodies

- **WHEN** the user drags a node of the force arrangement onto a neighbour and releases
- **THEN** the local re-settle plus its separation post-condition leave no overlapping body pairs among the bodies the pass may move (both endpoints within the re-settle radius and unpinned)
- **AND** nodes outside the re-settle radius and pinned nodes do not move

#### Scenario: A caged body is the one documented residue

- **WHEN** a dragged body ends up caged between bodies the pass may not move (pinned nodes, or nodes outside the re-settle radius) whose clearance is smaller than the dragged body's extent
- **THEN** the body keeps that intersection, and it is bounded to those user-fixed or out-of-neighbourhood bodies: an unmoved, unpinned pair is still separated, and the solver's own layouts remain clear

#### Scenario: Pinned bodies never overlap in the column arrangement

- **WHEN** the column arrangement is solved with pins carried from a force arrangement or a drag that intersect another body's position
- **THEN** the placed positions contain no overlapping body pairs
- **AND** a pin moves only when two pinned bodies themselves intersect

#### Scenario: Repulsion and cohesion knobs shape the force layout

- **WHEN** the force arrangement is solved with a different repulsion gain or a different cohesion than the default
- **THEN** the resulting positions differ from the defaults
- **AND** repeating the solve with the same knob tuple reproduces the same positions exactly

### Requirement: ComfyUI-style rendering
Nodes shall render as rounded frames with a title bar; left-side input ports and right-side output ports; cable edges approximated with box-drawing characters, color-coded by cable type; cluster containers from banner groups surround their circuits.

- Circuit nodes render a rounded frame titled with the circuit name plus the instance index when repeated, colored by the `graph_node_*` circuit tokens.
- Controller nodes render a rounded frame titled with the panel label and chain ordinal (for example `P2B8 #1`), colored by `graph_node_controller`.
- Input-jack and output-jack nodes render a rounded frame titled with the register token (for example `I1`, `O3`), colored by `graph_node_jack_input` and `graph_node_jack_output`.
- Register edges (a circuit reading or writing a hardware register) render with the `graph_edge_register` token under the existing precedence: topology-error red, then diff, then latency, then cable kind.
- Node frames SHALL be sized in world units from the layout's per-node width estimate and projected through the camera, so a node's drawn frame scales with the zoom and never exceeds the space the arrangement reserved for it; corner radius, borders, ports, cable strokes, arrows, and cluster chrome SHALL scale with the same zoom, subject to minimum clamps.
- Node titles SHALL be fitted to the frame — font shrunk to fit, then ellipsized — and SHALL be omitted, together with port markers, when the frame falls below the legibility threshold. Cluster titles are not on that threshold: they render at a fixed screen-space size and are omitted only when their cluster box has no room for the text (see `graph-node-scaling`).

#### Scenario: Node frame rendering
- **WHEN** the graph contains circuit, controller, input-jack, and output-jack nodes
- **THEN** each node renders as a rounded frame with its kind-specific title and color token.

#### Scenario: Edge color coding
- **WHEN** a cable of type "control" connects two circuits
- **THEN** the edge is rendered in cyan; "audio" in green; "midi" in magenta.

#### Scenario: Register edge color
- **WHEN** a circuit reads or writes a hardware register
- **THEN** the edge renders with the `graph_edge_register` token, and a topology-error or diff classification overrides it.

#### Scenario: Node frames scale with zoom
- **WHEN** the graph is displayed and the user zooms out or in
- **THEN** every node frame, its corner radius, borders, and ports scale with the zoom, so nodes never overlap on the column arrangement at any zoom and never drift apart as undersized frames.

#### Scenario: Title fits the frame
- **WHEN** a node's title is wider than its frame at the base font size
- **THEN** the title is shrunk and ellipsized to fit the frame, and is omitted entirely once the frame is too small to read.

### Requirement: Edge color from cable kind
The system SHALL color a graph edge by the declared `cable_kind` of the producing circuit when present, falling back to name-substring inference when absent. This preserves the existing classification of all embedded circuits byte-for-byte while letting plugin circuits declare their kind.

#### Scenario: Plugin circuit with declared kind
- **WHEN** a graph edge is produced by a plugin circuit that declares `cable_kind`
- **THEN** the edge renders with the token for that kind (control/audio/midi), regardless of the circuit's name substrings

#### Scenario: Embedded circuit unchanged
- **WHEN** a graph edge is produced by an embedded circuit with no declared kind
- **THEN** the edge renders exactly as before this change (substring inference)

### Requirement: Node color for plugin circuits
The system SHALL color a graph node for a plugin circuit using the circuit's declared `color` when present, falling back to substring inference otherwise.

#### Scenario: Plugin circuit with declared color
- **WHEN** a graph node is a plugin circuit that declares a `color` token
- **THEN** the node renders with that token

#### Scenario: Plugin circuit without declared color
- **WHEN** a graph node is a plugin circuit with no declared `color`
- **THEN** the node renders via the existing name-inference path, with no error

### Requirement: View-switch key

The system SHALL provide a `g g` key sequence to open the signal-flow graph view as a slot in the right column of the tiled layout. `Esc` closes the graph view and removes its slot from the right column.

#### Scenario: Open graph with g g
- **WHEN** in normal mode with a patch loaded, the user presses `g` then `g`
- **THEN** the graph view opens as a slot in the right column alongside the controller panels

#### Scenario: Close graph with Esc
- **WHEN** the graph view is open and the user presses `Esc`
- **THEN** the graph view closes, its slot is removed from the right column, and any component selection is preserved

### Requirement: FULL graph highlights influenced path

The system SHALL override per-cable edge color in the FULL graph view when an influence set is present: influenced edges use `graph_edge_highlight` (or `graph_edge_error` if topology validation also applies), uninfluenced edges use `graph_edge_dim` (dimmed). Node frames/borders follow `graph_node_highlight` vs `graph_node_dim` accordingly, preserving pairwise-distinct mono guarantees.

#### Scenario: Influence overrides kind color

- **WHEN** cable `_CLOCK` is of kind `control` (normally cyan) but is uninfluenced
- **THEN** it renders dimmed, not cyan-bright; when influenced it renders with the highlight token, not plain control color.

### Requirement: FILTERED graph is independently solved

The system SHALL independently `solve()` the filtered induced subgraph for its pane (bounded iterations until energy < threshold, then freeze), not reuse FULL graph positions.

#### Scenario: Filtered solve is independent

- **WHEN** the FILTERED graph has N nodes
- **THEN** its positions differ from the subset of FULL positions and it converges inside its own pane's bounding box.

### Requirement: Graph reflects disabled circuits

In the graph surface, a circuit instance with processing disabled SHALL render its node frame and its incident edges dimmed, overriding any influence highlight on those edges. Hovering a node SHALL keep normal hover styling. The `x` key SHALL toggle processing for the hovered node's circuit instance. Toggling SHALL rebuild the graph and recompute influence, emitting `GraphRebuilt`.

#### Scenario: Disabled node renders dim

- **WHEN** a circuit instance has processing disabled and the graph is rebuilt
- **THEN** that node's frame and all edges incident to it render dim, while enabled nodes and their edges render normally.

#### Scenario: Toggle via x key

- **WHEN** the graph surface is open and a node is hovered
- **THEN** pressing `x` disables (or re-enables) that circuit instance, rebuilds the graph, and shows a status message naming the circuit.

#### Scenario: Influence highlight yields to disabled

- **WHEN** a disabled circuit's edge would otherwise carry an influence highlight
- **THEN** the edge renders dim instead.

### Requirement: Graph node titles use circuit label override
The system SHALL render graph node titles (FULL and FILTERED panes) with the circuit-instance label when present, otherwise the circuit name + instance index, without changing graph physics or layout.

#### Scenario: Graph node override
- **WHEN** `circuits."motorfader:12"` is `T1 Accu` and the node is hovered
- **THEN** both FULL and FILTERED panes show `T1 Accu` as the node title and `hovered_graph_node` targeting is unchanged

### Requirement: Latency optimizer menu (`g o`)

The graph surface MUST provide a `g o` key chord that generates latency-optimized candidate orderings (via the `latency-optimizer` capability) and opens a candidate menu overlay. With no patch loaded it MUST show a status hint instead.

- The menu lists up to 3 candidates, best first: variant label + `avg X→Y · max A→B · back-edges N→M` (before → after).
- `j`/`k` navigate; `Enter` previews the selected candidate in memory (graph recolors via the latency ramp); `s` exports it save-as; `r` restores the original order; `Esc` closes the menu (restoring the original order if a preview is active).
- While the menu is open it owns all keys (mirroring the validation-modal priority).
- The status line MUST show the active candidate label while a preview is loaded.

#### Scenario: Open menu with candidates

Given a loaded patch with cables and `g o` pressed, the menu shows the generated candidates with before/after summaries.

#### Scenario: No patch loaded

Given no patch and `g o` pressed, the status line shows a hint that no patch is loaded; no menu opens.

#### Scenario: Preview then Esc restores

Given a candidate previewed and `Esc` pressed, the menu closes and the patch returns to its original section order and coloring.

#### Scenario: Export from menu

Given a candidate selected and `s` pressed, the reordered patch is written save-as (see `patch-writing`), the source is untouched, and the status confirms the written path.

### Requirement: Kitty-graphics graph rendering

The `kitty-gfx` feature SHALL be part of the default feature set. When the terminal supports the kitty graphics protocol and `kitty-gfx` is enabled, the graph surface SHALL render the signal-flow graph via the kitty graphics protocol by default: circuit nodes render as anti-aliased rounded rectangles with a title bar, cable edges render as anti-aliased colored curves with direction arrows, and labels render as rasterized text. The image SHALL be composited beneath the header, status, and picker text so those text cells remain readable above it.

When the terminal does not support kitty graphics (or the feature is off), the graph SHALL fall back to the existing box-drawing renderer without error.

#### Scenario: Image renderer in a kitty terminal

- **WHEN** the terminal supports kitty graphics, the default feature set is built, and the graph surface opens
- **THEN** the graph renders by default as an anti-aliased image with rounded-rect nodes and curved labeled edges, and each circuit name is legible as rasterized text

#### Scenario: Fallback without kitty support

- **WHEN** the terminal does not support the kitty graphics protocol (or the feature is disabled)
- **THEN** the graph renders via the existing box-drawing renderer, and no error is surfaced

#### Scenario: Image sits below text layer

- **WHEN** the graph image is composited and the header or status bar is visible
- **THEN** the image cells are positioned beneath the header/status text, so the text renders on top of (not behind) the graph

### Requirement: Pan and zoom navigation

The graph surface SHALL provide pan and zoom so the user can inspect a large layout at a legible scale. Zoom SHALL be driven by the mouse wheel (`+`/`-` step a preset scale) and pan by arrow keys, wheel-scroll on an overflowing layout, **or clicking the minimap**, reusing the existing physical-view camera model (zoom preset + pan offset). Zoom SHALL scale the node geometry with the camera — node frames, labels, ports, cable strokes, arrows, and cluster chrome — not only the spacing between nodes, and SHALL apply a level of detail that omits labels and port markers once frames fall below a legibility threshold, while a cluster title keeps its fixed screen-space size and is omitted only when its box has no room for it. The initial camera SHALL fit the graph against the actual visible pane (the graph slot rect in the class layout, the window canvas in the graph window), preserving aspect ratio and preferring to fill the canvas width, and SHALL frame the world bounds expanded by one node's world extent so whole node frames stay inside the pane. The zoom presets SHALL extend at least 2× below the fitted zoom, so zooming out from the fit reaches at least half the fitted scale. A zoom step SHALL be anchored at the visible pane's center.

#### Scenario: Zoom to legible scale

- **WHEN** a large patch's graph is spread beyond the available width and the user presses `+`
- **THEN** the view zooms in so nodes render larger, and the graph image is re-transmitted at the new scale

#### Scenario: Pan an overflowing graph

- **WHEN** the graph overflows the main area and the user presses an arrow key or scrolls
- **THEN** the view pans in that direction and the graph image is re-transmitted at the new offset

#### Scenario: Legible initial fit

- **WHEN** a graph opens without user pan/zoom
- **THEN** the camera frames the graph against the visible pane's actual size (not a fixed viewport), preserving aspect ratio and preferring to fill the canvas width, so the smallest node still renders at a readable width (no node collapses to 1–2 characters)

#### Scenario: Zoom-out reaches below half the fitted zoom

- **WHEN** the graph is at the fitted zoom and the user presses `-` repeatedly
- **THEN** the zoom steps below half the fitted scale, and each step is anchored at the visible pane's center so the content under the center stays put

#### Scenario: Zoom anchor uses the visible pane center

- **WHEN** the graph pane is smaller than the app window and the user presses `+` or `-`
- **THEN** the zoom is anchored at the graph pane's center, not the app window's center or the world origin

#### Scenario: Minimap click pans camera to clicked location

- **WHEN** graph pane is open and minimap is visible, AND user left-clicks inside the minimap panel
- **THEN** graph camera pans so the clicked minimap position maps to the world center of the visible viewport, preserving current zoom level

#### Scenario: Zoom scales node bodies

- **WHEN** the graph is at the fitted zoom and the user presses `-` (or zooms out with the wheel)
- **THEN** node frames and the spacing between them shrink by the same ratio, so the graph reads as a compact structure with no overlapping frames, and labels are omitted once frames fall below the legibility threshold

#### Scenario: Fit keeps whole node frames visible

- **WHEN** the graph opens or the user presses the fit-and-center key
- **THEN** the fit frames the world bounds expanded by one node's world extent, so every full node frame lies inside the visible pane

### Requirement: Center and fit-and-center keys

The graph surface SHALL provide `c` to center the graph: pan so the drawn content's center lands at the visible pane's center, keeping the current zoom. `Shift+c` SHALL refit and center: re-frame the whole graph against the visible pane's actual size, replacing the current zoom. Both keys act on the graph surface when it has focus; with no graph open or before the first render they are no-ops with no status change. The help modal SHALL document both keys.

#### Scenario: Center keeps zoom

- **WHEN** the graph pane is focused, the user has panned or zoomed, and presses `c`
- **THEN** the camera pans so the graph content's center aligns with the visible pane's center, and the zoom is unchanged

#### Scenario: Fit and center reframes the visible pane

- **WHEN** the graph pane is focused and the user presses `Shift+c`
- **THEN** the camera refits to frame the whole graph against the visible pane's actual size, centered in that pane

#### Scenario: No graph open

- **WHEN** the user presses `c` or `Shift+c` with no graph open
- **THEN** nothing changes and no status message appears

### Requirement: Latency coloring toggle on the g-prefix

The latency coloring toggle SHALL live on the `g c` chord while the graph surface is open, matching the other graph chords (`g g`, `g v`, `g d`, `g o`, `g s`), instead of the bare `c` key. Bare `c` is reserved for centering. The toggle's effect is unchanged: it flips the latency ramp on/off for cable coloring and reports the new state in the status line.

#### Scenario: Toggle latency coloring with g c

- **WHEN** the graph surface is open and the user presses `g` then `c`
- **THEN** latency coloring toggles and the status line reports `Latency coloring on/off`

#### Scenario: Bare c does not toggle latency coloring

- **WHEN** the graph surface is open and the user presses bare `c`
- **THEN** the graph centers and latency coloring state is unchanged

### Requirement: Interactions preserved on the image renderer

The system SHALL preserve every existing graph interaction when the image renderer is active: left-button node drag (re-settle + `NodeMoved`), hover highlight, `x` per-circuit processing disable, `e` label overlay, diff coloring, latency ramp coloring, and topology-error edge highlight. The published `graph_node_rects` SHALL be derived from the same camera the image uses so pointer hit-testing stays aligned with what was drawn.

#### Scenario: Drag a node on the image path

- **WHEN** the image renderer is active and the user drags a node
- **THEN** the node moves with the cursor, the local neighborhood re-settles, and `NodeMoved` is emitted — identical to box-drawing behavior

#### Scenario: Diff and latency coloring still apply

- **WHEN** the image renderer is active and a diff report or latency ramp is present
- **THEN** added/removed/changed edges and the latency ramp render with the same tokens as on the box-drawing path, and topology-error edges stay red

#### Scenario: Disable still works on the image path

- **WHEN** the image renderer is active, a node is hovered, and the user presses `x`
- **THEN** that circuit instance is disabled, the graph rebuilds, and the node/edges render dimmed

### Requirement: Theme colors map to RGB

The pixel renderer SHALL derive every node, edge, and label color from the active theme's semantic color tokens (`Color` → RGB), never from hardcoded RGB values. The existing color precedence (topology-error red > diff classification > latency ramp > cable kind) SHALL be preserved exactly in the pixel path.

#### Scenario: No hardcoded RGB

- **WHEN** the image renderer colors a node or edge
- **THEN** the RGB used derives from the active theme token (error/diff/ramp/kind), matching the box-drawing path's classification

#### Scenario: Error stays red

- **WHEN** an edge carries a topology-error finding
- **THEN** it renders in the error token (red) on the image path, above any diff or latency coloring

### Requirement: Graph camera zoom via focus

The graph pane SHALL respond to `+`/`-` for camera zoom when it has focus. `Shift++`/`Shift+-` SHALL adjust zoom regardless of which pane is focused. The existing mouse-wheel zoom behavior remains unchanged.

#### Scenario: Zoom focused graph
- **WHEN** the graph pane is focused and the user presses `+`
- **THEN** the graph camera zooms in and the graph image re-transmits at the new scale

#### Scenario: Zoom other pane
- **WHEN** the panel pane is focused and the user presses `Shift++`
- **THEN** the graph camera zooms in (if graph is open in the right column)

### Requirement: Cable tension keys

`Alt+[`/`Alt+]` SHALL lower/raise the graph's cable tension (solver spring stiffness) when the graph pane has focus and the force arrangement is active, re-solving the layout live. On the column arrangement the keys SHALL have no effect.

#### Scenario: Adjust cable tension

- **WHEN** the graph pane is focused, the force arrangement is active, and the user presses `Alt+]`
- **THEN** the cable tension increases by 0.05 and the layout re-solves

#### Scenario: Tension keys inert on the column arrangement

- **WHEN** the column arrangement is active and the user presses `Alt+]`
- **THEN** the layout does not change and no status is shown.

### Requirement: Manual pin and drag-to-place

The system SHALL let the user pin circuit nodes so manual placements survive the solver. Pinned nodes SHALL be fixed anchors the solver never moves. The `p` key SHALL toggle pin/unpin on the hovered graph node, and dragging a node SHALL place it as a fixed anchor (auto-pin at the dropped position). The first circuit in `.ini` file order SHALL be pinned by default as the graph's tip. Unpinning a node SHALL release it to re-flow. On the column arrangement, pinned nodes SHALL act as fixed-position anchors when the arrangement is recomputed.

#### Scenario: Tip is pinned by default

- **WHEN** a patch's graph opens
- **THEN** the first circuit in `.ini` order sits as a fixed left anchor and does not drift.

#### Scenario: Pin then place a node

- **WHEN** the user pins a hovered node with `p` and then drags it to a new position
- **THEN** the node stays where it was dropped, and subsequent solves do not move it.

#### Scenario: Drag auto-pins an unpinned node

- **WHEN** the user drags an unpinned node
- **THEN** it is pinned at the dropped position and remains there rather than snapping back to spring equilibrium.

#### Scenario: Unpin re-flows

- **WHEN** the user presses `p` on a pinned node
- **THEN** the node is released and the solver re-flows it into the layout.

#### Scenario: Pinned nodes anchor the column arrangement

- **WHEN** the column arrangement recomputes while a node is pinned
- **THEN** the pinned node keeps its fixed position and the remaining nodes arrange around it.

#### Scenario: Pinned anchors survive section reorder

- **WHEN** a preview reorders sections and rebuilds the graph
- **THEN** every still-present pinned circuit keeps its own previous position as its anchor (carried by circuit identity, never by index), and unpinned nodes arrange around those anchors.

### Requirement: GPU window surface

When the `gui` feature is enabled, the signal-flow graph SHALL also be renderable in a GPU-accelerated window that shows the same graph model, solver positions, and camera as the terminal tile. Every existing graph interaction (node drag with re-settle and `NodeMoved`, hover, `x` disable, `p` pin, `e` label overlay, diff and latency coloring, topology-error highlighting) SHALL behave identically in the window.

#### Scenario: Graph renders in the window

- **WHEN** the `gui` feature is enabled and the user opens the GPU window
- **THEN** the graph renders with the same nodes, edges, clusters, and colors as the terminal tile

#### Scenario: Interactions behave identically

- **WHEN** the user drags a node in the GPU window
- **THEN** the node moves with the cursor, the local neighborhood re-settles, and `NodeMoved` is emitted, exactly as on the terminal path

### Requirement: Circuit selection shared across surfaces

Selecting a circuit node in any graph surface (GPU window or terminal tile) SHALL set a shared selection that the panels and source viewer reflect: the source viewer jumps to the circuit's section and the panels highlight the associated hardware.

#### Scenario: Selection from terminal tile

- **WHEN** the user selects a circuit node in the terminal graph tile
- **THEN** the source viewer jumps to that circuit's section and the panels highlight the associated hardware

### Requirement: Register and hardware nodes
The system SHALL draw hardware registers as graph nodes and register reads/writes as directed edges, in addition to circuits and virtual cables.

- Controller nodes SHALL be created for the controller-declaring sections the parser recognizes (`[p2b8]`, `[b32]`, ...), numbered by chain order.
- Jack nodes SHALL be created on demand for master registers: a circuit writing a register produces an output-jack node, a circuit reading a register consumes an input-jack node.
- A register token SHALL belong to a declared controller when its letter is a controller register letter (`P`, `B`, `E`, `S`, `L`, `R`) and its unit number matches a declared controller ordinal; such tokens resolve to the controller node instead of a jack node.
- Register-edge direction SHALL come from the circuit catalog: a catalog output parameter writes its register references, a catalog input parameter reads them; for a circuit or parameter absent from the catalog, a parameter family of `output` or `led` writes and everything else reads.
- A controller-register letter without a matching declared controller unit SHALL fall back to a jack node (input when read, output when written).
- Jack nodes SHALL be shared across assignments (one node per token) and identical edges SHALL be deduplicated.
- When an assumed select state is set, a circuit classified NotSelected SHALL drop its controller register edges while keeping its cable and jack edges; with `hide_unselected` it SHALL be dropped from the graph entirely.

#### Scenario: Button read edge
- **WHEN** a button circuit contains `button = B1.1` and a controller is declared at ordinal 1
- **THEN** an edge from the controller node to the circuit renders, labeled `B1.1`.

#### Scenario: LED write edge
- **WHEN** a circuit contains `led = L1.1` and a controller is declared at ordinal 1
- **THEN** an edge from the circuit to the controller node renders, labeled `L1.1`.

#### Scenario: CV input jack
- **WHEN** a circuit reads `I1` in a catalog input parameter
- **THEN** an input-jack node `I1` is created (shared across circuits) and an edge from it to the circuit renders.

#### Scenario: CV output jack
- **WHEN** a circuit writes `O3` in a catalog output parameter
- **THEN** an output-jack node `O3` is created and an edge from the circuit to it renders.

#### Scenario: Unmatched controller register
- **WHEN** a circuit references `P3.1` but no controller is declared at ordinal 3
- **THEN** the token resolves to a jack node, not a controller node.

#### Scenario: Unknown circuit register convention
- **WHEN** a circuit absent from the catalog contains `led = L1.1` or `output = O1`
- **THEN** the assignment is treated as a write (circuit to target), matching the cable-direction fallback.

#### Scenario: Register edge deduplication
- **WHEN** two assignments in the same circuit write the same register with the same label
- **THEN** only one edge renders between the circuit and the target node.

#### Scenario: NotSelected circuit keeps signal flow
- **WHEN** a circuit's select expression evaluates to a value different from the assumed state
- **THEN** the circuit drops its controller register edges but keeps its cable and jack edges, and its node renders dim.

### Requirement: Select-state filtering
The system SHALL evaluate Droid select expressions against an assumed patch state and rebuild the graph so only the circuits that own the hardware keep their controller connections.

- The system SHALL evaluate expressions left to right with no operator precedence and no parentheses; a numeric literal with a `V` suffix SHALL be divided by 10 (`1V` = 0.1); an expression referencing a signal without an assumed value or using unrecognized syntax SHALL evaluate to unknown.
- The system SHALL discover every signal referenced by a `select` input, ranked by how many circuits select on it, with candidate values inferred from `selectat` literals, button-group `valueN` outputs, and the default `0`/`1` pair.
- A circuit SHALL be Selected when it has no `select` entry or its select expression equals the assumed value; NotSelected when it evaluates to another value; Unknown when the expression cannot be evaluated.
- The user SHALL open the select-state menu with `g s`, navigate signals with `j`/`k`, cycle candidate values with `[`/`]`, and close it with Esc, which clears the assumed state and restores the unassumed graph.
- The status bar SHALL report the selection summary while a state is assumed.
- The assumed state SHALL reset on patch load.

#### Scenario: Shared controller selection
- **WHEN** two circuits select on `S7.1` with `selectat` values `0` and `1` and the menu assumes `S7.1 = 0`
- **THEN** the first circuit keeps its controller edges and the second drops them, keeps its cables and jacks, and renders dim.

#### Scenario: Unknown expression keeps edges
- **WHEN** a select expression references a signal with no assumed value
- **THEN** the circuit is Unknown and keeps all its edges, and the menu makes no claim about it.

#### Scenario: Candidate inference from selectat
- **WHEN** a circuit's select is the bare signal `S7.1` and its `selectat` is `0.5`
- **THEN** `0.5` appears among the candidate values offered for `S7.1`.

#### Scenario: State resets on load
- **WHEN** a new patch is loaded while a select state is assumed
- **THEN** the assumed state is cleared and the graph renders unassumed.

### Requirement: Upstream dependency subgraph
The system SHALL compute, on request, the transitive set of nodes a chosen root depends on, and SHALL render only that set and the edges among its members.

- The dependency walk SHALL follow incoming edges (reversed) breadth-first from the root, visiting each node once so cycles terminate.
- The walk SHALL stop at controller and input-jack nodes: their incoming edges (LED writes, feedback) are not dependencies. A controller or input-jack root yields only itself.
- On the graph pane, `Shift+F` SHALL filter the view to the dependency set of the hovered node, falling back to the shared circuit selection when nothing is hovered, and SHALL be a silent no-op with a status hint when neither exists. The filter is on `Shift+F` because `f` is the band's maximize.
- The root SHALL be frozen when the filter engages; a second `Shift+F`, Esc, a patch load, or closing the graph SHALL clear the filter.
- The filtered view SHALL render only the dependency set and the edges with both endpoints in it, solved deterministically as a subset.
- The status bar SHALL report `Dependencies of <label>: N nodes` while the filter is active.
- The filter SHALL be presentation-only: the graph model, the influence traversal, and the patch SHALL remain unchanged.

#### Scenario: Output jack dependencies
- **WHEN** `Shift+F` is pressed on a graph containing an output jack fed by two producers and an unrelated circuit
- **THEN** the view renders only the output jack, the two producers, and the edges among them; the unrelated circuit is absent.

#### Scenario: Controller leaf stops the walk
- **WHEN** the dependency walk reaches a controller node via a circuit's LED write
- **THEN** the walk does not follow the controller's incoming edges; the controller is a leaf of the dependency set.

#### Scenario: Cycle terminates
- **WHEN** the graph contains a circular cable dependency
- **THEN** the walk visits each node in the cycle once and terminates.

#### Scenario: Filter clears
- **WHEN** the filter is active and `Shift+F` is pressed again, or Esc is pressed, or a patch is loaded
- **THEN** the full graph renders again.

#### Scenario: No root is a no-op
- **WHEN** `Shift+F` is pressed with no hovered node and no shared circuit selection
- **THEN** the view is unchanged and the status bar hints that no root is selected.

#### Scenario: f maximizes instead of filtering
- **WHEN** the graph pane holds focus and the user presses `f`
- **THEN** the band maximizes and the graph filter is unchanged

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

### Requirement: Configurable within-column ordering

The column arrangement SHALL order nodes within a column either by strict slot order (the default) or by barycenter crossing-minimization sweeps, selected by user configuration. The choice SHALL not affect which columns nodes land in, only their vertical order within a column.

#### Scenario: Strict slot order default

- **WHEN** no ordering preference is configured
- **THEN** nodes stack within each column in strict slot order.

#### Scenario: Barycenter ordering configured

- **WHEN** the ordering preference is set to barycenter crossing-minimization
- **THEN** nodes within each column order by the crossing-minimization sweeps while column assignment stays unchanged.

### Requirement: Same-type node grouping

The signal-flow graph SHALL group circuit nodes by circuit type at the default policy: every circuit of one type collapses into a single group node when that type has at least `min_group_size` drawn members (default 5). A run policy SHALL also be selectable, which groups only same-type circuits that are spatially clustered in the drawn layout or within a small graph distance along cables, so an operator can keep positional meaning when they want it.

Grouping SHALL be a post-solve view transform: the layout solver, the arrangement in force, determinism per input, and pin anchors SHALL be unchanged, and a group SHALL be placed at its members' centre.

A collapsed group SHALL render as one box labelled `<circuit> ×<count>` in that circuit's colour. When the members' drawn extent is narrow on at least one axis — within a small multiple of a nominal node width across, or of one node height down — the box SHALL enclose them, so a single column or row is enclosed however long it gets; when both axes are wide the box SHALL be one nominal node-sized box at the members' centroid, so a type spread across the graph draws compactly instead of covering the canvas. A group SHALL aggregate its members' incoming and outgoing cables into deduplicated group edges, and a cable whose both endpoints fall inside the group SHALL NOT be drawn while the group is collapsed.

A group SHALL expose its contents on hover, SHALL expand in place into its member nodes with a group outline on click or `Enter` and collapse again on repeat, and SHALL be isolatable with `o` so the pane draws that group's members together with their dimmed immediate neighbours under a refitted camera; a second `o` SHALL restore the previous view without requiring a hover or a selection. `Shift+O` SHALL toggle grouping for the whole graph.

Selection, diff classification, topology errors, the influence wash, and the dependency filter SHALL each light a group when any of its members matches, under the existing edge-colour precedence (topology error over diff over influence over cable kind).

#### Scenario: A type collapses into one box

- **WHEN** a patch draws at least `min_group_size` circuits of one type, and grouping uses the default type policy
- **THEN** they render as a single box labelled `<circuit> ×<count>` wherever they sit in the layout

#### Scenario: A stacked run collapses

- **WHEN** a column contains at least `min_group_size` contiguous nodes of one circuit type, and grouping uses the run policy
- **THEN** those nodes render as a single box labelled `<circuit> ×<count>`, and the drawn node count falls by the member count minus one

#### Scenario: Cabled same-type nodes group under the run policy

- **WHEN** the run policy is active and same-type circuits are joined through at most two cable hops and that component reaches `min_group_size`
- **THEN** they collapse into one group even when they are not drawn adjacent

#### Scenario: Small populations stay individual

- **WHEN** a circuit type, or a run-policy component, holds fewer members than `min_group_size`
- **THEN** every member renders individually and no group box is drawn

#### Scenario: A spread type draws compactly

- **WHEN** a type group's members are wide on both axes — spread past a small multiple of a nominal node width across and of one node height down
- **THEN** the group draws as one nominal node-sized box at the members' centroid rather than a box enclosing every member

#### Scenario: A real stack is enclosed

- **WHEN** a group's members are narrow on at least one axis — a single column or a single row, however long
- **THEN** the group box encloses them

#### Scenario: Cables aggregate onto the group

- **WHEN** a group is collapsed
- **THEN** its members' fan-out is deduplicated into distinct group edges, and cables internal to the group are not drawn

#### Scenario: Expand and collapse in place

- **WHEN** the user clicks a collapsed group or presses `Enter` while it is hovered
- **THEN** its member nodes are drawn inside a group outline that encloses every one of them, and a second click or `Enter` collapses it again

#### Scenario: Hover peeks at contents

- **WHEN** the pointer rests on a collapsed group
- **THEN** a popover names the group's contents and the layout does not change

#### Scenario: Isolate a group

- **WHEN** the user presses `o` with a group hovered or selected
- **THEN** the pane draws that group's members and their dimmed immediate neighbours under a refitted camera
- **AND** a second `o` restores the previous view without requiring a hover or a selection

#### Scenario: Toggle grouping off

- **WHEN** the user presses `Shift+O`
- **THEN** every node renders individually, and a second `Shift+O` restores grouping

#### Scenario: Group lights on member selection

- **WHEN** a circuit that belongs to a collapsed group is selected
- **THEN** that group renders with the selection highlight

#### Scenario: Grouping is deterministic

- **WHEN** the same graph, positions and settings are grouped twice
- **THEN** both results identify the same groups with the same members and the same drawn edges

### Requirement: Minimap region zoom and always-visible map

The signal-flow graph SHALL draw its minimap whenever it has a scene, not only when the world overflows the viewport; a scene that fits the canvas SHALL paint a viewport box clamped to the map's inner area that reads as "the whole scene is visible".

A press inside the minimap SHALL anchor a marquee rather than moving the camera. While the pointer is down the marquee SHALL track the pointer, clamped to the map's inner area, and SHALL be drawn as a translucent accent fill with a one-pixel accent stroke. On release the gesture SHALL zoom the graph to fit the world rectangle under the marquee; when the marquee spans fewer than three pixels on either axis it SHALL instead pan the camera to the anchored world point, unchanged from a plain click.

The fit SHALL use the graph's existing camera fit over the selected world rectangle, and SHALL latch the fit zoom preset. `Esc` SHALL cancel an active marquee without closing the graph. While the minimap owns the drag, the canvas SHALL NOT start a marquee selection, and the gesture SHALL NOT fall through to node selection or node drag.

The minimap↔world mapping SHALL have one implementation, shared by the pointer path and the painter.

#### Scenario: Drag a rectangle to zoom

- **WHEN** the user presses inside the minimap and releases after dragging a marquee larger than three pixels on both axes
- **THEN** the camera is fitted to the world rectangle under that marquee and the fit zoom preset is latched

#### Scenario: A short drag still pans

- **WHEN** the user presses and releases inside the minimap with a marquee under three pixels on at least one axis
- **THEN** the camera pans so the anchored world point becomes the viewport centre at the current zoom

#### Scenario: The marquee is visible while dragging

- **WHEN** the user is dragging inside the minimap
- **THEN** the marquee is painted over the map's dots, clamped to the map's inner area, and no canvas selection marquee starts

#### Scenario: Escape cancels a marquee

- **WHEN** the user presses `Esc` while dragging in the minimap
- **THEN** the marquee is discarded, the camera is unchanged, and the graph stays open

#### Scenario: The map is drawn at every zoom

- **WHEN** the graph's world fits the canvas
- **THEN** the minimap is still drawn, with a viewport box covering the map's inner area

#### Scenario: An empty scene has no map

- **WHEN** the graph has no nodes
- **THEN** no minimap is laid out and minimap gestures are inert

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
