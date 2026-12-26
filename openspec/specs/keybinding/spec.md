# Keybinding Specification

## Purpose

Vim-style prefix key system for the source viewer. The `g` key arms a prefix
mode with a lazy timeout; `g` + `v` opens the source viewer. While the viewer
is open, dedicated keys control scrolling, jumping, and closing.

## Requirements

### Requirement: Prefix key pattern for extensibility
The system SHALL use a prefix key pattern (`g` + action key) for extended commands to allow future expansion without conflicts. Single-key bindings remain for frequent actions.

#### Scenario: G prefix activation
- **WHEN** user presses `g`
- **THEN** the system enters prefix mode with status indicator "Prefix: g"

#### Scenario: Prefix timeout
- **WHEN** user presses `g` then waits more than 1 second without a second key
- **THEN** the prefix mode times out and returns to normal mode

#### Scenario: Esc cancels prefix
- **WHEN** user presses `g` then `Esc`
- **THEN** the prefix mode is cancelled immediately

#### Scenario: Non-matching key while prefix armed
Given prefix is armed
When user presses `h`
Then the prefix is cleared
And `h` processes as a normal key event

### Requirement: Source viewer shortcut
The system SHALL open the embedded source pane via `g` + `v`: while the prefix is armed, pressing `v` clears the prefix, opens the source viewer through `App::open_view` (it takes a small-class pane and focus), and initializes source state from the loaded patch. The initial position follows the selection rule (selected component's first occurrence, otherwise beginning of file).

#### Scenario: Open viewer with prefix
Given no prefix is armed
And a patch is loaded
When user presses `g` then `v`
Then `app.pane_holding(ViewType::SourceViewer)` is `Some`
And the source pane is focused with source content from the patch
And `app.prefix` is `None`

#### Scenario: Open viewer without patch
Given no patch is loaded
When user presses `g` then `v`
Then the source pane opens showing the empty-patch message

### Requirement: Signal-flow graph shortcut
The system SHALL open the signal-flow graph view via `g` + `g`: while the prefix is armed, pressing `g` clears the prefix and opens the graph view over the current patch (building the graph model, running the layout solver to convergence, and rendering nodes, edges, and clusters). The graph view renders in the native window.

#### Scenario: Open graph with g g
Given no prefix is armed
And a patch is loaded
When user presses `g` then `g`
Then the signal-flow graph view opens showing circuits as nodes and virtual cables as edges
And `app.prefix` is `None`
And the layout solver has run to convergence and frozen node positions

#### Scenario: Open graph without patch
Given no patch is loaded
When user presses `g` then `g`
Then the graph view opens showing the empty-patch message

#### Scenario: Close graph with Esc
Given the graph view is open
When user presses `Esc`
Then the graph view closes
And any selected component state stays unchanged

#### Scenario: Prefix keys remain distinct
Given prefix is armed
When user presses `g` then `v`
Then the source viewer opens (not the graph)
When user presses `g` then `g`
Then the graph view opens (not the source viewer)

#### Scenario: Existing keybindings preserved
All existing keybindings SHALL remain functional and unchanged while the graph view is closed; opening the graph view SHALL NOT alter shift group, scale, or picker state.

#### Scenario: g g opens the window when configured
Given the `gui` feature is always enabled and the `[gui] graph_window` toggle is removed
When user presses `g` then `g`
Then the graph surface opens in the native window, since the window is always present and there is no terminal tile

### Requirement: Viewer scroll controls
While the source pane is open, `j` SHALL scroll the source area down one line and `k` SHALL scroll up one line, with saturating arithmetic at 0 and clamping at the bottom of the content.

#### Scenario: Scroll viewer saturates at zero
Given viewer is open with scroll at 0
When user presses `k` (up)
Then the scroll position remains 0 (saturating)
When user presses `j` (down) three times
Then the scroll position is 3

#### Scenario: Arrow keys are not line scroll
Given viewer is open and focused
When user presses Up or Down
Then occurrence navigation runs (not one-line scroll)

### Requirement: Occurrence navigation keys
While the source pane is focused, Up SHALL move to the previous occurrence of the selected component, Down to the next occurrence, Home to the first, and End to the last, saturating at the bounds.

#### Scenario: Up/Down step occurrences
Given a component with three occurrences selected and cursor on the first
When user presses Down
Then the second occurrence scrolls into view
When user presses Up
Then the first occurrence scrolls into view

#### Scenario: Home/End jump to bounds
Given a component with occurrences selected
When user presses Home
Then the first occurrence is in view
When user presses End
Then the last occurrence is in view

### Requirement: View mode toggle key
While the source pane is open, `t` SHALL toggle between raw and prettified view modes.

#### Scenario: Toggle view mode
Given viewer is open showing raw text
When user presses `t`
Then prettified circuit blocks are shown
When user presses `t` again
Then raw text is shown again

### Requirement: Live panel interaction while viewer is open
While the source pane is open, component toggles (Enter/Space/click), shift-group changes (`1`–`4`), and scale (`+`/`-`) SHALL work regardless of viewer focus. Only conflicting navigation keys (`j`/`k`, Up/Down/Home/End) are routed by `ViewerFocus`; `Tab` switches focus.

#### Scenario: Panel keys work while source focused
Given viewer is open and source is focused
When user presses a digit, `+`, or Space on a hovered component
Then the shift group / scale / component state changes accordingly
And selecting a component scrolls the source view to its first occurrence

### Requirement: Esc cancels prefix without clearing shift group
`Esc` while the prefix is armed (and the viewer is closed) SHALL cancel the prefix without other side effects; it does not clear the active shift group.

#### Scenario: Cancel prefix with Escape
Given prefix is armed
And shift group 3 is active
When user presses `Esc`
Then `app.prefix` becomes `None`
And `app.active_shift` remains `Some(Group3)`

### Requirement: Resize mode activation
The system SHALL provide a resize mode activated via the `g r` key sequence. Resize mode allows module dimension adjustment via arrow keys.

#### Scenario: Enter resize mode
- **WHEN** user presses `g` then `r`
- **THEN** the system enters resize mode with status "RESIZE MODE (proportional)"

#### Scenario: Resize mode with free proportion
- **WHEN** user holds Shift while pressing `g r`
- **THEN** the system enters resize mode with status "RESIZE MODE (free)"

#### Scenario: Exit resize mode
- **WHEN** user presses `Esc` in resize mode
- **THEN** the system exits resize mode and returns to normal mode

### Requirement: Arrow key resize controls
While in resize mode, arrow keys SHALL adjust the selected module's dimensions. The behavior depends on whether proportional or free proportion mode is active.

#### Scenario: Right arrow in proportional mode
- **WHEN** user presses Right arrow in proportional resize mode
- **THEN** both width and height increase by one unit maintaining aspect ratio

#### Scenario: Left arrow in proportional mode
- **WHEN** user presses Left arrow in proportional resize mode
- **THEN** both width and height decrease by one unit (not below minimum)

#### Scenario: Up/Down arrows in free proportion mode
- **WHEN** user presses Up/Down arrows in free proportion mode
- **THEN** only height increases/decreases without affecting width

#### Scenario: Left/Right arrows in free proportion mode
- **WHEN** user presses Left/Right arrows in free proportion mode
- **THEN** only width decreases/increases without affecting height

### Requirement: Existing keybindings preserved
All existing keybindings SHALL remain functional and unchanged. New resize mode bindings SHALL NOT conflict with existing shortcuts.

#### Scenario: Legacy navigation works
- **WHEN** user presses `j`/`k`/arrows outside resize mode
- **THEN** component navigation functions as before

#### Scenario: Legacy toggle works
- **WHEN** user presses Enter/Space or clicks on a component outside resize mode
- **THEN** component toggling functions as before

#### Scenario: Legacy picker works
- **WHEN** user presses `l` outside resize mode
- **THEN** file picker opens as before

### Requirement: Status bar mode indication
The system SHALL display the current mode in the status bar to provide clear feedback about available keybindings.

#### Scenario: Normal mode indicator
- **WHEN** in normal mode with no patch loaded
- **THEN** status shows "Press 'l' to load a patch"

#### Scenario: Resize proportional mode indicator
- **WHEN** in resize mode (proportional)
- **THEN** status shows "RESIZE MODE (proportional) - Arrows: size, Esc: cancel"

#### Scenario: Resize free mode indicator
- **WHEN** in resize mode (free proportion)
- **THEN** status shows "RESIZE MODE (free) - Arrows: width/height, Shift+Arrows: opposite dim, Esc: cancel"

### Requirement: Split ratio keys
When any view is open in the right column, the `[` and `]` keys SHALL adjust the horizontal split ratio between the left panel pane and the right column.

#### Scenario: Widen right column
- **WHEN** the user presses `]`
- **THEN** the right column widens by 10% and the panels column shrinks accordingly

#### Scenario: Narrow right column
- **WHEN** the user presses `[`
- **THEN** the right column narrows by 10% and the panels column widens accordingly

#### Scenario: Ratio clamped
- **WHEN** the user adjusts past either bound
- **THEN** the ratio stops at 30% / 70% for either side

#### Scenario: No right column
- **WHEN** no view is open in the right column
- **THEN** pressing `[` or `]` has no effect on layout state

### Requirement: p toggles global processing pause

`p` SHALL toggle global processing pause from anywhere outside the picker (mirroring the global `q`/`l` keys), each toggle producing a status message.

#### Scenario: p pauses globally

- **WHEN** the user presses `p` with processing enabled
- **THEN** processing pauses and the status bar shows the paused state.

#### Scenario: p resumes

- **WHEN** the user presses `p` with processing paused
- **THEN** processing resumes.

### Requirement: x toggles hovered circuit processing in graph

`x` SHALL toggle processing for the hovered graph node's circuit instance while the graph surface is open, rebuilding the graph and recomputing influence. With no node hovered it is a no-op with no status message.

#### Scenario: x acts on hovered node

- **WHEN** the graph surface is open and a node is hovered
- **THEN** `x` toggles that circuit instance's processing state.

#### Scenario: x without hover is a no-op

- **WHEN** the graph surface is open and no node is hovered
- **THEN** `x` changes nothing.

### Requirement: Physical-view navigation keys

The system SHALL provide keys to pan the physical view when the rack overflows the pane, to change zoom, to fit the rack to the pane, and to toggle the skeleton reference mode. Overflow SHALL be judged against the pane the module UI is actually drawn in, not against a stored viewport size, so panning works whenever the drawn rack exceeds the pane on the pressed axis. The system SHALL provide two fit keys for the module UI pane: `Shift+F` SHALL apply the label fit (the larger of the whole-rack fit and the zoom every written label needs, clamped to the supported range) and `g f` SHALL apply the rack fit (the whole-rack fit alone). The status report SHALL name which fit applied.

`f` no longer applies a fit: it is the band's maximize (see "Pane layout keys"), and `Shift+F` is free for the labels fit because shifted glyphs are distinct keys. The three fit scenarios below keep their historical headings; read `Shift+F` in the first two as the labels fit and `g f` in the third as the rack fit.

#### Scenario: Pan keys move the viewport

- **WHEN** the rack is larger than the pane and the user presses a pan key
- **THEN** the viewport offset moves in the corresponding direction without changing zoom, and the status reports the offset

#### Scenario: Pan keys are inert on a fitting rack

- **WHEN** the drawn rack fits the pane on an axis and the user presses the pan key for that axis
- **THEN** the view does not move and the key falls through to its navigation meaning

#### Scenario: Fit key applies the label fit

- **WHEN** the user has zoomed and panned and then presses `Shift+F`
- **THEN** the view applies the label fit — every written label fits its cell — and the status reports `fit(labels)`

#### Scenario: Fit key returns to the fitted view

- **WHEN** the user has zoomed and panned and then presses a fit key
- **THEN** the rack is scaled to that fit and centred, and the status reports which fit applied

#### Scenario: Shift+F applies the rack fit

- **WHEN** the user presses `g f` with a module UI pane open
- **THEN** the view fits the whole rack to the pane, centring it, and the status reports `fit(rack)`

#### Scenario: g f without a module UI pane

- **WHEN** the user presses `g f` and no pane shows the module UI
- **THEN** the band is unchanged and the status reports that no module UI pane is open

#### Scenario: f no longer fits

- **WHEN** the module UI pane holds focus and the user presses `f`
- **THEN** the band maximizes and the zoom does not change

#### Scenario: Skeleton toggle switches presentation

- **WHEN** the user presses the skeleton-toggle key
- **THEN** the main view switches between full and skeleton presentation of the same layout, and back.

### Requirement: Carousel rotation keys

The system SHALL provide `Tab` and `Shift+Tab` to cycle views through the right-column slots. `Tab` cycles forward (graph → source viewer → physical → graph...); `Shift+Tab` cycles backward.

#### Scenario: Tab cycles forward
- **WHEN** the right column contains the graph view and the user presses `Tab`
- **THEN** the graph slot is replaced with the source viewer

#### Scenario: Shift+Tab cycles backward
- **WHEN** the right column contains the source viewer and the user presses `Shift+Tab`
- **THEN** the source viewer slot is replaced with the graph view

### Requirement: Vertical split toggle (retired)

The `\` split and the quad view (`g q`) were retired with the class-based pane layout: `\` is unbound and the split was never painted (it only flipped a flag nothing read). This requirement is retained as history and SHALL NOT be reimplemented without a new change proposal.

#### Scenario: Backslash is unbound
- **WHEN** the user presses `\`
- **THEN** nothing happens (no split, no status message)

### Requirement: Zoom family keys

The system SHALL consolidate zoom-like actions onto `+`/`-` with modifier variants:
- `+`/`-` (no modifier): scale the focused pane (the module UI steps its zoom presets when the module UI is focused, the graph camera zooms when graph is focused).
- `Shift++`/`Shift+-`: scale the other (non-focused) pane.
- `Alt+[`/`Alt+]`: adjust cable tension when graph has focus.

#### Scenario: Scale focused pane
- **WHEN** the graph pane is focused and the user presses `+`
- **THEN** the graph camera zooms in

#### Scenario: Scale other pane
- **WHEN** the graph pane is focused and the user presses `Shift++`
- **THEN** the panel pane scale increases

#### Scenario: Module UI zooms in presets

- **WHEN** the module UI pane is focused and the user presses `+`
- **THEN** the view steps to the next zoom preset above the current zoom, where the presets are multipliers of the true-1:1 baseline

#### Scenario: Module UI zoom wraps at the ends

- **WHEN** the module UI is at its largest preset and the user presses `+`
- **THEN** the view wraps to the smallest preset

### Requirement: Graph centering and fit keys

The graph surface SHALL bind `c` to center the graph (pan so the drawn content's center lands at the visible pane's center, keeping the current zoom) and `Shift+c` to fit-and-center (reframe the whole graph against the visible pane). The latency coloring toggle SHALL move from bare `c` to the `g c` chord. Bare `c` on surfaces other than the graph SHALL keep its existing meaning, if any.

#### Scenario: c centers the graph

- **WHEN** the graph surface is open and focused and the user presses `c`
- **THEN** the graph camera pans to center the drawn content in the visible pane and the zoom is unchanged

#### Scenario: Shift+c fits and centers the graph

- **WHEN** the graph surface is open and focused and the user presses `Shift+c`
- **THEN** the graph camera refits to frame the whole graph in the visible pane, centered

#### Scenario: g c toggles latency coloring

- **WHEN** the graph surface is open and the user presses `g` then `c`
- **THEN** latency coloring toggles and the status line reports the new state

#### Scenario: Non-matching key while prefix armed

- **WHEN** the g-prefix is armed and the user presses a key other than the known chords
- **THEN** the prefix is cleared and the key processes as a normal key event, so `g c` is the only way bare `c` toggles latency coloring while the chord list includes it

### Requirement: Graph arrange key

The graph pane SHALL bind `a` (no modifiers) to the arrange action: apply the active arrangement and refit; repeat presses cycle the arrangement algorithms.

#### Scenario: Help documents the key

- **WHEN** the user opens the graph help view
- **THEN** the key table lists `a` with its arrange/cycle meaning.

### Requirement: Upload keybindings

The app SHALL bind `U` (Shift+u) to opening the upload confirm modal, `y` / `n` to send / cancel inside it, and document all three in help.

#### Scenario: Help documents the keys

- **WHEN** the user opens the help view
- **THEN** the key table lists `U` with its upload meaning and the modal keys.

### Requirement: Help modal keybinding

The system SHALL open a floating help modal on `?` showing the keybindings for the current active view. The modal SHALL close on `Esc`, on `q` (without quitting the app), or on a mouse click outside the modal.

#### Scenario: Open help from the panels view
- **WHEN** the user presses `?` in the main panels/physical view
- **THEN** a floating help modal opens listing the main-view keybindings

#### Scenario: Help content follows the active view
- **WHEN** the user presses `?` while the graph surface is open
- **THEN** the help modal lists the graph-surface keybindings

#### Scenario: Esc closes help
- **WHEN** the help modal is open and the user presses `Esc`
- **THEN** the modal closes and the underlying view is unchanged

#### Scenario: q closes help without quitting
- **WHEN** the help modal is open and the user presses `q`
- **THEN** the modal closes and the app does not quit

#### Scenario: Click outside closes help
- **WHEN** the help modal is open and the user clicks outside the modal
- **THEN** the modal closes

#### Scenario: Click inside keeps help open
- **WHEN** the help modal is open and the user clicks inside the modal
- **THEN** the modal stays open

### Requirement: Help modal content reflects live bindings

The help modal opened by `?` SHALL list the keybindings that the handler actually binds for the active view. Every view the modal can describe (Module UI, Source Viewer, Signal-flow Graph, Validation, Optimizer, File Picker) SHALL have a non-empty keybinding table whose rows name the keys the handler dispatches for that surface, including prefix chords (`g s` select-state menu, `g f` rack fit), surface toggles (`\` left-pane split, `h` graph layout mode, `Shift+F` dependency filter, `i` influence filter, the module UI's label presentation and `Shift+F` labels fit), focus cycling (`Tab`/`Shift+Tab`), the band's `f`/`z` maximize, and modifier-qualified keys (`Alt+[`/`Alt+]` cable tension, `Shift`+`+`/`-` label scale) where the handler binds them. Rows SHALL use the key's actual modifier-qualified form rather than an unqualified lookalike.

#### Scenario: Panels table lists split, select-state, and focus keys

- **WHEN** the user opens help from the panels/physical view
- **THEN** the table includes `\` (toggle left-pane vertical split), `g s` (open select-state menu), and `Tab`/`Shift+Tab` (cycle pane focus)

#### Scenario: Graph table lists layout, filter, and tension keys

- **WHEN** the user opens help from the graph surface
- **THEN** the table includes `h` (toggle column/force layout), `Shift+F` (dependency filter), `i` (influence filter), `g s` (select-state menu), and `Alt+[`/`Alt+]` (cable tension)

#### Scenario: Physical table lists zoom, pan, and navigation keys

- **WHEN** the user opens help from the physical rack view
- **THEN** the table includes `+`/`-` (zoom presets), `Shift+F` (labels fit), `g f` (rack fit), `f`/`z` (maximize), the label-presentation key, the wheel and middle-drag gestures, arrow keys (pan rack), and `j`/`k` (navigate)

#### Scenario: Every view has a non-empty table

- **WHEN** the user opens help from any view
- **THEN** the modal shows at least the view title and one keybinding row

### Requirement: Pane layout keys

The system SHALL bind `z` and `f` to toggle the maximize of the focused pane, `Alt+b` to exchange the big pane's view with the focused pane's view, and `Alt+s` to exchange the two small panes. Both maximize keys SHALL mean the same thing with the same clearing rules (a second press, a focus change, or `Esc` restores the arrangement) and SHALL work in every pane and for every view. These keys SHALL apply in the main band and SHALL NOT fire while the file picker, the validation modal, the label overlay, or the help modal has focus. The help modal tables SHALL list all four keys.

#### Scenario: z toggles maximize
- **WHEN** the user presses `z`
- **THEN** the focused pane maximizes, and pressing `z` again restores the split

#### Scenario: f toggles maximize
- **WHEN** the user presses `f` with any pane focused
- **THEN** the focused pane maximizes, and pressing `f` again restores the split

#### Scenario: f clears like z
- **WHEN** a pane is maximized with `f` and the user presses `Tab` or `Esc`
- **THEN** the maximize clears and the arrangement returns, exactly as after `z`

#### Scenario: Alt+b swaps big with the focused pane
- **WHEN** the user presses `Alt+b` with a small pane focused
- **THEN** the big pane's view and the focused pane's view exchange places

#### Scenario: Alt+s swaps the small panes
- **WHEN** the user presses `Alt+s`
- **THEN** the two small panes exchange views

#### Scenario: Overlays take priority
- **WHEN** the help modal is open and the user presses `z`
- **THEN** the maximize does not toggle and the modal handles the key

#### Scenario: The picker keeps f
- **WHEN** the file picker holds focus and the user presses `f`
- **THEN** the picker toggles the favourite on the highlighted entry and the band is unchanged

#### Scenario: Help lists the layout keys
- **WHEN** the user opens help with `?`
- **THEN** the table lists `z`, `f`, `Alt+b`, and `Alt+s`

### Requirement: Performance-view label-scale keys

While the module UI shows the performance view, `Shift`+`+` and `Shift`+`-` SHALL
step the callout labels' base scale by 5 % each press, clamped to 50 % and 400 %,
and the status line SHALL report the resulting scale. At the clamp the key SHALL
be a no-op that still reports the limit. The same keys SHALL keep their existing
meaning everywhere else: `Shift`+`+`/`-` on the graph pane scales the other
pane's zoom, and on any other pane they do nothing.

Plain `+`/`-` SHALL keep the zoom meaning they have in that view (see
"Performance-view zoom"); the shifted pair is the only label-scale binding.

#### Scenario: Shift+plus enlarges the labels

- WHEN the performance view is open and the user presses `Shift`+`+`
- THEN every callout's base scale grows by 5 % and the status reports the new percentage

#### Scenario: Shift+minus shrinks the labels

- WHEN the performance view is open at 100 % and the user presses `Shift`+`-`
- THEN every callout's base scale drops to 95 % and the status reports it

#### Scenario: The clamp holds

- WHEN the base scale is 400 % and the user presses `Shift`+`+` again
- THEN the scale stays at 400 % and the status reports the limit

#### Scenario: Other surfaces are unchanged

- WHEN the graph pane or the source viewer holds focus and the user presses `Shift`+`+`
- THEN the performance label scale does not change and the focused pane keeps its own meaning for the key

### Requirement: Performance-view keybindings

The Physical pane SHALL bind `p` (no modifiers) to opening the performance view and provide a reset key restoring element states; `Esc` SHALL leave the performance view. All other panes keep their existing `p` meaning.

#### Scenario: Help documents the keys

- WHEN the user opens the module-UI help view
- THEN the key table lists `p` with its performance-view meaning and the reset key with its restore meaning.

### Requirement: LED toggle chord on the module UI

While the module UI pane is focused, `Ctrl+Enter` SHALL toggle the focused element's folded LED without changing the element's own state, and `Enter`/`Space` SHALL continue to toggle the element only. With no folded LED bound to the focused element the chord SHALL be a silent no-op, and while processing is paused it SHALL change nothing. The help modal's Module UI table SHALL list the chord.

#### Scenario: Chord toggles only the LED

- **WHEN** the module UI is focused, an element with a folded LED is hovered, and the user presses `Ctrl+Enter`
- **THEN** the folded LED's state toggles, the element's own state is unchanged, and the status bar reports the LED token and its new state

#### Scenario: Enter does not toggle the LED

- **WHEN** an element with a folded LED is hovered and the user presses `Enter` or `Space`
- **THEN** the element's own state toggles and its folded LED's state is unchanged

#### Scenario: No folded LED is a no-op

- **WHEN** the focused element has no bound LED and the user presses `Ctrl+Enter`
- **THEN** nothing changes and no status message is produced

#### Scenario: Paused blocks the chord

- **WHEN** processing is paused and the user presses `Ctrl+Enter` on an element with a folded LED
- **THEN** the LED's state is unchanged

#### Scenario: Help lists the chord

- **WHEN** the user opens help with `?` from the module UI
- **THEN** the Module UI key table lists `Ctrl+Enter` with its LED-toggle meaning

### Requirement: Label presentation key on the module UI

While the module UI pane holds focus, `a` SHALL cycle the label presentation through `off` → `auto` → `on` → `off`, report the resulting mode, and persist it as the `[physical] labels` setting. With any other pane focused, `a` SHALL keep its existing meaning, and the help modal's Module UI table SHALL list the new binding.

#### Scenario: Cycling reports the mode

- **WHEN** the module UI is focused and the user presses `a`
- **THEN** the presentation advances to the next mode and the status names it

#### Scenario: The mode survives a restart

- **WHEN** the user selects a presentation and starts the application again
- **THEN** the selection is still in effect

#### Scenario: Help lists the binding

- **WHEN** the user opens help with `?` from the module UI
- **THEN** the Module UI key table lists `a` with its label-presentation meaning

### Requirement: Graph grouping keys

The graph pane SHALL bind `o` (no modifiers) to isolate the hovered or selected group, `Enter` to expand or collapse the hovered group, and `Shift+O` to toggle grouping for the whole graph. `o` and `Enter` SHALL be silent no-ops when no group is hovered or selected. The `g o` prefix chord SHALL keep opening the optimizer and SHALL NOT be shadowed by the bare `o` binding. The help modal's graph table and the user manual SHALL list all three keys.

#### Scenario: Help documents the grouping keys

- **WHEN** the user opens the graph help view
- **THEN** the key table lists `o` (isolate group), `Enter` (expand or collapse group), and `Shift+O` (toggle grouping)

#### Scenario: Isolate without a group is inert

- **WHEN** the user presses `o` with no group hovered or selected
- **THEN** nothing changes and no status message is reported

#### Scenario: The g o chord still opens the optimizer

- **WHEN** the g-prefix is armed and the user presses `o`
- **THEN** the optimizer pane opens as before, and the isolate binding does not fire

#### Scenario: Expansion without a group is inert

- **WHEN** the user presses `Enter` with no group hovered
- **THEN** nothing changes and no status message is reported

### Requirement: Minimap drag gesture

The graph pane SHALL treat a drag inside the minimap as a region-zoom gesture: press anchors, drag tracks a marquee, release fits the camera to that region, and a drag shorter than three pixels on either axis stays a click-to-pan. `Esc` SHALL cancel an active marquee without closing the graph. The help modal's graph table and the user manual SHALL document the gesture.

#### Scenario: Help documents the gesture

- **WHEN** the user opens the graph help view
- **THEN** the key table lists the minimap drag as "zoom to dragged region"

#### Scenario: Escape cancels without closing

- **WHEN** the user presses `Esc` while a minimap marquee is active
- **THEN** the marquee is discarded and the graph pane stays open

### Requirement: Module UI camera keys

On the module UI pane, `c` SHALL centre the view on the focused element at the current zoom, and SHALL centre the rack when no element is focused. `Shift+C` SHALL apply the labels fit and SHALL clear the manual-navigation latch, so the automatic fit triggers — view open, patch load, rack change, pane resize — fit the view again. Both keys SHALL be silent no-ops on every other pane, and the help table for the pane SHALL list both, alongside the minimap's click and drag gestures.

The pair SHALL mean on the module UI what it already means on the signal-flow graph: bare `c` centres, `Shift+C` refits.

#### Scenario: c centres the focused element

- **WHEN** an element is focused on the module UI and the view has been panned away from it, then `c` is pressed
- **THEN** the pane pans so that element sits at the pane's centre, and the zoom does not change

#### Scenario: c with nothing focused centres the rack

- **WHEN** no element is focused and `c` is pressed
- **THEN** the rack is centred in the pane at the current zoom

#### Scenario: Shift+C re-arms automatic fitting

- **WHEN** the user has panned or zoomed by hand, which latches the view against automatic fits, and then presses `Shift+C`
- **THEN** the labels fit is applied immediately and a later patch load or pane resize fits the view again without another keypress

#### Scenario: The keys do not leak to other panes

- **WHEN** `c` or `Shift+C` is pressed while the source viewer, the graph, the picker or the optimizer holds focus
- **THEN** the module UI's camera does not move and the focused pane keeps its own meaning for those keys

#### Scenario: The help table documents the pair

- **WHEN** the help modal is opened with the module UI focused
- **THEN** it lists `c` as centring the focused element and `Shift+C` as fitting and re-arming, and it lists the minimap's click and drag gestures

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

## Design Decisions

- Decision 1: Lazy timeout check (no background timer). Rationale: the app is event-driven; checking expiry on the next keypress avoids threading complexity and keeps the event loop simple. A stale prefix that nobody presses is harmless.
- Decision 2: `Esc` cancels prefix without clearing shift group. Rationale: shift group activation is an independent concern from prefix mode. Cancelling a mistaken `g` press should not disturb an active shift view.
- Decision 3: `g` + `v` chosen for viewer (not `g` + `s` or `g` + `p`). Rationale: `v` is mnemonic for "viewer" and avoids collision with potential future `g` + `s` (save/search) bindings.
- Decision 4: Scroll uses `u16` saturating arithmetic. Rationale: prevents underflow on decrement at 0, avoids panic on overflow at max.
