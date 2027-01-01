---
colors:
  # Classic palette (terminal and mono described in Theming). Every token resolves
  # through Theme::egui_color / Theme::egui_from_rgb; terminal maps most tokens to Reset.
  base:
    background: default
    foreground: white
    muted: dark-gray
    border: dark-gray
    accent: blue
  component:
    button: white
    switch: white
    knob: magenta
    cv-in: cyan
    cv-out: green
    led: red
    fader-led-bar: yellow
    fader-slot: gray
    led-ring: white
  shift:
    group-1: yellow
    group-2: cyan
    group-3: magenta
    group-4: green
  state:
    hover-background: dark-gray
    hover-emphasis: reversed
    dim: dim
    emphasis: bold
  picker:
    fav-file: light-yellow
    fav-dir: light-green
  viewer:
    key: cyan
    status-background: dark-gray
    focused-border: yellow
    occurrence: yellow
    current-occurrence: yellow-on-dark-gray
    boolean-modifier: cyan
    exact-value-modifier: magenta
    minimap-occurrence: yellow
    minimap-modifier-boolean: cyan
    minimap-modifier-exact: magenta
    minimap-combined: magenta
  graph:
    canvas-background: black
    node-fill: dark-gray
    node-border: white
    node-title: yellow
    node-highlight: yellow
    node-dim: gray
    node-controller: green
    node-jack-input: cyan
    node-jack-output: green
    cluster-border: blue
    cluster-title: light-blue
    edge-control: cyan
    edge-audio: green
    edge-midi: magenta
    edge-unknown: dark-gray
    edge-register: dark-gray
    edge-error: red
    edge-highlight: white
    edge-dim: dark-gray
    edge-diff-added: green
    edge-diff-removed: magenta
    edge-diff-before: red
    edge-diff-after: blue
    node-diff-before: red
    node-diff-after: blue
    edge-latency-0: blue
    edge-latency-1: cyan
    edge-latency-2: green
    edge-latency-3: yellow
    edge-latency-4: red
    edge-latency-legend: blue
  physical:
    skeleton-module-outline: white
    performance-leader: light-cyan
  panes:
    focus-border: yellow
    unfocused-border: dark-gray
  validation:
    error: red
    warning: yellow
    hint: cyan
    modal-border: red
    selected-background: dark-gray
  optimizer:
    selected-background: dark-gray
    weight: yellow
  diff:
    added: green
    removed: magenta
typography:
  family:
    ui: egui-proportional
    code: egui-monospace
  size:
    ui-title: 12
    ui-body: 11
    ui-small: 9
    code: 13
    code-small: 11
    graph-node-label: 12-fixed-across-zoom
    module-cell-label: 10-fixed-across-zoom
    performance-callout-headline: "14-28-with-view-zoom"
    performance-callout-state: "0.8-of-headline-min-9"
    label-scale-range: "50-400-percent-in-5-percent-steps"
    label-scale-default: 100
  weight:
    emphasis: bold
    de-emphasis: dim
    hover: reversed
  line-height: 1.3
spacing:
  component-cell: 16x3-points
  header-height: 3
  status-height: 22-points
  main-min-height: 10
  panel-padding: 3
  pane-gap: 3
  picker-width-ratio: 0.7
  picker-height-ratio: 0.5
  viewer-sidebar-width-ratio: 0.2
  viewer-sidebar-min-width: 60
  viewer-status-height: 22
  viewer-minimap-width: 26
  graph-node: 22x5
  graph-cluster-padding: 2
  modal-width-ratio: 0.6
  modal-height-ratio: 0.7
  pane-split-default: 0.5
  pane-split-clamp: 0.3-0.7
  small-split-default: 0.5
geometry:
  face-depth: 0.66-of-cell-width
  face-ring: 0.60-of-cell-width
  pot-nut: 0.80-of-ring-radius
  pot-shaft: 0.38-of-ring-radius
  pot-slot: 0.28-0.82-of-ring-radius
  pot-base-line: 0.44-of-cell-width
  jack-mouth: 0.40-of-cell-width
  face-detail-full: 18-points
  face-detail-reduced: 10-points
elevation:
  level: none
motion:
  duration: 500ms-graph-settle-on-open-only
  easing: cubic-ease-out
radii:
  pane: 0
  modal: 8
  row: 2
shadows:
  shadow: none
---

# Design System

## Look and Feel

A flat, high-contrast native window with no decoration beyond thin borders and color: no gradients, no shadows, and no animation except the half-second graph settle on open. Visual hierarchy comes entirely from color and weight, with inverted emphasis on hover. The window is drawn with winit/egui/wgpu; the dark canvas reads as a single surface.

The interface reads like an instrument panel: the main view is a physical 1:1 faceplate model of the rack at millimeter scale, and each declared DROID controller (P2B8, Faderbank, Notebuttons, and more) is a bordered faceplate whose title names the controller, with every one of its interactive elements drawn at its faceplate position. The signal-flow graph shows the same circuits as a node network.

## Design Intent

- **Mirror the hardware.** Elements are grouped by physical controller and placed at their faceplate positions, so a user who knows the rack can find a control by where it physically lives. The physical module UI is the only hardware map; there is no separate compact panel representation. A declared rack inventory widens that map from the patch's hardware to the whole case, so the surface answers *what is in my rack* before it answers *what the patch uses*.
- **State is always visible.** Every component shows its current state inline: buttons on P2B8/B32/M4 render a state outline with the folded LED as inner fill (other buttons and switches show ON/OFF with filled/outline glyphs), knobs and encoders show a percentage, faders show a vertical track plus a bar in the `fader_led_bar` token, CV I/O shows direction.
- **Color is semantic, not decorative.** Each component kind has one color and each shift group has one color. The same color means the same thing everywhere it appears, and a theme swap recolors every surface at once.
- **Shift is a spotlight.** When a shift key (1-4) is held, elements of that shift group get a bold colored border with a `[SHIFT n]` marker; all other elements dim. The status bar repeats the active shift in its group color. On the module UI, member elements tint ring/glyph in the group token while non-members and unaddressed cells render unchanged.
- **Modifier is a wash.** A modifier hardware token tints every influenced cell with a wash in `hash(token)%16` hue; unaffected cells dim. Pressing the mouse down on a component holds the token while the button stays down, while `m` on the hovered (or selected) component, Ctrl+Click, or Ctrl+Shift+Click latches it; the latch survives release until `Esc`. Exactly one modifier is effective at a time — a second latch replaces the first. The same hue tints source `select` spans and graph edges/nodes. Rendering priority is `graph_edge_error` (red) > modifier hue > cable kind; shift border and modifier wash coexist.
- **Interaction is forgiving.** Hover highlights the component; click focuses it across surfaces without changing state, while `Enter`/`Space` toggles; scroll nudges values in small steps. Keyboard and mouse are interchangeable, and focus follows the clicked pane.

## Theming

Every color is a named semantic token resolved from the active theme at paint time through `egui_color` and `egui_from_rgb`; rendering code contains no raw literals. The token set covers component kinds (`button`, `switch`, `knob`, `cv_in`, `cv_out`, `led`, `fader_led_bar`), shift groups (`shift1`-`shift4`), chrome (`accent`, `muted`, `text`, `status_bg`), viewer keys and highlights (`viewer_key`, `focus_border`, `occurrence_highlight`, `modifier_boolean`, `modifier_exact`), the four minimap signal colors, pane borders (`pane_focus_border` and `pane_unfocused_border`), picker favourites (`picker_fav_file` and `picker_fav_dir`), the graph surface (node and cluster chrome, canvas background, node fill, edge kind colors, highlight and dim tokens, per-kind node frames for controllers and jacks, the register-edge token, diff colors, and the five-stop latency ramp), the physical skeleton outline and the callout leader line, validation severity and modal chrome, the optimizer selection and weight tokens, and the optimizer-preview diff tokens (worse red, better blue).

The three palettes are emitted from one macro table with a `classic, terminal, mono` column per token, so the token set cannot drift between palettes: a token added to one is a compile error in the other two. Three built-in themes ship, selected by name (case-insensitive; `-`, `_`, and space are interchangeable separators):

| Theme | Character |
|---|---|
| `classic` | The original ANSI palette: kind colors white/magenta/cyan/green/red, shifts yellow/cyan/magenta/green, blue accents (graph cluster titles in light blue so the group name clears text contrast), dark-gray chrome, black graph canvas |
| `terminal` | Every token is `Reset` (resolved to neutral bright white) except the few that need contrast: the graph canvas stays black and the diff tokens stay distinct grays so added and removed cables remain tellable |
| `mono` | Grayscale apart from two signal exceptions — `graph_edge_diff_before` (light yellow) and `graph_edge_register` (blue) — which no distinctness test pins, so they are the two remaining candidates for a grey sweep; shift tokens are pairwise distinct because shift groups are told apart by color alone |

The choice persists alongside label and latency settings. A missing file silently selects `classic` with sensible defaults; a malformed file or unknown theme name warns once at startup and falls back to `classic`. Per-patch labels live under the config directory keyed by canonicalized absolute patch path (`hw` per-token per-shift and `circuits` per node). The theme is installed before the window opens, so a session never renders with a half-selected palette.

## Main Band

The area below the header is a class-based pane layout. Every view belongs to a class: the signal-flow graph, the module UI, and the physical view are **big** (full-height) panes, while the source viewer and the optimizer are **small** (quarter-height) panes. The band is a full-height left big pane plus a right half that shows either one big pane or two stacked small panes — the right half splits into two small panes as soon as any small-class view is open, and collapses back to a single big pane when none is.

- **Startup**: the module UI occupies the left big pane and the source viewer a small pane on the right.
- **Focus**: exactly one pane owns the keyboard. `Tab` and `Shift+Tab` cycle focus forward and backward in tree order, skipping empty panes; clicking a pane focuses it. The focused pane draws the focus-border token, unfocused panes the unfocused-border token.
- **Keys**: `r` rotates the focused pane through its class carousel (big: graph, module UI, physical; small: source viewer, optimizer), focusing the view's existing pane when it is already open elsewhere. `z` or `f` maximizes the focused pane (cleared by a second press, a focus change, or `Esc`). `Alt+b` and `Alt+s` swap the two big panes and the two small panes. `Esc` closes the focused view, clearing a maximize first.
- **Splits**: `[` and `]` move the left big-pane boundary in ten percent steps clamped to 30 to 70 percent; `Alt+[` and `Alt+]` move the small-pane boundary (and, on the graph pane, lower and raise cable tension). Both ratios persist across patch loads within a session.
- **Esc on the module UI**: with a shift or modifier active, `Esc` clears that state first and closes the pane otherwise.

## Component Anatomy

Each element occupies a compact cell. A scale factor cycles through 75 percent, 100 percent, 150 percent, and 200 percent with wrapping, reported as `Scaling: N%`; the 75 percent floor keeps module cells boxable. The module UI rescales cells with zoom; the published hit rects match what is drawn.

Every element renders as a compact cell from one shared paint routine, so an element looks the same on every surface:

- **State marker**: the glyph is a small corner marker in the cell's top right, `h × 0.28` points clamped into a 6–9 pt band. A cell too small to hold any legible mark (under 3 pt unclamped) draws none; anything above that keeps the 6 pt floor instead of losing the glyph, so an element never stops being recognizable as the view zooms out. The marker paints last and the label text is clipped short of its column, so a label that fills the cell can never overdraw it.
- **Label lines**: the fitted label runs from the cell's left inset below the marker (10 → 6 pt ladder, word wrap, hard break for an over-long word, ellipsis only at the 6 pt floor and only while three characters stay visible).
- **State row**: the state text (ON/OFF, percentage, CV direction) in muted gray at a smaller proportional size, drawn under the last label line and only when the fitted layout kept room for it — short cells keep the label alone, and a cell whose label cannot be fitted draws the state alone (for example `0%`).
- A composed button face (P2B8/P4B2/B32 circle, M4 rectangle) instead draws its state outline with the folded LED as inner fill and its label beneath the shape when the cell has room for a label line; it draws no state-text row, because the shape carries the state.
- A pot, encoder or CV jack instead draws its hardware symbol in the cell's top `0.66 w` — pot and encoder a washer ring, hex nut, shaft and value slot (a pot adds the base line), a jack a bezel ring, filled mouth and cut cross — and fits its label to the band beneath, `h − 0.66 w`, so the symbol never shrinks for text. Such a cell draws no corner state marker: a pot's slot is the value, and a jack keeps the `◀`/`▶` direction marker on top of the face.
- Fader-marked knobs and encoders skip these rows and draw a bottom-up strip filled to the component's value in the `fader_led_bar` token.
- Label text never changes cell geometry or hit rects: a label that no ladder step can draw is omitted rather than shrunk below legibility, and the cell keeps its published rect.
- **Label colour**: a label paints in the element's own token — the component-kind token, tinted by the active shift group — and never in a state colour. On a composed face that distinction is visible: the outline turns `muted` when the button is off while its label stays the bright kind token. Callout headlines (annotation, performance view, hover reveal) follow the same label colour; only their state row is muted.

LEDs are never drawn as standalone cells. A pure model resolver (`Patch::folded_led_for_element`, shared by the painter and the key handler) maps each LED token to its owning element — an explicit patch pairing first (a bare `led = L.N` entry, or a numbered `ledN = L.M` paired by numeric suffix with a same-suffix element entry such as `buttonN`, `potN`, `encoderN`, `switchN`, or `faderN`), then the controller's positional default (see the module UI section). A folded LED publishes no hit rect of its own.

Glyphs by kind:

| Kind | On / value | Off / idle |
|---|---|---|
| Button | `●` | `○` |
| Switch (toggle) | `▣` for ON, `◉` + percentage for a value | `□` |
| Switch (rotary, S10) | `◉` for ON, `◉` + percentage for a value | `○` |
| LED | `●` | `○` |
| Knob / Encoder | pot or encoder face, percentage where the band holds it | dimmed face + `---` |
| Fader | `▮` + track filled to value | `▮` + empty track |
| CV in | `◀` `CV IN` | `◀` `CV IN` |
| CV out | `▶` `CV OUT` | `▶` `CV OUT` |

## Module UI (Physical View)

The module UI is the hardware map: a physical 1:1 faceplate model of the rack, and the only surface that renders controllers. It draws every interactive element of every declared controller at its faceplate position, with the rendering its element type calls for (pot face, encoder face, vertical fader track with thumb, composed button face, rotary switch, toggle switch, jack face). Faceplate artwork is not rendered; the faceplate background is plain.

- **Geometry**: a millimeter-accurate grid model of the rack (case rows, fold bars, mount sections, module faceplates) mapped to screen points with one isotropic scale — the same points per millimetre on both axes, 3.7795 pt/mm at 100 %, so panel proportions stay true and a round panel element renders round. The per-controller element geometry is generated from values measured off the manual faceplates (`tools/acquire_geometry.py`) and verified, so a family's arrangement — one column or a matrix — matches the hardware.
- **Element fidelity**: each controller renders its real elements — an M4 fader is a vertical track with a thumb, an S10 shows two rotary and eight toggle switches, a B32 keeps its 4×8 button grid. A family the panel arranges as one vertical column renders as one column at the panel's measured pitch (the P2B8, P4B2 and P10 pots, the S10 rotary switches, and the E4 encoders), a family the panel arranges as a matrix keeps its rows and columns (the P10's eight small pots in a 2×4 matrix), and the DB8E's encoder sits below its button grid.
- **Element faces**: a knob draws a pot face — a washer ring `0.60` of the cell wide around a hex nut (`0.80` circumradius with a flat top and bottom) with a shaft at `0.38` of the ring radius and a slot running from `0.28` to `0.82` of it — seated on a horizontal base line `0.44` of the cell wide and 1.2 pt thick; an encoder draws the same face with no base line, because the base line is the stroke that says the control is finite and has end stops. The slot carries the value on a 270° sweep — 0 at 7:30, straight up at half, 1 at 4:30 — and the `NN%` state row is not special-cased: the label ladder keeps it only when the `h − 0.66 w` band still holds it after the labelled lines. A CV jack draws a bezel ring around a filled socket mouth `0.40` of the cell wide, with the cross its contacts cut into the mouth, and its direction stays on the `◀`/`▶` corner marker and the `CV IN`/`CV OUT` state row — never on colour, because the `mono` palette gives both CV tokens the same grey. Detail follows the drawn ring diameter, not the cell and not the zoom: the full symbol at 18 pt and above, the ring plus the slot from 10 pt (a jack keeps its ring and mouth there and loses only the cross), the ring plus a centre dot below, so a 45 pt 12 mm pot and a 34 pt 9 mm pot are full at 100 % while a 26 pt 7 mm encoder or master jack is reduced there and reaches the full symbol above about 113 %, and pot and encoder converge below 18 pt with the label and the hover reveal naming them. A face occupies its cell and never shrinks or displaces for a label: the label takes the band beneath it, `h − 0.66 w`, and the published rect, the hit behaviour, the keyboard reach and the wheel step stay the cell's.
- **Rack inventory**: when a `[[physical.rack.rows]]` entry lists `modules`, that list decides which modules the rack shows, not the patch. Listed modules render in row order and, within a row, in list order; a listed module the patch never addresses still gets its faceplate with an empty component list; and every patch module the inventory leaves out is appended after the listed ones in declaration order, because a typo must never hide hardware. Exactly one master faceplate is always present — where the inventory places it, or at the head of the rack when no row names it — and `master` and `CV I/O` both name that slot, resolving to the model the pane draws. With no inventory the chain is the patch's, exactly as before.
- **Inventoried faces**: on an inventory-driven chain every declared cell of every module draws, including cells no patch token can name — the master's whole front, the R2M/R2C serial bridges, X7's `USB` — because the inventory says the hardware exists. Addressed cells keep their bright kind token, fitted label, state and hit rect; every other cell stays dim and unlabelled, publishes no hit rect, and is inert to keyboard navigation, clicking, hover reveal, selection, the label editor and the modifier wash, so a dim cell never lights up just because its module is in the rack. Cells draw where the geometry declares them, so an inventoried E4 reads as a dense dim matrix of its 128 LED cells rather than a ring. With no inventory the emission rule is the patch-derived one, and the master shows only the jacks the patch uses.
- **No patch, still a rack**: an inventory is a drawable rack on its own. With no patch loaded the pane paints the whole inventoried rack dim with every cell unaddressed and publishes no hit rects, while the pane title keeps naming the zoom, the fit that ran, the label presentation, the skeleton flag and the master model. Zoom, pan, the skeleton presentation, the label presentations and both fits stay live; with no written label to fit, the labels fit lands on the rack fit.
- **Unused elements**: every geometry-declared element renders even when the patch does not reference it — dimmed and unlabelled, with no hit rect — because the geometry decides what exists, not the patch. An unaddressed **rotary position** (a knob or encoder cell no component claims) draws the addressed face at a 0.75 alpha floor on the kind token, minus the washer ring at the full-detail step — the ring is what addressing adds, so the nut, the slot and a pot's base line are what carry it — so an unused pot or encoder reads as unused rather than merely unlit. Below an 18 pt face the reduced and centre-dot steps keep the addressed drawing at that same floor, because a ringless slot at the rack fit reads as a stray stroke rather than as hardware; the plain ring-plus-dot drawing therefore survives only as the sub-10 pt step. An unaddressed CV jack keeps its whole socket face, dimmed. Every other unaddressed element keeps the plain dim dot. The rule keys on the cell having no component rather than on the absence of a label, so an addressed element that merely lacks a label still draws its own marker and state. Unaddressed LEDs on fold-rule controllers stay suppressed (the fold covers their face); on a patch-derived chain the master faceplate is excluded from emission, while an inventory-driven chain draws it with the rest of its declared field. A cell's identity comes from the geometry data — an explicit element number and kind letter take precedence, the label is the fallback — and a cell with neither draws nothing on a patch-derived chain, because no token could ever reach it; the R2M/R2C serial bridges declare numbers but stay non-addressable, so they render without ever resolving a token.
- **Repeated instances**: repeated controllers render as separate faceplates, each titled with the controller name and instance number (`P2B8 1`, `P2B8 2`).
- **LEDs fold into their element**: an LED belonging to an element renders as part of it and never as a standalone cell. The binding follows the controller's physical design — B32, P2B8, and P4B2 button LEDs light the button face; each M4 LED fills the touch plate of its fader; each E4 encoder carries a ring of 32 LEDs; P8S8 slider LEDs light the slider track; master, G8, and X7 LEDs render beside their jack. An explicit patch pairing overrides the positional default; a pairing only counts when its parameter value is a bare LED token (`led = L4.23`), because the value is what the circuit writes to the register — a cable or expression (`led = _LED3_2_DRUMSEQ_STATE`) names a value and leaves the positional default in force, and the fold-rule face suppresses its positional LED twin in either case so no register can surface as its own cell.
- **LED colour and brightness**: rendering reflects the brightness and colour the patch writes to the LED registers. RGB controllers (M4, E4, master, G8, DB8E) render the patch-set colour; white-only controllers (B32) render brightness alone; an LED with no colour written renders in the device default. Static `ledcolor*`/`ledvalue*` sources (literals, constant expressions, single-hop constant cables) resolve at load into `Led { value, rgb }` through the manual's colour wheel — full-saturation hues on a wheel of period 1.2 running backwards through the hue circle, red at 0.8, so 0.2 cyan, 0.4 green, 0.6 yellow, 0.73 orange, 0.8 red, 1.0 magenta, 1.1 violet, 1.2 blue, and 1.4 repeats 0.2; dynamic sources fall back to white, B32 stays brightness-only, and toggles preserve `rgb`. Patch-driven LED colour is the one deliberate exception to theme-token-only colouring.
- **E4 rings**: each encoder's ring renders its own 32 LED registers (L1.1–L1.32 for the first, L1.33–L1.64 for the second, and so on), each segment showing that register's brightness and colour; the ring is never derived from the encoder's value. The ring's extent is the panel's measured ~24 mm square (32 segments at 2.76 mm pitch, 1.8 mm cells).
- **Master faceplate**: the rack starts with exactly one master faceplate — the model the patch resolved to, MASTER or MASTER18 — in its rack position, with that model's jacks, LEDs and button, and no separate CV I/O group. The two faces differ, not just in width: MASTER (8 HP) shows the 4×4 `I1..I8`/`O1..O8` jack grid with its LED matrix beside it, MASTER18 (6 HP) shows `O1..O8` plus its gate column — the `I1`/`I2` logic inputs and the `G1..G4` gate outputs, named with the tokens the patch language uses, so an `I1` marker lands on its own jack instead of back-filling onto `O1` — and has no LEDs. On an inventory-driven chain the faceplate draws that model's complete field (all sixteen jacks, the LED matrix and the SD button on MASTER; `O1..O8`, the gate column and the SD button on MASTER18), while a patch-derived chain draws only the cells the patch addresses. Input and output jacks stay distinguishable, and the pane title names the drawn model, because which of the two is on screen is the one thing the faceplate cannot show by itself. An element the resolved master has no cell for draws no cell — the view never invents a jack, and the `master_conflict` finding is what explains the absence.
- **Labels**: every referenced element shows its shift-aware label through the existing resolver (stored label for the layer, then layer 1, then the patch preamble, then the derived name), updating immediately when the shift layer changes. A label is fitted to its cell rather than clipped to a fixed font: the painter takes the largest step of a 10, 9, 8, 7, 6 pt monospace ladder at which the cell draws the whole label, wrapping at word boundaries, hard-breaking a single over-long word, and ellipsizing only at the 6 pt floor and only while three characters stay visible — a shorter fragment names nothing, so such a cell draws no label and leaves it to the hover reveal and the annotation. The in-cell state row yields to the label when a cell cannot hold both, and a fader's row additionally needs a text column that can hold two state characters. Nothing is drawn below 6 pt. Source headers and graph node titles show the circuit label override when present. The label store, active shift layer, and layer config are seeded into `App` at startup, so painters resolve labels from app state and never re-read the config file per frame. The centered single-field edit overlay reuses the same modifier hue for its hint.
- **Label presentation**: in-cell labels are fitted per cell as above; what no ladder step can draw whole is surfaced outside the rack. Three modes — `off` (cells only), `auto` (default: a side-bound callout for each explicitly written label whose cell has no in-cell layout — stored or patch preamble, never a derived token name, never an unaddressed element), `on` (every written label) — cycled with `a`, persisted as `[physical] labels`, and reported in the pane title. Because the default fit is the labels fit, `auto` is silent on a patch whose labels all fit. Callouts use the performance view's type (14 pt monospace headline, 11.2 pt state row) with a leader line to their cell, are placed by the proven side-bound stacking so they never overlap the rack or each other, and drop in a fixed family order (LEDs/jacks, buttons, switches, pots, faders) once the deepest band would pass 30 % of the pane — the focused cell and the selected circuit's cells never drop, and everything dropped stays reachable by hover. Hovering any element reveals its full label and state as a callout anchored to its cell, flipping side at the pane edge, in every mode and in skeleton; leaving the pane clears it. Nothing is drawn below 6 pt.
- **Fit**: the view opens at the **labels fit** — the greater of the whole-rack fit and the zoom every written label needs to be drawn whole, clamped to 25–400 %, so a dense patch opens readable and pans — centred on the pane on open, patch load, rack change, and pane resize. `Shift+F` applies that fit at any time and `g f` applies the rack fit (the whole-rack overview, where labels shrink away); the status bar and the pane title name which ran. Once the user zooms or pans (wheel, `+`/`-`, middle-drag) the automatic triggers leave the view alone until a fit key is pressed.
- **Shift**: with a shift active, elements of the active shift group get a bold border in the group color with a `[SHIFT n]` marker and all other elements dim.
- **Modifier wash**: with a modifier active, influenced cells render with a background wash in the modifier hue and unaffected cells dim slightly. The wash follows the held token while the mouse button is down and the latched token (`m`, Ctrl+Click) after release; `Esc` clears the latch. The wash is orthogonal to shift borders, so both coexist.
- **Interactions**: keyboard navigation between elements (`j`/`k` and the arrows when the rack fits), `Enter`/`Space` to toggle state, `Ctrl+Enter` to toggle the focused element's folded LED alone, the mouse wheel to adjust knobs and faders, the `m` latch, the `e` label editor, shift groups `1`–`4`, `Shift+F` to fit the written labels, `g f` to fit the whole rack, `a` to cycle the label presentation, and the selected-circuit highlight all live here. Pointing gestures are disambiguated by the hit cell and the modifier: a wheel over a knob, encoder, or fader adjusts its value by ±0.05, a wheel over the pane but not over an adjustable element zooms about the pointer, `Ctrl`+wheel zooms about the pointer anywhere, and a middle-drag pans — none of them selects or focuses. Clicking an element focuses it across surfaces — the cell stays highlighted, the source pane jumps to its occurrence, and the graph lights its register entity plus influence subtree with the camera panning onto it — and reports `Focused: <token>`; a click never toggles state. `Esc` clears an active shift or modifier first and closes the pane otherwise.
- **Minimap**: a 160 pt panel inset 8 pt from the pane's bottom-right, drawn whenever the pane has a rack — including when the whole rack already fits — because it is a place-finder rather than an overflow indicator. Its height follows the rack's aspect (56–120 pt), so a wide single-row case keeps the 56 pt floor and its modules get about 8.9 pt each: the map shows place and extent, never module names. It draws the case outline and one rect per module in `muted`, the focused element's module in `focus_border`, the part of the rack the pane shows as a viewport box in `accent` (clamped inside the map when everything is visible, so it reads as the whole rack), and the live marquee in `accent` while a drag is down. The panel is opaque over the rack it navigates and claims presses and the wheel before element hit-testing, so it behaves as a surface rather than an overlay: a click centres on the clicked rack point, a drag of three points or more fits the zoom to the dragged region. No new token — the three colours already exist in all three palettes — and no new pane-title segment, because the map is navigation chrome, not a state to report.
- **Pane chrome**: the pane draws the shared focus border and the title, which carries the view state — `Module UI · 149% fit(labels) · labels auto · skeleton off`, ellipsized to the pane width, with the zoom/fit segment (naming the fit that ran), the labels segment (only when not `off`), and the pan offset appearing only when meaningful.
- **Skeleton reference mode**: `s` swaps the full render for a pure geometry outline (case border, fold-bar dividers, mount regions, module frames, and element-cell markers) in the skeleton tokens. It is a presentation of the same layout, not a separate surface.
- **Zoom**: 100 % is true size — one millimetre is 3.7795 points, so a 25.4 mm module is 96 pt wide — and the supported range is 25 % to 400 %; `+` and `-` cycle the presets 75 percent, 100 percent, 150 percent, and 200 percent with wrap-around, stepping to the next preset in the direction of travel from the current (possibly fitted, off-ladder) zoom; the pane title reports the zoom and whether it is the fit value (`98% fit(labels)`).
- **Pan**: arrow keys pan the rack when it overflows its pane and fall back to element navigation when it fits; a middle-drag pans freely, and the wheel pans only as the overflow fallback while a wheel over a knob or fader adjusts its value.
- **Rack definition**: the rack is an ordered list of rows plus optional mount sections with auto-pack and per-module row overrides; absent config keeps a single-row case wide enough for the whole chain. A row may also name the modules it physically holds: a listed module is placed in that row in list order and `assign` never moves it, while every module the inventory leaves out is auto-packed in chain order and still honours `assign`. Auto-pack fills rows strictly top-to-bottom and always places a module wider than its row rather than dropping it.
- **Element state rendering**: each element renders its live state (composed button faces per above, other buttons and switches with a glyph, knobs and encoders with their face and, where the band holds it, a percentage, faders with a vertical track and a bar in the `fader_led_bar` token, CV I/O with its socket face and direction). Adjoined element-cell hit rects are clamped at draw time so distinct cells never publish overlapping rects at any zoom preset.
- **Border abutment and switch placement**: adjacent module borders abut exactly at every zoom preset; switch cells place per the controller's geometry data and never collapse onto a neighboring control's cell when geometry lacks a matching switch cell.

## Performance View

The Module UI's exploded-label reading mode (`p`): the rack shrinks to a compact
presentation at half the whole-rack fit, centred, and every written label that has no
in-cell layout is drawn as a large callout in the side field with a leader line back to
its cell, painted in the `performance_leader` token: light cyan in `classic`, chosen so a
leader never reads as a Cyan control cable or as one of the White module outlines, and
mid-gray in `mono`, distinct from the White headline text and the DarkGray dim chrome.
It is the same rack, the same cells and the same tokens — only the scale and the label
placement change.

- **Zoom**: the compact rack is the half fit multiplied by the Module UI's zoom, clamped
  at the whole-rack fit, so `+`/`-` and the wheel grow it from a quarter of the pane to
  the whole pane and it never overflows. No pan is needed or offered, and the zoom is
  shared: entering the view keeps the current zoom, leaving it keeps whatever the view
  set, so the two surfaces are one camera setting.
- **Labels follow the zoom**: a callout's size is the 14 pt headline times the zoom up to
  a 2× cap times the user's base scale — readable when the rack is small, never larger
  than the rack it describes. Headline is monospace, the state row is `0.8` of it with a
  9 pt floor, and the padding stays fixed so growth comes from the type and the row
  offset, not from the frame.
- **Base scale is the operator's knob**: `Shift`+`+`/`-` steps it 5 % at a time between
  50 % and 400 %, reports the result in the status line, and persists it as
  `[labels] performance_scale`. It exists because the honest tension in this view is type
  size against the side field the callouts need: at high zoom the field shrinks, and the
  operator — not a rule — decides how much label is still worth the space.
- **One size, two readers**: the effective size drives both the placement budget and the
  painter, so a label is never measured at one size and drawn at another; a scaled label
  cannot overlap its neighbour or the rack as a result. Annotations and the hover reveal
  outside this view keep their fixed 14 pt, because they are annotations on hardware, not
  the content of a reading view.

## Status Bar

A dark-gray band at the bottom, bordered and left-aligned. It shows the current status message, appends `| SHIFT n ACTIVE` in the group color when a shift is active, appends `| MOD B1.1 → N cells / M cables` in the modifier hue when a modifier is active (both can coexist), and permanently displays the current display setting as `Scale`. It also surfaces transient hints such as cable tension and latency summaries.

## File Picker

An overlay centered in the window, roughly 70 percent of the width and 50 percent of the height, with a blue-bordered block titled `File Picker`. Entries are listed with a `▶` marker on the selected row. Directories and `.ini` files are selectable, other files are not. When not at the filesystem root, the parent-directory entry is the first entry rendered as `..`; at the root no `..` entry appears. On Windows, a drive root also lists the other existing drives in place of the `..` entry, each rendered as a directory row labelled with its root spelling (`D:\`, `E:\`); they sit before the directory listing and stay visible while the filter is latched, and Enter on one switches to that drive. Other platforms show no drive rows, so the root listing is unchanged. Entries sort directories first, then `.ini` files. Favourited files and directories render in their distinct favourite tokens so the pinned section tells kinds apart at a glance.

## Source Viewer

Opened with `g` then `v`, the source viewer is a small-class pane: the header and status bands remain, the left big pane keeps the module UI, and the source viewer occupies a small pane on the right. An open file picker still has absolute precedence.

- **Adjustable split**: `[` and `]` move the left big-pane boundary in ten percent steps clamped to 30 to 70 percent, and `Alt+[` and `Alt+]` move the small-pane boundary. Both ratios persist across patch loads within a session.
- **Module UI pane**: the left big pane holds the module UI, with the focus token on its border while that pane is focused and the unfocused token otherwise.
- **Source pane**: internally split into a circuit sidebar, scrolling source content, and an optional minimap. The sidebar is about one fifth of the source-pane width with a minimum while retaining room for content. It is a blue-bordered `Circuits` block listing every section in parse order; repeated names are disambiguated as `copy`, `copy (1)`, `copy (2)`. The selected entry uses a muted backdrop; other entries are plain.
- **Focus emphasis**: the source content border and title use the focus token while that pane is focused and the unfocused token otherwise. `Tab` switches focus; `Esc` closes the viewer while preserving selection and source position.
- **Raw mode** (default): the content pane shows verbatim `.ini` lines, including comments and blank lines, with vertical scroll. The title is `Source [raw]`. `t` toggles to prettified mode without closing the viewer.
- **Prettified mode**: each circuit is rendered as a small box with a cap showing the circuit name in its kind color, one `key = value` line per setting with cyan keys and white values, and a base. Circuit frame colors reuse the component palette.
- **Selection highlights**: selected-token occurrences are yellow and bold; the current occurrence is yellow, bold, and reversed on dark gray. Boolean `select` spans are cyan, bold, and underlined; exact-value (`selectat`) spans are magenta, bold, and underlined. In prettified mode the same colors apply to values and token references.
- **Minimap**: when the loaded patch and window are wide enough, a `Map` column summarizes the full file. Plain lines use a muted dot; occurrence lines use a solid block in yellow; modifier lines use a shaded block in cyan for boolean or magenta for exact-value (combined lines are solid magenta). The visible viewport is shown as a reversed indicator and moves with source scroll. It hides when the window is too narrow.
- **Viewer status bar**: a dark-gray band with shortcut hints (`ESC` close, `j/k` scroll, `Up/Down` occurrence navigation, `Home/End` jumps, `t` toggle, `Tab` focus, `[ / ]` split) followed by any transient message so hints stay visible.
- **Empty states**: centered muted `No patch loaded` or `No circuits in patch` appears inside the source content border.
- **Live interaction**: the main window stays live while the viewer is open: toggles, shift groups, and scale work from either focus, and mouse clicks set focus to the clicked pane. Only conflicting navigation keys follow `Tab` focus.

## Signal-Flow Graph

Opened with `g` then `g`, the signal-flow graph is a big-class pane showing the patch's signal topology (circuits as nodes, virtual `_cable` connections as directed edges, and comment-banner groups as cluster containers). The header and status bands remain, and the rest of the band stays live alongside it.

- **Empty state**: with no patch loaded the surface shows the centered muted prompt `No patch loaded. Press 'l' to load.`
- **Clusters**: each banner group is a titled, plain-bordered container drawn as the padded union of its member nodes, so edges run behind the node frames. Members cohere toward the cluster centroid via a weak internal cohesion force so the group reads as a content container (force arrangement; the column arrangement draws the same container around its members without a cohesion force). Titles are fixed 12 pt screen-space text that never scales with zoom; they yield to boxes without room — a title paints only when the box's projected rect holds one title line plus the 3 pt top inset and room for three characters, so a box too small for that stays anonymous instead of showing an ellipsized fragment. In sections mode no container is drawn at all — the spec scenario "No cluster boxes drawn in sections mode" — because the lanes themselves already show each group as a contiguous band.
- **Edges**: cables render as polylines between ports, with the port areas covered by the node frames for a clean join. An edge's color is the cable kind of the producing circuit (declared `cable_kind` when present, otherwise name-substring inference): control in cyan, audio in green, midi in magenta, and unknown in dark gray, overridden by the red error token when a topology finding references the cable. Register edges (a circuit reading or writing a hardware register, directed by the catalog) render in the muted register token. Under an active select state, register edges whose circuit endpoint is classified `NotSelected` survive only when they reach a controller node. When the structural diff is shown, added or changed cables draw in the diff-added green and removed cables in the diff-removed magenta; error red still wins. Cable latency coloring (on by default, toggled by the `g c` prefix chord) replaces the kind color for non-error, non-diff cables with a blue to red ramp of five stops; back-edge cables always land on the hottest stop. Hovering a back-edge sink shows `reads _X 1 loop behind`.
- **Wiring-outlier detection**: a learned decision table classifies direct hardware bindings as implausible from binding features (distance, controller and rack flags, source and sink kind) with invariant guards applied at the call site and a preserved threshold fallback on a table miss. A second opinion z-scores each hardware token's influence size against per-kind corpus statistics and flags tokens beyond the band. Each finding is a warning topology finding so it lights the affected edge in red. Findings never block building or viewing the graph.
- **Nodes**: rounded frames titled with the circuit name, resolved store label, then nearest-upstream guessed label, then the raw name (in both full and filtered panes); repeated names append the instance index. Titles render at a fixed screen size and shrink to fit their frame with ellipsis, so zooming never changes label legibility. Circuit nodes use the white border and yellow title; controller nodes render in the controller token with a `P2B8 #1`-style title; input-jack and output-jack nodes render in their jack tokens with the register token as title. A left input port marks consumers and a right output port marks producers. A node whose circuit instance has processing disabled or whose section is classified `NotSelected` under an active select state renders dimmed; hover styling stays visible on dimmed nodes.
- **Groups**: circuits of one type collapse into a single box by default (`[graph] group_by = "type"`), titled `<circuit> ×<count>` (for example `encoder ×94` for the drum patch's encoder population); the `"run"` policy instead groups only same-type circuits that stack in the drawing or sit within two cable hops, so a group can mean a place. A group draws one box: when its members' union is narrow on at least one axis — a single column or a single row, however long — the box encloses them, and a two-dimensional spread draws one nominal node-sized box at the member centroid instead of covering the canvas; opening that box gathers its members into a compact grid on it, so a spread group expands where it was pressed instead of appearing to jump away from the pointer. A population below `[graph] min_group_size` (default 5) stays individual. The box wears the circuit's own chrome — `graph_node_border` over `graph_node_title` — and its label travels with its frame: the strongest class any member would have shown wins for both, in the surface's existing precedence (topology-error red > diff added/removed > selection or influence wash, taking the modifier hue while a modifier is latched > the circuit-kind frame), keeping the node path's thin-versus-thick border distinction scaled by zoom under the same floors. A collapsed group's label is its box's only text, so hovering peeks at its member labels; its cables are the members' aggregated, deduplicated fan-out, and an edge internal to a collapsed group is not drawn. Controllers and jacks are never grouped.
- **Layout arrangement**: the graph opens in the pane-aspect-aware sections arrangement by default: chains run in patch order as width-aware lanes packed left to right and wrapped into rows, the row target derived from the live graph pane's aspect, so the solved field tracks the pane instead of a fixed world width; banner groups read as density bands rather than drawn boxes. The first frame after a patch load adopts the pane aspect once (the load-time solve ran before any pane rect existed); a resize alone never re-solves. The deterministic column arrangement is retained — circuit nodes stack in dense-normalized depth columns (`0..N-1`) with width-aware, grid-snapped placement so nodes in a column never overlap; controller and input-jack nodes sit in a fixed left outer column and output jacks in a fixed right outer column. Within a column, nodes order by strict file order by default, or by crossing-minimization sweeps when `[layout] ordering = "barycenter"`. Pinned nodes hold their position as fixed anchors while the rest arrange around them. The force-directed solver is retained (spring convergence, tension, drag re-settle) and reachable via the `h` toggle, the `a` arrangement cycle, or `[layout] mode = "force"` (status `Layout: column` / `Layout: force` / `Layout: sections`). It is **non-overlapping at the shipped defaults**: no two node bodies intersect after a solve, after the re-settle a drag triggers, or in the column arrangement's pinned placement. Its repulsion is size-aware — inside a pair's required separation (`0.5·(w_i + w_j)`, up to ~480 for the widest bodies) a bounded linear penetration ramp pushes the pair apart, and beyond it the arrangement keeps its long-range inverse-square falloff with its own 120 cutoff, so the spread between frames that are already clear is unchanged and long chains cannot collapse. A bounded converging separation pass then enforces the invariant: it re-reads the whole pair set, sweeps in a cycling order while pairs persist, and stops only at zero overlapping pairs (cap 128 sweeps; the 511-body anchor needs 18). Per-cluster cohesion has a narrow legal band ≈[0.0063, 0.0068] and its default sits at the top of it — below the band a banner group's members interleave, above it the separation pass stops clearing its budget (`0.0069` needs ≈380 sweeps, `0.008` never converges within 512) — so the live cohesion row tops out at that ceiling rather than offering a regime where bodies stay overlapped (see the sliders panel below). **Sections mode** is the out-of-box arrangement (`h` toggles through column → force → sections; the `a` cycle is `Column-Strict → Column-Barycenter → Force → Sections`): one width-aware lane per circuit in patch order, packed left to right and wrapped into rows, so a 500-circuit patch reads as a roughly square field of lanes instead of a ribbon. Sections are never drawn objects — no banner-group rectangles appear in this mode — and they are read as *density*: because patch-order lanes keep each banner group's members adjacent, a group shows up as a contiguous band (a "Sternenhaufen in der Milchstrasse"). Fixed per-(group, row) anchors attract their members, cable springs pull across the bands, and size-aware repulsion keeps the bodies apart; a frame wider than its lane is clamped to the lane cap (240 world units) for both drawing and hit-testing, with its label ellipsized to fit. The layout follows the pane: the sections seed derives its lane row target from the live graph-pane aspect and adopts it once on the first frame after a patch load. Sections and force rendering are byte-identical to before, and the column arrangement keeps its own rendering wherever it is selected.
- **Sliders panel** (`S` on the focused graph pane): a small panel at the top-right of the graph pane whose three slider rows follow the active arrangement — plus an **Arrange** button. In the force arrangement the rows are repulsion (the gain on the size-aware ramp, `0.0..=3.0`, default 1.0), cohesion (the per-cluster strength, whose ceiling is the solver's own default by measurement: above it bodies stay overlapped, so the range never leaves the clearable band) and cable force (the existing tension, so `Alt+[`/`Alt+]` and the slider stay in sync); in sections the rows keep slice force (how hard a circuit holds its patch-order lane slot), section force (how tightly a banner group contracts onto its anchor) and the same cable row. The column arrangement has no forces, so `S` there lays out no panel and reports `Column arrangement has no forces to tune` instead; lowercase `s` keeps its sections-only toggle. Dragging a slider re-solves the active layout immediately and repaints; the panel rect consumes the pointer ahead of node-drag, marquee, and minimap, so a drag on a slider never grabs a node. A row commits only on a real user interaction — a press or drag on it, or a key on the focused row — because egui re-rounds a slider to its display precision on every frame, and that write-back would otherwise retune the knob and re-solve on the first painted frame. The **Arrange** button follows the arrangement: force re-solves from the seed and reports `Arranged (force)`, sections re-runs its solve from the current positions instead of the seed (an anneal, useful after manual drags) and reports `Arranged (sections)`. Slider values are session-only, like tension.
- **Settle on open**: a freshly opened graph settles visibly from a compact seed into its solved positions over half a second with a decelerating ease, then freezes; rebuilds, restores, and drags stay instant, and grabbing a node cancels the motion. Hover tracks the drawn (interpolated) positions throughout.
- **Interaction**: while the graph pane is focused it owns mouse input inside its slot. Pointer gestures are disambiguated by button and modifier: left-drag on empty canvas draws a translucent accent marquee (30-alpha fill, 1 pt accent stroke, reported from a 2 pt drag) that selects the nodes it covers; middle-drag and `Ctrl`+drag (Command on macOS) pan the camera; right-drag draws a zoom-to-rectangle frame — a 2 pt `graph_node_highlight` stroke with no fill, heavier than the selection marquee because its release moves the camera instead of selecting — whose release fits the camera to the world under the rectangle through the same fit the minimap region drag and `Shift+c` use, latches the zoom preset to that fit and reports `Zoom rectangle: world (min_x, min_y)-(max_x, max_y)`; a drag under 4 points on either axis does nothing, a right press on the minimap panel is refused, and `Esc` cancels a rectangle in flight. A `Ctrl` pan never marquee-selects, clears the committed selection, or grabs a node. Dragging a node repositions it; on release the layout locally re-settles around the node while distant nodes stay anchored, and the node auto-pins at the dropped position so the placement survives. `x` toggles processing for the hovered circuit instance; `p` toggles pin and unpin on the hovered node (the first circuit in file order is pinned by default). `c` centers the graph in the visible pane (pan only, zoom unchanged) and `Shift+c` fits and centers it against the published pane size, resetting the zoom preset to the fit index. `+` and `-` cycle the persistent camera zoom presets (the list floors at `0.03125`, exactly 2× deeper zoom-out than the previous minimum) and arrow keys pan the camera on overflow. `Alt+[` and `Alt+]` lower and raise cable tension and re-solve the layout live; the status bar reports the value and determinism holds per tension value (tension tunes the force arrangement; on the column arrangement the value is stored and reported while positions stay put). `h` toggles the layout arrangement through the column default, the force solver, and sections in turn, re-solving an open graph; `S` toggles the active arrangement's sliders panel (force or sections; the column arrangement has no forces and says so) and `Shift+A` follows the arrangement — force re-solves from the seed (`Arranged (force)`), sections re-runs its solve from the current positions (anneal, `Arranged (sections)`). `g s` opens the select-state overlay, `Shift+F` toggles the dependency filter on the hovered node (falling back to the shared circuit selection), and `Esc` clears the filter before it would close the slot. `Enter` on a collapsed group expands it in place and collapses it again (a click does the same), `o` isolates the hovered or selected group — its members plus their dimmed immediate neighbours under a refitted camera — and `Shift+O` toggles grouping for the whole graph. `Esc` closes the graph slot.
- **Minimap navigation**: the corner minimap is drawn at every zoom, not only when the layout overflows, so the viewport indicator is always readable; a layout that fits paints a box covering the map's inner area. Left-clicking pans the camera so the clicked world position becomes the viewport centre at the current zoom, and dragging a rectangle zooms the graph to fit that region (a drag under 3 px on either axis stays a click). The marquee is a translucent accent fill with a 1 px accent stroke, drawn over the dots and under the viewport box; `Esc` cancels it. While the map owns the drag the canvas marquee selects nothing, and the gesture never falls through to node selection or node drag.
- **Canvas and window**: the graph renders as an egui canvas inside its pane, or across the whole window when the window is the graph surface. Nodes, edges, cluster containers, and labels are painted from the shared scene description under the shared camera; hit rects are derived from the same camera so pointer handling stays aligned. The scene paints from the pane rect and window input maps back through the pane origin, so the pane and the window share one pointer path. The paint paths publish the visible pane size as `graph_canvas_px` every frame (pane rect / window canvas size), and the first-frame fit seeds against that real size rather than a fixed viewport. Every color derives from the active theme's semantic tokens with the existing precedence (error red > diff > latency ramp > cable kind) unchanged.
- **Desktop graph window**: the window opens at startup and is the only surface; no in-session key opens or closes it. It paints the same scene under the shared camera, so node positions, edges, and colors match the embedded tile; every interaction maps onto the same mutations. Canvas polish includes middle-drag and `Ctrl`+drag pan, right-drag zoom to a rectangle, cursor-anchored wheel zoom, marquee selection, a corner minimap with viewport indicator at every zoom (drag a rectangle in it to zoom to that region), and a hover tooltip showing the circuit name and latency. Clicking a node sets the shared circuit selection so the source viewer jumps and the module UI highlights the same node. All window colors derive from theme tokens; switching the theme re-themes window and tile together. The window never opens under tests.

## Select State

`g s` opens a centered overlay listing the patch's discovered select signals (register signals from `select`-style params and cable signals from the cable index) each with its inferred candidate values. The overlay is centered, about 60 percent by 70 percent, clamped and rounded, with a border in the validation modal border token, titled `Select state (N)`, with the hint `j/k:navigate [/]:cycle Esc:clear`.

- **Cycle**: `j` and `k` move between signals; `[`, `]`, and `Enter` cycle the selected signal's candidate value, writing the assumed state and rebuilding the graph so sections reclassify live. `Esc` closes the menu and clears the state.
- **Classification**: every section is labeled `Selected` (its select param matches the assumed value), `NotSelected` (the assumed value excludes it), or `Unknown` (no select-param match, always kept). Selected sections keep their full edges; `NotSelected` sections dim and lose their controller register edges except the shared cross-controller pair. An optional `hide_unselected` mode additionally drops `NotSelected` circuit nodes.
- **Status**: each cycle updates the status bar to `Select state: N selected / M unselected / K unknown`. The state is in-memory per session with no persistence and no `.ini` mutation.

## Patch Diff

Opened with `g` then `d`, the patch diff loads a second patch through the file picker and highlights the structural difference from the currently loaded patch. It is a read-only overlay on top of the graph and source surfaces.

- **Trigger**: `g d` opens the picker in diff mode; picking a second patch computes the added, removed, and changed cables and nodes. `d` toggles the overlay; `Esc` clears a component-scoped filter first, then hides the overlay.
- **Graph surface**: with the diff shown, edges whose cable was added or changed render in the diff-added token and removed cables in the diff-removed token. Topology-error red still takes precedence over the diff colors, and the diff colors take precedence over the cable-kind inference. A scoped diff filters the report so the graph highlights and the status hint's cable count match.
- **Nodes**: added or removed circuit nodes are distinguished alongside the edge highlights.
- **Status**: a trailing hint reports the diff scope and cable count in the status bar.

## Patch Validation

Loading a patch runs a schema-driven validation pass. Findings are sorted by line and column and each carries a severity (error, warning, or hint) plus a diagnostic code and message with its source span.

- **Modal**: when the load produces findings, a centered modal opens (about 60 percent by 70 percent, clamped, rounded border in the validation modal border token, titled with the counts). Each row reads `L{line}:{col} [E|W|H] [code] message` with the severity bracket in the error, warning, or hint color, the location in the text color, the code in muted, and the message in the text color; the selected row is highlighted with the selected-background token and non-selected rows dim. A fixed bottom hint lists `e` toggle, `j/k` navigate, `Enter` jump, `Esc` close.
- **Responsive**: in narrow windows the modal shrinks to near full width, mirroring the picker and overlay responsiveness.
- **Scope**: validation findings never block building or viewing the graph; they are informational feedback shown on load, and the same error red lights offending cables in the graph.

## Circuit Plugins

Users can extend the circuit schema without rebuilding by dropping TOML plugin files into the plugins directory (or a configured override; loading can be disabled). Each plugin file contributes one or more `[[circuit]]` tables that merge over the embedded schema: a plugin circuit wins on a name collision with a single warning per file, and a file that is malformed or missing the required `ramsize` is skipped with one warning and never aborts startup.

- **Format**: a circuit table declares `name` (case-insensitive), `category`, the required `ramsize`, optional `title` and `description`, optional rendering metadata `cable_kind` and `color`, and `inputs` and `outputs` parameter arrays. Each parameter carries `name`, `short`, `type`, optional `default`, and the `prefix`, `count`, and `start_at` expansion triple, so numbered plugin params expand through the same path as embedded ones.
- **`cable_kind`**: optional enum `control`, `audio`, `midi`, or `unknown` (case-insensitive). When declared it overrides the name-substring inference for edges produced by that circuit; when absent inference applies exactly as before.
- **`color`**: optional component-kind theme token name. When declared the graph node for that circuit uses it; when absent name-inference applies.
- **Merge rule**: plugin files apply in sorted-filename order, insert-or-override on collision, with a single shadow warning per file. Neutral defaults are applied by the schema layer, not the plugin loader.
- **Rendering precedence**: declared metadata feeds the same precedence chain: error red > diff colors > modifier hue > cable kind (now declared or inferred) > dim for disabled instances. Plugin circuits participate in RAM overflow validation and the latency cost model via their declared `ramsize`, so a plugin circuit can never silently disable RAM validation.

## Optimizer

Opened with `g` then `o`, the optimizer is a small-class pane: it proposes reorderings of the patch's section blocks that reduce forward-loop latency (the extra loop units a consumer reads from a producer that runs later in the scan). Each candidate is a section permutation scored by a cost model whose per-circuit average latency is proportional to the circuit's RAM size (overridable per circuit). The objective is a weighted blend of the summed and worst forward-loop latency; the pane shows the current weight. The module UI remains visible in the left big pane while the optimizer pane is open; the pane border uses the focus tokens.

- **Candidates**: banner min-sum (permutes within each banner group; degenerates to the whole file when the patch has no banners), global min-sum, and min-max. The search opens with a cheap ranking pass that targets back edges first, scales large patches via multilevel coarsening with banner groups as hints and variable-neighborhood refinement, and adds simulated annealing with a seeded PRNG. Each candidate is shown with its `before -> after` average and maximum latency summary. The identity ordering is always among the candidates.
- **Keys**: `j` and `k` move the selection, `Enter` previews, `r` restores the original order, `s` exports, `[` and `]` adjust the objective weight (0.0 is pure min-sum, 1.0 is pure min-max, blended in between; the pane owns these keys while focused and the status reports the weight, with candidates regenerating live), `Esc` closes the pane (restoring the file order when a preview is active).
- **Preview**: applying a candidate (clicking its row, or `Enter`) reorders sections in place and rebuilds the graph, so the latency ramp recolors live and the status bar reads `Preview: <label>`. While a preview is active, edges and node borders whose forward-loop latency got worse render red and better render blue against the file-order baseline (overriding kind, ramp, and patch-diff colors; error red, influence, and disabled dim still win). The camera refits the re-solved layout, the first circuit whose latency changed is selected so the source pane jumps and the module UI highlights with it, and focus stays on the optimizer pane so another row updates the diff and `r` still restores. The original order is remembered and restored on demand.
- **Export**: `s` writes a reordered copy to `<stem>-latopt.ini` next to the source file via the lossless writer (atomic write with an auto-suffix on collision); the status bar reports the export path. The loaded patch is never mutated.

## Processing Pause

Pressing `p` toggles a global pause of the simulated processing. While paused, all module-UI content renders dimmed, the header shows a `PROCESSING PAUSED` marker, and component mutations are blocked until `p` is pressed again. Geometry is unchanged while paused, so mouse hit-testing keeps working. Pause state resets on patch load. On the graph surface `p` instead toggles pin and unpin on the hovered node; processing pause is reached with `p` on every other surface.

## Empty State

With no patch loaded and no rack inventory configured, the main area shows the centered muted prompt `Press 'l' to load a patch`. A configured inventory fills it instead: the module UI paints the whole rack, dimmed and inert, so the case is visible before a patch is chosen.

## Visual Validation Provenance

Face correctness is proven by headless egui assertions: each surface's paint routine is driven through a plain `egui::Context` and the emitted shape and label lists are asserted for geometry and theme colors. The per-surface shape and label tests live with the painting code and the token-resolution matrix lives with the theme.

<!-- Last updated: 2026-10-04 · optimizer-preview diff (worse-red/better-blue edges and node borders vs the file-order baseline, camera refit, first-affected-circuit focus, click-row previews with optimizer focus retained); graph settle animation (500ms cubic ease-out from a compact seed on open, instant rebuilds, grab cancels); tree-derived guessed circuit labels with fixed screen-space label sizes (graph 12pt fitted, module cells 10pt constant across zoom); module-UI click is focus-across-surfaces, toggle stays on Enter/Space. -->
<!-- Last updated: 2026-10-12 · controller-geometry-fidelity: faceplate element geometry is measured (`tools/acquire_geometry.py` + verification) rather than assumed, so a family the panel stacks renders as one column at the panel's pitch (P2B8/P4B2/P10 pots, S10 rotary switches, E4 encoders) and a family the panel matrices keeps its rows and columns (P10's eight small pots); the E4/DB8E LED rings are the panel's measured ~24 mm squares; the DB8E encoder sits below its button grid. The Unused-elements bullet now records the as-built gap (bead droid_tui-xbm). -->
<!-- Last updated: 2026-11-01 · led-colour-manual-wheel: the scalar LED colour value now maps through the blue-7 manual's wheel (period 1.2, backwards through the hue circle, red at 0.8; 0.2 cyan, 0.4 green, 0.6 yellow, 0.73 orange, 1.0 magenta, 1.1 violet, 1.2 blue, 1.4 ≡ 0.2) instead of our own clamped red→magenta guess. -->
<!-- Last updated: 2026-10-13 · unreferenced-elements: every geometry-declared element renders (dimmed, unlabelled, never hit); stray fold-rule LEDs stay suppressed; full E4/DB8E rings complete; master faceplate excluded from emission. -->
<!-- Last updated: 2026-10-13 · shift-colour-module-ui: module-UI members tint ring/glyph in the active group token (shift_color slot + cell_visuals flag); non-members, unaddressed cells, and no-shift specs render exactly as before. -->
<!-- Last updated: 2026-10-13 · s10-switch-glyphs: S10 rotary switches render round (ON/OFF), toggles square; kind annotations drive the distinction, unannotated switches keep the toggle glyph. -->
<!-- Last updated: 2026-10-13 · sections-black-hole-solver: sections mode presents banner groups as density bands rather than drawn objects — width-aware patch-order lanes that wrap into rows, fixed per-(group,row) anchors drawing their members in, cable springs across the bands, size-aware repulsion, and no cluster rectangles; a frame wider than its lane is clamped to the lane cap for drawing and hit-testing. A `S` sliders panel at the top-right of the graph pane carries slice / section / cable sliders with live re-solve plus an Arrange button (`Shift+A`). Column remains the default. -->
<!-- Last updated: 2026-10-15 · force-arrangement-nonoverlap-and-sliders: the force arrangement is non-overlapping at the shipped defaults — size-aware repulsion (a bounded linear penetration ramp inside each pair's required separation, the long-range falloff retained beyond it), a bounded converging separation pass that sweeps until a fresh residual reads zero (cap 128, 18 sweeps on the 511-body anchor), and per-cluster cohesion with a narrow legal band ≈[0.0063, 0.0068] whose default sits at the top; the `S` sliders panel is arrangement-aware (force: repulsion / cohesion / cable; sections unchanged; the column arrangement lays out no panel and says so, lowercase `s` keeps the sections-only toggle), its rows commit only on real user interaction, and Arrange follows the arrangement (`Arranged (force)` from the seed, `Arranged (sections)` as an anneal). -->
<!-- Last updated: 2026-10-19T22:17:14+02:00 · cross-platform-builds: the file picker lists the other existing drives as directory rows when it sits at a Windows drive root — labelled with the root spelling (`D:\`), placed before the directory listing, kept visible while the filter is latched, and Enter switches drives; Linux and macOS roots render exactly as before, and no token, type or spacing value changed. -->
<!-- Last updated: 2026-11-01T02:30:00+01:00 · module-ui-label-fit: labels are fitted per cell by a 10 → 6 pt monospace ladder (word wrap, hard break for an over-long word, stacked glyphs in a tall-narrow fader column, an ellipsis only at the floor and only with three visible characters) instead of a fixed 10 pt font, the state row yields to the label, and the fit opens at the labels fit (`f`) with the whole-rack overview on `Shift+F` — named in the status bar and the pane title. `auto` annotates only written labels no step can draw whole, so it is silent on a patch whose labels fit; nothing is drawn below 6 pt. Fader cells now render their face and stacked label (`is_fader` had never been set from a loaded patch). -->

<!-- Last updated: 2026-11-01 · master-module-resolution: the master faceplate is the model the patch resolved to (MASTER 8 HP with its 4×4 jack grid and LED matrix, or MASTER18 6 HP with `O1..O8` and gate jacks), named in the pane title, and never invented where the model has no cell. -->

<!-- Last updated: 2026-11-01T22:59:49+01:00 · module-ui-rotary-visibility: the compact cell's state marker is a top-right corner mark clamped to a 6–9 pt band (a cell under 3 pt unclamped draws none, anything above keeps the 6 pt floor instead of losing the glyph, so an addressed rotary no longer goes blank at the smaller zoom presets); the marker paints last and the label text is clipped short of its column, because a fitted line spans the cell (melody3's E4 at 103 %: 6 pt `Encoder` in a 27 pt cell) and used to overdraw the glyph. An unaddressed rotary position draws a ring plus a centre dot (0.36 of the cell, 1.5 pt stroke, 0.75 alpha floor) rather than a 1 pt ring at half gamma, keyed on `component_index` instead of the label so an addressed element is never drawn as unused. No token, type or spacing value changed. -->

<!-- Last updated: 2026-11-02T01:52:13+01:00 · module-ui-rack-inventory: a configured `modules` list on `[[physical.rack.rows]]` now decides the rack — listed modules in row/list order with an unaddressed one keeping a full dimmed faceplate, patch modules absent from the inventory appended after them, the master always present and resolved from the patch or the default model. On an inventory-driven chain `rack_geometry` emits every declared cell of every module (identity-less ones included: the master's whole front, the R2M/R2C serial bridges, X7's `USB`), while addressed cells stay bright/labelled/hit-testable and the rest stay dim, unlabelled, rect-less and inert; with no inventory the patch-derived emission and the master suppression are unchanged. With an inventory and no patch the pane paints the whole rack dim with no hit rects, still naming zoom, fit, labels, skeleton and master in the title, and the labels fit lands on the rack fit. MASTER18's gate column now carries the token names `I1`, `I2`, `G1..G4` via declared element identity, so `I1` resolves to its own jack rather than `O1`. No token, type or spacing value changed. -->

<!-- Last updated: 2026-11-14 · cluster-title-legibility: banner-group (cluster) titles are fixed 12 pt screen-space text gated on the box's projected room (one title line plus the 3 pt top inset tall, three characters wide) instead of a zoom-scaled size with a 7 px floor, so a title no longer vanishes below zoom 0.58; the classic palette's `graph_cluster_title` moves ANSI Blue → LightBlue (2.44:1 → 6.45:1 on the black canvas) while `graph_cluster_border` stays Blue. Node labels were already fixed size. -->

<!-- Last updated: 2026-11-15 · graph-same-type-grouping: same-type circuits that stack in the drawing or sit within two cable hops collapse into one box per group titled `<circuit> ×<count>` in the circuit's own `graph_node_border`/`graph_node_title` chrome, the label carrying the same class as the frame under the surface's precedence (topology error > diff > selection or influence wash > circuit kind); hover peeks at the member labels, click/`Enter` expands in place, `o` isolates the group, `Shift+O` toggles grouping, and an edge internal to a collapsed group is not drawn. -->

<!-- Last updated: 2026-11-15T18:45:00+01:00 · minimap-region-zoom + same-type grouping: the group box is one per circuit type by default (type policy, run policy optional) with a thin-versus-spread extent rule; the minimap is always drawn and a dragged rectangle zooms to that region; the palette table is one source with mono's two signal-colour exceptions named; `fader-slot` and `led-ring` added to the token map. -->

<!-- Last updated: 2026-11-15T23:24:07+01:00 · faceplate-pot-jack-symbols: the Module UI's element list is now true — a pot draws a pot face (washer ring, hex nut, shaft, value slot on a 270° sweep, base line), an encoder the same face without the base line, a CV jack a bezel ring, filled mouth and cut cross — with detail on the drawn ring diameter (full at 18 pt, ring plus slot from 10 pt, ring plus dot below) and the label fitted to the `h − 0.66 w` band beneath the face. The unaddressed-rotary ring-plus-centre-dot rule now applies only below the reduced step; at full detail an unaddressed rotary drops the washer ring and an unaddressed jack keeps its whole face. New `geometry` token group for the symbol proportions; the `Knob / Encoder` glyph row, the composed-face anatomy bullet and the element-state bullet follow. No colour token changed. -->

<!-- Last updated: 2026-11-19T01:45:43+01:00 · view-maximize-and-performance-labels: the band has two maximize keys (`z` and `f`, same non-latching rules), the module UI’s labels fit and the graph’s dependency filter both sit on `Shift+F` (pane-scoped, so one glyph, one meaning per pane) and the rack fit moved to the `g f` chord. The performance view now zooms: the compact rack is `fit × 0.5 × zoom` clamped at the whole-rack fit, so `+`/`-` and the wheel scale it without a pan, and its callouts follow the zoom (14 pt × `min(zoom, 2)`) with an independent base scale on `Shift`+`+`/`-` (5 % steps, 50–400 %, persisted as `[labels] performance_scale`). Callout size is one number per frame shared by placement and paint, so a scaled label is never measured at one size and drawn at another; annotations and the hover reveal keep the fixed 14 pt. -->

<!-- Last updated: 2026-11-19T13:14:10+01:00 · performance-view-and-render-metrics-cleanup: the performance view has a section of its own now — the compact rack is the half fit times the shared zoom clamped at the whole-rack fit (no pan), callouts follow that zoom up to the 2× cap times the operator's base scale (`Shift`+`+`/`-`, 5 % steps, 50–400 %, persisted as `[labels] performance_scale`), and the effective size drives placement and paint together. Typography gains the callout ladder and the scale range as explicit tokens. Nothing token-related moved otherwise: the panel-surface render metrics the crate dropped had no colour, type or spacing behind it. -->

<!-- Last updated: 2026-11-19T13:45:36+01:00 · maintenance: the only change under a design surface since the 2026-11-19 performance-view pass is one attribute line in `src/gui/mod.rs` (`#[allow(unsafe_code)]` on the wgpu surface creation, part of the crate-wide `deny(unsafe_code)` rule) — no colour, type, spacing, motion or pane statement moved, so no section changed. Timestamp bumped so the derived-artifact chain stays newer than `src/`. -->

<!-- Last updated: 2026-12-12T15:31:12+01:00 · maintenance: no design surface changed since the 2026-11-19 pass (`git log --oneline --since=2026-11-19T13:45:36 -- src/` is empty), but a token-diff audit against the palette table found one token the document never carried — `performance_leader` (added by `be786a8` when the performance view gained its leader line, `src/theme.rs` `performance_leader: LightCyan, Reset, Gray`, consumed by `src/gui/physical.rs`). It now appears as `colors.physical.performance-leader`, in the Theming token enumeration, and in the Performance View statement that names what paints the leader; classic is unchanged and no other colour, type, spacing, motion or pane statement moved. -->

<!-- Last updated: 2026-12-12T21:05:00+01:00 · graph-view-aspect-and-zoom (apply findings): the out-of-box graph arrangement is the pane-aspect-aware sections arrangement, so the "Layout arrangement" statement now leads with it — lanes packed and wrapped under a row target derived from the live graph-pane aspect, one first-frame adoption per patch load, no re-solve on resize — and names the column and force arrangements as the retained alternatives reachable via `h`, the `a` cycle and `[layout] mode`. No colour, type, spacing, motion, radius or elevation token changed; banner containers stay a column/force-only visual, which is why the sections statement already says groups read as density. -->

<!-- Last updated: 2026-12-27T00:21:10+01:00 · graph-pointer-gestures + graph-group-gather: the signal-flow graph's Interaction statement now names the canvas pointer contract added by `f4ceb2e` — left-drag translucent accent marquee selection (2 pt minimum), middle-drag and Ctrl+drag (Command on macOS) camera pan that never marquee-selects, clears the committed selection or grabs a node, and right-drag zoom-to-rectangle (2 pt `graph_node_highlight` stroke, no fill; release fits through the same camera fit as the minimap region drag and `Shift+c`, latches the fit preset and reports the framed world bounds; under 4 pt on either axis does nothing, a right press on the minimap panel is refused, Esc cancels) — and the Desktop graph window canvas-polish list names the zoom rectangle and Ctrl pan beside middle-drag. The Groups paragraph already carried the spread-group gather from `aedfccc` (an opened spread card gathers its members into a compact grid on that card, so it expands where it was pressed) at commit time; no colour, type, spacing, motion, radius or elevation token changed, and `graph_node_highlight` already existed in every palette. -->
