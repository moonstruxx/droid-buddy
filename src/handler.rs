use std::time::{Duration, Instant};

use crate::app::Rect;
use egui::{Modifiers, PointerButton};
use winit::event::WindowEvent;
use winit::keyboard::NamedKey;

use crate::gui::ViewerFrame;
// Production: the module UI's and the picker overlay's input reports are applied
// from the paint layer (`gui::paint_panes` / `gui::paint_overlays`), not from the
// window frame. `MAX_ZOOM_STEP` bounds one wheel/key zoom step (D5).
use crate::gui::{PhysicalFrame, PickerFrame, MAX_ZOOM_STEP};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyCode {
    Char(char),
    Enter,
    Esc,
    Backspace,
    Tab,
    BackTab,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEvent {
    pub code: KeyCode,
    pub modifiers: Modifiers,
}

impl KeyEvent {
    pub fn new(code: KeyCode, modifiers: Modifiers) -> Self {
        Self { code, modifiers }
    }

    /// Convert the parts of a winit keyboard event into the neutral shape the
    /// handler binds. Produced characters become `Char` (shifted glyphs arrive
    /// as their symbol, e.g. `?` for Shift+/), named keys map to the matching
    /// code, and Shift+Tab becomes `BackTab`.
    /// Control maps to ctrl+command (the handler treats the pair as one), Super
    /// to `mac_cmd` only. Multi-character composition and unbound keys map to
    /// `None`, as do release events. winit reports modifiers via
    /// `ModifiersChanged` rather than on the key event, so the loop tracks the
    /// current state and passes it in. The parts API exists because
    /// `winit::event::KeyEvent` carries a private field and cannot be
    /// constructed outside winit.
    pub fn from_winit_parts(
        logical_key: &winit::keyboard::Key,
        state: winit::event::ElementState,
        winit_mods: winit::keyboard::ModifiersState,
    ) -> Option<Self> {
        if state != winit::event::ElementState::Pressed {
            return None;
        }
        let code = winit_key_code(logical_key, winit_mods)?;
        Some(Self::new(code, winit_modifiers(winit_mods)))
    }
}

/// Neutral key code for a winit logical key, or `None` when the key is not a
/// binding.
fn winit_key_code(
    logical_key: &winit::keyboard::Key,
    winit_mods: winit::keyboard::ModifiersState,
) -> Option<KeyCode> {
    match logical_key {
        winit::keyboard::Key::Character(ch) => single_char(ch.as_str()).map(KeyCode::Char),
        winit::keyboard::Key::Named(named) => named_key_code(*named, winit_mods),
        _ => None,
    }
}

/// The one character a `Key::Character` produces; multi-character composition
/// (IME, dead keys) is not a binding.
fn single_char(ch: &str) -> Option<char> {
    let mut chars = ch.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    Some(c)
}

/// Named keys, split by role so each match stays small; unbound names map to
/// `None`.
fn named_key_code(named: NamedKey, winit_mods: winit::keyboard::ModifiersState) -> Option<KeyCode> {
    named_editing_key(named, winit_mods).or_else(|| named_navigation_key(named))
}

/// Editing keys. Tab depends on Shift: Shift+Tab is the reverse focus step.
fn named_editing_key(
    named: NamedKey,
    winit_mods: winit::keyboard::ModifiersState,
) -> Option<KeyCode> {
    Some(match named {
        NamedKey::Enter => KeyCode::Enter,
        NamedKey::Escape => KeyCode::Esc,
        NamedKey::Backspace => KeyCode::Backspace,
        NamedKey::Tab if winit_mods.shift_key() => KeyCode::BackTab,
        NamedKey::Tab => KeyCode::Tab,
        NamedKey::Space => KeyCode::Char(' '),
        _ => return None,
    })
}

/// Arrow and boundary keys.
fn named_navigation_key(named: NamedKey) -> Option<KeyCode> {
    Some(match named {
        NamedKey::ArrowUp => KeyCode::Up,
        NamedKey::ArrowDown => KeyCode::Down,
        NamedKey::ArrowLeft => KeyCode::Left,
        NamedKey::ArrowRight => KeyCode::Right,
        NamedKey::Home => KeyCode::Home,
        NamedKey::End => KeyCode::End,
        _ => return None,
    })
}

/// Modifier flags for the neutral event: Control maps to ctrl+command (the
/// handler treats the pair as one) and Super to `mac_cmd` only.
fn winit_modifiers(winit_mods: winit::keyboard::ModifiersState) -> Modifiers {
    Modifiers {
        alt: winit_mods.alt_key(),
        ctrl: winit_mods.control_key(),
        shift: winit_mods.shift_key(),
        mac_cmd: winit_mods.super_key(),
        command: winit_mods.control_key(),
    }
}

pub mod key_modifiers {
    use egui::Modifiers;
    pub const NONE: Modifiers = Modifiers::NONE;
    pub const CONTROL: Modifiers = Modifiers {
        ctrl: true,
        alt: false,
        shift: false,
        mac_cmd: false,
        command: true,
    };
    pub const SHIFT: Modifiers = Modifiers {
        shift: true,
        alt: false,
        ctrl: false,
        mac_cmd: false,
        command: false,
    };
    pub const ALT: Modifiers = Modifiers {
        alt: true,
        ctrl: false,
        shift: false,
        mac_cmd: false,
        command: false,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

impl From<MouseButton> for PointerButton {
    fn from(b: MouseButton) -> Self {
        match b {
            MouseButton::Left => PointerButton::Primary,
            MouseButton::Right => PointerButton::Secondary,
            MouseButton::Middle => PointerButton::Middle,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEventKind {
    Moved,
    Down(MouseButton),
    Up(MouseButton),
    Drag(MouseButton),
    ScrollUp,
    ScrollDown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MouseEvent {
    pub kind: MouseEventKind,
    pub column: u16,
    pub row: u16,
    pub modifiers: Modifiers,
}

fn rect_contains(rect: Rect, col: u16, row: u16) -> bool {
    col >= rect.x && col < rect.x + rect.width && row >= rect.y && row < rect.y + rect.height
}

/// Apply the module UI's per-frame input report (module-ui-labels D7/D8). The
/// window paint routine (`gui::paint_panes`) produces the report and calls this
/// from the frame it just drew; the keyboard/pointer tests drive the same
/// function, so the production path and the tests share one applier.
///
/// D7 wheel disambiguation, decided where the pointer hit the spec (the frame
/// carries the answer): a wheel over an adjustable element arrives as
/// `value_adjust` and changes only that value; a wheel off it arrives as
/// `zoom` and scales about the cursor. Manual pan and zoom latch the view
/// (D4), and no gesture touches the selection or the pane focus.
pub(crate) fn handle_physical_frame(frame: &PhysicalFrame, app: &mut crate::app::App) {
    if frame.skeleton_toggle {
        app.physical_show_skeleton = !app.physical_show_skeleton;
        app.status_message = if app.physical_show_skeleton {
            String::from("Skeleton: on")
        } else {
            String::from("Skeleton: off")
        };
    }
    // A wheel over an adjustable element is a value adjust, never a camera
    // gesture: no zoom and no pan may ride along with it. The minimap panel
    // claims the wheel before any element does (module-ui-navigation D3): it is
    // painted opaque, so an element beneath it is not what the pointer is over.
    // The wheel's intent is resolved in the painter (`adjustable_cell_at`), which
    // this layer never sees, so the claim is made on the geometry both sides
    // publish — the wheel's cell and the panel rect — and a cell the panel
    // overlaps at all is dropped: the pointer may have been inside the panel, and
    // a value hidden under the map must never change.
    if let Some((index, delta)) = frame
        .value_adjust
        .filter(|(index, _)| !physical_minimap_covers_cell(app, *index))
    {
        if !app.processing_paused {
            if let Some(comp) = app
                .patch
                .as_mut()
                .and_then(|patch| patch.hw_components.get_mut(index))
            {
                adjust_value(comp, delta);
            }
        }
    }
    if frame.pan_delta != (0.0, 0.0) {
        // `physical_pan_by` also sets the manual-navigation latch (D4).
        app.physical_pan_by(frame.pan_delta.0, frame.pan_delta.1);
    }
    if let Some((factor, anchor)) = frame.zoom {
        // Cursor-anchored zoom with the graph canvas's sensitivity, clamped to
        // the supported range; latches the view like every manual zoom. The
        // input layer already clamps its wheel factor, but the applier bounds
        // every caller so no step can exceed the graph canvas's step.
        let factor = factor.clamp(1.0 / MAX_ZOOM_STEP, MAX_ZOOM_STEP);
        app.physical_zoom_about(factor, anchor);
    }
}

/// Whether a cell-space pointer lies on the module UI's minimap panel — the
/// terminal mouse path's form of the panel's precedence (module-ui-navigation
/// D3), mirroring [`claim_physical_minimap`] on the window path. `false` with no
/// map drawn and for a pointer outside the pane the map belongs to, so a panel
/// rect left over from another arrangement cannot claim a click.
fn physical_minimap_claims_cell(app: &crate::app::App, column: u16, row: u16) -> bool {
    let Some(panel) = app.physical_minimap.as_ref().map(|map| map.panel) else {
        return false;
    };
    let in_pane = app.pane_hit_rects.iter().any(|(id, rect)| {
        app.layout.pane(*id).view == Some(ViewType::Physical) && rect_contains(*rect, column, row)
    });
    if !in_pane {
        return false;
    }
    // The panel is window points and these events are cells — the app's own cell
    // geometry is points rounded into the grid — so the panel is compared in
    // that same rounded space.
    rect_pt_contains(panel, (f32::from(column) + 0.5, f32::from(row) + 0.5))
}

/// Whether the module UI's minimap panel overlaps the element cell published for
/// `index` — the wheel's half of the panel's pointer precedence
/// (module-ui-navigation D3). `false` with no map drawn, so the wheel keeps its
/// exact current meaning on a surface without one.
fn physical_minimap_covers_cell(app: &crate::app::App, index: usize) -> bool {
    let Some(panel) = app.physical_minimap.as_ref().map(|map| map.panel) else {
        return false;
    };
    app.component_rects.iter().any(|(cell, rect)| {
        *cell == index
            && panel_overlaps_cell(
                panel,
                (rect.x, rect.y),
                (rect.x + rect.width, rect.y + rect.height),
            )
    })
}

/// Whether a window point lies inside a model rect (min-inclusive, max-inclusive
/// so the panel's own edges stay the map's).
fn rect_pt_contains(rect: crate::physical::RectPt, point: (f32, f32)) -> bool {
    point.0 >= rect.x
        && point.0 <= rect.x + rect.w
        && point.1 >= rect.y
        && point.1 <= rect.y + rect.h
}

/// Whether a model rect overlaps the cell spanned by `(x0, y0)..(x1, y1)` — an
/// inclusive-touch test, so a cell the panel covers at all counts as covered.
fn panel_overlaps_cell(
    panel: crate::physical::RectPt,
    (x0, y0): (u16, u16),
    (x1, y1): (u16, u16),
) -> bool {
    let (cx0, cy0, cx1, cy1) = (f32::from(x0), f32::from(y0), f32::from(x1), f32::from(y1));
    panel.x <= cx1 && cx0 <= panel.x + panel.w && panel.y <= cy1 && cy0 <= panel.y + panel.h
}

/// Apply the source pane's per-frame input report: the wheel delta it saw over
/// its content column, converted to whole lines. Called by the pane dispatch
/// (`gui::paint_panes`), which is the layer that owns `&mut App` while the
/// painter only borrows it.
pub(crate) fn handle_viewer_frame(frame: &ViewerFrame, app: &mut crate::app::App) {
    if frame.scroll_delta != 0.0 {
        let delta = frame.scroll_delta as isize;
        if delta > 0 {
            app.source_scroll = app.source_scroll.saturating_add(delta as usize);
        } else {
            app.source_scroll = app.source_scroll.saturating_sub((-delta) as usize);
        }
    }
}

/// Apply the picker overlay's per-frame input report (window/egui path). The
/// wheel steps the selection (the stateless viewport follows it, so scrolled-to
/// rows stay visible), a hovered row moves the cursor only while the pointer is
/// actually moving — a resting pointer must not fight keyboard navigation — and
/// a click opens the row through the same `open_picker_entry` semantics as
/// Enter.
pub(crate) fn handle_picker_frame(frame: &PickerFrame, app: &mut crate::app::App) {
    if frame.scroll != 0 {
        let len = app.picker_entries.len();
        if len > 0 {
            let current = app.picker_index.min(len - 1);
            app.picker_index = if frame.scroll > 0 {
                current.saturating_add(frame.scroll as usize).min(len - 1)
            } else {
                current.saturating_sub((-frame.scroll) as usize)
            };
        }
    }
    if let Some(hovered) = frame.hovered {
        if frame.pointer_moved || frame.clicked.is_some() {
            app.picker_index = hovered.min(app.picker_entries.len().saturating_sub(1));
        }
    }
    if let Some(clicked) = frame.clicked {
        if let Some(path) = app.picker_entries.get(clicked).cloned() {
            open_picker_entry(app, path);
        }
    }
}

pub fn handle_window_event(
    event: &WindowEvent,
    modifiers: winit::keyboard::ModifiersState,
    app: &mut crate::app::App,
) -> bool {
    match event {
        WindowEvent::KeyboardInput { event, .. } => {
            handle_window_key_event(&event.logical_key, event.state, modifiers, app)
        }
        _ => false,
    }
}

/// Convert one winit keyboard event and run the shared dispatch. Returns
/// whether the handler asked to quit. Takes the event's parts so tests can
/// drive the conversion without constructing a winit `DeviceId` or `KeyEvent`
/// (the latter has a private field).
pub fn handle_window_key_event(
    logical_key: &winit::keyboard::Key,
    state: winit::event::ElementState,
    modifiers: winit::keyboard::ModifiersState,
    app: &mut crate::app::App,
) -> bool {
    // from_winit_parts filters release events; presses convert to the neutral
    // shape and run the same dispatch as the terminal key path.
    KeyEvent::from_winit_parts(logical_key, state, modifiers)
        .is_some_and(|key| handle_event(&key, app))
}

use std::collections::HashMap;
use std::path::PathBuf;

use crate::app::{
    is_entry_selectable, is_picker_parent_entry, App, GraphDrag, PrefixState, SourceViewMode,
    ViewType,
};
use crate::graph_group::{Group, GroupedView, ViewNode};
use crate::layout;
use crate::patch::{ComponentKind, ComponentState, HwComponent, NodeId, Patch, ShiftGroup};

/// How long an armed `g` prefix waits for its follow-up key before silently
/// cancelling. The timeout is lazy: it is checked only when the next event
/// arrives, so no timer thread or event-loop change is needed.
const PREFIX_TIMEOUT: Duration = Duration::from_secs(1);

/// Map a window-space pointer to an optimizer candidate row (change
/// `optimizer-click-focus`): rows start 24px below the pane top, are 16px
/// tall, and there are at most 12. Returns `None` outside a row. The `Rect`
/// and pointer are both in (truncated) point space, so the math matches the
/// `paint_optimizer` layout.
fn optimizer_row_at(pane: Rect, col: u16, row: u16, row_count: usize) -> Option<usize> {
    if col < pane.x || col >= pane.x + pane.width {
        return None;
    }
    if row <= pane.y || row >= pane.y + pane.height {
        return None;
    }
    let local_y = row - pane.y;
    if local_y < 24 {
        return None; // header zone
    }
    let r = (local_y - 24) / 16;
    (r < row_count.min(12) as u16).then_some(r as usize)
}

/// Cycle the physical panel scale presets (shared by the panels arm and the
/// graph arm's scale-the-other-pane path).
fn cycle_panel_scale(app: &mut App, plus: bool) {
    let next = next_scale_preset(app.physical_zoom, plus);
    app.scale_factor = next;
    // The physical renderers link `physical_zoom` from `scale_factor`
    // every frame; sync it here so the status hint below shows the
    // new zoom immediately instead of lagging one frame.
    app.physical_zoom = next;
    // D4: a manual zoom latches the module UI against automatic fits.
    app.note_physical_navigation();
    app.status_message = app
        .physical_status_hint()
        .unwrap_or_else(|| format!("Scaling: {}%", (next * 100.0) as u32));
}

/// The next preset strictly in the direction of travel from `current`
/// (module-ui-labels D5). The ladder values stay multipliers of the true-1:1
/// baseline, and an off-ladder fit value (e.g. 0.98) steps to the adjacent
/// preset instead of snapping: upward 0.98 → 1.0, downward → 0.75. The ends
/// wrap, preserving the established preset cycle.
fn next_scale_preset(current: f32, plus: bool) -> f32 {
    const PRESETS: [f32; 4] = [0.75, 1.0, 1.5, 2.0];
    if plus {
        PRESETS
            .iter()
            .copied()
            .find(|p| *p > current + f32::EPSILON)
            .unwrap_or(PRESETS[0])
    } else {
        PRESETS
            .iter()
            .rev()
            .copied()
            .find(|p| *p < current - f32::EPSILON)
            .unwrap_or(PRESETS[PRESETS.len() - 1])
    }
}

/// Focus the pane under the pointer, if any (spec "Focus routing across
/// panes": a mouse click inside a pane focuses that pane). An empty pane has
/// no view to focus, so it is left alone.
fn focus_pane_at(app: &mut App, column: u16, row: u16) {
    let Some((id, _)) = app
        .pane_hit_rects
        .iter()
        .find(|(_, rect)| rect_contains(*rect, column, row))
    else {
        return;
    };
    if let Some(view) = app.layout.pane(*id).view {
        app.open_view(view);
    }
}

/// `[`/`]`: move the left/right big-pane boundary in 10% steps, clamped to
/// 30–70% (spec "Adaptive pane layout"). Returns the status line for the
/// resulting split; the ratio is snapped so repeated presses stay exact.
fn adjust_big_boundary(app: &mut App, delta: f32) -> String {
    app.adjust_main_split_ratio(delta);
    let ratio = (app.layout.main_split_ratio * 10.0).round() / 10.0;
    app.layout.main_split_ratio = ratio;
    format!("Split: {:.0}%/{:.0}%", ratio * 100.0, 100.0 - ratio * 100.0)
}

/// `Alt+[`/`Alt+]`: move the boundary between the two small panes in 10%
/// steps, clamped to 30–70% (spec "Adaptive pane layout"). Returns the status
/// line for the resulting split.
fn adjust_small_boundary(app: &mut App, delta: f32) -> String {
    app.adjust_small_split_ratio(delta);
    let ratio = (app.layout.small_split_ratio * 10.0).round() / 10.0;
    app.layout.small_split_ratio = ratio;
    format!(
        "Small split: {:.0}%/{:.0}%",
        ratio * 100.0,
        100.0 - ratio * 100.0
    )
}

fn open_embedded_viewer(app: &mut App) {
    // Class-routed open: the source viewer takes a small pane and focus with
    // it (which is what makes the source pane own keys).
    app.open_view(ViewType::SourceViewer);
    app.prefix = None;
    // Initial-position rule: BOF when nothing selected, else first occurrence
    // of the selected component.
    if let Some(token) = app.selected_component.clone() {
        if let Some(patch) = app.patch.as_ref() {
            if let Some(spans) = patch.occurrence_index.get(&token) {
                if let Some(first) = spans.first() {
                    app.source_scroll = first.line;
                    app.occurrence_cursor = 0;
                    return;
                }
            }
        }
        // Selected token has no occurrence: fall through to BOF but keep
        // selection and reset cursor.
        app.source_scroll = 0;
        app.occurrence_cursor = 0;
    } else {
        app.source_scroll = 0;
        app.occurrence_cursor = 0;
    }
}

fn handle_edit_overlay_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // Inline label-edit overlay eats all keys (highest priority: overlay > picker > prefix > graph > source > panels).
    if app.editing.is_some() {
        return Some(handle_edit_state_key(key, app));
    }
    None
}

/// The overlay's own table: transport keys first, then draft typing. Every code
/// is consumed while the overlay is open, including unbound ones — nothing may
/// reach the surfaces beneath it.
fn handle_edit_state_key(key: &KeyEvent, app: &mut App) -> bool {
    match key.code {
        KeyCode::Esc => {
            app.cancel_edit();
            app.status_message = String::from("Edit cancelled");
        }
        KeyCode::Enter => commit_label_edit(app),
        KeyCode::Backspace => {
            if let Some(state) = app.editing.as_mut() {
                state.draft.pop();
            }
        }
        KeyCode::Char(c) if key.modifiers.is_none() || key.modifiers == key_modifiers::SHIFT => {
            handle_edit_draft_char(app, c);
        }
        _ => {}
    }
    false
}

fn commit_label_edit(app: &mut App) {
    match app.commit_edit() {
        Ok(()) => app.status_message = String::from("Label saved"),
        Err(e) => app.status_message = format!("Save failed: {e}"),
    }
}

/// Typing a draft: a layer digit cycles the shift layer instead of entering the
/// character, and any rejected digit still types itself.
fn handle_edit_draft_char(app: &mut App, c: char) {
    if apply_edit_layer_digit(app, c) {
        return;
    }
    if let Some(state) = app.editing.as_mut() {
        state.draft.push(c);
    }
}

fn apply_edit_layer_digit(app: &mut App, c: char) -> bool {
    if !c.is_ascii_digit() || c == '0' {
        return false;
    }
    let settings = crate::config::load(&crate::theme::canonical_theme_name, crate::theme::THEMES);
    let max = if settings.labels.layers_enabled {
        settings.labels.max_shift_layer.clamp(1, 8)
    } else {
        1
    };
    let digit = c as u8 - b'0';
    if !(1..=max).contains(&digit) || !app.cycle_edit_layer(digit) {
        return false;
    }
    if let Some(line) = app.editing_status_line(
        settings.labels.layers_enabled,
        settings.labels.max_shift_layer,
    ) {
        app.status_message = line;
    }
    true
}

fn handle_help_modal_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // Help modal (design D1): sits directly below the edit overlay in the
    // priority chain (overlay > help > picker > validation > optimizer > ...).
    // While open it eats all keys except Esc and q, both of which close it and
    // return false — so `q` closes help instead of quitting, scoped to the
    // modal's lifetime.
    if app.showing_help {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                app.close_help();
                return Some(false);
            }
            _ => return Some(false),
        }
    }
    None
}

fn handle_help_open_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // `?` opens the help modal from any view (design D2). Matched without a
    // modifier guard because the key arrives with SHIFT (Shift+/), the same
    // convention as `+` (Shift+=). The edit overlay above already eats it.
    if matches!(key.code, KeyCode::Char('?')) {
        app.open_help();
        return Some(false);
    }
    None
}

fn handle_picker_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // If file picker is showing, handle picker navigation
    if app.showing_picker {
        return Some(handle_picker_event(key, app));
    }
    None
}

fn handle_validation_modal_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // Validation modal overlay: priority third (overlay > picker > validation).
    // When open it eats all keys; j/k navigate, Esc/e close, Enter jumps to source.
    if app.showing_validation {
        match key.code {
            KeyCode::Esc => {
                app.showing_validation = false;
                return Some(false);
            }
            KeyCode::Char('e') if key.modifiers.is_none() => {
                app.showing_validation = false;
                return Some(false);
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if app.validation_cursor + 1 < app.validation_issues.len() {
                    app.validation_cursor += 1;
                }
                return Some(false);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if app.validation_cursor > 0 {
                    app.validation_cursor -= 1;
                }
                return Some(false);
            }
            KeyCode::Enter => {
                if let Some(issue) = app.validation_issues.get(app.validation_cursor).cloned() {
                    app.source_scroll = issue.span.line;
                    // Open the source viewer pane and focus it so the jumped
                    // span is visible (class-routed open).
                    app.open_view(ViewType::SourceViewer);
                    app.showing_validation = false;
                }
                return Some(false);
            }
            _ => return Some(false),
        }
    }
    None
}

fn handle_upload_modal_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // Upload confirm modal (change `midi-upload`, task 1.2): an overlay like
    // the validation modal — while open it eats all keys; `y` sends when a
    // transport path exists (else the status names what's missing and the
    // modal stays), `n`/`Esc` cancel silently (no process, rack untouched).
    if app.upload_modal.is_some() {
        match key.code {
            KeyCode::Esc | KeyCode::Char('n') => {
                app.cancel_upload_modal();
                return Some(false);
            }
            KeyCode::Char('y') => {
                if let Err(e) = app.start_upload_send() {
                    app.status_message = format!("Upload blocked: {e}");
                }
                return Some(false);
            }
            _ => return Some(false),
        }
    }
    None
}

fn handle_validation_toggle_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // `e` toggles validation modal open when not already showing and issues exist.
    // Respects label-edit priority: if a hovered node/component or source header
    // would consume `e` for label editing, let that handler run instead.
    if matches!(key.code, KeyCode::Char('e'))
        && key.modifiers.is_none()
        && !app.validation_issues.is_empty()
        && !app.showing_validation
    {
        let has_label_target = app.hovered_graph_node.is_some()
            || app.hovered_component.is_some()
            || app.view_focused(ViewType::SourceViewer);
        if !has_label_target {
            app.showing_validation = true;
            if app.validation_cursor >= app.validation_issues.len() {
                app.validation_cursor = 0;
            }
            return Some(false);
        }
    }
    None
}

fn handle_prefix_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // Lazy prefix timeout: a prefix that outlived its window cancels itself
    // and the current key is processed normally below.
    if app
        .prefix
        .as_ref()
        .is_some_and(|p| p.started.elapsed() > PREFIX_TIMEOUT)
    {
        app.prefix = None;
    }

    // While a prefix is armed, only its follow-up key and Esc are special;
    // any other key cancels the prefix and falls through to normal handling
    // (so a second `g` simply re-arms with a fresh timeout).
    if app.prefix.is_some() {
        match key.code {
            KeyCode::Char('v') => {
                // Class-routed open: the source viewer takes a small pane and
                // focus with it.
                open_embedded_viewer(app);
                return Some(false);
            }
            KeyCode::Char('g') => {
                // `g g` opens the graph surface in a big pane.
                app.open_graph();
                // Focus follows it so Esc/keys act on the graph pane.
                app.open_view(ViewType::Graph);
                app.prefix = None;
                return Some(false);
            }
            KeyCode::Char('d') => {
                // `g d` opens picker for B patch (patch-diff-viewer).
                app.diff_picker_active = true;
                app.showing_picker = true;
                if app.picker_dir.as_os_str().is_empty() {
                    app.picker_dir = std::env::current_dir().unwrap_or_default();
                }
                // Re-opening is not a directory change, but a filter latch must
                // never outlive a close.
                app.reset_picker_filter();
                app.picker_index = 0;
                app.refresh_picker_entries();
                app.prefix = None;
                return Some(false);
            }
            KeyCode::Char('o') => {
                // `g o` opens the optimizer as a right-column pane (change
                // `tiled-window-manager`, 5.1): `open_view` handles the
                // already-open focus case and the slot cap, and lands focus
                // on the pane.
                app.open_view(ViewType::Optimizer);
                app.prefix = None;
                return Some(false);
            }
            KeyCode::Char('c') => {
                // `g c` toggles cable latency coloring. The bare `c` key now
                // centers the graph (design D3), so latency coloring lives on
                // this chord only.
                app.toggle_latency_coloring();
                app.prefix = None;
                return Some(false);
            }
            KeyCode::Char('q') => {
                // Quad view is retired with the class layout: `g q` is an
                // unbound prefix follow-up, so it just cancels the prefix.
                app.prefix = None;
                return Some(false);
            }
            KeyCode::Char('f') => {
                // `g f` applies the *rack* fit — the whole-rack overview, the
                // sibling of `Shift+F`'s labels fit (design D2). It is
                // pane-scoped, not focus-scoped: the fit writes the module UI's
                // zoom and offset, so it reaches the pane wherever it sits in
                // the band, and states plainly when there is no such pane
                // instead of silently doing nothing.
                app.prefix = None;
                if app.pane_holding(ViewType::Physical).is_some() {
                    fit_physical_pane(app, true);
                } else {
                    app.status_message = String::from("No module UI pane open");
                }
                return Some(false);
            }
            KeyCode::Char('s') => {
                if app.open_select_menu() {
                    app.prefix = None;
                    return Some(false);
                }
                app.prefix = None;
                return Some(false);
            }
            KeyCode::Esc => {
                app.prefix = None;
                return Some(false);
            }
            _ => {
                app.prefix = None;
            }
        }
    }
    None
}

fn handle_diff_overlay_esc(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // Diff overlay Esc handling: clear scope first, then overlay (before viewer/graph Esc).
    if matches!(key.code, KeyCode::Esc) {
        if app.diff_scope.is_some() {
            app.diff_scope = None;
            app.status_message = String::from("Diff scope cleared");
            app.prefix = None;
            return Some(false);
        }
        if app.diff_showing {
            app.diff_showing = false;
            app.status_message = String::from("Diff hidden");
            app.prefix = None;
            return Some(false);
        }
    }
    None
}

fn handle_select_state_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // Select-state menu (change C 4.1): when active, j/k navigate cursor,
    // [/] cycle candidates with live rebuild, Esc clears.
    if app.select_state.is_some() {
        match key.code {
            KeyCode::Esc => {
                app.close_select_menu();
                return Some(false);
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if let Some(st) = app.select_state.as_mut() {
                    let n = st.signals.len();
                    if n > 0 && st.cursor + 1 < n {
                        st.cursor += 1;
                    }
                }
                return Some(false);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Some(st) = app.select_state.as_mut() {
                    if st.cursor > 0 {
                        st.cursor -= 1;
                    }
                }
                return Some(false);
            }
            KeyCode::Char('[') => {
                app.cycle_select_candidate(-1);
                return Some(false);
            }
            KeyCode::Char(']') | KeyCode::Enter => {
                app.cycle_select_candidate(1);
                return Some(false);
            }
            _ => {}
        }
    }
    None
}

fn handle_filter_and_performance_esc(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // Dependency-filter Esc handling (change D task 2.1): Esc clears the
    // filter before the tiled Esc that would close the focused view.
    if matches!(key.code, KeyCode::Esc) && app.dependency_root.is_some() {
        app.clear_dependency_filter();
        app.prefix = None;
        return Some(false);
    }

    // Performance-view Esc handling (change `performance-view`, task 1.1):
    // Esc leaves the performance view before the pane-close Esc below, so
    // the Physical pane stays open.
    if matches!(key.code, KeyCode::Esc) && app.showing_performance {
        app.showing_performance = false;
        app.status_message = String::from("Performance view closed");
        app.prefix = None;
        return Some(false);
    }
    None
}

/// The band-level pane keys: `z`/`f` toggle the non-latching maximize, `Alt+b`
/// exchanges the big pane's view with the focused pane's, `Alt+s` exchanges the
/// two small panes, and `Esc` clears a maximize before it would close a view.
///
/// `f` is a second maximize rather than a pane key
/// (`view-maximize-and-performance-labels` D1): the band's default arrangement
/// is three tiles, so putting one view on the whole band should not require
/// learning where the maximize lives for that view. Both keys call the same
/// [`App::maximize_toggle`], so the clearing rules cannot drift between them.
/// The pane-scoped meanings that used to sit on `f` moved to `Shift+F` (labels
/// fit, graph dependency filter) and `g f` (rack fit).
fn handle_layout_pane_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // Class-layout pane keys (change `pane-class-layout`, task 3.1). Priority
    // is overlay (help / validation / label editor) > picker > armed `g`
    // prefix > these keys > the per-view routing below, so `z`/`f`, `Alt+b`, and
    // `Alt+s` act on the band from any focused pane but never while the edit
    // overlay, help modal, validation modal, or picker has focus (spec
    // "Overlays take priority"). The select-state menu is a centered overlay
    // too and consumes them (spec "Overlays render above the pane layout").
    if app.select_state.is_none() {
        if key.code == KeyCode::Esc && key.modifiers.is_none() {
            // Spec "Esc clears maximize first": restore the arrangement
            // instead of closing the focused view; the view stays open. This
            // path runs even when the band has no other open view, where the
            // focus-routing Esc below would be a no-op.
            if app.layout.maximized.is_some() {
                app.layout.maximized = None;
                app.status_message = String::from("Layout restored");
                app.prefix = None;
                return Some(false);
            }
        } else if key.modifiers.alt {
            match key.code {
                KeyCode::Char('b') => {
                    app.swap_big();
                    return Some(false);
                }
                KeyCode::Char('s') => {
                    app.swap_small();
                    return Some(false);
                }
                _ => {}
            }
        } else if matches!(key.code, KeyCode::Char('z' | 'f')) {
            app.maximize_toggle();
            return Some(false);
        }
    }
    None
}

fn handle_focus_routing_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // Focus routing across panes (spec "Focus routing across panes"): exactly
    // one pane is focused; `Tab`/`Shift+Tab` cycle focus forward/backward in
    // tree order (skipping empty panes), and `Esc` closes the focused pane's
    // view. The maximize-restore, overlay, filter, and armed-prefix Esc paths
    // all returned above.
    //
    // A minimap region zoom in flight is the graph pane's own transient state,
    // so Esc drops that first and keeps the view open — the next Esc closes the
    // pane as before. Checked here because this is where the pane's Esc lives;
    // the graph key table below never sees an Esc that reached this far.
    if key.code == KeyCode::Esc && app.minimap_drag.take().is_some() {
        app.status_message = String::from("Minimap zoom cancelled");
        return Some(false);
    }
    // A zoom-to-rectangle drag on the canvas is the same transient state: Esc
    // drops the rectangle and leaves the view (and the camera) as it was.
    if key.code == KeyCode::Esc && app.graph_zoom_rect.take().is_some() {
        app.status_message = String::from("Zoom rectangle cancelled");
        return Some(false);
    }
    // The module UI's minimap marquee is the same kind of transient state on its
    // own pane (module-ui-navigation D4): Esc drops the marquee, leaves the zoom
    // and the pane untouched, and the next Esc closes the view as before.
    if key.code == KeyCode::Esc && app.physical_minimap_drag.take().is_some() {
        app.status_message = String::from("Minimap marquee cancelled");
        return Some(false);
    }
    let shift = key.modifiers.shift;
    if key.code == KeyCode::Tab && !shift {
        app.cycle_focus(true);
        return Some(false);
    }
    if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
        app.cycle_focus(false);
        return Some(false);
    }
    if key.code == KeyCode::Esc && key.modifiers.is_none() {
        // Spec "Esc closes the focused view": a view pane (graph, optimizer,
        // source viewer) closes, leaving its pane empty. The module UI is the
        // physical rack view (module-ui design D1) and keeps the old Panels
        // modifier-wash meaning: a held shift group or latched modifier clears
        // first, otherwise the module UI closes like any other view.
        match app.focused_view() {
            Some(ViewType::Graph | ViewType::Optimizer | ViewType::SourceViewer) => {
                app.close_focused_view();
            }
            _ => {
                if app.active_shift.is_some() || app.latched_component.is_some() {
                    app.active_shift = None;
                    if app.latched_component.is_some() {
                        app.latched_component = None;
                        app.refresh_modifier_influence();
                        app.status_message = String::from("Shift and modifier cleared");
                    } else {
                        app.status_message = String::from("Shift cleared");
                    }
                } else {
                    app.close_focused_view();
                }
            }
        }
        app.prefix = None;
        return Some(false);
    }
    None
}

fn handle_optimizer_pane_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // Optimizer pane (change `tiled-window-manager`, 5.1): the optimizer is
    // a right-column view, so its keys respond only while the optimizer slot
    // holds focus (mirroring the graph/viewer pane dispatch). Esc already
    // closed the slot above via `close_focused_view`; unhandled keys fall
    // through so q/Ctrl+C quit and `l` still opens the picker.
    if app.view_focused(ViewType::Optimizer)
        && (handle_optimizer_nav_key(app, &key.code)
            || handle_optimizer_action_key(app, &key.code)
            || handle_optimizer_weight_key(app, &key.code))
    {
        return Some(false);
    }
    None
}

/// Candidate navigation: `j`/`Down` and `k`/`Up` move the cursor, clamped to
/// the candidate list.
fn handle_optimizer_nav_key(app: &mut App, code: &KeyCode) -> bool {
    match code {
        KeyCode::Char('j') | KeyCode::Down => {
            let len = app.optimizer.as_ref().map_or(0, |s| s.candidates.len());
            if let Some(state) = app.optimizer.as_mut() {
                if state.cursor + 1 < len {
                    state.cursor += 1;
                }
            }
            true
        }
        KeyCode::Char('k') | KeyCode::Up => {
            if let Some(state) = app.optimizer.as_mut() {
                if state.cursor > 0 {
                    state.cursor -= 1;
                }
            }
            true
        }
        _ => false,
    }
}

/// The candidate's three verbs: preview, restore the baseline, export.
fn handle_optimizer_action_key(app: &mut App, code: &KeyCode) -> bool {
    match code {
        KeyCode::Enter => {
            let idx = app.optimizer.as_ref().map_or(0, |s| s.cursor);
            app.optimizer_preview(idx);
            true
        }
        KeyCode::Char('r') => {
            app.optimizer_restore();
            true
        }
        KeyCode::Char('s') => {
            let idx = app.optimizer.as_ref().map_or(0, |s| s.cursor);
            app.optimizer_export(idx);
            true
        }
        _ => false,
    }
}

/// Weight slider (design D5): `[`/`]` step ±0.1 in [0,1], `0`/`1` snap to the
/// endpoints. Claimed here so the split-ratio handlers never see the brackets
/// while the optimizer pane is focused.
fn handle_optimizer_weight_key(app: &mut App, code: &KeyCode) -> bool {
    match code {
        KeyCode::Char('[') => step_optimizer_weight(app, -0.1),
        KeyCode::Char(']') => step_optimizer_weight(app, 0.1),
        KeyCode::Char('0') => app.optimizer_set_weight(0.0),
        KeyCode::Char('1') => app.optimizer_set_weight(1.0),
        _ => return false,
    }
    true
}

/// A step only exists relative to a candidate list; the snap keys above stay
/// unconditional because they also recover from an absent one.
fn step_optimizer_weight(app: &mut App, delta: f32) {
    if let Some(state) = app.optimizer.as_ref() {
        app.optimizer_set_weight(state.weight + delta);
    }
}

fn handle_label_edit_entry_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // Label edit overlay entry: `e` (lowercase, no mods) with priority graph hover > source header > panel hover.
    let wants_edit =
        matches!(key.code, KeyCode::Char('e')) && key.modifiers.is_none() && app.patch.is_some();
    if wants_edit
        && (begin_hovered_graph_edit(app)
            || begin_source_header_circuit_edit(app)
            || begin_hovered_component_edit(app))
    {
        return Some(false);
    }
    None
}

fn begin_hovered_graph_edit(app: &mut App) -> bool {
    match app.hovered_graph_node {
        Some(index) => begin_graph_node_edit(app, index),
        None => false,
    }
}

fn begin_hovered_component_edit(app: &mut App) -> bool {
    match app.hovered_component {
        Some(index) => begin_hw_label_edit(app, index),
        None => false,
    }
}

/// Source-header `e`: the instance whose header span contains the cursor line.
/// Mapping is by span (not by scroll arithmetic) because section bodies share
/// the section's identity.
fn begin_source_header_circuit_edit(app: &mut App) -> bool {
    if !app.view_focused(ViewType::SourceViewer) {
        return false;
    }
    let Some(patch) = app.patch.as_ref() else {
        return false;
    };
    let Some(index) = section_index_at_line(patch, app.source_scroll) else {
        return false;
    };
    let Some(nid) = section_instance_at(patch, index) else {
        return false;
    };
    let draft = app
        .current_patch_path
        .as_ref()
        .and_then(|p| app.label_store.circuit_label(p, &nid))
        .unwrap_or_default();
    open_circuit_edit(app, &nid, draft);
    true
}

/// The last section whose header sits at or above `line` — the section the
/// cursor line falls under (headers are ordered by construction).
fn section_index_at_line(patch: &Patch, line: usize) -> Option<usize> {
    let mut chosen = None;
    for (i, section) in patch.sections.iter().enumerate() {
        if section.header_span.line <= line {
            chosen = Some(i);
        } else {
            break;
        }
    }
    chosen
}

/// A section's identity is its name plus its occurrence ordinal: the parser
/// keeps repeats, so the same circuit name appears once per instance.
fn section_instance_at(patch: &Patch, index: usize) -> Option<NodeId> {
    let name = patch.sections[index].name.clone();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut node = None;
    for (i, section) in patch.sections.iter().enumerate() {
        let entry = counts.entry(section.name.clone()).or_insert(0);
        if i == index {
            node = Some(NodeId::circuit(&name, *entry));
            break;
        }
        *entry += 1;
    }
    node
}

/// Open the circuit label overlay: the one place its status line is composed,
/// so every surface that starts a circuit edit reports the same layer sentence.
fn open_circuit_edit(app: &mut App, nid: &NodeId, draft: String) {
    app.editing = Some(crate::app::EditState::new_circuit(nid.clone(), draft));
    let settings = crate::config::load(&crate::theme::canonical_theme_name, crate::theme::THEMES);
    if let Some(line) = app.editing_status_line(
        settings.labels.layers_enabled,
        settings.labels.max_shift_layer,
    ) {
        app.status_message = line;
    } else {
        app.status_message = format!("Editing circuit {}:{}", nid.name(), nid.instance());
    }
}

/// Open the HW label overlay for `app.patch.hw_components[index]`, which two
/// surfaces reach: an `e` over the module UI's hovered element and an `e` over
/// the source pane with a hovered token. The edit starts at the layer the active
/// shift implies, clamped by the `[labels]` policy (a disabled policy shows layer
/// 1), seeded with the stored label as the draft. One helper, because the two
/// copies had drifted apart in exactly the ways a copy drifts: they loaded the
/// settings twice and formatted the status twice.
fn begin_hw_label_edit(app: &mut App, index: usize) -> bool {
    let Some(comp) = app
        .patch
        .as_ref()
        .and_then(|patch| patch.hw_components.get(index))
    else {
        return false;
    };
    let token = comp.id.clone();
    let settings = crate::config::load(&crate::theme::canonical_theme_name, crate::theme::THEMES);
    let max = settings.labels.max_shift_layer.clamp(1, 8);
    let raw_layer = match app.active_shift {
        Some(ShiftGroup::Group2) => 2,
        Some(ShiftGroup::Group3) => 3,
        Some(ShiftGroup::Group4) => 4,
        Some(ShiftGroup::Group1) | None => 1,
    };
    let layer = if settings.labels.layers_enabled {
        raw_layer.clamp(1, max)
    } else {
        1
    };
    let draft = app
        .current_patch_path
        .as_ref()
        .and_then(|p| app.label_store.hw_label(p, &token, layer))
        .unwrap_or_default();
    app.editing = Some(crate::app::EditState::new_hw(token.clone(), layer, draft));
    app.status_message = app
        .editing_status_line(
            settings.labels.layers_enabled,
            settings.labels.max_shift_layer,
        )
        .unwrap_or_else(|| format!("Editing {token} / Group{layer}"));
    true
}

/// The graph surface's key table (`g g`), routed only while the graph pane holds
/// focus (spec "Keys route to the focused view"). Global keys (`q`, Ctrl+C, `l`)
/// fall through to the shared dispatch by answering `None`.
///
/// The steps below are the table's own sections, one per responsibility. Their
/// codes are disjoint, so the order between them is arbitrary, and a code no
/// section claims falls straight through to the shared table — the same answer
/// the single `match` gave. Grouping runs first because its rows own `o`,
/// `Enter` and `Shift+O` and answer `false` again when nothing is hovered: `Enter`
/// must still reach the shared element chord, and `g o` never arrives here at all
/// (the armed prefix step sits earlier in the chain, so the chord still opens the
/// optimizer).
fn handle_graph_pane_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    if app.view_focused(ViewType::Graph) {
        if handle_grouping_key(app, &key.code) {
            return Some(false);
        }
        if handle_graph_node_key(app, &key.code) {
            return Some(false);
        }
        if handle_graph_camera_key(app, &key.code) {
            return Some(false);
        }
        if handle_graph_filter_key(app, &key.code) {
            return Some(false);
        }
        if handle_graph_layout_mode_key(app, &key.code) {
            return Some(false);
        }
        if handle_graph_arrangement_key(app, &key.code) {
            return Some(false);
        }
        if handle_graph_sliders_key(app, &key.code) {
            return Some(false);
        }
        if handle_graph_scale_key(key, app) {
            return Some(false);
        }
    }
    None
}

/// The graph pane's group-view rows: `o` isolates a group, `Enter` opens or
/// closes it in place, `Shift+O` turns the grouping pass on or off. `true` means
/// this table answered the key.
///
/// `Enter` answers `false` when no group is hovered, so the shared element chord
/// keeps it and an inert press reports nothing (spec "Expansion without a group
/// is inert").
fn handle_grouping_key(app: &mut App, code: &KeyCode) -> bool {
    match code {
        KeyCode::Char('o') => {
            // graph-same-type-grouping D4/D7: `o` isolates the hovered group as
            // its own subset — the induced-subgraph shape the `Shift+F`/`i`
            // filters already use — falling back to the group holding the shared circuit
            // selection. With neither there is no group to isolate, so the press
            // is silent and inert (spec "Isolate without a group is inert").
            //
            // An isolate restores from its own state first, and unconditionally:
            // isolating draws the group through its members, which drops the
            // hover that opened it (the index belonged to the grouping answer
            // that just changed), so resolving the target from the pointer alone
            // would leave the second press inert until the user hovered a group
            // again.
            let target = app
                .isolated_group
                .or(app.hovered_group)
                .or_else(|| app.selected_group());
            if let Some(group) = target {
                app.toggle_group_isolated(group);
            }
            true
        }
        KeyCode::Enter => {
            // graph-same-type-grouping D7: `Enter` acts on the group under the
            // pointer as the pane draws it — a collapsed box or an expanded
            // group's outline, both of which publish `hovered_group`
            // (`toggle_group_in_place`).
            let Some(group) = app.hovered_group else {
                return false;
            };
            toggle_group_in_place(app, group);
            true
        }
        KeyCode::Char('O') => {
            // Shift+O (winit reports it as `Char('O')`) turns the grouping pass on
            // or off for the whole graph — the runtime reversal design D1 relies
            // on. Group-view preference, not patch state.
            app.toggle_graph_grouping();
            true
        }
        _ => false,
    }
}

/// The graph pane's hovered-node rows: `p` pins and `x` pauses processing on the
/// node under the pointer. Both are silent no-ops with no hover, and both answer
/// `true` so the key never reaches another surface (pause stays on `p` there).
fn handle_graph_node_key(app: &mut App, code: &KeyCode) -> bool {
    match code {
        KeyCode::Char('p') => {
            // Task 3.1 (design D7): `p` toggles pin/unpin on the hovered
            // graph node, mirroring the `x` processing toggle. Silent
            // no-op without hover; the rebuild + re-solve re-anchors the
            // layout.
            if let Some(idx) = app.hovered_graph_node {
                graph_node_pin_toggle(app, idx);
            }
            true
        }
        KeyCode::Char('x') => {
            if let Some(idx) = app.hovered_graph_node {
                graph_node_processing_toggle(app, idx);
            }
            true
        }
        _ => false,
    }
}

/// The graph pane's camera rows: `c` centers, `Shift+c` refits, `Shift+z`
/// frames the committed selection, the arrows pan. `true` means the key belonged
/// here.
fn handle_graph_camera_key(app: &mut App, code: &KeyCode) -> bool {
    match code {
        KeyCode::Char('c') => {
            // Bare `c` centers the graph in the visible pane (design D3);
            // Ctrl+C (quit) is matched above with its modifier guard.
            app.center_graph_camera();
            true
        }
        KeyCode::Char('C') => {
            // Shift+c (winit reports Shift+c as `Char('C')`): refit the
            // camera to the published pane size and reset the preset to
            // the fitted zoom (design D3/D4).
            let viewport = app.graph_canvas_px.unwrap_or((1280.0, 800.0));
            app.fit_graph_camera(viewport);
            app.status_message = format!(
                "Graph zoom {:.0}%",
                App::GRAPH_ZOOM_PRESETS[App::GRAPH_ZOOM_FIT_INDEX] * 100.0
            );
            true
        }
        KeyCode::Char('Z') => {
            // Shift+z (winit reports Shift+z as `Char('Z')`): zoom the camera
            // to the committed node selection through the same world-rect fit
            // the minimap region zoom uses (graph-view-aspect-and-zoom 2.3/D4).
            // An empty selection is a silent no-op, and the action moves the
            // camera only — never the nodes or the selection.
            app.fit_graph_camera_to_selection();
            true
        }
        KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down => {
            // Task 2.3: arrows pan the graph camera on the graph surface
            // (mirrors the physical pan-on-overflow model, but gated to the
            // graph's own camera). When the camera has not been seeded yet
            // (the box-drawing path), this is a no-op so navigation is
            // unchanged.
            let (dx, dy) = match code {
                KeyCode::Left => (-1, 0),
                KeyCode::Right => (1, 0),
                KeyCode::Up => (0, -1),
                KeyCode::Down => (0, 1),
                _ => (0, 0),
            };
            app.graph_pan_if_overflow(dx, dy);
            true
        }
        _ => false,
    }
}

/// The graph pane's filter rows: `Shift+F` for the dependency filter, `i` for
/// the influence filter. Both root at the hovered node and fall back to the
/// shared circuit selection; a second press of either restores the full graph.
///
/// The dependency filter sits on the shifted glyph because `f` is the band's
/// maximize (design D2); shifted keys arrive as their symbol, so `Shift+F` is
/// `Char('F')` and never collides with the maximize.
fn handle_graph_filter_key(app: &mut App, code: &KeyCode) -> bool {
    match code {
        KeyCode::Char('F') => {
            // Change D task 2.1: the upstream dependency filter rooted at the
            // hovered node (fallback: the shared circuit selection); a second
            // `Shift+F` restores the full graph.
            app.toggle_dependency_filter();
            true
        }
        KeyCode::Char('i') => {
            // Change D task 2.1: `i` toggles the influence-filtered induced
            // subgraph rooted at the hovered node (fallback: the shared
            // circuit selection); a second `i` restores the full graph.
            app.toggle_influence_filter();
            true
        }
        _ => false,
    }
}

/// The graph pane's layout-mode row: `h` cycles column → force → sections on the
/// focused pane.
///
/// graph-column-layout D5: flipping the mode then rebuilding re-solves under the
/// new arrangement (`solve_graph_positions` dispatches by mode) and emits
/// `GraphRebuilt`; the status mirrors the tension hint. The mode order matches the
/// `a` arrangement cycle's order, so the two user-facing arrangement controls
/// agree (sections-black-hole-solver 5.2).
fn handle_graph_layout_mode_key(app: &mut App, code: &KeyCode) -> bool {
    match code {
        KeyCode::Char('h') if app.view_focused(ViewType::Graph) => {
            app.layout_mode = match app.layout_mode {
                crate::config::LayoutMode::Column => crate::config::LayoutMode::Force,
                crate::config::LayoutMode::Force => crate::config::LayoutMode::Sections,
                crate::config::LayoutMode::Sections => crate::config::LayoutMode::Column,
            };
            app.status_message = match app.layout_mode {
                crate::config::LayoutMode::Column => String::from("Layout: column"),
                crate::config::LayoutMode::Force => String::from("Layout: force"),
                crate::config::LayoutMode::Sections => String::from("Layout: sections"),
            };
            if app.graph.is_some() {
                app.rebuild_graph();
            }
            true
        }
        _ => false,
    }
}

/// The graph pane's arrangement rows: `a` applies the active arrangement and
/// cycles on repeat, `Shift+A` applies it without cycling.
///
/// `Shift+A` answers `false` in column mode, which lays out no forces: the press
/// then falls through to the shared dispatch, as it always did.
fn handle_graph_arrangement_key(app: &mut App, code: &KeyCode) -> bool {
    match code {
        KeyCode::Char('a') => {
            // graph-arrange-cycle 2.2: `a` applies the active arrangement
            // (rebuild + refit) and cycles layouts on repeat presses.
            // Graph-pane-only, like `h`/`c`.
            app.apply_arrangement();
            true
        }
        KeyCode::Char('A') => {
            // sections-black-hole-solver 3.2 (design D5) +
            // force-arrangement-nonoverlap-and-sliders D7: `A` applies the
            // active arrangement's Arrange action without cycling it —
            // sections re-anneals from the current positions, force
            // re-solves from its seed under the current knobs. No conflict
            // with lowercase `a` (arrangement cycle): winit reports Shift+a
            // as `Char('A')`, a distinct code.
            match app.layout_mode {
                crate::config::LayoutMode::Sections => {
                    app.arrange_sections();
                    true
                }
                crate::config::LayoutMode::Force => {
                    app.arrange_force();
                    true
                }
                crate::config::LayoutMode::Column => false,
            }
        }
        _ => false,
    }
}

/// The graph pane's sliders rows: `Shift+S` toggles the active arrangement's
/// panel, lowercase `s` toggles the sections panel only.
///
/// Lowercase `s` is the sections panel's historical toggle, so in the other
/// arrangements it answers `false` and keeps falling through to the shared
/// dispatch (open/focus the module-UI pane, and toggle the skeleton inside it).
fn handle_graph_sliders_key(app: &mut App, code: &KeyCode) -> bool {
    match code {
        // `S` toggles the sliders panel of the active arrangement
        // (sections-black-hole-solver 5.2 + force-arrangement-nonoverlap-
        // and-sliders D7). Force and sections own the panel (three knobs
        // each); the status names the arrangement it belongs to.
        KeyCode::Char('S') => {
            let arrangement = match app.layout_mode {
                crate::config::LayoutMode::Force => Some("force"),
                crate::config::LayoutMode::Sections => Some("sections"),
                crate::config::LayoutMode::Column => None,
            };
            let Some(name) = arrangement else {
                // Column lays out no panel: there is nothing to tune, so
                // report that rather than opening one (design D7).
                app.status_message = String::from("Column arrangement has no forces to tune");
                return true;
            };
            app.showing_sliders = !app.showing_sliders;
            let state = if app.showing_sliders { "on" } else { "off" };
            app.status_message = format!("Sliders panel: {state} ({name})");
            true
        }
        KeyCode::Char('s') => {
            if app.layout_mode != crate::config::LayoutMode::Sections {
                return false;
            }
            app.showing_sliders = !app.showing_sliders;
            app.status_message = if app.showing_sliders {
                String::from("Sliders panel: on (sections)")
            } else {
                String::from("Sliders panel: off (sections)")
            };
            true
        }
        _ => false,
    }
}

/// The graph pane's scale rows: `+`/`-` scale a pane or step the zoom preset,
/// `[`/`]` set cable tension (`Alt`) or move the big-pane boundary. The modifiers
/// pick the meaning, so this one reads the whole event.
///
/// The zoom family is change `tiled-window-manager` 4.2: plain scales the focused
/// pane (graph camera zoom when the graph slot is focused), `Shift` scales the
/// other one. The camera re-seeds a fit on open; pan/zoom both re-emit the image
/// on the next draw (drag/hover/x/e are unchanged).
fn handle_graph_scale_key(key: &KeyEvent, app: &mut App) -> bool {
    match key.code {
        KeyCode::Char('+' | '-') => {
            let plus = matches!(key.code, KeyCode::Char('+'));
            let step = if plus { 1 } else { -1 };
            if key.modifiers.shift == app.view_focused(ViewType::Graph) {
                cycle_panel_scale(app, plus);
            } else {
                app.graph_zoom_preset_step(step);
            }
            true
        }
        KeyCode::Char('[' | ']') => {
            // `Alt` adjusts cable tension on the focused graph pane (design
            // D9: determinism holds per tension value); plain brackets move
            // the left/right big-pane boundary (spec "Adaptive pane
            // layout"). The optimizer pane's weight slider returns before
            // this branch.
            if key.modifiers.alt {
                let dir = if matches!(key.code, KeyCode::Char(']')) {
                    1
                } else {
                    -1
                };
                app.adjust_tension(dir);
                return true;
            }
            let delta = if matches!(key.code, KeyCode::Char('[')) {
                -0.1
            } else {
                0.1
            };
            app.status_message = adjust_big_boundary(app, delta);
            true
        }
        _ => false,
    }
}

fn handle_viewer_pane_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // Embedded viewer pane handling, routed only while the source viewer pane
    // holds focus (spec "Keys route to the focused view"). Global keys (`q`,
    // Ctrl+C, `l`) fall through to the shared dispatch below.
    if app.view_focused(ViewType::SourceViewer)
        && (handle_viewer_mode_key(app, &key.code)
            || handle_viewer_scroll_key(app, &key.code)
            || handle_viewer_occurrence_key(app, &key.code))
    {
        return Some(false);
    }
    None
}

/// The viewer's presentation rows: `t`, the pane boundary and the pause
/// toggle. The three steps' codes are disjoint, so their order is arbitrary.
fn handle_viewer_mode_key(app: &mut App, code: &KeyCode) -> bool {
    match code {
        KeyCode::Char('t') => {
            app.source_view_mode = match app.source_view_mode {
                SourceViewMode::Raw => SourceViewMode::Prettified,
                SourceViewMode::Prettified => SourceViewMode::Raw,
            };
            true
        }
        KeyCode::Char('[' | ']') => {
            // Plain brackets move the left/right big-pane boundary; the
            // source viewer does not own them (spec "Adaptive pane
            // layout").
            let delta = if matches!(code, KeyCode::Char('[')) {
                -0.1
            } else {
                0.1
            };
            app.status_message = adjust_big_boundary(app, delta);
            true
        }
        // Pause toggle stays live when source focused (global q/l level).
        KeyCode::Char('p') => {
            app.toggle_processing_pause();
            true
        }
        _ => false,
    }
}

fn handle_viewer_scroll_key(app: &mut App, code: &KeyCode) -> bool {
    match code {
        KeyCode::Char('j') => {
            app.source_scroll = app.source_scroll.saturating_add(1);
            true
        }
        KeyCode::Char('k') => {
            app.source_scroll = app.source_scroll.saturating_sub(1);
            true
        }
        _ => false,
    }
}

fn handle_viewer_occurrence_key(app: &mut App, code: &KeyCode) -> bool {
    match code {
        KeyCode::Down => {
            step_occurrence(app, true);
            true
        }
        KeyCode::Up => {
            step_occurrence(app, false);
            true
        }
        KeyCode::Home => {
            if app.selected_component.is_some() {
                app.jump_to_occurrence(0);
            }
            true
        }
        KeyCode::End => {
            jump_to_last_occurrence(app);
            true
        }
        _ => false,
    }
}

/// Occurrence cursor movement is a no-op without a selected token, which is
/// how `Up`/`Down` stay free for other surfaces' meaning.
fn step_occurrence(app: &mut App, forward: bool) {
    if app.selected_component.is_some() {
        let next = if forward {
            app.occurrence_cursor.saturating_add(1)
        } else {
            app.occurrence_cursor.saturating_sub(1)
        };
        app.jump_to_occurrence(next);
    }
}

fn jump_to_last_occurrence(app: &mut App) {
    let Some(token) = app.selected_component.clone() else {
        return;
    };
    let last = app
        .patch
        .as_ref()
        .and_then(|patch| patch.occurrence_index.get(&token))
        .filter(|spans| !spans.is_empty())
        .map(Vec::len)
        .map(|len| len - 1);
    if let Some(last) = last {
        app.jump_to_occurrence(last);
    }
}

fn handle_label_edit_focus_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // Label edit overlay entry (`e` on focused datum): overlay > picker > prefix > graph > source > panels.
    // Priority: graph hovered node -> viewer source header -> panel hovered token.
    let wants_edit =
        matches!(key.code, KeyCode::Char('e')) && key.modifiers.is_none() && app.editing.is_none();
    if wants_edit
        && (begin_focused_graph_node_edit(app)
            || begin_focused_source_header_edit(app)
            || begin_hovered_component_edit(app))
    {
        return Some(false);
    }
    None
}

/// Graph-focused `e`: the hovered node's label, drafted from the resolved
/// circuit store (layer-aware) rather than the raw bucket.
fn begin_focused_graph_node_edit(app: &mut App) -> bool {
    if !app.view_focused(ViewType::Graph) {
        return false;
    }
    let Some(idx) = app.hovered_graph_node else {
        return false;
    };
    let Some(node) = app.graph.as_ref().and_then(|g| g.nodes.get(idx)).cloned() else {
        return false;
    };
    let draft = app
        .current_circuit_store()
        .get(&node.id)
        .cloned()
        .unwrap_or_default();
    open_circuit_edit(app, &node.id, draft);
    true
}

/// Source-focused `e`: the section the selection points at. No selected
/// occurrence falls back to the first section, which is why the target is a
/// line number and not an index; a selected occurrence starts no edit here and
/// lets the panel fallback run.
fn begin_focused_source_header_edit(app: &mut App) -> bool {
    if !app.view_focused(ViewType::SourceViewer) {
        return false;
    }
    let Some(patch) = app.patch.as_ref() else {
        return false;
    };
    let target_line = app
        .selected_component
        .as_ref()
        .and_then(|tok| patch.occurrence_index.get(tok))
        .and_then(|spans| spans.first())
        .map_or(0, |s| s.line);
    if target_line != 0 {
        return false;
    }
    let Some(first) = patch.sections.first() else {
        return false;
    };
    let nid = NodeId::circuit(&first.name, 0);
    let draft = app
        .current_circuit_store()
        .get(&nid)
        .cloned()
        .unwrap_or_default();
    open_circuit_edit(app, &nid, draft);
    true
}

fn handle_physical_pane_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    // Performance view (change `performance-view`, task 1.1): `p` with the
    // Physical pane focused opens the performance view. View-scoped — `p` on
    // every other pane keeps its exact current meaning (global processing
    // pause, pin/unpin on the graph pane), which the arms above and below
    // still own. Unhandled keys fall through to the shared dispatch.
    if app.view_focused(ViewType::Physical) {
        match key.code {
            KeyCode::Char('p') => {
                app.showing_performance = true;
                app.status_message = String::from("Performance view \u{2014} Esc to exit");
                return Some(false);
            }
            KeyCode::Char('R') => {
                // Task 1.4: `R` (Shift+r) restores every element state to
                // rest without touching selection/focus/shift. Precedent:
                // Shift+c for fit; plain `r` stays the class carousel below.
                app.reset_element_states();
                app.status_message = String::from("Element states reset");
                return Some(false);
            }
            _ => {}
        }
    }
    None
}

/// Terminal key table: every shared/global key that no overlay or pane step
/// claimed.
///
/// A chain of per-surface steps using the same `Option<quit>` protocol as
/// [`handle_event`], in the original arm order. This table is terminal, so its
/// last step answers whatever reaches it and the caller never falls through.
fn handle_shared_key(key: &KeyEvent, app: &mut App) -> bool {
    let steps: [KeyHandler; 8] = [
        handle_session_key,
        handle_app_global_key,
        handle_physical_surface_key,
        handle_prefix_and_diff_key,
        handle_shift_and_modifier_key,
        handle_layout_adjust_key,
        handle_element_key,
        handle_navigation_key,
    ];
    for step in steps {
        if let Some(quit) = step(key, app) {
            return quit;
        }
    }
    false
}

/// Quit and upload: the two paths that end the session or hand the patch to
/// hardware.
fn handle_session_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    match key.code {
        KeyCode::Char('q') => {
            // Quitting never orphans a background send: reap the child now
            // (window-close quits are covered by `UploadSend`'s `Drop`).
            app.abort_upload_send();
            Some(true)
        }
        KeyCode::Char('c') if key.modifiers.ctrl => {
            app.abort_upload_send();
            Some(true)
        }
        KeyCode::Char('U') => {
            // `U` (Shift+u, like `R`/`Shift+c`) opens the upload confirm
            // modal for the in-memory patch; `y`/`n` inside it send/cancel.
            app.open_upload_modal();
            Some(false)
        }
        _ => None,
    }
}

/// App-wide switches that are not tied to one pane: the file picker, the
/// global processing pause, and the focused pane's view carousel.
fn handle_app_global_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    match key.code {
        KeyCode::Char('l') => {
            // Opens the picker whether or not a patch is already loaded,
            // so a loaded patch can be swapped for a different one. The dir
            // enters through `enter_picker_dir` so the listing starts unfiltered.
            app.showing_picker = true;
            app.enter_picker_dir(std::env::current_dir().unwrap_or_default());
            Some(false)
        }
        KeyCode::Char('p') => {
            app.toggle_processing_pause();
            Some(false)
        }
        KeyCode::Char('r') => {
            // Carousel key: rotate the focused pane's view through the views
            // of its window class (graph/module UI/physical for big panes,
            // source viewer/optimizer for small). No-op on an empty pane and
            // for the optimizer pane, which owns `r` (restore) above.
            app.cycle_view_in_slot(true);
            Some(false)
        }
        _ => None,
    }
}

/// The module UI's presentation keys that no pane table claims: the skeleton
/// toggle, its two fits, and the label-presentation cycle.
///
/// `f` is not here: it is the band's maximize (`view-maximize-and-performance-
/// labels` D2). The labels fit it used to carry sits on `Shift+F` — the shifted
/// glyph is a distinct key, so both the module UI and the graph can read it
/// without a collision — and the rack fit moved to the `g f` prefix.
fn handle_physical_surface_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    match key.code {
        KeyCode::Char('s') => {
            // `s` opens/focuses the Physical tile slot (design D12). While
            // the Physical slot holds focus, `s` toggles the skeleton
            // presentation inside the slot — the physical surface's own
            // presentation switch (mirroring how `p` acts on the graph
            // surface). Free in the normal-key path — the optimizer
            // overlay's `s` (export) returns earlier.
            handle_physical_skeleton_key(app);
            Some(false)
        }
        KeyCode::Char('F') if app.view_focused(ViewType::Physical) => {
            // module-ui-label-fit D8, re-homed by
            // `view-maximize-and-performance-labels` D2: `Shift+F` performs the
            // *labels* fit and centres the module UI, clearing the
            // manual-navigation latch. Free because the graph's `Shift+F`
            // (dependency filter) is graph-scoped, and the file picker owns `F`
            // only inside its own overlay (which returns before this arm).
            fit_physical_pane(app, false);
            Some(false)
        }
        KeyCode::Char('a') if app.view_focused(ViewType::Physical) => {
            // module-ui-labels D6/D10: `a` cycles the label presentation
            // off -> auto -> on while the module UI pane holds focus, and
            // reports the new mode. Free here because the graph's `a`
            // (arrangement cycle) is graph-scoped and returns in the arm above;
            // every other pane keeps its existing `a` meaning.
            app.label_presentation = app.label_presentation.next();
            app.status_message = format!("Labels: {}", app.label_presentation.as_str());
            Some(false)
        }
        KeyCode::Char('c') if app.view_focused(ViewType::Physical) => {
            // module-ui-navigation D4/D5: bare `c` centres the view on the
            // focused element and falls back to the rack when nothing is
            // focused — the meaning `c` already has on the graph surface. Free
            // here: the only `c` claims elsewhere are the `g c` latency chord
            // (armed prefix, returns above) and Ctrl+C quit (`handle_session_key`
            // guards its modifier), and the graph's own `c` is graph-scoped.
            center_physical_view(app);
            Some(false)
        }
        KeyCode::Char('C') if app.view_focused(ViewType::Physical) => {
            // module-ui-navigation D4: `Shift+C` is the graph's `Shift+C` on
            // this surface — refit now — and the labels fit is what it refits
            // to. The fit clears `physical_nav_latched` and the fit marker as a
            // side effect, which is the re-arm: the automatic triggers (view
            // open, patch load, rack change, pane resize) fit the view again
            // without another keypress. `Shift+F` reaches the same fit as the
            // plain manual one; the status line reports the zoom landed on.
            fit_physical_pane(app, false);
            Some(false)
        }
        _ => None,
    }
}

/// The `s` arm: focus decides whether `s` opens the slot or toggles the
/// skeleton, so that branch lives with the skeleton state, not the key table.
fn handle_physical_skeleton_key(app: &mut App) {
    if app.view_focused(ViewType::Physical) {
        app.physical_show_skeleton = !app.physical_show_skeleton;
        app.status_message = if app.physical_show_skeleton {
            String::from("Skeleton: on")
        } else {
            String::from("Skeleton: off")
        };
    } else {
        app.open_view(ViewType::Physical);
    }
}

/// The `c` arm: element first, rack second, reported in one place so the three
/// outcomes stay in that order.
fn center_physical_view(app: &mut App) {
    let token = app.selected_component.clone();
    let status = if token
        .as_deref()
        .is_some_and(|token| app.physical_center_on_component(token))
    {
        format!("Centred on {}", token.as_deref().unwrap_or_default())
    } else if app.physical_center_on_rack() {
        String::from("Centred on rack")
    } else {
        String::from("Nothing to centre")
    };
    app.status_message = status;
}

/// Run one of the module UI's two fits and report the rack/zoom status
/// segment when it ran. `whole_rack` selects the `g f` rack overview over
/// `Shift+F`'s labels fit; both no-op while the pane has no measured size.
fn fit_physical_pane(app: &mut App, whole_rack: bool) {
    let Some((w, h)) = app.physical_pane_size() else {
        return;
    };
    let fitted = if whole_rack {
        app.fit_physical_view_rack(w, h)
    } else {
        app.fit_physical_view(w, h)
    };
    if fitted {
        app.status_message = app.physical_status_hint().unwrap_or_default();
    }
}

/// The vim-style `g` prefix and the diff toggle that follows it.
fn handle_prefix_and_diff_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    match key.code {
        KeyCode::Char('g') => {
            // Enter prefix mode; a repeated `g` re-arms the timer via the
            // cancel-and-fall-through path above.
            app.prefix = Some(PrefixState {
                started: Instant::now(),
            });
            Some(false)
        }
        KeyCode::Char('d') if key.modifiers.is_none() => {
            if app.diff_report.is_some() {
                app.toggle_diff_showing();
                if app.diff_showing {
                    app.diff_scope = app.selected_component.clone();
                    if let Some(scoped) = app.status_for_scope() {
                        app.status_message = scoped;
                    } else if let Some(report) = &app.diff_report {
                        app.status_message = format!(
                            "Diff shown: +{} -{} ~{} cables, +{} -{} ~{} nodes",
                            report.added_cables.len(),
                            report.removed_cables.len(),
                            report.changed_cables.len(),
                            report.added_nodes.len(),
                            report.removed_nodes.len(),
                            report.changed_nodes.len()
                        );
                    } else {
                        app.status_message = String::from("Diff shown");
                    }
                } else {
                    app.status_message = String::from("Diff hidden");
                }
            }
            Some(false)
        }
        _ => None,
    }
}

/// Shift groups and the modifier latch: the two "which elements does this
/// apply to" switches.
fn handle_shift_and_modifier_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    match key.code {
        KeyCode::Char(digit @ '1'..='4') => {
            app.active_shift = Some(match digit {
                '1' => ShiftGroup::Group1,
                '2' => ShiftGroup::Group2,
                '3' => ShiftGroup::Group3,
                _ => ShiftGroup::Group4,
            });
            app.status_message = format!("Shift {digit} active");
            Some(false)
        }
        KeyCode::Char('m') => {
            // Modifier latch alias (design D): `m` toggles the single-var
            // latch for the hovered component, falling back to the selected
            // one. The MOD status reports the union's counts.
            let token = app
                .hovered_component
                .and_then(|idx| {
                    app.patch
                        .as_ref()
                        .and_then(|p| p.hw_components.get(idx))
                        .map(|c| c.id.clone())
                })
                .or_else(|| app.selected_component.clone());
            match token {
                Some(tok) => {
                    let on = app.toggle_modifier_latch(&tok);
                    app.status_message = if on {
                        app.modifier_status()
                            .unwrap_or_else(|| format!("MOD {tok} latched"))
                    } else {
                        String::from("Modifier latch cleared")
                    };
                }
                None => {
                    app.status_message = String::from("No component to latch");
                }
            }
            Some(false)
        }
        _ => None,
    }
}

/// Boundary and scale keys: the two split ratios, the panel scale ladder, and
/// the performance callouts' label scale on the shifted `+`/`-` glyphs.
///
/// The layout asymmetry is inherent (`view-maximize-and-performance-labels`
/// D5, because `KeyEvent::from_winit_parts` yields the produced character):
/// `Shift+-` produces `Char('_')` on every layout, but `Shift++` produces
/// `Char('*')` only where `+` is itself unshifted (German) and `Char('+')`
/// plus the shift flag where it is not (US). Both up-step forms are therefore
/// accepted, while the down step needs just its one glyph.
fn handle_layout_adjust_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    match key.code {
        KeyCode::Char('[' | ']') => {
            // Boundary keys (spec "Adaptive pane layout"): `Alt+[`/`Alt+]`
            // move the small-pane boundary, plain `[`/`]` the left/right big
            // boundary. The optimizer (weight) and graph (tension) panes own
            // their `[`/`]` variants and returned before this arm.
            let delta = if matches!(key.code, KeyCode::Char('[')) {
                -0.1
            } else {
                0.1
            };
            app.status_message = if key.modifiers.alt {
                adjust_small_boundary(app, delta)
            } else {
                adjust_big_boundary(app, delta)
            };
            Some(false)
        }
        KeyCode::Char('*' | '_') => {
            // Design D5: the shifted pair as the *glyph* the layout produces.
            // Bound only while the module UI pane shows the performance view;
            // anywhere else the glyph stays unbound (the graph pane's own
            // shifted pair, which scales the other pane's zoom, returned in an
            // earlier step and keeps priority).
            if !(app.showing_performance && app.view_focused(ViewType::Physical)) {
                return None;
            }
            report_performance_label_scale(app, matches!(key.code, KeyCode::Char('*')));
            Some(false)
        }
        KeyCode::Char('+' | '-') => {
            // Zoom family (change `tiled-window-manager`, 4.2): plain scales
            // the panels pane; `Shift` scales the other pane, which the graph
            // arm above already owns while the graph is open. With the
            // performance view showing on the focused module UI, the shifted
            // pair steps the callout scale instead (D5) — on the US layout
            // this arm is where `Shift++` arrives.
            if key.modifiers.shift {
                if app.showing_performance && app.view_focused(ViewType::Physical) {
                    report_performance_label_scale(app, matches!(key.code, KeyCode::Char('+')));
                    return Some(false);
                }
                return None;
            }
            cycle_panel_scale(app, matches!(key.code, KeyCode::Char('+')));
            Some(false)
        }
        _ => None,
    }
}

/// One label-scale step and its report: both numbers on one line because the
/// two trade the same pane space (design D5). The value is reported even when
/// the clamp swallowed the step, so a press that cannot move is still
/// observable.
fn report_performance_label_scale(app: &mut App, up: bool) {
    let scale = app.step_performance_label_scale(up);
    app.status_message = format!(
        "Labels {}% \u{B7} zoom {}%",
        (scale * 100.0).round() as u32,
        (app.physical_zoom * 100.0).round() as u32,
    );
}

/// The element chord: `Ctrl+Enter` toggles only the hovered element's folded
/// LED, `Enter`/`Space` toggles the element and selects it.
fn handle_element_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    if !matches!(key.code, KeyCode::Enter | KeyCode::Char(' ')) {
        return None;
    }
    // LED chord (button-led-composition): Ctrl+Enter toggles the hovered
    // element's folded LED, never the element itself.
    if key.modifiers.ctrl && matches!(key.code, KeyCode::Enter) {
        toggle_folded_led(app);
    } else {
        toggle_hovered_element(app);
    }
    Some(false)
}

/// The LED chord's action. A silent no-op without a hovered element, without a
/// folded LED bound to it (task-3.1's resolver: explicit `led` pairing, else the
/// controller's positional default, the same binding the painter folds), or
/// while processing is paused.
fn toggle_folded_led(app: &mut App) {
    let Some(idx) = app.hovered_component else {
        return;
    };
    if app.processing_paused {
        return;
    }
    // Resolve on the borrowed patch and carry only the LED's index out, so the
    // mutable pass below cannot alias the immutable one.
    let led_idx = {
        let Some(patch) = app.patch.as_ref() else {
            return;
        };
        let Some(component) = patch.hw_components.get(idx) else {
            return;
        };
        let Some(led_id) = crate::patch::folded_led_for_element(component) else {
            return;
        };
        let Some(led_idx) = patch.hw_components.iter().position(|c| c.id == led_id) else {
            return;
        };
        led_idx
    };
    let Some(patch) = app.patch.as_mut() else {
        return;
    };
    let Some(led) = patch.hw_components.get_mut(led_idx) else {
        return;
    };
    toggle_component(led);
    let state = match &led.state {
        ComponentState::On => "On",
        ComponentState::Led { value, .. } if *value > 0.5 => "On",
        _ => "Off",
    };
    app.status_message = format!("LED {}: {}", led.id, state);
}

/// `Enter`/`Space`: toggle the hovered element's state and select it.
///
/// The selection commits even while processing is paused (the pause blocks the
/// toggle, not the jump) and even with the source pane closed, so reopening it
/// lands on the element's line.
fn toggle_hovered_element(app: &mut App) {
    let Some(idx) = app.hovered_component else {
        return;
    };
    let Some(token) = app
        .patch
        .as_ref()
        .and_then(|p| p.hw_components.get(idx))
        .map(|c| c.id.clone())
    else {
        return;
    };
    if !app.processing_paused {
        let toggled = app
            .patch
            .as_mut()
            .and_then(|patch| patch.hw_components.get_mut(idx))
            .map(|comp| {
                toggle_component(comp);
                comp.label.clone()
            });
        if let Some(label) = toggled {
            app.status_message = format!("Toggled: {label}");
        }
    }
    app.select_component(token);
}

/// Movement: `j`/`k` always navigate; the arrows pan the module UI while it
/// overflows and fall back to navigation when the rack fits.
fn handle_navigation_key(key: &KeyEvent, app: &mut App) -> Option<bool> {
    match key.code {
        KeyCode::Up => {
            // Physical-view pan: arrows pan the rack only while the physical
            // pane holds focus (spec "Keys route to the focused view"), and
            // fall back to panel navigation when the rack fits. j/k always
            // navigate.
            if app.view_focused(ViewType::Physical) && app.physical_pan_if_overflow(0, -1) {
                return Some(false);
            }
            navigate(app, -1);
            Some(false)
        }
        KeyCode::Down => {
            if app.view_focused(ViewType::Physical) && app.physical_pan_if_overflow(0, 1) {
                return Some(false);
            }
            navigate(app, 1);
            Some(false)
        }
        KeyCode::Left => {
            if app.view_focused(ViewType::Physical) {
                app.physical_pan_if_overflow(-1, 0);
            }
            Some(false)
        }
        KeyCode::Right => {
            if app.view_focused(ViewType::Physical) {
                app.physical_pan_if_overflow(1, 0);
            }
            Some(false)
        }
        KeyCode::Char('k') => {
            navigate(app, -1);
            Some(false)
        }
        KeyCode::Char('j') => {
            navigate(app, 1);
            Some(false)
        }
        // Unreachable Esc: the focus-routing Esc above handles every Esc that
        // reaches this point (the diff/filter/select-menu/prefix/maximize paths
        // all return earlier), so it shares the wildcard's no-op fallback.
        _ => None,
    }
}

/// One step of the priority chain: `None` when the key is not that surface's,
/// `Some(quit)` when the step consumed it.
type KeyHandler = fn(&KeyEvent, &mut App) -> Option<bool>;

/// Handle one key event. Returns true if the app should quit.
///
/// The array below is the priority chain in its original order: overlays
/// first, then the armed `g` prefix, the mode overlays, pane layout and focus
/// routing, the per-pane key tables, and finally the shared/global table. The
/// first step that answers `Some` consumes the key.
///
/// Handler protocol: every `handle_*_key` helper returns `Option<bool>` —
/// `None` means "not this surface's key, fall through to the next step", and
/// `Some(quit)` means the key was handled and this function returns `quit`.
/// `handle_shared_key` is the terminal table: it composes its own per-surface
/// steps and answers the key that survives the chain above.
pub fn handle_event(key: &KeyEvent, app: &mut App) -> bool {
    // Reap a finished background upload first (non-blocking `try_wait`): the
    // verdict lands in the status line on the next event after completion.
    app.poll_upload();

    let chain: [KeyHandler; 19] = [
        // Overlays: label edit, help, `?`, picker, validation, upload,
        // validation toggle.
        handle_edit_overlay_key,
        handle_help_modal_key,
        handle_help_open_key,
        handle_picker_key,
        handle_validation_modal_key,
        handle_upload_modal_key,
        handle_validation_toggle_key,
        // Armed `g` prefix, then the mode overlays (diff scope, select menu,
        // dependency filter, performance view).
        handle_prefix_key,
        handle_diff_overlay_esc,
        handle_select_state_key,
        handle_filter_and_performance_esc,
        // Pane layout (maximize / swap / Alt+b / Alt+s) and focus routing
        // (Tab / Shift+Tab / Esc-close).
        handle_layout_pane_key,
        handle_focus_routing_key,
        // Per-pane key tables: optimizer, label-edit entry (the two `e` blocks
        // sit on both sides of the pane routing), graph, source viewer,
        // label-edit entry from focus, physical/performance.
        handle_optimizer_pane_key,
        handle_label_edit_entry_key,
        handle_graph_pane_key,
        handle_viewer_pane_key,
        handle_label_edit_focus_key,
        handle_physical_pane_key,
    ];
    for step in chain {
        if let Some(quit) = step(key, app) {
            return quit;
        }
    }

    // Shared/global table (`q`, Ctrl+C, `U`, `l`, digits, ...): terminal, so it
    // answers every key that reached it.
    handle_shared_key(key, app)
}

/// One step of the mouse surface chain: `true` when the surface consumed the
/// event, `false` to fall through to the next surface.
type MouseHandler = fn(MouseEvent, &mut App) -> bool;

/// Handle mouse input: hover highlight, click-to-toggle, and scroll to
/// adjust knob/fader values. Hit-testing uses `app.component_rects`, which
/// the renderer rebuilds every frame from the actual on-screen layout.
///
/// The array below is the surface priority chain in its original order, and
/// that order is precedence, not preference: help closes on a click outside its
/// modal over every surface, the picker owns the pointer before any pane, the
/// graph pane claims a press before element hit-testing, and the source
/// viewer's minimap and the module UI's map each claim the pointer ahead of the
/// element under them. The first step answering `true` consumes the event; the
/// element dispatch after the chain is terminal.
pub fn handle_mouse_event(mouse: MouseEvent, app: &mut App) {
    // An open label-edit overlay owns the pointer outright.
    if app.editing.is_some() {
        return;
    }

    let chain: [MouseHandler; 5] = [
        // Overlays: help, picker.
        handle_help_mouse,
        handle_picker_mouse,
        // Panes and their maps: the graph pane's focus claim, then the source
        // viewer's minimap and the module UI's map, both ahead of the element
        // hit-test.
        handle_graph_pane_mouse,
        handle_source_minimap_mouse,
        handle_module_ui_mouse,
    ];
    for step in chain {
        if step(mouse, app) {
            return;
        }
    }

    // Terminal: the element under the pointer.
    handle_element_mouse(mouse, app);
}

/// Help modal click-outside close (design D4): a left-button Down outside the
/// renderer-published modal rect closes help over any surface. First in the
/// chain so it works even when help overlays the picker or the graph — a click
/// over either closes help instead of selecting a file or focusing a pane. A
/// click inside the modal falls through to the surface underneath.
fn handle_help_mouse(mouse: MouseEvent, app: &mut App) -> bool {
    if !app.showing_help {
        return false;
    }
    let inside = app
        .help_modal_rect
        .is_some_and(|rect| rect_contains(rect, mouse.column, mouse.row));
    if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) && !inside {
        app.close_help();
        return true;
    }
    false
}

/// The picker overlay owns the pointer for as long as it is open: it sits ahead
/// of every pane and of element hit-testing, so a click cannot reach the patch
/// underneath it. Its own hover/click gestures arrive through
/// `handle_picker_frame` from the paint layer.
fn handle_picker_mouse(_mouse: MouseEvent, app: &mut App) -> bool {
    app.showing_picker
}

/// Class-layout mouse routing: the graph is a pane, not a full-screen
/// surface, so its mouse handling applies only while the pointer is inside
/// the graph pane's published hit rect. A left-click inside the pane focuses
/// it (spec "Focus routing across panes": a mouse click inside a pane focuses
/// that pane); events elsewhere fall through to the panel/source routing below.
fn handle_graph_pane_mouse(mouse: MouseEvent, app: &mut App) -> bool {
    let over_graph = app.pane_hit_rects.iter().any(|(id, rect)| {
        app.layout.pane(*id).view == Some(ViewType::Graph)
            && rect_contains(*rect, mouse.column, mouse.row)
    });
    if !over_graph {
        // The pointer left the graph pane, so it owns no node or group: clear
        // here so the graph cannot keep a stale hover highlight.
        app.hovered_graph_node = None;
        app.hovered_group = None;
        return false;
    }
    // The graph pane takes the click for focus only: node hover, selection,
    // dragging and minimap panning are hit-tested in world space through the
    // shared camera by `handle_graph_window_frame`, the one live pointer path
    // (droid_tui-7e retired the terminal rect-based path).
    if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
        app.open_view(ViewType::Graph);
    }
    true
}

/// Source viewer minimap click-to-scroll: uses renderer-published minimap
/// geometry with the same proportional mapping as the viewport indicator in
/// ui.rs (indicator: `scroll * inner_h / total_lines`). The click must work
/// whenever the embedded viewer is visible, regardless of focus, and takes
/// precedence over panel interactions and element hit-testing.
fn handle_source_minimap_mouse(mouse: MouseEvent, app: &mut App) -> bool {
    if app.pane_holding(ViewType::SourceViewer).is_none() {
        return false;
    }
    let Some(rect) = app.minimap_rect else {
        return false;
    };
    if !rect_contains(rect, mouse.column, mouse.row)
        || !matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
    {
        return false;
    }
    scroll_source_to_minimap_click(app, rect, mouse.row);
    true
}

/// Line count the source minimap maps over: the raw source lines when the patch
/// carries them, else one row per section, never zero.
fn source_minimap_total_lines(app: &App) -> Option<usize> {
    app.patch.as_ref().map(|patch| {
        if patch.raw_lines.is_empty() {
            patch.sections.len().max(1)
        } else {
            patch.raw_lines.len()
        }
    })
}

/// Map a click row in the source minimap onto `source_scroll`: the inverse of
/// the viewport indicator's `scroll * inner_h / total_lines`, centered so the
/// clicked line lands mid-viewport and clamped to the last full viewport.
fn scroll_source_to_minimap_click(app: &mut App, rect: Rect, row_y: u16) {
    let Some(total_lines) = source_minimap_total_lines(app) else {
        return;
    };
    // Mirror ui.rs render_minimap: the inner area excludes the 1-cell border on
    // each side; the viewport height proxy is inner_h.
    let inner_h = rect.height.saturating_sub(2) as usize;
    if inner_h == 0 {
        return;
    }
    let inner_y = rect.y.saturating_add(1);
    // Map the click y to an inner row, clamping border clicks to the nearest
    // inner row so the fraction stays 0..1.
    let row = if row_y < inner_y {
        0
    } else if row_y >= inner_y + inner_h as u16 {
        inner_h.saturating_sub(1)
    } else {
        (row_y - inner_y) as usize
    };
    // Invert the indicator mapping: row = scroll * inner_h / total
    // -> scroll = row * total / inner_h (top-aligned).
    let raw_target = row * total_lines / inner_h;
    // Center the clicked line in the viewport, matching the requirement's
    // "minus viewport half" and keeping the handler/ui mapping consistent so
    // the indicator tracks.
    let viewport_h = inner_h;
    let centered = raw_target.saturating_sub(viewport_h / 2);
    let max_scroll = total_lines.saturating_sub(viewport_h);
    app.source_scroll = centered.min(max_scroll);
}

/// module-ui-navigation D3: the module UI's map panel claims the pointer
/// before element hit-testing on this path too, so a press over the map
/// focuses no element, adjusts no value, and pans nothing. The panel is
/// published in window points and these events are cells — the app's own
/// cell geometry is points rounded into the grid — so the panel is compared
/// in that same rounded space. Gestures themselves stay on the window frame
/// path (`handle_graph_window_frame`), which is the live pointer path.
fn handle_module_ui_mouse(mouse: MouseEvent, app: &mut App) -> bool {
    if !physical_minimap_claims_cell(app, mouse.column, mouse.row) {
        return false;
    }
    // A press on the map still focuses the pane it lives in; only the element
    // under it loses the press.
    if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
        focus_pane_at(app, mouse.column, mouse.row);
    }
    app.hovered_component = None;
    true
}

/// Element hit-testing for the module UI — hover, press, release and wheel on
/// the component under the pointer. Terminal step of the mouse chain, so it
/// runs only after every surface above declined the event.
fn handle_element_mouse(mouse: MouseEvent, app: &mut App) {
    let hit = app
        .component_rects
        .iter()
        .find(|(_, rect)| rect_contains(*rect, mouse.column, mouse.row))
        .map(|(idx, _)| *idx);
    match mouse.kind {
        MouseEventKind::Moved => app.hovered_component = hit,
        MouseEventKind::Down(MouseButton::Left) => handle_element_press(mouse, app, hit),
        MouseEventKind::Up(_) => handle_element_release(app),
        MouseEventKind::ScrollUp => handle_element_wheel(app, hit, -1, 0.05),
        MouseEventKind::ScrollDown => handle_element_wheel(app, hit, 1, -0.05),
        _ => {}
    }
}

/// A left press: focus the pane under the pointer, then either press the
/// component under it or clear the selection on empty space.
fn handle_element_press(mouse: MouseEvent, app: &mut App, hit: Option<usize>) {
    // A click inside a pane focuses that pane (spec "Focus routing
    // across panes"); an empty pane has no view to focus.
    focus_pane_at(app, mouse.column, mouse.row);
    match hit {
        Some(idx) => press_component(mouse, app, idx),
        None => clear_selection_on_empty_press(mouse, app),
    }
}

/// A press on a component: hover it, toggle it (unless processing is paused),
/// arm the modifier chord, then select it.
fn press_component(mouse: MouseEvent, app: &mut App, idx: usize) {
    app.hovered_component = Some(idx);
    let Some(token) = app
        .patch
        .as_ref()
        .and_then(|p| p.hw_components.get(idx))
        .map(|c| c.id.clone())
    else {
        return;
    };
    if !app.processing_paused {
        if let Some(patch) = &mut app.patch {
            if let Some(comp) = patch.hw_components.get_mut(idx) {
                toggle_component(comp);
                app.status_message = format!("Toggled: {}", comp.label);
            }
        }
    }
    // Modifier hold: mouse Down without keyboard modifiers on a component.
    // Sets `hold_component` so the panels paint a wash backdrop; clears
    // when the mouse is released or leaves the panel area. Ctrl+Click /
    // Ctrl+Shift+Click toggle the persistent single-var latch instead
    // (design D chord); the momentary hold stays on the plain Down.
    if mouse.modifiers.ctrl {
        let on = app.toggle_modifier_latch(&token);
        app.status_message = if on {
            app.modifier_status()
                .unwrap_or_else(|| format!("MOD {token} latched"))
        } else {
            String::from("Modifier latch cleared")
        };
    } else if mouse.modifiers == key_modifiers::NONE {
        app.hold_component = Some(token.clone());
        app.refresh_modifier_influence();
        if let Some(status) = app.modifier_status() {
            app.status_message = status;
        }
    }
    app.select_component(token);
}

/// Empty-space click: clear the selection without moving `source_scroll`
/// (deselection stability). Clicks on the minimap column (click-to-scroll owns
/// it) and on the source viewer pane (a bare source click keeps the selection
/// so occurrence navigation keeps working there) leave the selection alone.
fn clear_selection_on_empty_press(mouse: MouseEvent, app: &mut App) {
    let on_minimap = app
        .minimap_rect
        .is_some_and(|rect| rect_contains(rect, mouse.column, mouse.row));
    let over_viewer_pane = app.pane_hit_rects.iter().any(|(id, rect)| {
        app.layout.pane(*id).view == Some(ViewType::SourceViewer)
            && rect_contains(*rect, mouse.column, mouse.row)
    });
    if !on_minimap && !over_viewer_pane {
        app.clear_selected_component();
    }
}

/// Momentary hold release: drop the held token and its wash. The status clears
/// only when no latch survives; otherwise it falls back to the latched MOD line.
fn handle_element_release(app: &mut App) {
    if app.hold_component.is_none() {
        return;
    }
    app.hold_component = None;
    app.refresh_modifier_influence();
    if app.latched_component.is_none() {
        app.status_message.clear();
    } else if let Some(status) = app.modifier_status() {
        app.status_message = status;
    }
}

/// Wheel on a component: pan the rack while it overflows (physical-view
/// wheel-pan, design D5 — `physical_pan_if_overflow` also gates the viewer and
/// graph surfaces away), otherwise step the hovered knob/fader value by
/// `delta` in the wheel's direction.
fn handle_element_wheel(app: &mut App, hit: Option<usize>, pan_dy: i32, delta: f32) {
    if app.physical_pan_if_overflow(0, pan_dy) {
        return;
    }
    let Some(idx) = hit else {
        return;
    };
    if app.processing_paused {
        return;
    }
    if let Some(patch) = &mut app.patch {
        if let Some(comp) = patch.hw_components.get_mut(idx) {
            adjust_value(comp, delta);
        }
    }
}

/// Bound a dragged node's position to a sane virtual-plane window. Mouse
/// coordinates are already inside the terminal, but the grab offset can carry
/// the sum far out; the renderer's min/max fit maps any bounded set onto the
/// surface, so this only guards against float blowup while keeping the node
/// reachable.
const DRAG_POSITION_LIMIT: f32 = 10_000.0;
fn clamp_drag(v: f32) -> f32 {
    v.clamp(-DRAG_POSITION_LIMIT, DRAG_POSITION_LIMIT)
}

/// `x` on the hovered graph node: toggle per-circuit processing and rebuild
/// the graph (terminal graph key; shared with the GPU window, task 3.1).
/// No-op without a hovered node; the caller has already consumed the key.
fn graph_node_processing_toggle(app: &mut App, idx: usize) {
    let Some(node) = app.graph.as_ref().and_then(|g| g.nodes.get(idx)).cloned() else {
        return;
    };
    let now_disabled = app.toggle_circuit_processing(&node.circuit, node.instance_index);
    app.rebuild_graph();
    app.status_message = if now_disabled {
        format!(
            "Processing disabled: {} {}",
            node.circuit, node.instance_index
        )
    } else {
        format!(
            "Processing enabled: {} {}",
            node.circuit, node.instance_index
        )
    };
}

/// `p` on the hovered graph node: toggle the pin anchor and rebuild the graph
/// (terminal graph key; shared with the GPU window, task 3.1). No-op without
/// a hovered node.
fn graph_node_pin_toggle(app: &mut App, idx: usize) {
    let Some(node) = app.graph.as_ref().and_then(|g| g.nodes.get(idx)).cloned() else {
        return;
    };
    let now_pinned = app.toggle_pin(&node.id);
    app.rebuild_graph();
    app.status_message = if now_pinned {
        format!("Pinned: {} {}", node.circuit, node.instance_index)
    } else {
        format!("Unpinned: {} {}", node.circuit, node.instance_index)
    };
}

/// `e` on the hovered graph node: open the circuit label edit overlay with the
/// stored label as draft (the terminal graph `e` branch, extracted so the GPU
/// window shares it, task 3.1). Returns whether an edit was started.
fn begin_graph_node_edit(app: &mut App, idx: usize) -> bool {
    let Some(node) = app.graph.as_ref().and_then(|g| g.nodes.get(idx)).cloned() else {
        return false;
    };
    let draft = app
        .current_patch_path
        .as_ref()
        .and_then(|p| app.label_store.circuit_label(p, &node.id))
        .unwrap_or_default();
    open_circuit_edit(app, &node.id, draft);
    true
}

/// Apply one GPU-graph-window frame to the shared `App` (task 3.1).
///
/// The window is another pointer/keyboard surface over the same graph: hover
/// and drag hit-test window-space pointers against the graph layout via
/// [`crate::graph_render::GraphCamera`] (`pixel → world → node index`),
/// mirroring how node hit-testing drives the terminal surface. `x`/`p`/`e`
/// act on the hovered node exactly like the terminal graph keys. No camera
/// yet (graph not fitted) means nothing is interactive. The windowed loop in
/// `main.rs` owns both the window and the `App`, so it calls this once per
/// painted frame (D6: the loop acts on what it owns).
///
/// Read as resolve pointer → resolve targets → dispatch. The steps are the
/// frame's stages in their original order; the ones that used to end the frame
/// with an early `return` say so through a `bool` instead.
pub fn handle_graph_window_frame(frame: &crate::gui::WindowFrame, app: &mut App) {
    // Reap a finished background upload (same non-blocking poll as the key
    // path, so mouse-only frames still land the verdict).
    app.poll_upload();
    // The picker overlay owns window input while it is open: its own frame
    // report (wheel/hover/click) is applied by the painter
    // (`gui::paint_overlays` -> `handle_picker_frame`), so the graph beneath
    // must not also drag, select, or zoom.
    if app.showing_picker {
        return;
    }
    // The panes that take the pointer without a graph own the frame first; a
    // pointer over one of them never reaches the graph beneath.
    if route_physical_pane_pointer(frame, app) || route_optimizer_pane_pointer(frame, app) {
        return;
    }
    // Resolve the camera before anything is hit-tested, so hover and drag agree
    // with the pan/zoom just applied.
    let Some((camera, origin)) = sync_window_camera(frame, app) else {
        app.hovered_graph_node = None;
        app.hovered_group = None;
        // A rectangle whose camera vanished mid-drag (grouping change, patch
        // load) cannot be fitted to anything; drop it with the camera.
        app.graph_zoom_rect = None;
        return;
    };
    let world = graph_world_sizes(app);
    let world_point = frame
        .pointer
        .map(|(px, py)| camera.pixel_to_world(px - origin.0, py - origin.1));
    // Both targets are resolved before dispatch: the group answers a press on its
    // own drawn body, the node answers a press on a member inside an open group.
    // An open spread group draws its members gathered on its card, so the node
    // test reads the grouping answer's drawn list, not the layout's positions.
    let drawn = graph_drawn_positions(app);
    let group_hit = group_hover_target(app, &world, world_point);
    let node_hit = node_hover_target(&drawn, &world, world_point, camera.zoom);
    publish_graph_hover(app, group_hit, node_hit);
    // The right button owns the zoom-to-rectangle drag. Claimed here, on the
    // press frame, because `WindowFrame` carries no press origin: a rectangle
    // that starts on the minimap panel must not zoom the world beneath it.
    let mods = app.pointer_mods;
    if apply_zoom_rect_press(frame, app, origin, mods) {
        return;
    }
    if apply_zoom_rect_drag(frame, app, mods) {
        return;
    }
    commit_window_marquee(frame, app);
    commit_window_selection(frame, app);

    // Ctrl+primary is the mouse pan (`sync_window_camera` above already applied
    // its delta): it must not also select, open a group, anchor a minimap
    // marquee or grab a node.
    if !mods.ctrl
        && frame.primary_pressed
        && handle_window_press(frame, app, node_hit, &camera, origin)
    {
        return;
    }
    if !mods.ctrl && apply_window_drag(frame, app, &camera, origin) {
        return;
    }
    if release_zoom_rect(app, &camera, origin, mods) {
        return;
    }
    if release_minimap_drag(frame, app, origin) {
        return;
    }
    release_window_drag(frame, app);
    apply_window_graph_keys(frame, app);
}

/// Module UI (Physical pane) pointer routing for the window frame. The module UI
/// has no graph, so this runs before the graph-camera gate: hover/click on the
/// rack works with no graph open. `true` = the pointer was over a Physical pane
/// and the frame is done; a pointer elsewhere drops a stale module-UI hover and
/// lets the frame continue.
fn route_physical_pane_pointer(frame: &crate::gui::WindowFrame, app: &mut App) -> bool {
    let Some((px, py)) = frame.pointer else {
        return false;
    };
    let col = px.round().max(0.0) as u16;
    let row = py.round().max(0.0) as u16;
    let in_physical_pane = app.pane_hit_rects.iter().any(|(id, rect)| {
        app.layout.pane(*id).view == Some(ViewType::Physical) && rect_contains(*rect, col, row)
    });
    if !in_physical_pane {
        // Pointer is over a different pane: drop a stale module-UI hover, then
        // fall through to the graph logic unchanged.
        app.hovered_component = None;
        return false;
    }
    // module-ui-navigation D3: the map's panel is painted over the rack, so it
    // claims the pointer before element hit-testing — a press there focuses no
    // element and starts no drag, and a gesture already anchored on it keeps the
    // pointer wherever the drag ends. Checked before the hit below, so no cell
    // under the panel can win the frame.
    if claim_physical_minimap(frame, app) {
        return true;
    }
    let hit = app
        .component_rects
        .iter()
        .find(|(_, rect)| rect_contains(*rect, col, row))
        .map(|(idx, _)| *idx);
    app.hovered_component = hit;
    if frame.primary_pressed {
        focus_pane_at(app, col, row);
        if let Some(idx) = hit {
            let token_id = app
                .patch
                .as_ref()
                .and_then(|p| p.hw_components.get(idx))
                .map(|c| c.id.clone());
            if let Some(token) = token_id {
                // Click semantics (droid_tui-8ia, decided): a left-click
                // on a module-UI element FOCUSES it across surfaces and
                // never toggles state — the element stays selected, the
                // source pane jumps to its occurrence, and the graph
                // highlights its register entity + influence subtree.
                // State toggle stays on Enter/Space over the hovered
                // cell (`handle_event`).
                app.select_component(token.clone());
                // Focus the graph on the element's own node(s) when the
                // graph pane is open (its camera + canvas are then
                // published). `select_component` already filled the
                // influence set with the register endpoints.
                if app.pane_holding(ViewType::Graph).is_some() {
                    let focus = app.influence.as_ref().map(|s| s.influenced_nodes.clone());
                    if let Some(focus) = focus {
                        app.center_graph_camera_on_nodes(&focus);
                    }
                }
                app.status_message = format!("Focused: {token}");
            }
        }
    }
    true
}

/// Claim the module UI's minimap panel for this pointer frame
/// (module-ui-navigation D3); `true` = the pointer belongs to the map and the
/// frame is done.
///
/// Precedence is the whole point: the panel is painted opaque over the rack, so
/// a press on it must reach neither element hit-testing nor a node drag, and a
/// gesture that started there owns the pointer wherever it ends — a drag can run
/// off the panel, and its release must still be the map's.
///
/// No pane-origin shift applies here, unlike [`apply_minimap_press`]: the graph
/// publishes its panel canvas-relative while its pointer arrives in window
/// space, but this panel is published straight from the pane's absolute rect
/// (`gui::paint_panes`), so panel and pointer are already in the same space.
/// Both the panel and the transform the release inverts are the painter's own
/// published answer ([`crate::app::App::physical_minimap`]), never a second
/// derivation of the same geometry (design D2).
fn claim_physical_minimap(frame: &crate::gui::WindowFrame, app: &mut App) -> bool {
    // A gesture in flight answers first, before the panel is consulted: the map
    // can be dropped mid-drag (performance view, patch load) and the marquee
    // must still end with it rather than linger.
    if app.physical_minimap_drag.is_some() {
        if frame.primary_released {
            release_physical_minimap_drag(app);
            return true;
        }
        if let Some(pointer) = frame.pointer {
            update_physical_minimap_drag(app, pointer);
        }
        return true;
    }
    let Some(pointer) = frame.pointer else {
        return false;
    };
    let Some(panel) = app.physical_minimap.as_ref().map(|map| map.panel) else {
        return false;
    };
    if !rect_pt_contains(panel, pointer) {
        return false;
    }
    // Nothing beneath the panel is hovered: the hover reveal and Enter/Space
    // must not name an element the map covers.
    app.hovered_component = None;
    if frame.primary_pressed {
        // A press on the map still focuses the pane it lives in (spec "Focus
        // routing across panes"); only the element under it loses the press.
        focus_pane_at(
            app,
            pointer.0.round().max(0.0) as u16,
            pointer.1.round().max(0.0) as u16,
        );
        // A click is a zero-extent drag: the anchor is placed here and the
        // release decides between centring and region zoom, so the view cannot
        // jump on the press frame.
        let (ax, ay) = clamp_to_physical_minimap(panel, pointer);
        app.physical_minimap_drag = Some((ax, ay, ax, ay));
    }
    true
}

/// Clamp a window point into the minimap's map area — the panel inset by
/// [`crate::physical::RACK_MINIMAP_INSET`], the area the case and its modules
/// are drawn in. A drag that left the map lands on the nearest edge, so the
/// marquee never names rack the panel does not show.
fn clamp_to_physical_minimap(panel: crate::physical::RectPt, point: (f32, f32)) -> (f32, f32) {
    let inset = crate::physical::RACK_MINIMAP_INSET;
    let (w, h) = (panel.w - 2.0 * inset, panel.h - 2.0 * inset);
    let (x0, y0, x1, y1) = if w > 0.0 && h > 0.0 {
        (
            panel.x + inset,
            panel.y + inset,
            panel.x + inset + w,
            panel.y + inset + h,
        )
    } else {
        (panel.x, panel.y, panel.x + panel.w, panel.y + panel.h)
    };
    (point.0.clamp(x0, x1), point.1.clamp(y0, y1))
}

/// Extend the live module-UI marquee to `pointer` for one drag frame, clamped
/// into the map area. A no-op without a marquee in flight.
fn update_physical_minimap_drag(app: &mut App, pointer: (f32, f32)) {
    let Some((ax, ay, _cx, _cy)) = app.physical_minimap_drag else {
        return;
    };
    let Some(panel) = app.physical_minimap.as_ref().map(|map| map.panel) else {
        return;
    };
    let (cx, cy) = clamp_to_physical_minimap(panel, pointer);
    app.physical_minimap_drag = Some((ax, ay, cx, cy));
}

/// Finish a module-UI map gesture on release. A click — a marquee shorter than
/// [`MINIMAP_DRAG_MIN_PX`] on either axis, the graph map's own threshold —
/// centres the pane on the rack point under the press; a real drag fits the zoom
/// to the rack region the marquee covers. The marquee is always cleared.
///
/// Both answers come from the published map's own transform (design D2): the
/// pointer inverts the painter's scale rather than deriving a second one.
fn release_physical_minimap_drag(app: &mut App) {
    let Some((ax, ay, cx, cy)) = app.physical_minimap_drag.take() else {
        return;
    };
    // The map can vanish mid-gesture (a patch load, the performance view); the
    // marquee goes with it rather than naming rack nothing can be fitted to.
    let Some(transform) = app.physical_minimap.as_ref().map(|map| map.transform) else {
        return;
    };
    if (cx - ax).abs() < MINIMAP_DRAG_MIN_PX || (cy - ay).abs() < MINIMAP_DRAG_MIN_PX {
        // A click: a zero-size rect centres the pane on the point under the
        // press, at the current zoom.
        let (x, y) = crate::physical::minimap_rack_point(transform, (ax, ay));
        if app.physical_center_on_rect(crate::physical::RectPt::new(x, y, 0.0, 0.0)) {
            app.status_message = format!("Minimap: centred on ({x:.0}, {y:.0})");
        }
        return;
    }
    let (min_x, min_y, max_x, max_y) =
        crate::physical::minimap_rack_bounds(transform, (ax, ay), (cx, cy));
    if app.physical_fit_region(min_x, min_y, max_x, max_y) {
        app.status_message = format!(
            "Minimap zoom {}%: rack ({min_x:.0}, {min_y:.0})-({max_x:.0}, {max_y:.0})",
            (app.physical_zoom * 100.0) as u32
        );
    }
}

/// Optimizer pane pointer routing (optimizer-click-focus): a click on a candidate
/// row previews it (the Enter-equivalent) — the preview recolors the graph by
/// latency change and focuses the affected node across views. Handled before the
/// graph-camera gate so it works even with no graph open. `true` = the pointer was
/// over the optimizer pane and the frame is done, whether or not it landed on a
/// row (the pane keeps its own scroll state either way).
fn route_optimizer_pane_pointer(frame: &crate::gui::WindowFrame, app: &mut App) -> bool {
    let Some((px, py)) = frame.pointer else {
        return false;
    };
    let col = px.round().max(0.0) as u16;
    let row = py.round().max(0.0) as u16;
    let in_optimizer = app.pane_hit_rects.iter().find(|(id, rect)| {
        app.layout.pane(*id).view == Some(ViewType::Optimizer) && rect_contains(*rect, col, row)
    });
    let Some((_, rect)) = in_optimizer else {
        return false;
    };
    let row_count = app.optimizer.as_ref().map_or(0, |s| s.candidates.len());
    if let Some(ri) = optimizer_row_at(*rect, col, row, row_count) {
        if let Some(state) = app.optimizer.as_mut() {
            state.cursor = ri;
        }
        if frame.primary_pressed {
            app.optimizer_preview(ri);
        }
    }
    true
}

/// Resolve this frame's camera and pane origin, applying the pan/zoom the window
/// reported before any hit test, so hover and drag rects stay aligned with the
/// freshly painted view. `None` = no camera yet (the graph has not been fitted),
/// which is what makes the graph non-interactive.
///
/// The scene is painted as absolute window coordinates from the graph pane's
/// origin (the egui painter has no translate; the scene builder shifts the camera
/// by the pane origin), but this shared camera is pane-relative. The pointer and
/// wheel-zoom anchor arrive in window coordinates, so they are mapped into the
/// pane before the world mapping, or click/drag/wheel land one pane origin away
/// from the drawn node.
///
/// Window pan/zoom reaches the shared camera (design D5): both surfaces consume
/// the same camera, so a middle-drag or wheel zoom in the window moves the
/// terminal tile identically.
fn sync_window_camera(
    frame: &crate::gui::WindowFrame,
    app: &mut App,
) -> Option<(crate::graph_render::GraphCamera, (f32, f32))> {
    let mut camera = app.graph_camera?;
    let origin = graph_pane_origin(app);
    if frame.pan_delta != (0.0, 0.0) {
        camera = crate::gui::camera_pan(&camera, frame.pan_delta.0, frame.pan_delta.1);
    }
    if let Some((factor, (ax, ay))) = frame.zoom {
        camera = crate::gui::camera_zoom_about(&camera, factor, (ax - origin.0, ay - origin.1));
    }
    app.graph_camera = Some(camera);
    Some((camera, origin))
}

/// Every node's world-space `(width, height)`, the extents the painter draws and
/// therefore the extents the hit tests measure against. Empty with no graph open.
///
/// [`crate::layout::drawn_world_sizes`] is mode-aware (in sections mode it
/// applies the lane width cap), so the test rect matches the drawn frame instead
/// of reaching past a capped node (graph-zoom-node-scaling, design decision 5).
fn graph_world_sizes(app: &App) -> Vec<(f32, f32)> {
    app.graph.as_ref().map_or_else(Default::default, |graph| {
        crate::layout::drawn_world_sizes(app.layout_mode, graph)
    })
}

/// The positions the graph pane draws its nodes at: the solved/animated ones,
/// except that an open spread group draws its members gathered on its card
/// ([`crate::graph_group::GroupedView::drawn`]). Warmed through the cached
/// grouping answer rather than recomputed, so the hit test and the painter read
/// one list (ADR 40).
fn graph_drawn_positions(app: &mut App) -> Vec<(f32, f32)> {
    let display = app.graph_display_positions();
    app.grouped_view()
        .map_or(display, |view| view.drawn.clone())
}

/// The group under the window pointer, as the pane draws it: a collapsed group's
/// box first, then an expanded group's outline.
///
/// Group extents are world-space bodies exactly like a node (design D4), so hover
/// and click travel this same pointer path instead of a second rect list: the
/// extents are projected through the one camera the painter draws with, and the
/// group's index is what the hover publishes. A group draws either as one
/// collapsed box or, once open, as its members inside an outline (design D5), so
/// both are targets — the outline is what lets a second press reach the group it
/// just opened. Collapsed boxes are tested first: that path keeps the priority it
/// has always had.
fn group_hover_target(
    app: &mut App,
    world: &[(f32, f32)],
    world_point: Option<(f32, f32)>,
) -> Option<usize> {
    let (wx, wy) = world_point?;
    let isolated = app.isolated_group;
    let view = app.grouped_view()?;
    let collapsed = collapsed_group_boxes(view, world, isolated);
    let outlines = expanded_group_boxes(view, world);
    collapsed
        .iter()
        .chain(outlines.iter())
        .find(|(_, (x0, y0, x1, y1))| wx >= *x0 && wx < *x1 && wy >= *y0 && wy < *y1)
        .map(|(group, _)| *group)
}

/// The node under the window pointer, tested against the positions that are drawn
/// — the settle interpolation while an animation runs, and the gathered grid of
/// an open spread group (`positions` is what the pane paints, see
/// [`graph_drawn_positions`]), not the solved ones.
///
/// Hit-testing is in world units against each node's own world extent
/// (graph-zoom-node-scaling, design decision 5): the drawn frame *is* that rect
/// projected through the camera, so the test is exact at every zoom and needs no
/// `/ zoom` conversion. A minimum hit size, converted into world units, keeps a
/// node selectable when its drawn frame is only a few pixels, expanding the test
/// rect symmetrically. First match wins.
fn node_hover_target(
    positions: &[(f32, f32)],
    world: &[(f32, f32)],
    world_point: Option<(f32, f32)>,
    zoom: f32,
) -> Option<usize> {
    let (wx, wy) = world_point?;
    let min_w = App::GRAPH_MIN_HIT_PX / zoom;
    let min_h = App::GRAPH_MIN_HIT_PX / zoom;
    positions.iter().enumerate().find_map(|(i, &(x, y))| {
        let (w, h) = world.get(i).copied().unwrap_or((0.0, 0.0));
        let hw = (w.max(min_w) - w) / 2.0;
        let hh = (h.max(min_h) - h) / 2.0;
        (wx >= x - hw && wx < x + w + hw && wy >= y - hh && wy < y + h + hh).then_some(i)
    })
}

/// Publish this frame's hover: the group under the pointer and then the node
/// under it. Both are `None` without a pointer, which is what clears them.
///
/// The node hit test sees every model node even inside an open group: the
/// grouping view is a drawing answer, so a member's frame keeps answering hover
/// (the `p`/`x` keys stay meaningful on it) while a press over a collapsed box
/// opens the group instead of selecting.
///
/// Back-edge sink hover (design D2): surface "reads _X 1 loop behind" in the
/// status bar when the hover enters a node that has one; a node without a back
/// edge leaves the previous status untouched. This lived only in the terminal
/// mouse path until droid_tui-7e1 retired it, so porting it here is what keeps the
/// behaviour on the surface users actually use.
fn publish_graph_hover(app: &mut App, group_hit: Option<usize>, node_hit: Option<usize>) {
    let previous_hover = app.hovered_graph_node;
    app.hovered_group = group_hit;
    app.hovered_graph_node = node_hit;
    if app.hovered_graph_node != previous_hover {
        if let Some(text) = app
            .hovered_graph_node
            .and_then(|idx| app.back_edge_hover_status(idx))
        {
            app.status_message = text;
        }
    }
}

/// Commit the marquee selection the window reported (ibu-marquee-selection): the
/// window already highlighted `marquee.nodes` in scene order, so the first
/// enclosed index is the primary. It arrives in the same window-space mapping the
/// click path uses, matching the drawn highlight.
///
/// `marquee.nodes` are scene-body indices, and a collapsed group is one body
/// standing in for all its members, so the index no longer names the same
/// `graph.nodes` entry once anything is grouped; the grouping view restores the
/// mapping (design D4). An empty marquee is a no-op, and the selection guard keeps
/// a held drag from churning scroll/cursor through repeated `select_circuit`
/// calls.
fn commit_window_marquee(frame: &crate::gui::WindowFrame, app: &mut App) {
    // A minimap gesture names a region of the map, not nodes: the press that
    // anchored it returned before any node was taken, and the canvas marquee the
    // same drag produces over the panel must not also select what it covers.
    if app.minimap_drag.is_some() {
        return;
    }
    let Some(first) = frame
        .marquee
        .as_ref()
        .and_then(|m| m.nodes.first().copied())
    else {
        return;
    };
    let isolated = app.isolated_group;
    let primary = app
        .grouped_view()
        .and_then(|view| scene_body_node(view, isolated, first));
    if let Some(node_id) = primary
        .and_then(|node| app.graph.as_ref().and_then(|g| g.nodes.get(node)))
        .map(|n| n.id.clone())
    {
        if app.selected_circuit() != Some(&node_id) {
            app.select_circuit(node_id);
        }
    }
}

/// Publish the frame's retained node selection into `App`
/// (graph-view-aspect-and-zoom 2.0).
///
/// The window keeps the committed marquee set between frames (`next_selection`)
/// and reports it on every frame, while `commit_window_marquee` only names the
/// primary. Resolving to `NodeId`s here means a later rebuild that reorders nodes
/// cannot leave a stale scene index behind, and a collapsed group body
/// contributes every member it hides ([`scene_body_selection`]) instead of being
/// counted as one node. A minimap gesture names map regions, not nodes, so it
/// publishes nothing — the guard the primary commit applies.
fn commit_window_selection(frame: &crate::gui::WindowFrame, app: &mut App) {
    if app.minimap_drag.is_some() {
        return;
    }
    let isolated = app.isolated_group;
    let model_indices = app.grouped_view().map_or_else(Vec::new, |view| {
        scene_body_selection(view, isolated, &frame.selection)
    });
    let Some(graph) = app.graph.as_ref() else {
        return;
    };
    let node_ids: Vec<NodeId> = model_indices
        .into_iter()
        .filter_map(|index| graph.nodes.get(index))
        .map(|node| node.id.clone())
        .collect();
    app.set_graph_selection(node_ids);
}

/// Dispatch this frame's press. `true` ends the frame, which is what the early
/// returns in this path always did: the minimap, a group's own drawn body, and a
/// press on empty canvas all act alone, and none of them reaches the drag,
/// release, or key steps below.
///
/// Precedence is the whole point of this helper. The minimap is painted over the
/// scene, so it answers first. A press on a group's drawn body then belongs to the
/// group (`apply_group_press`) — except over an open group's member, which is a
/// node again and selects like any other. Only then does a node take the press.
fn handle_window_press(
    frame: &crate::gui::WindowFrame,
    app: &mut App,
    node_hit: Option<usize>,
    camera: &crate::graph_render::GraphCamera,
    origin: (f32, f32),
) -> bool {
    if apply_minimap_press(frame, app, origin) {
        return true;
    }
    if let Some(group) = app.hovered_group {
        if apply_group_press(app, group, node_hit) {
            return true;
        }
    }
    let Some(node_index) = node_hit else {
        app.hovered_graph_node = None;
        return true;
    };
    app.hovered_graph_node = Some(node_index);
    // Clicking a node selects its circuit (design D4) — shared selection
    // propagates to the source viewer, panels, and terminal tile.
    if let Some(node) = app.graph.as_ref().and_then(|g| g.nodes.get(node_index)) {
        app.select_circuit(node.id.clone());
    }
    let Some((px, py)) = frame.pointer else {
        return true;
    };
    // A gathered member is drawn away from the position the layout holds for it
    // (its open spread group gathered it onto the card), so a drag would move a
    // position nobody can see while the drawn body stayed put. The selection
    // above still lands; dragging waits for the group to be closed.
    if app
        .grouped_view()
        .is_some_and(|view| view.is_gathered(node_index))
    {
        return false;
    }
    // A grab ends the animation: the drag must start from the final solved
    // layout, not the animated position under the cursor.
    app.cancel_graph_settle();
    let (wx, wy) = camera.pixel_to_world(px - origin.0, py - origin.1);
    if let Some((nx, ny)) = app.graph_positions.get(node_index).copied() {
        // Grab offset in world units so the node follows the pointer
        // without jumping on the first drag delta (mirrors GraphDrag).
        app.graph_drag = Some(GraphDrag {
            node_index,
            offset_x: nx - wx,
            offset_y: ny - wy,
        });
    }
    false
}

/// Minimum marquee extent (window points) on either axis before a minimap drag
/// is a region zoom: below it the gesture is a click, which keeps panning to the
/// anchor's world point.
const MINIMAP_DRAG_MIN_PX: f32 = 3.0;

/// The minimap panel's map area in window points: the published panel (published
/// canvas-relative, so the pane origin shifts it into window space) inset by
/// [`crate::gui::MINIMAP_INSET`]. `None` without a published panel, or with a
/// panel too small to hold its own inset. The drag clamp and the marquee's own
/// bounds both come from here, so they cannot disagree.
fn minimap_inner_window(app: &App, origin: (f32, f32)) -> Option<(f32, f32, f32, f32)> {
    let panel = app.graph_minimap_panel_egui?;
    let inset = crate::gui::MINIMAP_INSET;
    let (w, h) = (panel.width() - 2.0 * inset, panel.height() - 2.0 * inset);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    Some((
        panel.min.x + origin.0 + inset,
        panel.min.y + origin.1 + inset,
        w,
        h,
    ))
}

/// Clamp a window-space point into the minimap's map area; a point outside the
/// panel (a drag that left the map) lands on the nearest edge, so the marquee
/// never names world beyond what the panel shows.
fn clamp_to_minimap(app: &App, point: (f32, f32), origin: (f32, f32)) -> (f32, f32) {
    let Some((x, y, w, h)) = minimap_inner_window(app, origin) else {
        return point;
    };
    (point.0.clamp(x, x + w), point.1.clamp(y, y + h))
}

/// Pan the camera so `world` is the canvas centre — the minimap's click action,
/// shared by the press path's click release. Silent without a seeded camera
/// (nothing has been fitted yet, so there is nothing to pan).
fn pan_minimap_to_world(app: &mut App, world: (f32, f32)) {
    let Some(mut camera) = app.graph_camera else {
        return;
    };
    let (vw, vh) = app.graph_canvas_px.unwrap_or((800.0, 600.0));
    camera.pan = (
        world.0 * camera.zoom - vw / 2.0,
        world.1 * camera.zoom - vh / 2.0,
    );
    app.graph_camera = Some(camera);
    app.status_message = format!("Minimap click: pan to ({:.0}, {:.0})", world.0, world.1);
}

/// A press inside the minimap panel starts a region-zoom marquee; `true` = the
/// press was the minimap's, so the scene beneath it stays untouched.
///
/// A click is a zero-extent drag: nothing moves here, and the release
/// ([`release_minimap_drag`]) pans to the anchor's world point exactly as the
/// click always did. A drag becomes a zoom instead, so the camera cannot jump on
/// the press frame.
///
/// `panel_egui` is canvas-relative while the pointer is window-space, so the pane
/// origin shifts it into window space here. The anchor is clamped into the
/// panel's map area, so a press on the panel's inset border starts at the nearest
/// map edge. The transform's scale gate keeps a degenerate map (a zero extent
/// divides by zero) from anchoring a marquee at all — the same map
/// [`crate::gui::minimap_world_point`] refuses to invert.
fn apply_minimap_press(frame: &crate::gui::WindowFrame, app: &mut App, origin: (f32, f32)) -> bool {
    let (Some(pointer), Some(panel_egui)) = (frame.pointer, app.graph_minimap_panel_egui) else {
        return false;
    };
    let (ox, oy) = origin;
    let panel_window = egui::Rect::from_min_size(
        egui::pos2(panel_egui.min.x + ox, panel_egui.min.y + oy),
        panel_egui.size(),
    );
    if !panel_window.contains(egui::pos2(pointer.0, pointer.1)) {
        return false;
    }
    if let Some((_bx, _by, _bw, _bh, _ix, _iy, sx, sy)) = app.graph_minimap_transform {
        if sx > 0.0 && sy > 0.0 {
            // Both corners live inside the map area from the start: a press on
            // the panel's inset border anchors at the nearest map edge instead
            // of naming world the panel does not show.
            let anchor = clamp_to_minimap(app, (pointer.0, pointer.1), origin);
            app.minimap_drag = Some((anchor.0, anchor.1, anchor.0, anchor.1));
        }
    }
    true
}

/// Extend the live minimap marquee to `pointer` for one drag frame, clamped into
/// the map area. A no-op without a marquee in flight.
fn update_minimap_drag(app: &mut App, pointer: (f32, f32), origin: (f32, f32)) {
    let Some((ax, ay, _cx, _cy)) = app.minimap_drag else {
        return;
    };
    let (cx, cy) = clamp_to_minimap(app, pointer, origin);
    app.minimap_drag = Some((ax, ay, cx, cy));
}

/// Finish a minimap gesture on release. A click — a marquee shorter than
/// [`MINIMAP_DRAG_MIN_PX`] on either axis — pans to the anchor's world point,
/// exactly as the click always did; a real drag fits the camera to the world rect
/// under the marquee. The marquee is always cleared and `true` = consumed, so the
/// release never falls through to node handling: a gesture that began on the
/// minimap owns the pointer wherever it ended.
fn release_minimap_drag(
    frame: &crate::gui::WindowFrame,
    app: &mut App,
    origin: (f32, f32),
) -> bool {
    if !frame.primary_released {
        return false;
    }
    let Some((ax, ay, cx, cy)) = app.minimap_drag.take() else {
        return false;
    };
    // The map can vanish mid-gesture (a grouping change drops the minimap); the
    // marquee goes with it rather than naming world nothing can be fitted to.
    let Some(transform) = app.graph_minimap_transform else {
        return true;
    };
    let (ox, oy) = origin;
    if (cx - ax).abs() < MINIMAP_DRAG_MIN_PX || (cy - ay).abs() < MINIMAP_DRAG_MIN_PX {
        let world = crate::gui::minimap_world_point(transform, (ax - ox, ay - oy));
        pan_minimap_to_world(app, world);
        return true;
    }
    let (min_x, min_y, max_x, max_y) =
        crate::gui::minimap_world_bounds(transform, (ax - ox, ay - oy), (cx - ox, cy - oy));
    let (vw, vh) = app.graph_canvas_px.unwrap_or((800.0, 600.0));
    app.graph_camera = Some(crate::graph_render::GraphCamera::fit_to_world_with_nodes(
        crate::graph_render::WorldBounds {
            min_x,
            min_y,
            max_x,
            max_y,
        },
        app.graph_fit_node_world(),
        (vw, vh),
        0.0,
    ));
    // The bookkeeping `fit_graph_camera` does for a fit: the zoom preset latches
    // back onto the fitted-zoom entry, so `+`/`-` step from the region's frame
    // instead of from the zoom the user left behind.
    app.graph_zoom_preset = App::GRAPH_ZOOM_FIT_INDEX as u8;
    app.status_message =
        format!("Minimap zoom: world ({min_x:.0}, {min_y:.0})-({max_x:.0}, {max_y:.0})");
    true
}

/// Minimum span of a zoom-to-rectangle drag, in window points. A shorter drag
/// on either axis is consumed but moves nothing, so a right click never lurches
/// the camera.
const ZOOM_RECT_MIN_PX: f32 = 4.0;

/// Whether a window-space point lies on the graph minimap panel. The panel is
/// published canvas-relative by the painter, so the pane origin is added here.
fn minimap_claims_point(app: &crate::app::App, pointer: (f32, f32), origin: (f32, f32)) -> bool {
    app.graph_minimap_panel_egui.is_some_and(|panel| {
        let window = egui::Rect::from_min_size(
            egui::pos2(panel.min.x + origin.0, panel.min.y + origin.1),
            panel.size(),
        );
        window.contains(egui::pos2(pointer.0, pointer.1))
    })
}

/// Anchor a zoom-to-rectangle drag on the secondary-button press frame.
/// `true` = the press is the rectangle's, so the frame is done.
///
/// A press on the minimap panel is refused: the map owns its own corner, and a
/// rectangle that started there would zoom the world beneath a panel that is
/// drawn over it.
fn apply_zoom_rect_press(
    frame: &crate::gui::WindowFrame,
    app: &mut crate::app::App,
    origin: (f32, f32),
    mods: crate::app::PointerMods,
) -> bool {
    if !mods.secondary_pressed {
        return false;
    }
    let Some(pointer) = frame.pointer else {
        return false;
    };
    if minimap_claims_point(app, pointer, origin) {
        return false;
    }
    app.graph_zoom_rect = Some((pointer.0, pointer.1, pointer.0, pointer.1));
    true
}

/// Extend the live zoom-to-rectangle drag to this frame's pointer; `true` = a
/// drag is in flight and owns the frame.
fn apply_zoom_rect_drag(
    frame: &crate::gui::WindowFrame,
    app: &mut crate::app::App,
    mods: crate::app::PointerMods,
) -> bool {
    if !mods.secondary_down {
        return false;
    }
    let Some((ax, ay, _cx, _cy)) = app.graph_zoom_rect else {
        return false;
    };
    let Some(pointer) = frame.pointer else {
        return true;
    };
    app.graph_zoom_rect = Some((ax, ay, pointer.0, pointer.1));
    true
}

/// Finish a zoom-to-rectangle drag on the secondary-button release: fit the
/// camera to the world rect the rectangle covers, through the same
/// `fit_to_world_with_nodes` the minimap region zoom and `Shift+Z` use, and
/// latch the fitted-zoom preset so `+`/`-` step from this frame. A drag shorter
/// than [`ZOOM_RECT_MIN_PX`] on either axis is consumed and does nothing.
/// `true` = the release belonged to the rectangle.
fn release_zoom_rect(
    app: &mut crate::app::App,
    camera: &crate::graph_render::GraphCamera,
    origin: (f32, f32),
    mods: crate::app::PointerMods,
) -> bool {
    if !mods.secondary_released {
        return false;
    }
    let Some((ax, ay, cx, cy)) = app.graph_zoom_rect.take() else {
        return false;
    };
    if (cx - ax).abs() < ZOOM_RECT_MIN_PX || (cy - ay).abs() < ZOOM_RECT_MIN_PX {
        return true;
    }
    let a = camera.pixel_to_world(ax - origin.0, ay - origin.1);
    let b = camera.pixel_to_world(cx - origin.0, cy - origin.1);
    let (min_x, max_x) = (a.0.min(b.0), a.0.max(b.0));
    let (min_y, max_y) = (a.1.min(b.1), a.1.max(b.1));
    let (vw, vh) = app.graph_canvas_px.unwrap_or((800.0, 600.0));
    app.graph_camera = Some(crate::graph_render::GraphCamera::fit_to_world_with_nodes(
        crate::graph_render::WorldBounds {
            min_x,
            min_y,
            max_x,
            max_y,
        },
        app.graph_fit_node_world(),
        (vw, vh),
        0.0,
    ));
    app.graph_zoom_preset = App::GRAPH_ZOOM_FIT_INDEX as u8;
    app.status_message =
        format!("Zoom rectangle: world ({min_x:.0}, {min_y:.0})-({max_x:.0}, {max_y:.0})");
    true
}

/// Apply a press that landed on group `group`; `true` = the group consumed it.
/// A collapsed box opens the group instead of selecting: the box is not a node, so
/// it must not fall through to selecting whichever member's frame happens to sit
/// under the point, and the members stay reachable through expand or isolate
/// (design D4). An open group takes the opposite order, because its members are
/// drawn bodies again: a press on one selects it (node hit first, as on any other
/// node), and only the outline around them closes the group.
fn apply_group_press(app: &mut App, group: usize, node_hit: Option<usize>) -> bool {
    if group_drawn_expanded(app, group) && node_hit.is_some() {
        return false;
    }
    toggle_group_in_place(app, group);
    true
}

/// Move the dragged node for one drag frame. `true` = the frame ended, matching the
/// early returns this path always had when there was nothing to move.
///
/// The node moves only when the button was already down at the start of the frame:
/// egui reports `primary_pressed` and `primary_down` together on the press frame,
/// and the press frame only grabs the node (mirrors the terminal Down/Drag event
/// split).
fn apply_window_drag(
    frame: &crate::gui::WindowFrame,
    app: &mut App,
    camera: &crate::graph_render::GraphCamera,
    origin: (f32, f32),
) -> bool {
    if !frame.primary_down || frame.primary_pressed {
        return false;
    }
    // A minimap marquee owns the drag: it extends the region instead of moving a
    // node, and the press that anchored it returned before any node was grabbed.
    if app.minimap_drag.is_some() {
        if let Some(pointer) = frame.pointer {
            update_minimap_drag(app, pointer, origin);
        }
        return true;
    }
    let Some(drag) = app.graph_drag.as_ref() else {
        return true;
    };
    let Some(graph) = app.graph.as_ref() else {
        return true;
    };
    let Some(node_id) = graph.nodes.get(drag.node_index).map(|n| n.id.clone()) else {
        return true;
    };
    let Some((px, py)) = frame.pointer else {
        return true;
    };
    let (wx, wy) = camera.pixel_to_world(px - origin.0, py - origin.1);
    if let Some(pos) = app.graph_positions.get_mut(drag.node_index) {
        *pos = (
            clamp_drag(wx + drag.offset_x),
            clamp_drag(wy + drag.offset_y),
        );
    }
    let pins = app.pinned_indices(graph);
    // Same knob source as the terminal drag path: the re-settle honors the
    // panel's repulsion/cohesion, not just the cable tension.
    let knobs = app.force_solve_knobs();
    layout::local_resettle(
        graph,
        &mut app.graph_positions,
        &node_id,
        layout::LOCAL_RADIUS,
        layout::LOCAL_ITERATIONS,
        &pins,
        knobs,
    );
    app.notify_node_moved(&node_id);
    false
}

/// Drop a finished drag (design D7): the node becomes a fixed anchor so it stays
/// where it was placed instead of snapping back on a rebuild (mirrors the
/// terminal).
fn release_window_drag(frame: &crate::gui::WindowFrame, app: &mut App) {
    if !frame.primary_released {
        return;
    }
    if let Some(drag) = app.graph_drag.take() {
        if let Some(node) = app
            .graph
            .as_ref()
            .and_then(|g| g.nodes.get(drag.node_index))
        {
            app.pinned.insert(node.id.clone());
        }
    }
}

/// Apply the window's keyboard report, which mirrors the terminal graph keys.
///
/// The camera keys act on the pane without a hovered node (`c`/`Shift+c`, design
/// D3; the fit status text matches the terminal path exactly), so they run in their
/// own pass; the node keys need the hovered node and act on it like the terminal
/// `x`/`p`/`e`.
fn apply_window_graph_keys(frame: &crate::gui::WindowFrame, app: &mut App) {
    for key in &frame.keys {
        match key {
            crate::gui::WindowGraphKey::CenterGraph => {
                app.center_graph_camera();
            }
            crate::gui::WindowGraphKey::FitGraph => {
                let viewport = app.graph_canvas_px.unwrap_or((1280.0, 800.0));
                app.fit_graph_camera(viewport);
                app.status_message = format!(
                    "Graph zoom {:.0}%",
                    App::GRAPH_ZOOM_PRESETS[App::GRAPH_ZOOM_FIT_INDEX] * 100.0
                );
            }
            crate::gui::WindowGraphKey::ToggleProcessing
            | crate::gui::WindowGraphKey::TogglePin
            | crate::gui::WindowGraphKey::BeginEdit => {}
        }
    }

    for key in &frame.keys {
        let Some(idx) = app.hovered_graph_node else {
            continue;
        };
        match key {
            crate::gui::WindowGraphKey::ToggleProcessing => graph_node_processing_toggle(app, idx),
            crate::gui::WindowGraphKey::TogglePin => graph_node_pin_toggle(app, idx),
            crate::gui::WindowGraphKey::BeginEdit => {
                begin_graph_node_edit(app, idx);
            }
            crate::gui::WindowGraphKey::CenterGraph | crate::gui::WindowGraphKey::FitGraph => {
                // Handled above: the camera keys act on the pane, not a node.
            }
        }
    }
}

/// The min corner (in points) of the graph pane the renderer published for
/// this frame — the origin the full graph scene is painted from. (0, 0) when
/// the graph fills the whole window or no pane rect was published yet (the
/// whole-window canvas origin).
fn graph_pane_origin(app: &App) -> (f32, f32) {
    app.pane_hit_rects
        .iter()
        .find(|(id, _)| app.layout.pane(*id).view == Some(crate::app::ViewType::Graph))
        .map_or((0.0, 0.0), |(_, rect)| {
            (f32::from(rect.x), f32::from(rect.y))
        })
}

/// Slack the painter puts around a collapsed group's member footprint, mirroring
/// `GROUP_PAD` in `src/gui/graph.rs`.
///
/// The hit box must be the drawn box (ADR 40), and that pad is private to the
/// painter, so the interaction layer carries the value too: change one and the
/// other must follow.
const GROUP_BOX_PAD: f32 = 6.0;

/// Slack an expanded group's outline keeps around its members, in world units —
/// at zoom 1 the counterpart of `CLUSTER_PAD` in `src/gui/graph.rs`, which the
/// painter adds in spec space (so it is that value divided by the zoom). Carried
/// here for the same reason as [`GROUP_BOX_PAD`]: the outline hit box must be
/// the drawn outline (ADR 40).
const GROUP_OUTLINE_PAD: f32 = 8.0;

/// Every collapsed group's drawn box paired with its group index, ready to be
/// projected through the camera on the graph window's pointer path.
///
/// Only a collapsed group draws a body: an expanded group draws its members
/// individually, and an isolate draws its own group expanded (design D4), so
/// neither has a box under the pointer — [`expanded_group_boxes`] carries their
/// outline instead. Order follows the group indices, so the first match on a hit
/// is deterministic.
fn collapsed_group_boxes(
    view: &GroupedView,
    world: &[(f32, f32)],
    isolated: Option<usize>,
) -> Vec<(usize, (f32, f32, f32, f32))> {
    let mut boxes = Vec::new();
    for (group_index, group) in view.groups.iter().enumerate() {
        if isolated == Some(group_index) {
            continue;
        }
        let Some(&first) = group.members.first() else {
            continue;
        };
        if !matches!(view.nodes.get(first), Some(ViewNode::Group(g)) if *g == group_index) {
            continue;
        }
        boxes.push((group_index, group_world_box(group, world)));
    }
    boxes
}

/// World-space extent `(min_x, min_y, max_x, max_y)` of collapsed group
/// `group`'s drawn box.
///
/// The members' frame union grown by one member body and [`GROUP_BOX_PAD`] on
/// every side — node positions are top-left corners, so the union reaches one
/// body down-right of the group's `bbox` and the box is centred on it. This is
/// the same extent `gui::graph::group_node_spec` paints, computed from the same
/// `world` slice the node hit test reads, so both surfaces answer one source
/// (ADR 40).
///
/// Reads [`Group::bbox`], the compacted drawn box, because a collapsed group paints
/// exactly that body; the members' own union ([`Group::members_bbox`]) belongs to
/// the expanded outline, not to this box.
fn group_world_box(group: &Group, world: &[(f32, f32)]) -> (f32, f32, f32, f32) {
    let (min_x, min_y, max_x, max_y) = group.bbox;
    let mut member = (0.0_f32, 0.0_f32);
    for &member_index in &group.members {
        let (w, h) = world.get(member_index).copied().unwrap_or_default();
        member = (member.0.max(w), member.1.max(h));
    }
    let width = (max_x - min_x) + member.0 + 2.0 * GROUP_BOX_PAD;
    let height = (max_y - min_y) + member.1 + 2.0 * GROUP_BOX_PAD;
    let centre = (
        group.center.0 + member.0 / 2.0,
        group.center.1 + member.1 / 2.0,
    );
    (
        centre.0 - width / 2.0,
        centre.1 - height / 2.0,
        centre.0 + width / 2.0,
        centre.1 + height / 2.0,
    )
}

/// Every expanded group's drawn outline paired with its group index, in the shape
/// [`collapsed_group_boxes`] returns.
///
/// A group is drawn expanded when the pass lays its members out individually
/// instead of standing one box in for them; that is also exactly the condition
/// the painter's `build_group_outlines` skips a group on, so this enumerates the
/// outlines that exist on screen. An isolate arrives here too: `App` folds it
/// into the expanded set when it computes the view (design D4), so the isolated
/// group's outline answers the pointer like any other open group's. Order follows
/// the group indices, so the first match on a hit is deterministic.
fn expanded_group_boxes(
    view: &GroupedView,
    world: &[(f32, f32)],
) -> Vec<(usize, (f32, f32, f32, f32))> {
    let mut boxes = Vec::new();
    for (group_index, group) in view.groups.iter().enumerate() {
        if group.members.is_empty() {
            continue;
        }
        if group
            .members
            .iter()
            .any(|&m| view.nodes.get(m) == Some(&ViewNode::Group(group_index)))
        {
            continue;
        }
        boxes.push((group_index, group_outline_box(group, world)));
    }
    boxes
}

/// World-space extent `(min_x, min_y, max_x, max_y)` of expanded group
/// `group`'s drawn outline.
///
/// The members' union grown by [`GROUP_OUTLINE_PAD`] on every side — the same
/// extent `gui::graph::build_group_outlines` encloses, from the same `world`
/// slice the node hit test reads, so the outline under the pointer is the one
/// painted (ADR 40). It reads [`Group::members_bbox`], which the grouping pass
/// publishes for the positions the members are *drawn* at — the gathered grid of
/// an open spread group, never [`Group::bbox`], which is the compacted body.
///
/// The collapsed card's own box is part of the extent, because opening a group
/// must not move the group off the point that pressed it: a gathered spread grid
/// is smaller than the card it gathered onto, and the press point lies in that
/// card. Unlike the collapsed box the outline is not re-centred: an open group
/// keeps its members where they are drawn and only wraps them.
fn group_outline_box(group: &Group, world: &[(f32, f32)]) -> (f32, f32, f32, f32) {
    let (min_x, min_y, max_x, max_y) = group.members_bbox;
    let mut member = (0.0_f32, 0.0_f32);
    for &member_index in &group.members {
        let (w, h) = world.get(member_index).copied().unwrap_or_default();
        member = (member.0.max(w), member.1.max(h));
    }
    let outline = (
        min_x - GROUP_OUTLINE_PAD,
        min_y - GROUP_OUTLINE_PAD,
        max_x + member.0 + GROUP_OUTLINE_PAD,
        max_y + member.1 + GROUP_OUTLINE_PAD,
    );
    let card = group_world_box(group, world);
    (
        outline.0.min(card.0),
        outline.1.min(card.1),
        outline.2.max(card.2),
        outline.3.max(card.3),
    )
}

/// Is group `group` drawn open on the graph — its members laid out individually
/// inside a group outline (design D5) — rather than as one collapsed box?
///
/// Read from the grouping state, not from the drawn view, because the two ways to
/// be open are stored differently: an isolate draws its group open without ever
/// joining `App::expanded_groups` (`App::compute_grouped_view` folds it in), so a
/// press that read only the set would act on a state the user cannot see.
fn group_drawn_expanded(app: &App, group: usize) -> bool {
    app.expanded_groups.contains(&group) || app.isolated_group == Some(group)
}

/// Open or close group `group` as the pane draws it; returns whether it is
/// expanded now.
///
/// Closing reverses whatever draws the group open, so a repeat press always
/// lands: an isolate goes with the isolate (clearing only the expanded set would
/// leave the group open and the press inert), and only then is the explicit
/// expansion dropped. `App` invalidates the grouping answer on either, which is
/// what keeps the drawn state and the stored state together.
fn toggle_group_in_place(app: &mut App, group: usize) -> bool {
    if !group_drawn_expanded(app, group) {
        return app.toggle_group_expanded(group);
    }
    if app.isolated_group == Some(group) {
        app.toggle_group_isolated(group);
    }
    if app.expanded_groups.contains(&group) {
        return app.toggle_group_expanded(group);
    }
    false
}

/// The model node a drawn scene body stands for.
///
/// `SceneSpec::nodes` holds drawn bodies, not model nodes: grouping emits one box
/// at its first member's slot and skips the other members, so a scene index and
/// a `graph.nodes` index part company as soon as anything collapses. Rebuilding
/// the drawn order from the view restores the mapping — an individual body is
/// its own node, and a group body resolves to the group's first member, the
/// first of the identical circuits it stands in for. `isolated` names the group
/// the painter draws expanded (design D4); `None` is the plain case.
fn scene_body_node(
    view: &GroupedView,
    isolated: Option<usize>,
    scene_index: usize,
) -> Option<usize> {
    scene_body_selection(view, isolated, &[scene_index])
        .into_iter()
        .next()
}

/// Model node indices behind a retained scene-body selection, in scene order and
/// deduplicated (graph-view-aspect-and-zoom 2.0).
///
/// The same mapping as [`scene_body_node`], widened: one drawn body is one model
/// node, except a collapsed group body, which stands in for every member it
/// hides. Taking only the group's first member there would frame one node and
/// call it the selection. Out-of-range indices are skipped exactly as the paint
/// path skips them, and a scene drawn with grouping off maps one-to-one.
fn scene_body_selection(
    view: &GroupedView,
    isolated: Option<usize>,
    scene_indices: &[usize],
) -> Vec<usize> {
    // Rebuild the drawn order from the view: each body's model nodes, in scene
    // order. A collapsed group contributes its members where its box is drawn.
    let mut drawn: Vec<Vec<usize>> = Vec::with_capacity(view.nodes.len());
    let mut emitted = vec![false; view.groups.len()];
    for (node, entry) in view.nodes.iter().enumerate() {
        let ViewNode::Group(group) = *entry else {
            drawn.push(vec![node]);
            continue;
        };
        if isolated == Some(group) {
            drawn.push(vec![node]);
            continue;
        }
        let Some(group_view) = view.groups.get(group) else {
            continue;
        };
        if std::mem::replace(&mut emitted[group], true) {
            continue;
        }
        drawn.push(group_view.members.clone());
    }
    let mut resolved: Vec<usize> = Vec::new();
    for &index in scene_indices {
        let Some(members) = drawn.get(index) else {
            continue;
        };
        for &member in members {
            if !resolved.contains(&member) {
                resolved.push(member);
            }
        }
    }
    resolved
}

fn adjust_value(comp: &mut HwComponent, delta: f32) {
    if let ComponentState::Value(v) = comp.state {
        comp.state = ComponentState::Value((v + delta).clamp(0.0, 1.0));
    }
}

fn toggle_component(comp: &mut crate::patch::HwComponent) {
    match comp.kind {
        ComponentKind::Button | ComponentKind::Switch | ComponentKind::Led => {
            comp.state = match &comp.state {
                ComponentState::Led { value, rgb } => {
                    let rgb = *rgb;
                    ComponentState::Led {
                        value: if *value > 0.5 { 0.0 } else { 1.0 },
                        rgb,
                    }
                }
                ComponentState::On => ComponentState::Off,
                _ => ComponentState::On,
            };
        }
        ComponentKind::Knob
        | ComponentKind::CvIn
        | ComponentKind::CvOut
        | ComponentKind::Encoder => {
            if let ComponentState::Value(v) = comp.state {
                comp.state = ComponentState::Value((v + 0.1).min(1.0));
            }
        }
    }
}

fn navigate(app: &mut App, delta: i32) {
    if let Some(patch) = &app.patch {
        let len = patch.hw_components.len() as i32;
        if len == 0 {
            return;
        }
        let current = app.hovered_component.unwrap_or(0) as i32;
        let next = ((current + delta) % len + len) % len;
        app.hovered_component = Some(next as usize);
    }
}

/// One step of the picker's key-group chain: `true` when the group recognised
/// and consumed the key, so the following groups are not tried.
type PickerKeyHandler = fn(&KeyEvent, &mut App) -> bool;

/// Keys while the file picker is open. The picker owns every key in that
/// state, so this always answers `false` (never a quit): the chain below only
/// decides which group acts, and an unmatched key is a no-op.
///
/// Group order is binding precedence, not preference: `q` and the digits are
/// bound commands, so they must be claimed before the generic printable arm
/// that would otherwise auto-latch the filter on them.
fn handle_picker_event(key: &KeyEvent, app: &mut App) -> bool {
    let chain: [PickerKeyHandler; 7] = [
        handle_picker_cancel_key,
        handle_picker_navigation_key,
        handle_picker_favourite_key,
        handle_picker_digit_key,
        handle_picker_filter_edit_key,
        handle_picker_type_key,
        handle_picker_confirm_key,
    ];
    for step in chain {
        if step(key, app) {
            break;
        }
    }
    false
}

/// Esc: close the picker and drop the latching filter. Both picker modes share
/// the flag pair, so both are cleared.
fn handle_picker_cancel_key(key: &KeyEvent, app: &mut App) -> bool {
    if key.code != KeyCode::Esc {
        return false;
    }
    app.reset_picker_filter();
    app.showing_picker = false;
    app.diff_picker_active = false;
    true
}

/// Up/`k` and Down/`j`: move the highlight one row, clamped at both ends.
fn handle_picker_navigation_key(key: &KeyEvent, app: &mut App) -> bool {
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => {
            if app.picker_index > 0 {
                app.picker_index -= 1;
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if app.picker_index < app.picker_entries.len().saturating_sub(1) {
                app.picker_index += 1;
            }
        }
        _ => return false,
    }
    true
}

/// `f`/`F` (file-picker spec precedence): while the filter is latched, `f`
/// appends like any printable character; the favourite toggle only applies
/// while the filter is off. `Ctrl+f` is the latch toggle in both states, and
/// Alt-modified keys do nothing.
fn handle_picker_favourite_key(key: &KeyEvent, app: &mut App) -> bool {
    let KeyCode::Char(c @ ('f' | 'F')) = key.code else {
        return false;
    };
    if key.modifiers.ctrl {
        toggle_picker_filter_latch(app);
    } else if !key.modifiers.alt {
        if app.picker_filter_active {
            append_picker_filter_char(app, c);
        } else if key.modifiers.is_none() {
            toggle_picker_favourite(app);
        }
    }
    true
}

/// Digits fast-select a pinned favourite slot (0-based in the sorted
/// favourites list). Directories navigate in, files open like Enter;
/// out-of-range digits are silent, and Ctrl/Alt-modified digits do nothing.
fn handle_picker_digit_key(key: &KeyEvent, app: &mut App) -> bool {
    let KeyCode::Char(d @ '0'..='9') = key.code else {
        return false;
    };
    if !key.modifiers.ctrl && !key.modifiers.alt {
        let slot = d.to_digit(10).unwrap_or(0) as usize;
        if let Some(fav) = app.picker_entries_with_favourites().get(slot) {
            open_picker_entry(app, fav.clone());
        }
    }
    true
}

/// `q` and Backspace: `q` ends the latching filter without quitting, and with
/// the filter off it is a bound no-op (explicitly not an auto-latch);
/// Backspace edits the filter while it is latched.
fn handle_picker_filter_edit_key(key: &KeyEvent, app: &mut App) -> bool {
    match key.code {
        // The picker owns keys while open, so this arm is the only `q` route
        // and must not fall through to the quit path.
        KeyCode::Char('q') if app.picker_filter_active => {
            app.reset_picker_filter();
            app.refresh_picker_entries();
            true
        }
        KeyCode::Char('q') => true,
        KeyCode::Backspace if app.picker_filter_active => {
            app.picker_filter.pop();
            app.refresh_picker_entries();
            true
        }
        _ => false,
    }
}

/// Any other printable character: append it to the latched filter, or
/// auto-latch with it as the filter's first character. Ctrl/Alt chords are
/// never typed into the filter.
fn handle_picker_type_key(key: &KeyEvent, app: &mut App) -> bool {
    let KeyCode::Char(c) = key.code else {
        return false;
    };
    if key.modifiers.ctrl || key.modifiers.alt {
        return false;
    }
    if !app.picker_filter_active {
        latch_picker_filter(app);
    }
    append_picker_filter_char(app, c);
    true
}

/// Enter: open the highlighted entry (directories navigate in, `.ini` files
/// load and close the picker).
fn handle_picker_confirm_key(key: &KeyEvent, app: &mut App) -> bool {
    if key.code != KeyCode::Enter {
        return false;
    }
    confirm_picker_selection(app);
    true
}

/// Open the highlighted picker entry, treating the parent ".." sentinel as
/// "step up one directory".
fn confirm_picker_selection(app: &mut App) {
    let Some(selected_path) = app.picker_entries.get(app.picker_index).cloned() else {
        return;
    };
    if !is_entry_selectable(&selected_path) {
        return;
    }
    // Parent ".." sentinel: navigate up to the picker dir's parent. Handled
    // before the metadata `is_dir` branch because a bare ".." path resolves
    // against the process cwd, not picker_dir.
    if is_picker_parent_entry(&selected_path) {
        if let Some(parent) = app.picker_dir.parent().map(std::path::Path::to_path_buf) {
            app.enter_picker_dir(parent);
        }
        return;
    }
    open_picker_entry(app, selected_path);
}

/// `Ctrl+f`: toggle the latching filter (spec scenario: Toggle filter with
/// Ctrl+f). A second press while active turns it off and clears the string.
fn toggle_picker_filter_latch(app: &mut App) {
    if app.picker_filter_active {
        unlatch_picker_filter(app);
    } else {
        latch_picker_filter(app);
    }
}

/// Latch the filter on with an empty string and announce it; the character
/// that caused the latch becomes the filter's first.
fn latch_picker_filter(app: &mut App) {
    app.picker_filter_active = true;
    app.picker_filter.clear();
    app.status_message = String::from("Filter: on (type to filter)");
}

/// Latch the filter off, clear the string and restore the full listing.
fn unlatch_picker_filter(app: &mut App) {
    app.picker_filter_active = false;
    app.picker_filter.clear();
    app.status_message = String::from("Filter: off");
    app.refresh_picker_entries();
}

/// Append one character to the latched picker filter and re-filter the
/// listing. The narrowing list may have dropped the previously selected entry;
/// refresh clamps to the tail, so re-anchor at the top instead of leaving a
/// stale position.
fn append_picker_filter_char(app: &mut App, c: char) {
    let previous = app.picker_index;
    app.picker_filter.push(c);
    app.refresh_picker_entries();
    if previous >= app.picker_entries.len() {
        app.picker_index = 0;
    }
}

/// Toggle the highlighted picker entry as a favourite (the filter-off `f`
/// binding, file-picker-favourites 3.1). Directories toggle like files; the
/// pinned section shows both. Only the parent sentinel is excluded. The
/// highlight follows the re-sorted list afterwards.
fn toggle_picker_favourite(app: &mut App) {
    let Some(selected_path) = app.picker_entries.get(app.picker_index).cloned() else {
        return;
    };
    if is_picker_parent_entry(&selected_path) {
        return;
    }
    let target_key = crate::favorites::FavoritesStore::canonical_key(&selected_path);
    let now_favourited = app.favorites.toggle(&selected_path);
    let _ = app.favorites.save();
    let label = selected_path.file_name().map_or_else(
        || selected_path.to_string_lossy().to_string(),
        |n| n.to_string_lossy().to_string(),
    );
    app.status_message = if now_favourited {
        format!("Favourited: {label}")
    } else {
        format!("Unfavourited: {label}")
    };
    app.refresh_picker_entries();
    if let Some(pos) = app
        .picker_entries
        .iter()
        .position(|p| crate::favorites::FavoritesStore::canonical_key(p) == target_key)
    {
        app.picker_index = pos;
    } else if app.picker_index >= app.picker_entries.len() {
        app.picker_index = app.picker_entries.len().saturating_sub(1);
    }
}

/// Open a picker entry: directories navigate in-place (picker stays open),
/// `.ini` files load through the diff or patch path and close the picker.
/// Shared by the Enter arm and the digit-slot fast-select arm so both keep
/// identical open semantics.
fn open_picker_entry(app: &mut App, path: PathBuf) {
    let is_dir = path.metadata().is_ok_and(|m| m.is_dir());
    if is_dir {
        // Directory change: `enter_picker_dir` moves the listing and resets
        // the filter, since a filter string typed against the old listing
        // describes nothing in the new one.
        app.enter_picker_dir(path);
        return;
    }
    if app.diff_picker_active {
        match app.load_diff_patch(&path) {
            Ok(()) => {
                if let Some(scoped) = app.status_for_scope() {
                    app.status_message = scoped;
                } else if let Some(report) = &app.diff_report {
                    app.status_message = format!(
                        "Diff loaded: +{} -{} ~{} cables, +{} -{} ~{} nodes",
                        report.added_cables.len(),
                        report.removed_cables.len(),
                        report.changed_cables.len(),
                        report.added_nodes.len(),
                        report.removed_nodes.len(),
                        report.changed_nodes.len()
                    );
                }
                app.selected_file = Some(path);
                app.showing_picker = false;
                app.diff_picker_active = false;
                app.reset_picker_filter();
            }
            Err(e) => {
                app.status_message = format!("Failed to load diff patch: {e}");
            }
        }
    } else {
        match Patch::from_ini_file(&path) {
            Ok(patch) => {
                // Route through load_patch_at so picker loads run
                // validation, the Error gate, and LabelStore path
                // keying. The picker must close on both outcomes: a
                // gated load has to surface the validation modal,
                // and the picker outranks it in key priority.
                let _ = app.load_patch_at(&path, patch);
                app.hovered_component = None;
                app.selected_file = Some(path);
                app.showing_picker = false;
                app.diff_picker_active = false;
                app.reset_picker_filter();
            }
            Err(e) => {
                app.status_message = format!("Failed to load patch: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Rect, ViewerFocus};
    use crate::events::Event;
    use crate::patch::Patch;
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};

    fn fav_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    /// Point the platform data directory at `dir` for the duration of one test.
    ///
    /// Both inputs are set because `platform.rs` prefers `%APPDATA%` on Windows
    /// and XDG everywhere else: isolating only `XDG_CONFIG_HOME` left the Windows
    /// CI job writing into — and reading leftovers from — the runner's `AppData`,
    /// which is where the favourites and plugin tests diverged on that platform.
    /// Restoring through `Drop` keeps a failed assertion from leaking the override
    /// into the next test; the `fav_lock` mutex still serialises the env access.
    struct DataDirIsolation {
        xdg: Option<std::ffi::OsString>,
        appdata: Option<std::ffi::OsString>,
    }

    impl DataDirIsolation {
        fn new(dir: &std::path::Path) -> Self {
            let xdg = std::env::var_os("XDG_CONFIG_HOME");
            let appdata = std::env::var_os("APPDATA");
            std::env::set_var("XDG_CONFIG_HOME", dir);
            std::env::set_var("APPDATA", dir);
            Self { xdg, appdata }
        }
    }

    impl Drop for DataDirIsolation {
        fn drop(&mut self) {
            match self.xdg.take() {
                Some(value) => std::env::set_var("XDG_CONFIG_HOME", value),
                None => std::env::remove_var("XDG_CONFIG_HOME"),
            }
            match self.appdata.take() {
                Some(value) => std::env::set_var("APPDATA", value),
                None => std::env::remove_var("APPDATA"),
            }
        }
    }

    fn app_with_fixture() -> App {
        let content = std::fs::read_to_string("fixtures/own_buttons.ini").unwrap();
        let patch = Patch::from_ini_str(&content, String::from("own_buttons")).unwrap();
        let mut app = App::new();
        app.patch = Some(patch);
        // Place component 0 (B1.1) at (0,0)-(16,2) and component 1 (L1.1) at (16,0)-(32,2).
        app.component_rects = vec![(0, Rect::new(0, 0, 16, 2)), (1, Rect::new(16, 0, 16, 2))];
        app
    }

    fn app_with_source_navigation() -> App {
        let patch =
            Patch::from_ini_file(std::path::Path::new("fixtures/source_navigation.ini")).unwrap();
        let mut app = App::new();
        app.load_patch(patch);
        app.component_rects = vec![(0, Rect::new(0, 0, 16, 2)), (1, Rect::new(16, 0, 16, 2))];
        app
    }

    fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: key_modifiers::NONE,
        }
    }

    #[test]
    fn hover_sets_hovered_component_from_rect_hit() {
        let mut app = app_with_fixture();
        handle_mouse_event(mouse(MouseEventKind::Moved, 5, 1), &mut app);
        assert_eq!(app.hovered_component, Some(0));

        handle_mouse_event(mouse(MouseEventKind::Moved, 20, 1), &mut app);
        assert_eq!(app.hovered_component, Some(1));

        handle_mouse_event(mouse(MouseEventKind::Moved, 100, 50), &mut app);
        assert_eq!(app.hovered_component, None);
    }

    #[test]
    fn click_toggles_button() {
        let mut app = app_with_fixture();
        assert!(matches!(
            app.patch.as_ref().unwrap().hw_components[0].state,
            ComponentState::Off
        ));
        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 5, 1),
            &mut app,
        );
        assert!(matches!(
            app.patch.as_ref().unwrap().hw_components[0].state,
            ComponentState::On
        ));
    }

    #[test]
    fn momentary_hold_sets_mod_status_and_release_clears_or_keeps_latch() {
        let mut app = app_with_fixture();
        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 5, 1),
            &mut app,
        );
        assert_eq!(app.hold_component.as_deref(), Some("B1.1"));
        let held = app.modifier_status().expect("hold reports MOD");
        assert!(held.starts_with("MOD B1.1"), "status: {held}");
        assert_eq!(app.status_message, held);

        handle_mouse_event(mouse(MouseEventKind::Up(MouseButton::Left), 5, 1), &mut app);
        assert!(app.hold_component.is_none());
        assert!(app.status_message.is_empty());

        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 5, 1),
            &mut app,
        );
        app.toggle_modifier_latch("B1.1");
        let latched = app.modifier_status().expect("latch reports MOD");
        handle_mouse_event(mouse(MouseEventKind::Up(MouseButton::Left), 5, 1), &mut app);
        assert!(app.hold_component.is_none());
        assert_eq!(app.status_message, latched);
    }

    #[test]
    fn scroll_adjusts_knob_value() {
        let content = "[pot]\n    pot = P1.1\n    output = _X\n";
        let patch = Patch::from_ini_str(content, String::from("t")).unwrap();
        let mut app = App::new();
        app.patch = Some(patch);
        app.component_rects = vec![(0, Rect::new(0, 0, 16, 2))];
        // A roomy pane so the live rack fits and the wheel can adjust rather
        // than pan (overflow is judged from the live extent, D5).
        app.note_physical_pane_rect(Rect::new(0, 0, 1000, 600));

        handle_mouse_event(mouse(MouseEventKind::ScrollUp, 5, 1), &mut app);
        match app.patch.as_ref().unwrap().hw_components[0].state {
            ComponentState::Value(v) => assert!((v - 0.05).abs() < 1e-6),
            _ => panic!("expected Value state"),
        }

        handle_mouse_event(mouse(MouseEventKind::ScrollDown, 5, 1), &mut app);
        match app.patch.as_ref().unwrap().hw_components[0].state {
            ComponentState::Value(v) => assert!(v.abs() < 1e-6),
            _ => panic!("expected Value state"),
        }
    }

    /// A patch-loaded app whose rack overflows a deterministic 80×24 main
    /// viewport on both axes (4.3 pan tests).
    fn app_with_overflowing_rack() -> App {
        let mut app = app_with_fixture();
        app.note_physical_pane_rect(Rect::new(0, 0, 80, 24));
        app
    }

    #[test]
    fn arrow_pan_pans_toward_pressed_direction_when_rack_overflows() {
        let mut app = app_with_overflowing_rack();
        // Physical is the module UI and holds focus at startup (design D1), so
        // arrows already route to its pan — no `s` needed to focus it.
        // Right/Down pan positive (screen content shifts opposite, D5);
        // Left/Up reverse. Panning must not move the keyboard cursor.
        handle_event(&key(KeyCode::Right), &mut app);
        assert_eq!(app.physical_offset, (8.0, 0.0));
        assert_eq!(app.hovered_component, None, "pan must not navigate");
        handle_event(&key(KeyCode::Down), &mut app);
        assert_eq!(app.physical_offset, (8.0, 8.0));
        handle_event(&key(KeyCode::Left), &mut app);
        assert_eq!(app.physical_offset, (0.0, 8.0));
        handle_event(&key(KeyCode::Up), &mut app);
        assert_eq!(app.physical_offset, (0.0, 0.0));
        assert_eq!(
            app.status_message,
            "Physical 100% \u{B7} Pan 0/0 \u{B7} Skeleton: off"
        );
    }

    #[test]
    fn arrow_keys_preserve_navigation_when_rack_fits() {
        let mut app = app_with_fixture();
        app.note_physical_pane_rect(Rect::new(0, 0, 1000, 600));
        // Rack fits the viewport: Down/Up navigate, Left/Right stay no-ops.
        handle_event(&key(KeyCode::Down), &mut app);
        assert_eq!(app.hovered_component, Some(1));
        handle_event(&key(KeyCode::Up), &mut app);
        assert_eq!(app.hovered_component, Some(0));
        handle_event(&key(KeyCode::Left), &mut app);
        handle_event(&key(KeyCode::Right), &mut app);
        assert_eq!(app.physical_offset, (0.0, 0.0));
    }

    #[test]
    fn arrow_pan_only_when_the_physical_pane_is_focused() {
        let mut app = app_with_overflowing_rack();
        // Physical IS the module UI and is focused at startup: arrows pan the overflowing rack.
        handle_event(&key(KeyCode::Right), &mut app);
        assert_eq!(app.physical_offset, (8.0, 0.0));
        handle_event(&key(KeyCode::Down), &mut app);
        assert_eq!(app.physical_offset, (8.0, 8.0));

        // Switch focus to a small pane: arrows should NOT pan (source viewer
        // focused), so the offset stays exactly where the physical pane left it.
        handle_event(&key(KeyCode::Tab), &mut app); // -> viewer pane (SmallTop)
        handle_event(&key(KeyCode::Right), &mut app);
        assert_eq!(
            app.physical_offset,
            (8.0, 8.0),
            "physical offset should not change when viewer focused"
        );

        // Switch back to Physical: arrows pan again, from the unchanged offset.
        handle_event(&key(KeyCode::Tab), &mut app); // -> Physical pane (BigLeft)
        handle_event(&key(KeyCode::Right), &mut app);
        assert_eq!(app.physical_offset, (16.0, 8.0));
    }

    #[test]
    fn wheel_pans_when_rack_overflows_and_adjusts_knob_otherwise() {
        let content = "[pot]\n    pot = P1.1\n    output = _X\n";
        let patch = Patch::from_ini_str(content, String::from("t")).unwrap();
        let mut app = App::new();
        app.patch = Some(patch);
        app.component_rects = vec![(0, Rect::new(0, 0, 16, 2))];
        app.note_physical_pane_rect(Rect::new(0, 0, 80, 24));

        // Vertical overflow forces panning even over a hovered knob cell;
        // scroll up pans up (negative offset) and leaves the value alone.
        handle_mouse_event(mouse(MouseEventKind::ScrollUp, 5, 1), &mut app);
        assert_eq!(app.physical_offset, (0.0, -8.0));
        match app.patch.as_ref().unwrap().hw_components[0].state {
            ComponentState::Value(v) => assert!(v.abs() < 1e-6, "pan must not adjust"),
            _ => panic!("expected Value state"),
        }
        handle_mouse_event(mouse(MouseEventKind::ScrollDown, 5, 1), &mut app);
        assert_eq!(app.physical_offset, (0.0, 0.0));

        // Rack fits a roomy pane: the wheel adjusts the hovered knob as before.
        // The overflow judge uses the live rack extent, so the published pane
        // (not a stored rack size) decides.
        app.note_physical_pane_rect(Rect::new(0, 0, 800, 600));
        handle_mouse_event(mouse(MouseEventKind::ScrollUp, 5, 1), &mut app);
        match app.patch.as_ref().unwrap().hw_components[0].state {
            ComponentState::Value(v) => assert!((v - 0.05).abs() < 1e-6),
            _ => panic!("expected Value state"),
        }
    }

    #[test]
    fn zoom_shows_physical_status_hint_with_patch_loaded() {
        let mut app = app_with_fixture();
        // `+` climbs one preset (100% → 150%) and folds the zoom into the
        // physical segment instead of the legacy "Scaling: N%" message.
        handle_event(&key(KeyCode::Char('+')), &mut app);
        assert_eq!(app.scale_factor, 1.5);
        assert_eq!(app.physical_zoom, 1.5);
        assert_eq!(
            app.status_message,
            "Physical 150% \u{B7} Pan 0/0 \u{B7} Skeleton: off"
        );
    }

    // ---- Performance-view label scale (change
    // `view-maximize-and-performance-labels`, task 2.3 / design D5) ----

    /// The performance view open on the focused module UI pane (the default
    /// layout's left big pane), which is what the shifted `+`/`-` arm requires.
    fn performance_app() -> App {
        let mut app = app_with_fixture();
        app.showing_performance = true;
        app
    }

    #[test]
    fn shifted_plus_glyphs_step_the_performance_label_scale_up() {
        // D5: `Shift++` is `Char('*')` where `+` needs no shift and
        // `Char('+')` plus the shift flag where it does (US `Shift+=`).
        for glyph in [shift_key(KeyCode::Char('*')), shift_key(KeyCode::Char('+'))] {
            let mut app = performance_app();
            handle_event(&glyph, &mut app);
            assert!(
                (app.performance_label_scale - 1.05).abs() < 1e-5,
                "{glyph:?} must step the scale up by 5 points"
            );
            assert_eq!(app.status_message, "Labels 105% \u{B7} zoom 100%");
            // The label scale is independent of the shared zoom.
            assert_eq!(app.physical_zoom, 1.0);
        }
    }

    #[test]
    fn shifted_minus_glyphs_step_the_performance_label_scale_down() {
        // D5: `Shift+-` yields `Char('_')` on both layouts, so both forms mean
        // the same thing here; the flagged `-` is the US counterpart.
        for glyph in [shift_key(KeyCode::Char('_')), shift_key(KeyCode::Char('-'))] {
            let mut app = performance_app();
            handle_event(&glyph, &mut app);
            assert!(
                (app.performance_label_scale - 0.95).abs() < 1e-5,
                "{glyph:?} must step the scale down by 5 points"
            );
            assert_eq!(app.status_message, "Labels 95% \u{B7} zoom 100%");
            assert_eq!(app.physical_zoom, 1.0);
        }
    }

    #[test]
    fn performance_label_scale_clamps_at_both_ends_and_still_reports() {
        let mut app = performance_app();
        app.performance_label_scale = crate::config::MAX_PERFORMANCE_SCALE as f32;
        handle_event(&shift_key(KeyCode::Char('*')), &mut app);
        assert_eq!(
            app.performance_label_scale,
            crate::config::MAX_PERFORMANCE_SCALE as f32
        );
        assert_eq!(app.status_message, "Labels 400% \u{B7} zoom 100%");

        let mut app = performance_app();
        app.performance_label_scale = crate::config::MIN_PERFORMANCE_SCALE as f32;
        handle_event(&shift_key(KeyCode::Char('_')), &mut app);
        assert_eq!(
            app.performance_label_scale,
            crate::config::MIN_PERFORMANCE_SCALE as f32
        );
        assert_eq!(app.status_message, "Labels 50% \u{B7} zoom 100%");
    }

    #[test]
    fn shifted_label_scale_keys_are_unbound_without_the_performance_view() {
        for glyph in [
            shift_key(KeyCode::Char('*')),
            shift_key(KeyCode::Char('_')),
            shift_key(KeyCode::Char('+')),
            shift_key(KeyCode::Char('-')),
        ] {
            let mut app = app_with_fixture();
            assert!(!app.showing_performance);
            handle_event(&glyph, &mut app);
            assert_eq!(
                app.performance_label_scale, 1.0,
                "{glyph:?} must not touch the scale outside the performance view"
            );
            assert_eq!(app.physical_zoom, 1.0, "{glyph:?} must not zoom either");
        }
    }

    #[test]
    fn plain_plus_keeps_the_zoom_path_in_the_performance_view() {
        // Spec "Performance-view zoom": the shifted pair is the only
        // label-scale binding; plain `+` still climbs the zoom ladder.
        let mut app = performance_app();
        handle_event(&key(KeyCode::Char('+')), &mut app);
        assert_eq!(app.scale_factor, 1.5);
        assert_eq!(app.physical_zoom, 1.5);
        assert_eq!(app.performance_label_scale, 1.0);
        assert_eq!(
            app.status_message,
            "Physical 150% \u{B7} Pan 0/0 \u{B7} Skeleton: off"
        );
    }

    #[test]
    fn graph_pane_shifted_plus_keeps_its_pane_scale_meaning() {
        // The graph arm runs before the layout step and owns `Shift`+`+`/`-`
        // while the graph holds focus: it must keep scaling the panels pane and
        // never step the label scale, even with the performance view flagged on.
        use crate::panes::PaneId;
        let mut app = app_with_fixture();
        app.showing_performance = true;
        app.layout.big_left.view = Some(ViewType::Graph);
        app.layout.focus = PaneId::BigLeft;
        handle_event(&shift_key(KeyCode::Char('+')), &mut app);
        assert_eq!(app.performance_label_scale, 1.0);
        assert_eq!(app.scale_factor, 1.5);
        assert!(
            !app.status_message.starts_with("Labels"),
            "{}",
            app.status_message
        );
    }

    #[test]
    fn mouse_ignored_while_picker_open() {
        let mut app = app_with_fixture();
        app.showing_picker = true;
        handle_mouse_event(mouse(MouseEventKind::Moved, 5, 1), &mut app);
        assert_eq!(app.hovered_component, None);
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, key_modifiers::NONE)
    }

    // MIDI upload (change `midi-upload`, task 1.2): `U` (Shift+u) opens the
    // confirm modal for the in-memory patch; `y` sends when a path exists,
    // `n`/`Esc` cancel silently; `q` aborts a running send.

    fn upload_key() -> KeyEvent {
        KeyEvent::new(KeyCode::Char('U'), key_modifiers::SHIFT)
    }

    fn blocked_transport() -> crate::app::UploadTransport {
        // Both tools present on Linux, no port listed: the blocked status
        // names the listing command that ran (`sendmidi list`).
        crate::app::UploadTransport {
            amidi: true,
            sendmidi: true,
            droid_port: None,
            other_ports: Vec::new(),
        }
    }

    fn blocked_amidi_only_transport() -> crate::app::UploadTransport {
        crate::app::UploadTransport {
            amidi: true,
            sendmidi: false,
            droid_port: None,
            other_ports: Vec::new(),
        }
    }

    /// Fork a sender that is still running when the assertion reads it. The
    /// payload path travels as the trailing argument (`spawn_upload` appends
    /// it), so the fake must accept one: a bare `sleep 30` exits at once with
    /// an extra-operand usage error, and `poll_upload` then reaps it before the
    /// key is routed, which is exactly the race this helper removes. `sh -c`
    /// takes the path as `$0` and sleeps for the whole assertion.
    fn spawn_live_send(app: &mut App) {
        let payload = app.upload_payload().expect("fixture renders");
        app.spawn_upload(
            "sh",
            &[String::from("-c"), String::from("sleep 30")],
            &payload,
            "hw:2,0,0",
        )
        .expect("spawn sh -c 'sleep 30'");
        assert!(
            app.upload_send.is_some(),
            "the fake sender must stay running"
        );
    }

    #[test]
    fn big_u_without_patch_reports_and_opens_nothing() {
        let mut app = App::new();
        let quit = handle_event(&upload_key(), &mut app);
        assert!(!quit);
        assert!(app.upload_modal.is_none());
        assert!(app.status_message.contains("No patch loaded"));
    }

    #[test]
    fn big_u_with_patch_opens_modal_with_byte_count() {
        let mut app = app_with_fixture();
        let expected = app.upload_payload().expect("fixture renders").len();
        let quit = handle_event(&upload_key(), &mut app);
        assert!(!quit);
        let confirm = app.upload_modal.as_ref().expect("modal opens");
        assert_eq!(confirm.byte_count, expected);
    }

    #[test]
    fn modal_cancel_keys_are_silent() {
        for code in [KeyCode::Char('n'), KeyCode::Esc] {
            let mut app = app_with_fixture();
            handle_event(&upload_key(), &mut app);
            assert!(app.upload_modal.is_some());
            app.status_message = String::from("steady");
            let quit = handle_event(&key(code), &mut app);
            assert!(!quit);
            assert!(app.upload_modal.is_none());
            assert!(app.upload_send.is_none(), "cancel spawns no process");
            assert_eq!(app.status_message, "steady", "cancel is silent");
        }
    }

    #[test]
    fn modal_y_without_path_keeps_modal_and_names_missing() {
        let mut app = app_with_fixture();
        app.open_upload_modal_with(64, blocked_transport());
        let quit = handle_event(&key(KeyCode::Char('y')), &mut app);
        assert!(!quit);
        assert!(app.upload_modal.is_some(), "modal stays for retry/cancel");
        assert!(app.upload_send.is_none(), "no process spawns");
        assert!(app.status_message.contains("Upload blocked"));
        assert!(app.status_message.contains("`sendmidi list`"));
    }

    #[test]
    fn modal_y_without_path_on_amidi_only_machine_names_amidi_list() {
        let mut app = app_with_fixture();
        app.open_upload_modal_with(64, blocked_amidi_only_transport());
        let quit = handle_event(&key(KeyCode::Char('y')), &mut app);
        assert!(!quit);
        assert!(app.upload_modal.is_some(), "modal stays for retry/cancel");
        assert!(app.upload_send.is_none(), "no process spawns");
        assert!(app.status_message.contains("Upload blocked"));
        assert!(app.status_message.contains("`amidi -l`"));
    }

    #[test]
    fn modal_eats_other_keys() {
        let mut app = app_with_fixture();
        app.open_upload_modal_with(64, blocked_transport());
        let quit = handle_event(&key(KeyCode::Char('l')), &mut app);
        assert!(!quit);
        assert!(!app.showing_picker, "picker must not open under the modal");
        assert!(app.upload_modal.is_some());
    }

    #[test]
    fn big_u_blocked_while_send_in_flight() {
        let mut app = app_with_fixture();
        spawn_live_send(&mut app);
        let quit = handle_event(&upload_key(), &mut app);
        assert!(!quit);
        assert!(app.upload_modal.is_none());
        assert_eq!(app.status_message, "Upload already in progress");
        app.abort_upload_send();
    }

    #[test]
    fn quit_aborts_running_send() {
        let mut app = app_with_fixture();
        spawn_live_send(&mut app);
        let quit = handle_event(&key(KeyCode::Char('q')), &mut app);
        assert!(quit);
        assert!(app.upload_send.is_none());
    }

    // Task 3.1: help modal (`?`).
    //
    // `?` opens the help modal from any view; while open it eats all keys
    // except Esc/q (both close it and return false, so q does not quit), and a
    // left-button Down outside the published modal rect closes it over any
    // surface (design D1/D2/D4).

    #[test]
    fn question_mark_opens_help_from_panels() {
        let mut app = App::new();
        assert!(!app.showing_help);
        let quit = handle_event(&key(KeyCode::Char('?')), &mut app);
        assert!(!quit);
        assert!(app.showing_help);
    }

    #[test]
    fn question_mark_opens_help_from_every_view() {
        // Panels (default) is covered above; exercise the other surfaces.
        let mut app = App::new();
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        handle_event(&key(KeyCode::Char('?')), &mut app);
        assert!(app.showing_help, "help must open over the viewer");

        let mut app = App::new();
        app.open_view(ViewType::Graph);
        handle_event(&key(KeyCode::Char('?')), &mut app);
        assert!(app.showing_help, "help must open over the graph");

        let mut app = App::new();
        app.showing_validation = true;
        handle_event(&key(KeyCode::Char('?')), &mut app);
        assert!(app.showing_help, "help must open over the validation modal");

        let mut app = App::new();
        app.patch = Some(
            crate::patch::Patch::from_ini_str("[button]\n    button = B1.1\n", String::from("t"))
                .unwrap(),
        );
        assert!(app.open_optimizer());
        handle_event(&key(KeyCode::Char('?')), &mut app);
        assert!(app.showing_help, "help must open over the optimizer");

        let mut app = App::new();
        app.showing_picker = true;
        handle_event(&key(KeyCode::Char('?')), &mut app);
        assert!(app.showing_help, "help must open over the picker");
    }

    #[test]
    fn help_parity_keys_dispatch_through_the_handler() {
        // Task 2.2: every key synced into the help tables in 1.1-1.4 must
        // reach its handler branch without being swallowed by an earlier one,
        // and `?` must still open the modal over the surfaces those tables
        // document.

        // `?` opens the help modal over each surface whose table changed.
        for (label, app) in [
            ("panels", App::new()),
            ("picker", {
                let mut a = App::new();
                a.showing_picker = true;
                a
            }),
        ] {
            let mut app = app;
            handle_event(&key(KeyCode::Char('?')), &mut app);
            assert!(app.showing_help, "? must open help over {label}");
        }
        let mut app = app_with_fixture();
        open_graph_slot(&mut app);
        handle_event(&key(KeyCode::Char('?')), &mut app);
        assert!(app.showing_help, "? must open help over the graph");
        let mut app = app_with_source_navigation();
        open_optimizer(&mut app);
        handle_event(&key(KeyCode::Char('?')), &mut app);
        assert!(app.showing_help, "? must open help over the optimizer");

        // Panels: `g s` opens the select menu, and Tab/Shift+Tab cycle pane
        // focus while a slot is open.
        let mut app = app_with_select_patch();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('s')), &mut app);
        assert!(app.select_state.is_some(), "g s opens the select menu");

        let mut app = app_with_source_navigation();
        open_viewer(&mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::SmallTop);
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(
            app.layout.focus,
            crate::panes::PaneId::BigLeft,
            "Tab cycles forward"
        );
        handle_event(&shift_tab(), &mut app);
        assert_eq!(
            app.layout.focus,
            crate::panes::PaneId::SmallTop,
            "Shift+Tab cycles backward"
        );

        // Graph: `h` toggles the arrangement, `Shift+F` the dependency filter,
        // `i` the influence filter, and `Alt+[`/`Alt+]` the cable tension.
        let mut app = app_with_fixture();
        open_graph_slot(&mut app);
        // `h` is asserted from the column start of its cycle; sections is the
        // out-of-box default since graph-view-aspect-and-zoom 1.7.
        app.layout_mode = crate::config::LayoutMode::Column;
        handle_event(&key(KeyCode::Char('h')), &mut app);
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Force);
        assert_eq!(app.status_message, "Layout: force");

        app.hovered_graph_node = Some(0);
        handle_event(&key(KeyCode::Char('F')), &mut app);
        assert!(
            app.dependency_root.is_some(),
            "Shift+F engages the dependency filter"
        );

        app.select_component(String::from("B1.1"));
        assert!(
            app.influence.is_some(),
            "fixture seeds an influence subtree"
        );
        handle_event(&key(KeyCode::Char('i')), &mut app);
        assert!(
            app.influence_filter_active,
            "i engages the influence filter"
        );

        // `g s` also opens the select menu from the graph surface.
        let mut app = app_with_select_patch();
        open_graph_slot(&mut app);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('s')), &mut app);
        assert!(
            app.select_state.is_some(),
            "g s opens the select menu on the graph"
        );

        // Tension is a force-path control: run the force solver so `Alt+[`/
        // `Alt+]` re-solve and report.
        let mut app = app_with_fixture();
        app.layout_mode = crate::config::LayoutMode::Force;
        open_graph_slot(&mut app);
        let default = crate::layout::DEFAULT_TENSION;
        handle_event(&alt_key(KeyCode::Char(']')), &mut app);
        assert_eq!(
            app.tension,
            default + crate::layout::TENSION_STEP,
            "Alt+] raises cable tension"
        );
        handle_event(&alt_key(KeyCode::Char('[')), &mut app);
        assert_eq!(app.tension, default, "Alt+[ lowers cable tension");

        // Physical: `+`/`-` cycle zoom presets, arrows pan an overflowing
        // rack, and j/k navigate without panning.
        let mut app = app_with_overflowing_rack();
        handle_event(&key(KeyCode::Char('+')), &mut app);
        assert_eq!(app.scale_factor, 1.5, "+ steps the zoom preset");
        handle_event(&key(KeyCode::Char('-')), &mut app);
        assert_eq!(app.scale_factor, 1.0, "- steps the zoom preset back");
        // Focus the physical pane so arrows route to its pan.
        handle_event(&key(KeyCode::Char('s')), &mut app);
        handle_event(&key(KeyCode::Right), &mut app);
        assert_eq!(app.physical_offset, (8.0, 0.0), "Right pans the rack");
        handle_event(&key(KeyCode::Left), &mut app);
        assert_eq!(app.physical_offset, (0.0, 0.0), "Left pans back");
        handle_event(&key(KeyCode::Char('j')), &mut app);
        assert_eq!(app.hovered_component, Some(1), "j navigates");
        handle_event(&key(KeyCode::Char('k')), &mut app);
        assert_eq!(app.hovered_component, Some(0), "k navigates");

        // Picker: Ctrl+f latches the filter.
        let mut app = App::new();
        app.showing_picker = true;
        assert!(!handle_event(&ctrl_f_key(), &mut app));
        assert!(app.picker_filter_active, "Ctrl+f latches the picker filter");

        // Optimizer: 0/1 snap the objective weight to its endpoints.
        let mut app = app_with_source_navigation();
        open_optimizer(&mut app);
        handle_event(&key(KeyCode::Char('1')), &mut app);
        assert_eq!(
            app.optimizer.as_ref().unwrap().weight,
            1.0,
            "1 snaps the weight to 1.0"
        );
        handle_event(&key(KeyCode::Char('0')), &mut app);
        assert_eq!(
            app.optimizer.as_ref().unwrap().weight,
            0.0,
            "0 snaps the weight to 0.0"
        );
    }

    #[test]
    fn esc_closes_help_and_returns_false() {
        let mut app = App::new();
        handle_event(&key(KeyCode::Char('?')), &mut app);
        assert!(app.showing_help);
        let quit = handle_event(&key(KeyCode::Esc), &mut app);
        assert!(!quit);
        assert!(!app.showing_help);
    }

    #[test]
    fn q_closes_help_without_quitting() {
        let mut app = App::new();
        handle_event(&key(KeyCode::Char('?')), &mut app);
        assert!(app.showing_help);
        // q while help is open closes help and does NOT quit.
        let quit = handle_event(&key(KeyCode::Char('q')), &mut app);
        assert!(!quit, "q must not quit while help is open");
        assert!(!app.showing_help);
    }

    #[test]
    fn help_eats_other_keys() {
        let mut app = App::new();
        handle_event(&key(KeyCode::Char('?')), &mut app);
        assert!(app.showing_help);
        // A random key while help is open is swallowed (returns false, no quit).
        let quit = handle_event(&key(KeyCode::Char('l')), &mut app);
        assert!(!quit);
        assert!(app.showing_help, "help stays open on unrelated keys");
    }

    #[test]
    fn click_outside_closes_help() {
        let mut app = App::new();
        handle_event(&key(KeyCode::Char('?')), &mut app);
        assert!(app.showing_help);
        // Publish a modal rect, then click well outside it.
        app.help_modal_rect = Some(Rect::new(10, 10, 40, 20));
        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 2, 2),
            &mut app,
        );
        assert!(!app.showing_help, "click outside the modal must close help");
    }

    #[test]
    fn click_inside_keeps_help_open() {
        let mut app = App::new();
        handle_event(&key(KeyCode::Char('?')), &mut app);
        assert!(app.showing_help);
        app.help_modal_rect = Some(Rect::new(10, 10, 40, 20));
        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 20, 15),
            &mut app,
        );
        assert!(
            app.showing_help,
            "click inside the modal must keep help open"
        );
    }

    #[test]
    fn plus_and_minus_cycle_scale_presets_with_status() {
        let mut app = App::new();
        // From the 100% default, '-' steps down one preset to 75%.
        handle_event(&key(KeyCode::Char('-')), &mut app);
        assert_eq!(app.scale_factor, 0.75);
        assert_eq!(app.status_message, "Scaling: 75%");

        // '+' climbs back through the presets.
        handle_event(&key(KeyCode::Char('+')), &mut app);
        assert_eq!(app.scale_factor, 1.0);
        assert_eq!(app.status_message, "Scaling: 100%");
        handle_event(&key(KeyCode::Char('+')), &mut app);
        assert_eq!(app.scale_factor, 1.5);
        handle_event(&key(KeyCode::Char('+')), &mut app);
        assert_eq!(app.scale_factor, 2.0);

        // At the top preset, '+' wraps around to the bottom.
        handle_event(&key(KeyCode::Char('+')), &mut app);
        assert_eq!(app.scale_factor, 0.75);
    }

    #[test]
    fn scale_ladder_steps_from_an_off_ladder_fit_zoom() {
        // D5: a fitted zoom need not sit on the ladder; `+`/`-` step to the
        // next preset in the direction of travel instead of snapping.
        let mut app = App::new();
        app.physical_zoom = 0.98;
        app.scale_factor = 0.98;
        handle_event(&key(KeyCode::Char('+')), &mut app);
        assert_eq!(app.physical_zoom, 1.0, "0.98 steps up to 1.0");
        assert_eq!(app.scale_factor, 1.0);

        let mut down = App::new();
        down.physical_zoom = 0.98;
        down.scale_factor = 0.98;
        handle_event(&key(KeyCode::Char('-')), &mut down);
        assert_eq!(down.physical_zoom, 0.75, "0.98 steps down to 0.75");
        assert_eq!(down.scale_factor, 0.75);

        // Above the ladder the same rule applies (fit may exceed 2.0).
        let mut high = App::new();
        high.physical_zoom = 2.6;
        high.scale_factor = 2.6;
        handle_event(&key(KeyCode::Char('+')), &mut high);
        assert_eq!(high.physical_zoom, 0.75, "past the top wraps to the floor");
        let mut high_down = App::new();
        high_down.physical_zoom = 2.6;
        high_down.scale_factor = 2.6;
        handle_event(&key(KeyCode::Char('-')), &mut high_down);
        assert_eq!(high_down.physical_zoom, 2.0, "steps down to the top preset");
    }

    #[test]
    fn shift_f_refits_the_module_ui_and_clears_the_latch() {
        let mut app = app_with_fixture();
        app.note_physical_pane_rect(Rect::new(0, 0, 640, 520));
        app.apply_physical_fit_triggers();
        let fitted = app.physical_zoom;
        assert!(app.physical_fit_zoom.is_some(), "the view opened fitted");

        // A manual zoom latches the view.
        handle_event(&key(KeyCode::Char('+')), &mut app);
        assert!(app.physical_nav_latched);
        assert_ne!(app.physical_zoom, fitted);

        // `Shift+F` on the focused module UI pane returns to the labels fit.
        handle_event(&key(KeyCode::Char('F')), &mut app);
        assert!(!app.physical_nav_latched, "fit clears the latch");
        assert!(
            (app.physical_zoom - fitted).abs() < 1e-6,
            "Shift+F refits: {fitted} -> {}",
            app.physical_zoom
        );
        assert!(
            app.status_message.contains("fit"),
            "status names the fitting zoom: {}",
            app.status_message
        );
    }

    /// module-ui-label-fit 2.3 / D8, re-homed by
    /// `view-maximize-and-performance-labels` D2: `Shift+F` and `g f` each apply
    /// *their own* fit. On a rack whose written label needs more than the
    /// whole-rack fit the two keys land on different zooms, and the status names
    /// which one ran.
    #[test]
    fn shift_f_fits_labels_and_g_f_fits_the_rack() {
        // A written preamble label on a 9 mm button: the labels fit lifts above
        // the whole-rack fit on a pane this small.
        let ini = "# B1.1: Trigger input\n\n[p4b2]\n    pot1 = P1.1\n    pot2 = P1.2\n    pot3 = P1.3\n    pot4 = P1.4\n    button1 = B1.1\n    led1 = L1.1\n    button2 = B1.2\n    led2 = L1.2\n";
        let patch = Patch::from_ini_str(ini, String::from("label-fit-handler"))
            .expect("the label-fit fixture parses");
        let mut app = App::new();
        assert!(app.load_patch(patch), "the label-fit fixture loads clean");
        app.note_physical_pane_rect(Rect::new(0, 0, 260, 200));
        app.apply_physical_fit_triggers();

        // `g f` first, so the rack fit is not the one the trigger left.
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('f')), &mut app);
        let rack_fit = app.physical_zoom;
        assert_eq!(app.physical_fit_mode, Some(crate::app::FitMode::Rack));
        assert!(
            app.status_message.contains("fit(rack)"),
            "g f reports the rack fit: {}",
            app.status_message
        );
        assert!(!app.physical_nav_latched, "a fit clears the latch");

        // `Shift+F` then applies the labels fit, which on this patch lifts.
        handle_event(&key(KeyCode::Char('F')), &mut app);
        assert_eq!(app.physical_fit_mode, Some(crate::app::FitMode::Labels));
        assert!(
            app.status_message.contains("fit(labels)"),
            "Shift+F reports the labels fit: {}",
            app.status_message
        );
        assert!(
            app.physical_zoom > rack_fit,
            "the labels fit lifts above the rack fit ({} vs {rack_fit})",
            app.physical_zoom
        );
    }

    // Task 2.3: graph camera persistent state + wheel/arrow zoom-pan.
    //
    // A camera must be seeded (like the renderer does on the first kitty frame)
    // before zoom/pan apply; on the box-drawing path the camera is `None` so
    // both are no-ops and preserve the old navigation behavior.

    fn seed_graph_camera(app: &mut App) {
        use crate::graph_render::{GraphCamera, WorldBounds};
        let node_world = app.graph_fit_node_world();
        app.graph_camera = Some(GraphCamera::fit_to_world_with_nodes(
            WorldBounds::from_positions(&app.graph_positions),
            node_world,
            (960.0, 480.0),
            App::GRAPH_MIN_NODE_PX,
        ));
        app.graph_canvas_px = Some((960.0, 480.0));
    }

    fn alt_key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, key_modifiers::ALT)
    }

    fn shift_key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, key_modifiers::SHIFT)
    }

    // ---- Class-layout pane keys (change `pane-class-layout`, task 3.1) ----

    #[test]
    fn z_toggles_maximize_of_the_focused_pane() {
        use crate::panes::PaneId;
        let mut app = app_with_fixture();
        assert!(app.layout.maximized.is_none());
        // Default focus is the left big pane holding the module UI.
        handle_event(&key(KeyCode::Char('z')), &mut app);
        assert_eq!(app.layout.maximized, Some(PaneId::BigLeft));
        assert_eq!(app.status_message, "Maximized");
        // A second `z` restores the arrangement with the same views.
        handle_event(&key(KeyCode::Char('z')), &mut app);
        assert!(app.layout.maximized.is_none());
        assert_eq!(app.status_message, "Layout restored");
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
    }

    #[test]
    fn z_maximizes_the_focused_small_pane() {
        use crate::panes::PaneId;
        let mut app = app_with_fixture();
        handle_event(&key(KeyCode::Tab), &mut app); // -> SmallTop (source viewer)
        assert_eq!(app.layout.focus, PaneId::SmallTop);
        handle_event(&key(KeyCode::Char('z')), &mut app);
        assert_eq!(app.layout.maximized, Some(PaneId::SmallTop));
    }

    #[test]
    fn focus_change_clears_the_maximize() {
        let mut app = app_with_fixture();
        handle_event(&key(KeyCode::Char('z')), &mut app);
        assert!(app.layout.maximized.is_some());
        handle_event(&key(KeyCode::Tab), &mut app);
        assert!(app.layout.maximized.is_none());
    }

    #[test]
    fn esc_clears_maximize_before_closing_the_view() {
        let mut app = app_with_fixture();
        handle_event(&key(KeyCode::Char('z')), &mut app);
        assert!(app.layout.maximized.is_some());
        let view_before = app.layout.big_left.view;
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.layout.maximized.is_none());
        assert_eq!(app.layout.big_left.view, view_before, "view must stay open");
        assert_eq!(app.status_message, "Layout restored");
    }

    #[test]
    fn esc_clears_maximize_even_with_no_other_open_view() {
        use crate::panes::PaneId;
        let mut app = app_with_fixture();
        // Close the source viewer so the band has no small view; the tiled Esc
        // dispatch below would not run in that state.
        handle_event(&key(KeyCode::Tab), &mut app); // focus SmallTop
        handle_event(&key(KeyCode::Esc), &mut app); // close source viewer
        assert!(app.layout.small_top.view.is_none());
        handle_event(&key(KeyCode::Char('z')), &mut app);
        assert_eq!(app.layout.maximized, Some(PaneId::SmallTop));
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.layout.maximized.is_none());
        assert_eq!(app.status_message, "Layout restored");
    }

    // ---- Change `view-maximize-and-performance-labels`, task 1.1 ----
    //
    // `f` is a second binding of the band's non-latching maximize, checked in
    // the layout table so it acts from whichever view holds focus. The three
    // pane-scoped meanings it used (module UI labels fit, module UI rack fit,
    // graph dependency filter) moved to `Shift+F` and `g f`.

    #[test]
    fn f_maximizes_from_every_focused_view() {
        use crate::panes::PaneId;
        // Module UI: the startup focus is the left big pane holding it.
        let mut app = app_with_fixture();
        handle_event(&key(KeyCode::Char('f')), &mut app);
        assert_eq!(app.layout.maximized, Some(PaneId::BigLeft));

        // Graph: `g g` lands focus on the graph pane.
        let mut app = app_with_fixture();
        open_graph_slot(&mut app);
        let graph_pane = app.layout.focus;
        assert_eq!(
            app.layout.pane(graph_pane).view,
            Some(ViewType::Graph),
            "g g focuses the graph pane"
        );
        handle_event(&key(KeyCode::Char('f')), &mut app);
        assert_eq!(app.layout.maximized, Some(graph_pane));

        // Source viewer: `g v` lands focus on the small pane holding it.
        let mut app = app_with_fixture();
        open_viewer(&mut app);
        let viewer_pane = app.layout.focus;
        assert_eq!(
            app.layout.pane(viewer_pane).view,
            Some(ViewType::SourceViewer)
        );
        handle_event(&key(KeyCode::Char('f')), &mut app);
        assert_eq!(app.layout.maximized, Some(viewer_pane));

        // Optimizer: `g o` lands focus on the small pane holding it.
        let mut app = app_with_fixture();
        open_optimizer(&mut app);
        let optimizer_pane = app.layout.focus;
        assert_eq!(
            app.layout.pane(optimizer_pane).view,
            Some(ViewType::Optimizer)
        );
        handle_event(&key(KeyCode::Char('f')), &mut app);
        assert_eq!(app.layout.maximized, Some(optimizer_pane));
    }

    #[test]
    fn f_again_tab_and_esc_restore_the_arrangement() {
        use crate::panes::PaneId;
        let mut app = app_with_fixture();
        handle_event(&key(KeyCode::Char('f')), &mut app);
        assert_eq!(app.layout.maximized, Some(PaneId::BigLeft));

        // A second `f` restores.
        handle_event(&key(KeyCode::Char('f')), &mut app);
        assert!(app.layout.maximized.is_none());
        assert_eq!(app.status_message, "Layout restored");

        // `Tab` clears it with the focus change.
        handle_event(&key(KeyCode::Char('f')), &mut app);
        assert!(app.layout.maximized.is_some());
        handle_event(&key(KeyCode::Tab), &mut app);
        assert!(app.layout.maximized.is_none());

        // `Esc` clears it before the view would close.
        handle_event(&key(KeyCode::Char('f')), &mut app);
        assert!(app.layout.maximized.is_some());
        let focused_view = app.layout.pane(app.layout.focus).view;
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.layout.maximized.is_none());
        assert_eq!(
            app.layout.pane(app.layout.focus).view,
            focused_view,
            "Esc restores the arrangement instead of closing the view"
        );
    }

    #[test]
    fn picker_keeps_f_for_favourites() {
        use tempfile::TempDir;
        let _env_guard = fav_lock().lock().unwrap();
        let xdg_dir = TempDir::new().unwrap();
        let _data_dir = DataDirIsolation::new(xdg_dir.path());

        let mut app = picker_app_at("fixtures/picker_test");
        app.picker_index = picker_index_of(&app, "patch_a.ini");
        handle_event(&key(KeyCode::Char('f')), &mut app);
        assert!(
            app.layout.maximized.is_none(),
            "the picker's f must not maximize the band"
        );
        assert_eq!(app.favorites.favourites.len(), 1, "f toggles the favourite");
        assert!(
            app.status_message.starts_with("Favourited"),
            "status: {:?}",
            app.status_message
        );
        assert!(
            app.showing_picker,
            "toggling a favourite keeps the picker open"
        );
    }

    #[test]
    fn shift_f_fits_labels_on_the_module_ui_and_filters_the_graph() {
        // The module UI's labels fit moved off `f`.
        let mut app = app_with_fixture();
        app.note_physical_pane_rect(Rect::new(0, 0, 640, 520));
        app.apply_physical_fit_triggers();
        // A manual zoom latches the view; `Shift+F` is the fit that clears it.
        handle_event(&key(KeyCode::Char('+')), &mut app);
        assert!(app.physical_nav_latched);
        handle_event(&key(KeyCode::Char('F')), &mut app);
        assert_eq!(app.physical_fit_mode, Some(crate::app::FitMode::Labels));
        assert!(!app.physical_nav_latched, "Shift+F clears the latch");
        assert!(app.layout.maximized.is_none(), "Shift+F never maximizes");

        // The graph's dependency filter moved off `f` too.
        let mut app = app_with_fixture();
        open_graph_slot(&mut app);
        app.hovered_graph_node = Some(0);
        handle_event(&key(KeyCode::Char('F')), &mut app);
        assert!(
            app.dependency_root.is_some(),
            "Shift+F engages the dependency filter"
        );
        assert!(app.layout.maximized.is_none(), "Shift+F never maximizes");
    }

    #[test]
    fn g_f_fits_the_rack_without_focusing_or_maximizing() {
        // A written preamble label on a 9 mm button: the labels fit lifts above
        // the whole-rack fit on a pane this small, so the two fits differ.
        let ini = "# B1.1: Trigger input\n\n[p4b2]\n    pot1 = P1.1\n    pot2 = P1.2\n    pot3 = P1.3\n    pot4 = P1.4\n    button1 = B1.1\n    led1 = L1.1\n    button2 = B1.2\n    led2 = L1.2\n";
        let patch = Patch::from_ini_str(ini, String::from("rack-fit-handler"))
            .expect("the rack-fit fixture parses");
        let mut app = App::new();
        assert!(app.load_patch(patch), "the rack-fit fixture loads clean");
        app.note_physical_pane_rect(Rect::new(0, 0, 260, 200));
        app.apply_physical_fit_triggers();
        let labels_fit = app.physical_zoom;
        assert_eq!(app.physical_fit_mode, Some(crate::app::FitMode::Labels));

        // Focus leaves the module UI; `g f` still reaches its pane.
        handle_event(&key(KeyCode::Tab), &mut app);
        assert!(!app.view_focused(ViewType::Physical));
        assert!(app.pane_holding(ViewType::Physical).is_some());
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('f')), &mut app);
        assert_eq!(app.physical_fit_mode, Some(crate::app::FitMode::Rack));
        assert!(
            app.status_message.contains("fit(rack)"),
            "g f reports the rack fit: {}",
            app.status_message
        );
        assert!(
            app.physical_zoom < labels_fit,
            "the rack fit sits below the labels fit: {} vs {labels_fit}",
            app.physical_zoom
        );
        assert!(app.layout.maximized.is_none(), "g f never maximizes");
    }

    #[test]
    fn g_f_without_a_module_ui_pane_changes_nothing() {
        let mut app = app_with_fixture();
        // The graph takes the left big pane, so no pane holds the module UI.
        app.open_view(ViewType::Graph);
        assert!(app.pane_holding(ViewType::Physical).is_none());
        let layout_before = app.layout.clone();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('f')), &mut app);
        assert_eq!(app.layout, layout_before, "the band is unchanged");
        assert_eq!(app.status_message, "No module UI pane open");
    }

    #[test]
    fn alt_b_promotes_the_focused_small_view_into_the_big_pane() {
        use crate::panes::PaneId;
        let mut app = app_with_fixture();
        handle_event(&key(KeyCode::Tab), &mut app); // focus SmallTop (source viewer)
        assert_eq!(app.layout.small_top.view, Some(ViewType::SourceViewer));
        handle_event(&alt_key(KeyCode::Char('b')), &mut app);
        assert_eq!(app.layout.big_left.view, Some(ViewType::SourceViewer));
        assert_eq!(app.layout.small_top.view, Some(ViewType::Physical));
        assert_eq!(app.layout.focus, PaneId::SmallTop, "focus is preserved");
    }

    #[test]
    fn alt_b_reports_noop_when_the_only_big_pane_is_focused() {
        let mut app = app_with_fixture();
        // Startup small arrangement: BigLeft is the only big pane and holds focus.
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
        handle_event(&alt_key(KeyCode::Char('b')), &mut app);
        assert_eq!(app.status_message, "No swap applies");
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        assert_eq!(app.layout.small_top.view, Some(ViewType::SourceViewer));
    }

    #[test]
    fn alt_s_exchanges_the_two_small_panes() {
        let mut app = app_with_fixture();
        // Default: SmallTop holds the source viewer, SmallBottom is empty.
        handle_event(&alt_key(KeyCode::Char('s')), &mut app);
        assert_eq!(app.layout.small_top.view, None);
        assert_eq!(app.layout.small_bottom.view, Some(ViewType::SourceViewer));
    }

    #[test]
    fn alt_s_exchanges_a_promoted_view_pair() {
        let mut app = app_with_fixture();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('o')), &mut app); // optimizer -> SmallBottom
        assert_eq!(app.layout.small_bottom.view, Some(ViewType::Optimizer));
        assert_eq!(app.layout.small_top.view, Some(ViewType::SourceViewer));
        handle_event(&alt_key(KeyCode::Char('s')), &mut app);
        assert_eq!(app.layout.small_top.view, Some(ViewType::Optimizer));
        assert_eq!(app.layout.small_bottom.view, Some(ViewType::SourceViewer));
    }

    #[test]
    fn alt_s_reports_noop_without_small_panes() {
        let mut app = app_with_fixture();
        // Close the only small-class view: the right half becomes one big pane.
        handle_event(&key(KeyCode::Tab), &mut app); // focus SmallTop
        handle_event(&key(KeyCode::Esc), &mut app); // close source viewer
        assert!(!app.layout.has_small_view());
        handle_event(&alt_key(KeyCode::Char('s')), &mut app);
        assert_eq!(app.status_message, "No swap applies");
    }

    #[test]
    fn help_modal_consumes_the_pane_layout_keys() {
        let mut app = app_with_fixture();
        handle_event(&key(KeyCode::Char('?')), &mut app);
        assert!(app.showing_help);
        handle_event(&key(KeyCode::Char('z')), &mut app);
        assert!(app.layout.maximized.is_none(), "help eats z");
        handle_event(&alt_key(KeyCode::Char('b')), &mut app);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        handle_event(&alt_key(KeyCode::Char('s')), &mut app);
        assert_eq!(app.layout.small_top.view, Some(ViewType::SourceViewer));
    }

    #[test]
    fn picker_consumes_the_pane_layout_keys() {
        let mut app = app_with_fixture();
        handle_event(&key(KeyCode::Char('l')), &mut app);
        assert!(app.showing_picker);
        handle_event(&key(KeyCode::Char('z')), &mut app);
        assert!(app.layout.maximized.is_none());
        handle_event(&alt_key(KeyCode::Char('s')), &mut app);
        assert_eq!(app.layout.small_top.view, Some(ViewType::SourceViewer));
    }

    // Task 4.3 handler parity: the centered overlays (validation modal, label
    // editor) consume the pane-layout keys exactly like the help modal and the
    // picker (keybinding spec "SHALL NOT fire while ... the validation modal,
    // the label overlay ... has focus").
    #[test]
    fn validation_modal_consumes_the_pane_layout_keys() {
        let mut app = app_with_fixture();
        app.showing_validation = true;
        handle_event(&key(KeyCode::Char('z')), &mut app);
        assert!(app.layout.maximized.is_none(), "validation eats z");
        handle_event(&alt_key(KeyCode::Char('b')), &mut app);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        handle_event(&alt_key(KeyCode::Char('s')), &mut app);
        assert_eq!(app.layout.small_top.view, Some(ViewType::SourceViewer));
        assert!(app.showing_validation, "the modal stays open");
    }

    #[test]
    fn label_overlay_consumes_the_pane_layout_keys() {
        let mut app = app_with_fixture();
        app.editing = Some(crate::app::EditState::new_hw(
            String::from("B1.1"),
            1,
            String::new(),
        ));
        handle_event(&key(KeyCode::Char('z')), &mut app);
        assert!(app.layout.maximized.is_none(), "label overlay eats z");
        handle_event(&alt_key(KeyCode::Char('b')), &mut app);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        handle_event(&alt_key(KeyCode::Char('s')), &mut app);
        assert_eq!(app.layout.small_top.view, Some(ViewType::SourceViewer));
        assert!(app.editing.is_some(), "the overlay stays open");
    }

    // Spec "Swap the two big panes": with no small view open both halves are
    // big panes, and `Alt+b` exchanges their views while focus stays put.
    #[test]
    fn alt_b_exchanges_the_two_big_panes_through_dispatch() {
        use crate::panes::PaneId;
        let mut app = app_with_fixture();
        // Two big panes (no small view): module UI left, graph right. Exercise
        // the real Alt+b dispatch on that arrangement.
        app.layout.big_right.view = Some(ViewType::Graph);
        app.layout.small_top.view = None;
        assert_eq!(app.layout.focus, PaneId::BigLeft);

        handle_event(&alt_key(KeyCode::Char('b')), &mut app);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Graph));
        assert_eq!(app.layout.big_right.view, Some(ViewType::Physical));
        assert_eq!(app.layout.focus, PaneId::BigLeft, "focus preserved");
    }

    #[test]
    fn graph_plus_cycles_zoom_presets_and_wraps() {
        let mut app = app_with_fixture();
        app.open_graph();
        // Direct `open_graph` leaves focus on the pane it placed the graph in;
        // focus it through `open_view` as `g g` does, since the zoom arm
        // requires the graph pane to own focus.
        app.open_view(ViewType::Graph);
        seed_graph_camera(&mut app);

        let z0 = app.graph_camera.unwrap().zoom;
        handle_event(&key(KeyCode::Char('+')), &mut app);
        let z1 = app.graph_camera.unwrap().zoom;
        assert!(
            (z1 - z0 * 1.5).abs() < 1e-2,
            "'+' zooms in one preset: {z0} -> {z1}"
        );
        // Presets are multipliers of the fitted zoom: 1.0 is
        // GRAPH_ZOOM_FIT_INDEX (8), one '+' lands on 1.5 (index 9).
        assert_eq!(app.graph_zoom_preset, App::GRAPH_ZOOM_FIT_INDEX as u8 + 1);
        assert!(app.status_message.contains("Graph zoom"));

        // Wrap at the top preset (800%) back to the bottom (0.78125%):
        // the deep zoom-out steps exist so a fitted camera can reach the
        // true fit of a large patch.
        // Step through: 1.5 -> 2.0 -> 4.0 -> 8.0 -> wrap to 0.0078125
        for _ in 0..4 {
            handle_event(&key(KeyCode::Char('+')), &mut app);
        }
        let z_wrapped = app.graph_camera.unwrap().zoom;
        assert!(
            (z_wrapped - 0.007_812_5).abs() < 1e-2,
            "wrap from 800% to 0.78125%: {z0} -> {z_wrapped}"
        );
        assert_eq!(app.graph_zoom_preset, 0);
    }

    #[test]
    fn graph_arrows_pan_and_zoom_reemits_next_frame() {
        let mut app = app_with_fixture();
        app.open_graph();
        seed_graph_camera(&mut app);
        // Camera fit centers the content; force an overflow so pan is allowed.
        // The canvas must be small enough to overflow even for the compact
        // layered seed (a tall fan-out graph fits height-first, so its world
        // width at the fitted zoom is small).
        let before = app.graph_camera.unwrap().pan;
        app.graph_canvas_px = Some((20.0, 20.0));
        handle_event(&key(KeyCode::Right), &mut app);
        let after = app.graph_camera.unwrap().pan;
        assert!(
            (after.0 - before.0).abs() > 1.0,
            "arrow pans the camera when it overflows: {before:?} -> {after:?}"
        );
    }

    #[test]
    fn graph_zoom_pan_are_noop_until_camera_seeded() {
        // Without a seeded camera (box-drawing path), '+' and arrows must not
        // panic and must leave the camera None (old navigation preserved).
        let mut app = app_with_fixture();
        app.open_graph();
        app.open_view(ViewType::Graph);
        assert!(app.graph_camera.is_none());
        handle_event(&key(KeyCode::Char('+')), &mut app);
        handle_event(&key(KeyCode::Up), &mut app);
        assert!(app.graph_camera.is_none());
        assert!(app.pane_holding(ViewType::Graph).is_some());
    }

    #[test]
    fn open_graph_resets_the_camera_to_unfitted() {
        let mut app = app_with_fixture();
        // A stale camera from a prior graph must not survive a re-open.
        app.graph_camera = Some(crate::graph_render::GraphCamera::default());
        app.graph_zoom_preset = 3;
        app.graph_canvas_px = Some((1280.0, 720.0));
        app.open_graph();
        assert!(app.graph_camera.is_none());
        // Default preset is the fitted zoom (1.0, GRAPH_ZOOM_FIT_INDEX), not
        // a stale one.
        assert_eq!(app.graph_zoom_preset, App::GRAPH_ZOOM_FIT_INDEX as u8);
        assert!(app.graph_canvas_px.is_none());
    }

    #[test]
    fn c_centers_graph_camera_on_graph_surface() {
        // Design D3: bare `c` pans so the drawn bounds' center maps to the
        // visible pane's center. Zoom stays untouched, and latency coloring
        // is no longer flipped by the bare key (it moved to the `g c` chord).
        let mut app = app_with_fixture();
        app.open_graph();
        // Seed an off-center camera + canvas, as the renderer publishes them.
        app.graph_camera = Some(crate::graph_render::GraphCamera {
            zoom: 2.0,
            pan: (10.0, 20.0),
        });
        app.graph_canvas_px = Some((640.0, 300.0));
        let latency_before = app.latency_coloring;

        handle_event(&key(KeyCode::Char('c')), &mut app);

        let cam = app.graph_camera.unwrap();
        assert_eq!(cam.zoom, 2.0, "centering must not change zoom");
        assert_ne!(cam.pan, (10.0, 20.0), "centering must pan");
        assert_eq!(app.status_message, "Graph centered");
        assert_eq!(
            app.latency_coloring, latency_before,
            "bare c must not flip latency coloring"
        );
    }

    #[test]
    fn c_centering_is_noop_until_camera_and_canvas_are_published() {
        // Mirror of the app.rs contract: without a published camera or canvas
        // size the center is a silent no-op (box-drawing path) — no pan, no
        // status change.
        let mut app = app_with_fixture();
        app.open_graph();
        assert!(app.graph_camera.is_none());

        handle_event(&key(KeyCode::Char('c')), &mut app);

        assert!(app.graph_camera.is_none());
        assert_ne!(app.status_message, "Graph centered");
    }

    #[test]
    fn shift_c_refits_graph_camera_against_published_canvas() {
        // Design D3/D4: Shift+c is a full refit against the published pane
        // size, and the zoom preset resets to the fitted-zoom entry so the
        // `+`/`-` cycle and the first-frame fit agree.
        let mut app = app_with_fixture();
        app.open_graph();
        app.graph_camera = Some(crate::graph_render::GraphCamera {
            zoom: 9.0,
            pan: (123.0, 456.0),
        });
        app.graph_zoom_preset = 0;
        app.graph_canvas_px = Some((640.0, 300.0));

        handle_event(&shift_key(KeyCode::Char('C')), &mut app);

        assert_eq!(app.graph_zoom_preset, App::GRAPH_ZOOM_FIT_INDEX as u8);
        assert_eq!(app.graph_canvas_px, Some((640.0, 300.0)));
        assert!(
            app.status_message.contains("Graph zoom"),
            "unexpected status: {:?}",
            app.status_message
        );
        let cam = app.graph_camera.unwrap();
        assert!(cam.zoom > 0.0 && cam.zoom.is_finite(), "refit zooms");
    }

    #[test]
    fn shift_c_falls_back_to_default_viewport_before_first_publish() {
        // Before the renderer publishes a canvas size the refit uses the
        // default viewport and publishes it, so later keys anchor on it.
        let mut app = app_with_fixture();
        app.open_graph();
        app.graph_camera = Some(crate::graph_render::GraphCamera {
            zoom: 9.0,
            pan: (123.0, 456.0),
        });
        assert!(app.graph_canvas_px.is_none());

        handle_event(&shift_key(KeyCode::Char('C')), &mut app);

        assert_eq!(app.graph_canvas_px, Some((1280.0, 800.0)));
        assert_eq!(app.graph_zoom_preset, App::GRAPH_ZOOM_FIT_INDEX as u8);
    }

    // ---- graph-view-aspect-and-zoom 2.3: zoom the camera to the selection ----

    #[test]
    fn shift_z_frames_the_committed_selection_in_the_live_pane() {
        let mut app = app_with_graph();
        let ids: Vec<NodeId> = app
            .graph
            .as_ref()
            .expect("graph open")
            .nodes
            .iter()
            .take(2)
            .map(|n| n.id.clone())
            .collect();
        assert_eq!(ids.len(), 2, "fixture needs two nodes to frame");
        app.set_graph_selection(ids.clone());

        let rect = app.graph_selection_world_rect().expect("two nodes frame");
        // The fake pane `app_with_graph` publishes is 192 x 40 px.
        let viewport = (192.0_f32, 40.0_f32);
        let positions_before = app.graph_positions.clone();
        let primary_before = app.selected_circuit.clone();

        handle_event(&shift_key(KeyCode::Char('Z')), &mut app);

        let cam = app
            .graph_camera
            .expect("zoom-to-selection seeds the camera");
        // The rect already spans whole bodies plus the margin, so the fit is a
        // pure frame of that rect (no extra node extent) inside the fake pane.
        let expected = crate::graph_render::GraphCamera::fit_to_world_with_nodes(
            crate::graph_render::WorldBounds {
                min_x: rect.0,
                min_y: rect.1,
                max_x: rect.2,
                max_y: rect.3,
            },
            (0.0, 0.0),
            viewport,
            0.0,
        );
        assert!(
            (cam.zoom - expected.zoom).abs() < 1e-6,
            "zoom frames the selection rect: {} vs {}",
            cam.zoom,
            expected.zoom
        );
        // The rect centre maps to the viewport centre and every corner stays on
        // the canvas: that is what "frames the rect for this pane" means.
        let (cx, cy) =
            cam.world_to_pixel(f32::midpoint(rect.0, rect.2), f32::midpoint(rect.1, rect.3));
        assert!(
            (cx - viewport.0 / 2.0).abs() < 1.0,
            "rect centred on x: {cx}"
        );
        assert!(
            (cy - viewport.1 / 2.0).abs() < 1.0,
            "rect centred on y: {cy}"
        );
        let (min_px, min_py) = cam.world_to_pixel(rect.0, rect.1);
        let (max_px, max_py) = cam.world_to_pixel(rect.2, rect.3);
        assert!(
            min_px > -1.0 && min_py > -1.0,
            "top-left corner is on canvas: ({min_px}, {min_py})"
        );
        assert!(
            max_px < viewport.0 + 1.0 && max_py < viewport.1 + 1.0,
            "bottom-right corner is on canvas: ({max_px}, {max_py})"
        );
        assert_eq!(app.graph_zoom_preset, App::GRAPH_ZOOM_FIT_INDEX as u8);
        assert!(app.status_message.contains("Graph zoom"));
        // Framing is a camera move only: the selection, the primary node and the
        // node positions are unchanged.
        assert_eq!(app.graph_selection(), ids.as_slice());
        assert_eq!(app.selected_circuit, primary_before);
        assert_eq!(app.graph_positions, positions_before);
    }

    #[test]
    fn esc_after_zoom_to_selection_keeps_the_existing_escape_path() {
        let mut app = app_with_graph();
        let ids: Vec<NodeId> = app
            .graph
            .as_ref()
            .expect("graph open")
            .nodes
            .iter()
            .take(2)
            .map(|n| n.id.clone())
            .collect();
        app.set_graph_selection(ids.clone());
        handle_event(&shift_key(KeyCode::Char('Z')), &mut app);
        assert!(
            app.graph_camera.is_some(),
            "the action framed the selection"
        );

        // The minimap region zoom keeps no post-fit transient state: only the
        // in-flight `minimap_drag` marquee exists, and a keyboard action has no
        // gesture. So this reuses "nothing at all": no marker is installed and
        // Esc takes its pre-existing route — closing the focused graph view —
        // rather than a second cancel semantics.
        handle_event(&key(KeyCode::Esc), &mut app);

        assert!(
            app.minimap_drag.is_none(),
            "no zoom-cancel marker was added"
        );
        assert_eq!(app.status_message, "Closed Graph");
        assert!(
            app.pane_holding(ViewType::Graph).is_none(),
            "Esc keeps its existing meaning"
        );
        assert_eq!(
            app.graph_selection(),
            ids.as_slice(),
            "framing and Esc never change the selection"
        );

        // Re-opening goes through the normal first-frame fit path again: the
        // selection framing does not outlive the view, so the pre-action framing
        // path governs the next graph.
        app.pane_hit_rects = vec![(crate::panes::PaneId::BigLeft, Rect::new(8, 0, 192, 40))];
        app.open_graph();
        assert!(app.graph_camera.is_none());
    }

    // ---- graph-view-aspect-and-zoom 2.4: no-ops and non-interference ----

    #[test]
    fn shift_z_with_empty_selection_is_a_silent_noop() {
        // The frameable-selection gate lives inside the action, so an empty
        // selection changes neither camera nor status; the key stays owned by
        // the graph pane and never reaches another surface.
        let mut app = app_with_graph();
        app.set_graph_selection(Vec::new());
        assert!(app.graph_selection().is_empty());
        app.graph_camera = Some(crate::graph_render::GraphCamera {
            zoom: 3.0,
            pan: (7.0, 9.0),
        });
        app.graph_zoom_preset = 0;
        app.graph_canvas_px = Some((640.0, 300.0));
        app.status_message = String::from("steady");
        let positions_before = app.graph_positions.clone();
        let primary_before = app.selected_circuit.clone();

        let quit = handle_event(&shift_key(KeyCode::Char('Z')), &mut app);

        assert!(!quit, "Shift+Z never quits");
        let cam = app.graph_camera.expect("the camera stays as it was");
        assert_eq!(cam.zoom, 3.0);
        assert_eq!(cam.pan, (7.0, 9.0));
        assert_eq!(app.graph_zoom_preset, 0, "no preset step");
        assert_eq!(app.status_message, "steady", "an empty selection is silent");
        assert_eq!(app.graph_positions, positions_before, "positions untouched");
        assert_eq!(app.selected_circuit, primary_before, "primary untouched");
        assert!(app.graph_selection().is_empty());
    }

    #[test]
    fn shift_z_with_graph_pane_unfocused_does_not_move_the_camera_or_another_pane() {
        use crate::panes::PaneId;

        // A non-empty selection proves the guard under test is focus, not the
        // empty-set no-op above. Exercise both focus targets named in the spec
        // scenario: the module UI (Physical) and the source viewer.
        for focus in [PaneId::BigLeft, PaneId::SmallTop] {
            let mut app = app_with_fixture();
            if focus == PaneId::SmallTop {
                // Small view present: graph left, viewer focused in SmallTop.
                app.layout.small_top.view = Some(ViewType::SourceViewer);
                app.layout.big_left.view = Some(ViewType::Graph);
            } else {
                // Two big panes (no small view): module UI left, graph right.
                app.layout.small_top.view = None;
                app.layout.big_left.view = Some(ViewType::Physical);
                app.layout.big_right.view = Some(ViewType::Graph);
            }
            app.layout.focus = focus;
            app.pane_hit_rects = vec![
                (PaneId::BigLeft, Rect::new(0, 0, 96, 40)),
                (PaneId::BigRight, Rect::new(96, 0, 96, 40)),
                (PaneId::SmallTop, Rect::new(0, 40, 96, 8)),
            ];
            app.build_graph_state();

            let ids: Vec<NodeId> = app
                .graph
                .as_ref()
                .expect("graph built")
                .nodes
                .iter()
                .take(2)
                .map(|n| n.id.clone())
                .collect();
            assert!(!ids.is_empty(), "the fixture needs a frameable node");
            app.set_graph_selection(ids.clone());
            app.graph_camera = Some(crate::graph_render::GraphCamera {
                zoom: 3.0,
                pan: (7.0, 9.0),
            });
            app.graph_zoom_preset = 0;
            app.status_message = String::from("steady");
            let positions_before = app.graph_positions.clone();
            assert!(
                !app.view_focused(ViewType::Graph),
                "graph must not hold focus for this case ({focus:?})"
            );

            let quit = handle_event(&shift_key(KeyCode::Char('Z')), &mut app);

            assert!(!quit, "{focus:?}: Shift+Z never quits");
            let cam = app.graph_camera.expect("the camera stays as it was");
            assert_eq!((cam.zoom, cam.pan), (3.0, (7.0, 9.0)), "{focus:?}");
            assert_eq!(app.graph_zoom_preset, 0, "{focus:?}: no preset step");
            assert_eq!(app.status_message, "steady", "{focus:?}: no status change");
            assert_eq!(app.layout.focus, focus, "{focus:?}: focus unchanged");
            assert_eq!(app.graph_selection(), ids.as_slice(), "{focus:?}");
            assert_eq!(app.graph_positions, positions_before, "{focus:?}");
        }
    }

    #[test]
    fn selection_does_not_hijack_h_and_a_arrangement_bindings() {
        // `h` and `a` keep their arrangement meanings while a non-empty node
        // selection is present; the new Shift+Z key does not take them over, and
        // the selection survives the re-solve they trigger.
        let mut app = app_with_graph();
        let ids: Vec<NodeId> = app
            .graph
            .as_ref()
            .expect("graph open")
            .nodes
            .iter()
            .take(2)
            .map(|n| n.id.clone())
            .collect();
        app.set_graph_selection(ids.clone());

        // `h`: Column -> Force, rebuilds and reports the mode. Pinned to the
        // column start; sections is the out-of-box default (1.7).
        app.layout_mode = crate::config::LayoutMode::Column;
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Column);
        handle_event(&key(KeyCode::Char('h')), &mut app);
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Force);
        assert_eq!(app.status_message, "Layout: force");
        assert_eq!(
            app.graph_selection(),
            ids.as_slice(),
            "h keeps the selection, it does not consume it"
        );

        // `a`: applies the active arrangement (force) and cycles onward.
        handle_event(&key(KeyCode::Char('a')), &mut app);
        assert_eq!(app.status_message, "Arrangement: force");
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Sections);
        assert_eq!(
            app.graph_selection(),
            ids.as_slice(),
            "a keeps the selection, it does not consume it"
        );
    }

    #[test]
    fn selection_does_not_hijack_plus_minus_zoom_presets() {
        // `+`/`-` keep stepping the graph zoom presets while a non-empty node
        // selection is present; the selection is presentation state and is not
        // replaced by a framing action here.
        let mut app = app_with_graph();
        let ids: Vec<NodeId> = app
            .graph
            .as_ref()
            .expect("graph open")
            .nodes
            .iter()
            .take(2)
            .map(|n| n.id.clone())
            .collect();
        app.set_graph_selection(ids.clone());
        seed_graph_camera(&mut app);
        let z0 = app.graph_camera.expect("seeded camera").zoom;

        handle_event(&key(KeyCode::Char('+')), &mut app);
        let z1 = app.graph_camera.expect("camera kept").zoom;
        assert!(
            (z1 - z0 * 1.5).abs() < 1e-2,
            "'+' still zooms one preset: {z0} -> {z1}"
        );
        assert_eq!(app.graph_zoom_preset, App::GRAPH_ZOOM_FIT_INDEX as u8 + 1);
        assert!(app.status_message.contains("Graph zoom"));
        assert_eq!(
            app.graph_selection(),
            ids.as_slice(),
            "'+' keeps the selection"
        );

        handle_event(&key(KeyCode::Char('-')), &mut app);
        let z2 = app.graph_camera.expect("camera kept").zoom;
        assert!(
            (z2 - z0).abs() < 1e-2,
            "'-' steps the preset back: {z1} -> {z2}"
        );
        assert_eq!(app.graph_zoom_preset, App::GRAPH_ZOOM_FIT_INDEX as u8);
        assert_eq!(
            app.graph_selection(),
            ids.as_slice(),
            "'-' keeps the selection"
        );
    }

    #[test]
    fn g_c_toggles_latency_coloring_with_existing_status_text() {
        // Design D3: latency coloring moved to the `g c` chord; the status
        // text keeps its existing shape.
        let mut app = app_with_fixture();
        open_graph_slot(&mut app);
        assert!(app.latency_coloring, "latency coloring on by default");

        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('c')), &mut app);

        assert!(!app.latency_coloring);
        assert_eq!(app.status_message, "Latency coloring off (g c to toggle)");

        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('c')), &mut app);

        assert!(app.latency_coloring);
        assert_eq!(app.status_message, "Latency coloring on (g c to toggle)");
    }

    /// Open the graph slot via `g` then `g`.
    fn open_graph_slot(app: &mut App) {
        handle_event(&key(KeyCode::Char('g')), app);
        handle_event(&key(KeyCode::Char('g')), app);
        assert!(app.pane_holding(ViewType::Graph).is_some());
    }

    #[test]
    fn shift_f_engages_dependency_filter_on_hovered_node() {
        let mut app = app_with_fixture();
        open_graph_slot(&mut app);
        let root = app.graph.as_ref().unwrap().nodes[0].id.clone();
        app.hovered_graph_node = Some(0);
        handle_event(&key(KeyCode::Char('F')), &mut app);
        assert_eq!(app.dependency_root, Some(root));
        assert!(!app.dependency_nodes.is_empty());
        assert!(
            app.status_message.starts_with("Dependencies of "),
            "unexpected status: {:?}",
            app.status_message
        );
        // The subset solves deterministically: every subset node has a finite
        // position in the full-length array.
        for &i in &app.dependency_nodes {
            let (x, y) = app.graph_positions[i];
            assert!(x.is_finite() && y.is_finite(), "node {i} unsolved");
        }
    }

    #[test]
    fn shift_f_falls_back_to_circuit_selection_when_nothing_hovered() {
        let mut app = app_with_fixture();
        open_graph_slot(&mut app);
        let root = app.graph.as_ref().unwrap().nodes[0].id.clone();
        app.selected_circuit = Some(root.clone());
        handle_event(&key(KeyCode::Char('F')), &mut app);
        assert_eq!(app.dependency_root, Some(root));
    }

    #[test]
    fn shift_f_without_hover_or_selection_hints_and_keeps_full_graph() {
        let mut app = app_with_fixture();
        open_graph_slot(&mut app);
        handle_event(&key(KeyCode::Char('F')), &mut app);
        assert!(app.dependency_root.is_none());
        assert_eq!(app.status_message, "No graph node selected");
    }

    #[test]
    fn shift_f_toggles_off_and_esc_clears_the_filter() {
        let mut app = app_with_fixture();
        open_graph_slot(&mut app);
        app.hovered_graph_node = Some(0);
        handle_event(&key(KeyCode::Char('F')), &mut app);
        assert!(app.dependency_root.is_some());
        // A second `Shift+F` restores the full graph.
        handle_event(&key(KeyCode::Char('F')), &mut app);
        assert!(app.dependency_root.is_none());
        assert!(app.dependency_nodes.is_empty());
        // Re-engage, then Esc clears without closing the graph slot.
        app.hovered_graph_node = Some(0);
        handle_event(&key(KeyCode::Char('F')), &mut app);
        assert!(app.dependency_root.is_some());
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.dependency_root.is_none());
        assert!(
            app.pane_holding(ViewType::Graph).is_some(),
            "Esc clears the filter, not the graph"
        );
    }

    #[test]
    fn picker_enter_on_parent_entry_navigates_up_without_closing() {
        let mut app = picker_app_at("fixtures/picker_test");
        assert!(
            is_picker_parent_entry(&app.picker_entries[0]),
            "parent entry is the '..' sentinel"
        );
        app.picker_index = 0;
        handle_picker_event(&key(KeyCode::Enter), &mut app);
        assert!(app.showing_picker, "picker stays open when navigating up");
        assert_eq!(app.picker_dir, std::path::PathBuf::from("fixtures"));
        assert!(app.patch.is_none());
    }

    /// Open the embedded source viewer via `g` then `v`.
    fn open_viewer(app: &mut App) {
        handle_event(&key(KeyCode::Char('g')), app);
        handle_event(&key(KeyCode::Char('v')), app);
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
    }

    #[test]
    fn bracket_split_keys_adjust_the_big_boundary_with_no_viewer() {
        // Class layout: `[`/`]` move the left/right big-pane boundary from the
        // even 0.5 default, independent of any open view.
        let mut app = App::new();
        assert_eq!(app.layout.main_split_ratio, 0.5);
        handle_event(&key(KeyCode::Char('[')), &mut app);
        assert_eq!(app.layout.main_split_ratio, 0.4);
        assert_eq!(app.status_message, "Split: 40%/60%");
        handle_event(&key(KeyCode::Char(']')), &mut app);
        assert_eq!(app.layout.main_split_ratio, 0.5);
    }

    #[test]
    fn close_bracket_increases_big_boundary_and_clamps_at_0_7() {
        let mut app = App::new();
        // 0.5 -> 0.6 -> 0.7 (clamp).
        handle_event(&key(KeyCode::Char(']')), &mut app);
        assert_eq!(app.layout.main_split_ratio, 0.6);
        handle_event(&key(KeyCode::Char(']')), &mut app);
        assert_eq!(app.layout.main_split_ratio, 0.7);
        assert_eq!(app.status_message, "Split: 70%/30%");
        // Further presses clamp at the upper bound.
        handle_event(&key(KeyCode::Char(']')), &mut app);
        assert_eq!(app.layout.main_split_ratio, 0.7);
    }

    #[test]
    fn open_bracket_decreases_big_boundary_and_clamps_at_0_3() {
        let mut app = App::new();
        // 0.5 -> 0.4 -> 0.3 (clamp).
        handle_event(&key(KeyCode::Char('[')), &mut app);
        assert_eq!(app.layout.main_split_ratio, 0.4);
        handle_event(&key(KeyCode::Char('[')), &mut app);
        assert_eq!(app.layout.main_split_ratio, 0.3);
        assert_eq!(app.status_message, "Split: 30%/70%");
        // Further presses clamp at the lower bound.
        handle_event(&key(KeyCode::Char('[')), &mut app);
        assert_eq!(app.layout.main_split_ratio, 0.3);
    }

    /// Open the optimizer menu via `g` then `o`.
    fn open_optimizer(app: &mut App) {
        handle_event(&key(KeyCode::Char('g')), app);
        handle_event(&key(KeyCode::Char('o')), app);
        assert!(app.optimizer.is_some());
    }

    #[test]
    fn g_o_opens_optimizer_menu_with_candidates() {
        let mut app = app_with_fixture();
        open_optimizer(&mut app);
        let state = app.optimizer.as_ref().unwrap();
        assert!(!state.candidates.is_empty());
        assert!(state.candidates.len() <= 3);
        assert_eq!(state.cursor, 0);
        assert_eq!(
            state.original_order.len(),
            app.patch.as_ref().unwrap().sections.len()
        );
    }

    #[test]
    fn g_o_without_patch_shows_hint_and_keeps_menu_closed() {
        let mut app = App::new();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('o')), &mut app);
        assert!(app.optimizer.is_none());
        assert!(
            app.status_message.contains("No patch loaded"),
            "unexpected status: {:?}",
            app.status_message
        );
    }

    #[test]
    fn optimizer_jk_navigate_and_enter_previews_and_restores() {
        let mut app = app_with_fixture();
        open_optimizer(&mut app);
        let n = app.optimizer.as_ref().unwrap().candidates.len();
        if n < 2 {
            return;
        }
        // j moves down (wraps at the end), k moves up.
        handle_event(&key(KeyCode::Char('j')), &mut app);
        assert_eq!(app.optimizer.as_ref().unwrap().cursor, 1);
        handle_event(&key(KeyCode::Char('k')), &mut app);
        assert_eq!(app.optimizer.as_ref().unwrap().cursor, 0);

        // Enter previews candidate 0: sections reordered, graph rebuilt.
        let original: Vec<String> = app
            .patch
            .as_ref()
            .unwrap()
            .sections
            .iter()
            .map(|s| s.name.clone())
            .collect();
        handle_event(&key(KeyCode::Enter), &mut app);
        let previewed = app.optimizer.as_ref().unwrap().previewing;
        assert_eq!(previewed, Some(0));
        assert!(app.graph.is_some());
        assert!(
            app.status_message.contains("Preview:"),
            "unexpected status: {:?}",
            app.status_message
        );

        // r restores the original order.
        handle_event(&key(KeyCode::Char('r')), &mut app);
        assert_eq!(app.optimizer.as_ref().unwrap().previewing, None);
        let restored: Vec<String> = app
            .patch
            .as_ref()
            .unwrap()
            .sections
            .iter()
            .map(|s| s.name.clone())
            .collect();
        assert_eq!(restored, original);
    }

    #[test]
    fn optimizer_esc_closes_and_restores_preview() {
        let mut app = app_with_fixture();
        open_optimizer(&mut app);
        let original: Vec<String> = app
            .patch
            .as_ref()
            .unwrap()
            .sections
            .iter()
            .map(|s| s.name.clone())
            .collect();
        handle_event(&key(KeyCode::Enter), &mut app);
        assert!(app.optimizer.as_ref().unwrap().previewing.is_some());
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.optimizer.is_none());
        let after: Vec<String> = app
            .patch
            .as_ref()
            .unwrap()
            .sections
            .iter()
            .map(|s| s.name.clone())
            .collect();
        assert_eq!(after, original, "Esc must restore the file order");
    }

    #[test]
    fn optimizer_preview_arms_baseline_and_focuses_affected_circuit() {
        // Task 4.1 (optimizer-click-focus): `g o` captures the file-order
        // latency baseline, `Enter` previews + focuses the first affected
        // circuit across views, `r` clears the diff baseline.
        let mut app = app_with_fixture();
        app.open_graph();
        assert!(app.graph.is_some());
        open_optimizer(&mut app);
        let base_len = app
            .optimizer_diff_state
            .as_ref()
            .expect("baseline captured on open")
            .before_cable
            .len();
        assert_eq!(base_len, app.graph.as_ref().unwrap().edges.len());

        handle_event(&key(KeyCode::Enter), &mut app);
        assert_eq!(app.optimizer.as_ref().unwrap().previewing, Some(0));
        assert!(
            app.optimizer_diff_state.is_some(),
            "preview keeps the baseline"
        );
        // Focus consistency: selected iff some edge latency moved vs baseline
        // (mirrors `first_affected_node` without calling it).
        let state = app.optimizer_diff_state.as_ref().unwrap();
        let graph = app.graph.as_ref().unwrap();
        let mut changed = false;
        if let Some(lat) = graph.latency.as_ref() {
            for (i, edge) in graph.edges.iter().enumerate() {
                if i >= state.before_latency.len() || state.before_cable.get(i) != Some(&edge.cable)
                {
                    continue;
                }
                let current = lat
                    .edges
                    .iter()
                    .find(|l| l.edge_index == i)
                    .map_or(0.0, |l| l.latency);
                if (current - state.before_latency[i]).abs() > 1e-6 {
                    changed = true;
                    break;
                }
            }
        }
        assert_eq!(
            app.selected_circuit.is_some(),
            changed,
            "cross-view focus follows the latency delta"
        );

        // `r` restores the file order and clears the diff baseline.
        handle_event(&key(KeyCode::Char('r')), &mut app);
        assert_eq!(app.optimizer.as_ref().unwrap().previewing, None);
        assert!(app.optimizer_diff_state.is_none());
    }

    #[test]
    fn optimizer_row_at_maps_rows_and_rejects_chrome() {
        // Task 4.1 (optimizer-click-focus): row hit-testing — 24px header,
        // 16px rows, 12-row cap, pane bounds.
        let pane = Rect::new(10, 20, 200, 300);
        assert_eq!(optimizer_row_at(pane, 15, 20 + 24, 3), Some(0));
        assert_eq!(optimizer_row_at(pane, 15, 20 + 24 + 16, 3), Some(1));
        assert_eq!(optimizer_row_at(pane, 15, 20 + 24 + 2 * 16, 3), Some(2));
        // Header zone, past the last row, outside the pane, no rows.
        assert_eq!(optimizer_row_at(pane, 15, 20 + 10, 3), None);
        assert_eq!(optimizer_row_at(pane, 15, 20 + 24 + 3 * 16, 3), None);
        assert_eq!(optimizer_row_at(pane, 5, 20 + 24, 3), None);
        assert_eq!(optimizer_row_at(pane, 15, 20 + 24, 0), None);
        // 12-row cap governs beyond 12 rows.
        assert_eq!(optimizer_row_at(pane, 15, 20 + 24 + 11 * 16, 20), Some(11));
        assert_eq!(optimizer_row_at(pane, 15, 20 + 24 + 12 * 16, 20), None);
    }

    #[test]
    fn optimizer_weight_keys_step_snap_and_clamp() {
        // source_navigation.ini is weight-sensitive: its best ordering under
        // the weighted objective differs from the pure MinSum one, so stepping
        // w must change the candidate summaries (own_buttons ties everywhere).
        let mut app = app_with_source_navigation();
        open_optimizer(&mut app);
        // Starts at the MinSum endpoint.
        assert_eq!(app.optimizer.as_ref().unwrap().weight, 0.0);
        let candidates_at_0 = app.optimizer.as_ref().unwrap().candidates.clone();

        // `]` steps +0.1; the status line reports the new weight.
        handle_event(&key(KeyCode::Char(']')), &mut app);
        assert_eq!(app.optimizer.as_ref().unwrap().weight, 0.1);
        assert!(
            app.status_message.contains("w = 0.1"),
            "status reports w: {:?}",
            app.status_message
        );
        // Candidates are regenerated under the weighted objective: the best
        // ordering can differ from the MinSum one on this patch.
        let candidates_at_01 = app.optimizer.as_ref().unwrap().candidates.clone();
        assert_ne!(
            candidates_at_01[0].order, candidates_at_0[0].order,
            "weighted objective must change the best candidate on this fixture"
        );

        // `[` steps back down to the MinSum endpoint.
        handle_event(&key(KeyCode::Char('[')), &mut app);
        assert_eq!(app.optimizer.as_ref().unwrap().weight, 0.0);

        // `0`/`1` snap straight to the endpoints.
        handle_event(&key(KeyCode::Char('1')), &mut app);
        assert_eq!(app.optimizer.as_ref().unwrap().weight, 1.0);
        handle_event(&key(KeyCode::Char('0')), &mut app);
        assert_eq!(app.optimizer.as_ref().unwrap().weight, 0.0);

        // `]` past the top clamps at 1.0; `[` past the bottom clamps at 0.0.
        handle_event(&key(KeyCode::Char('1')), &mut app);
        for _ in 0..5 {
            handle_event(&key(KeyCode::Char(']')), &mut app);
        }
        assert_eq!(app.optimizer.as_ref().unwrap().weight, 1.0);
        // Ten steps down from 1.0 reach 0.0; an eleventh `[` must stay at the floor.
        for _ in 0..11 {
            handle_event(&key(KeyCode::Char('[')), &mut app);
        }
        assert_eq!(app.optimizer.as_ref().unwrap().weight, 0.0);

        // Esc still closes the menu; `g o` still reopens it.
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.optimizer.is_none());
        open_optimizer(&mut app);
        assert!(app.optimizer.is_some());
    }

    #[test]
    fn optimizer_weight_keys_do_not_shift_viewer_split() {
        // The optimizer pane owns `[`/`]` while focused (spec "Weight key
        // stays view-local"); closing it hands the boundary keys back.
        let mut app = app_with_fixture();
        open_optimizer(&mut app);
        handle_event(&key(KeyCode::Char(']')), &mut app);
        assert_eq!(
            app.layout.main_split_ratio, 0.5,
            "optimizer `]` must not move the big boundary"
        );
        assert_eq!(app.optimizer.as_ref().unwrap().weight, 0.1);
        handle_event(&key(KeyCode::Esc), &mut app);
        // With the optimizer closed `]` moves the big boundary again.
        handle_event(&key(KeyCode::Char(']')), &mut app);
        assert_eq!(app.layout.main_split_ratio, 0.6);
    }

    #[test]
    fn optimizer_export_writes_latopt_file_next_to_source() {
        use tempfile::TempDir;
        let dir = TempDir::new().unwrap();
        let content = std::fs::read_to_string("fixtures/cable_banner_combos.ini").unwrap();
        let src = dir.path().join("patch.ini");
        std::fs::write(&src, &content).unwrap();
        let patch = Patch::from_ini_file(&src).unwrap();
        let mut app = App::new();
        app.patch = Some(patch);
        app.current_patch_path = Some(src.clone());
        open_optimizer(&mut app);
        let n = app.optimizer.as_ref().unwrap().candidates.len();
        if n == 0 {
            return;
        }
        handle_event(&key(KeyCode::Char('s')), &mut app);
        let dest = dir.path().join("patch-latopt.ini");
        assert!(
            dest.exists(),
            "expected exported file at {:?}",
            dest.display()
        );
        // The export re-parses and keeps the same section set.
        let reparsed = Patch::from_ini_file(&dest).unwrap();
        assert_eq!(
            reparsed.sections.len(),
            app.patch.as_ref().unwrap().sections.len()
        );
    }

    #[test]
    fn ctrl_c_quits() {
        let mut app = App::new();
        let quit = handle_event(
            &KeyEvent::new(KeyCode::Char('c'), key_modifiers::CONTROL),
            &mut app,
        );
        assert!(quit);
    }

    #[test]
    fn keyboard_navigation_continues_from_mouse_hover() {
        let mut app = app_with_fixture();
        // Mouse hovers component 1, then 'j' should move to component 2 —
        // keyboard nav must pick up where the mouse left off, not reset it.
        handle_mouse_event(mouse(MouseEventKind::Moved, 20, 1), &mut app);
        assert_eq!(app.hovered_component, Some(1));

        handle_event(&key(KeyCode::Char('j')), &mut app);
        assert_eq!(app.hovered_component, Some(2));
    }

    #[test]
    fn keyboard_toggle_and_mouse_click_agree_on_target() {
        let mut app = app_with_fixture();
        handle_mouse_event(mouse(MouseEventKind::Moved, 5, 1), &mut app);
        assert_eq!(app.hovered_component, Some(0));

        // Enter (keyboard) toggles whatever is currently hovered, same as a click would.
        handle_event(&key(KeyCode::Enter), &mut app);
        assert!(matches!(
            app.patch.as_ref().unwrap().hw_components[0].state,
            ComponentState::On
        ));
    }

    fn ctrl_enter() -> KeyEvent {
        KeyEvent::new(KeyCode::Enter, key_modifiers::CONTROL)
    }

    fn idx_of(app: &App, id: &str) -> usize {
        app.patch
            .as_ref()
            .unwrap()
            .hw_components
            .iter()
            .position(|c| c.id == id)
            .unwrap_or_else(|| panic!("no component {id}"))
    }

    #[test]
    fn ctrl_enter_toggles_only_the_folded_led() {
        let mut app = app_with_fixture();
        let btn = idx_of(&app, "B1.1");
        let led = idx_of(&app, "L1.1");
        app.hovered_component = Some(btn);
        let quit = handle_event(&ctrl_enter(), &mut app);
        assert!(!quit);
        let patch = app.patch.as_ref().unwrap();
        assert!(
            matches!(patch.hw_components[led].state, ComponentState::On),
            "folded LED L1.1 must toggle on"
        );
        assert!(
            matches!(patch.hw_components[btn].state, ComponentState::Off),
            "element state must be unchanged"
        );
        assert!(
            app.status_message.contains("L1.1"),
            "status must report the LED token, got {:?}",
            app.status_message
        );
    }

    #[test]
    fn enter_and_space_toggle_only_the_element() {
        for code in [KeyCode::Enter, KeyCode::Char(' ')] {
            let mut app = app_with_fixture();
            let btn = idx_of(&app, "B1.1");
            let led = idx_of(&app, "L1.1");
            app.hovered_component = Some(btn);
            handle_event(&key(code.clone()), &mut app);
            let patch = app.patch.as_ref().unwrap();
            assert!(
                matches!(patch.hw_components[btn].state, ComponentState::On),
                "element must toggle for {code:?}"
            );
            assert!(
                matches!(patch.hw_components[led].state, ComponentState::Off),
                "folded LED must be unchanged for {code:?}"
            );
        }
    }

    #[test]
    fn ctrl_enter_without_folded_led_is_silent_noop() {
        // Hover the LED component itself: `folded_led_for_element` binds
        // nothing to an `L` token (no stored pairing, no positional default
        // for the L family), so the chord must be a silent no-op. A `B`
        // element with its stored pairing cleared still resolves through the
        // positional default and therefore still has a folded LED.
        let mut app = app_with_fixture();
        let led = idx_of(&app, "L1.1");
        app.hovered_component = Some(led);
        let before = app.status_message.clone();
        let quit = handle_event(&ctrl_enter(), &mut app);
        assert!(!quit);
        let patch = app.patch.as_ref().unwrap();
        assert!(matches!(
            patch.hw_components[led].state,
            ComponentState::Off
        ));
        assert_eq!(
            app.status_message, before,
            "no status message without a folded LED"
        );
    }

    #[test]
    fn ctrl_enter_paused_toggles_nothing() {
        let mut app = app_with_fixture();
        let btn = idx_of(&app, "B1.1");
        let led = idx_of(&app, "L1.1");
        app.hovered_component = Some(btn);
        app.processing_paused = true;
        handle_event(&ctrl_enter(), &mut app);
        let patch = app.patch.as_ref().unwrap();
        assert!(
            matches!(patch.hw_components[led].state, ComponentState::Off),
            "LED must not toggle while paused"
        );
        assert!(
            matches!(patch.hw_components[btn].state, ComponentState::Off),
            "element must not toggle while paused"
        );
    }

    #[test]
    fn enter_preserves_coloured_led_rgb_and_alternates_value() {
        let mut app = app_with_fixture();
        let led = idx_of(&app, "L1.1");
        let rgb = Some([255, 128, 0]);
        app.patch.as_mut().unwrap().hw_components[led].state =
            ComponentState::Led { value: 0.0, rgb };
        app.hovered_component = Some(led);
        handle_event(&key(KeyCode::Enter), &mut app);
        match &app.patch.as_ref().unwrap().hw_components[led].state {
            ComponentState::Led { value, rgb: kept } => {
                assert!(
                    (*value - 1.0).abs() < 1e-6,
                    "value must flip to 1.0, got {value}"
                );
                assert_eq!(*kept, rgb, "rgb must survive toggle");
            }
            other => panic!("coloured LED must stay Led, got {other:?}"),
        }
        handle_event(&key(KeyCode::Enter), &mut app);
        match &app.patch.as_ref().unwrap().hw_components[led].state {
            ComponentState::Led { value, rgb: kept } => {
                assert!(
                    value.abs() < 1e-6,
                    "value must flip back to 0.0, got {value}"
                );
                assert_eq!(*kept, rgb, "rgb must survive second toggle");
            }
            other => panic!("coloured LED must stay Led, got {other:?}"),
        }
    }

    #[test]
    fn space_preserves_coloured_led_rgb() {
        let mut app = app_with_fixture();
        let led = idx_of(&app, "L1.1");
        let rgb = Some([0, 128, 255]);
        app.patch.as_mut().unwrap().hw_components[led].state =
            ComponentState::Led { value: 1.0, rgb };
        app.hovered_component = Some(led);
        handle_event(&key(KeyCode::Char(' ')), &mut app);
        match &app.patch.as_ref().unwrap().hw_components[led].state {
            ComponentState::Led { value, rgb: kept } => {
                assert!(value.abs() < 1e-6, "value must flip to 0.0, got {value}");
                assert_eq!(*kept, rgb, "rgb must survive toggle");
            }
            other => panic!("coloured LED must stay Led, got {other:?}"),
        }
    }

    #[test]
    fn ctrl_enter_preserves_folded_led_rgb() {
        let mut app = app_with_fixture();
        let btn = idx_of(&app, "B1.1");
        let led = idx_of(&app, "L1.1");
        let rgb = Some([64, 200, 32]);
        app.patch.as_mut().unwrap().hw_components[led].state =
            ComponentState::Led { value: 0.0, rgb };
        app.hovered_component = Some(btn);
        handle_event(&ctrl_enter(), &mut app);
        match &app.patch.as_ref().unwrap().hw_components[led].state {
            ComponentState::Led { value, rgb: kept } => {
                assert!(
                    (*value - 1.0).abs() < 1e-6,
                    "value must flip to 1.0, got {value}"
                );
                assert_eq!(*kept, rgb, "rgb must survive chord toggle");
            }
            other => panic!("folded coloured LED must stay Led, got {other:?}"),
        }
        assert_eq!(app.status_message, "LED L1.1: On");
    }

    #[test]
    fn shift_key_bindings_1_through_4() {
        let mut app = App::new();
        for (ch, expected) in [
            ('1', ShiftGroup::Group1),
            ('2', ShiftGroup::Group2),
            ('3', ShiftGroup::Group3),
            ('4', ShiftGroup::Group4),
        ] {
            handle_event(&key(KeyCode::Char(ch)), &mut app);
            assert_eq!(app.active_shift, Some(expected));
        }
        handle_event(&key(KeyCode::Esc), &mut app);
        assert_eq!(app.active_shift, None);
    }

    fn picker_app_at(dir: &str) -> App {
        let mut app = App::new();
        app.favorites = crate::favorites::FavoritesStore::default();
        app.picker_dir = std::path::PathBuf::from(dir);
        app.showing_picker = true;
        app.refresh_picker_entries();
        app
    }

    fn picker_index_of(app: &App, file_name: &str) -> usize {
        app.picker_entries
            .iter()
            .position(|p| p.file_name().is_some_and(|n| n == file_name))
            .unwrap_or_else(|| panic!("no picker entry named {file_name}"))
    }

    fn ctrl_f_key() -> KeyEvent {
        KeyEvent::new(KeyCode::Char('f'), key_modifiers::CONTROL)
    }

    fn type_picker_chars(app: &mut App, chars: &str) {
        for c in chars.chars() {
            handle_picker_event(&KeyEvent::new(KeyCode::Char(c), key_modifiers::NONE), app);
        }
    }

    #[test]
    fn picker_ctrl_f_latches_filter_with_empty_string() {
        let mut app = picker_app_at("fixtures/picker_test");
        assert!(!app.picker_filter_active);
        let quit = handle_picker_event(&ctrl_f_key(), &mut app);
        assert!(!quit);
        assert!(app.picker_filter_active);
        assert!(app.picker_filter.is_empty());
        assert_eq!(app.status_message, "Filter: on (type to filter)");
        // Latching: the picker stays open with the full listing unchanged.
        assert!(app.showing_picker);
    }

    #[test]
    fn picker_filter_chars_append_and_narrow_listing() {
        let mut app = picker_app_at("fixtures/picker_test");
        handle_picker_event(&ctrl_f_key(), &mut app);
        type_picker_chars(&mut app, "patch_a");
        assert_eq!(app.picker_filter, "patch_a");
        let names: Vec<String> = app
            .picker_entries
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        assert!(names.iter().any(|n| n.ends_with("patch_a.ini")));
        assert!(!names.iter().any(|n| n.ends_with("patch_b.ini")));
        assert!(!names.iter().any(|n| n.ends_with("readme.txt")));
        assert!(!names.iter().any(|n| n.ends_with("subdir")));
        // The `..` sentinel stays visible for up-navigation.
        assert!(app.picker_entries.iter().any(|p| is_picker_parent_entry(p)));
    }

    #[test]
    fn picker_backspace_pops_last_filter_char() {
        let mut app = picker_app_at("fixtures/picker_test");
        handle_picker_event(&ctrl_f_key(), &mut app);
        type_picker_chars(&mut app, "abba");
        assert_eq!(app.picker_filter, "abba");
        handle_picker_event(&key(KeyCode::Backspace), &mut app);
        assert_eq!(app.picker_filter, "abb");
        // Backspacing down to the empty string restores the full listing.
        for _ in 0..3 {
            handle_picker_event(&key(KeyCode::Backspace), &mut app);
        }
        assert!(app.picker_filter.is_empty());
        assert!(app.picker_filter_active, "backspace keeps the latch on");
        let names: Vec<String> = app
            .picker_entries
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        assert!(names.iter().any(|n| n.ends_with("readme.txt")));
    }

    #[test]
    fn picker_digits_still_fast_select_favourites_while_filter_active() {
        let mut app = picker_app_at("fixtures/picker_test");
        app.favorites = crate::favorites::FavoritesStore {
            favourites: vec![
                String::from("fixtures/picker_test/patch_a.ini"),
                String::from("fixtures/picker_test/patch_b.ini"),
            ],
        };
        app.refresh_picker_entries();
        handle_picker_event(&ctrl_f_key(), &mut app);
        type_picker_chars(&mut app, "p");
        // Out-of-range digit: silent, and NOT appended to the filter string.
        handle_picker_event(&key(KeyCode::Char('9')), &mut app);
        assert_eq!(app.picker_filter, "p");
        assert!(app.showing_picker);
        // Slot 0 fast-selects the first sorted favourite (patch_a.ini).
        handle_picker_event(&key(KeyCode::Char('0')), &mut app);
        assert!(!app.showing_picker);
        assert_eq!(app.patch.as_ref().unwrap().name, "patch_a");
        assert!(!app.picker_filter_active);
    }

    #[test]
    fn picker_q_resets_filter_without_quitting() {
        let mut app = picker_app_at("fixtures/picker_test");
        handle_picker_event(&ctrl_f_key(), &mut app);
        type_picker_chars(&mut app, "patch_a");
        assert!(app.picker_filter_active);
        let quit = handle_picker_event(&key(KeyCode::Char('q')), &mut app);
        assert!(!quit, "q must not quit while the picker is open");
        assert!(app.showing_picker);
        assert!(!app.picker_filter_active);
        assert!(app.picker_filter.is_empty());
        let names: Vec<String> = app
            .picker_entries
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        // After q resets the filter the full root listing is restored; the
        // fixture root contains patch_a.ini and subdir/patch_b is not in the
        // root listing, so check for a root entry that was filtered away.
        assert!(names.iter().any(|n| n.ends_with("patch_a.ini")));
        assert!(names.iter().any(|n| n.ends_with("subdir")));
    }

    /// Directory changes reset the latching filter: a string typed against the
    /// old listing describes nothing in the new one.
    #[test]
    fn picker_enter_into_subdirectory_resets_filter() {
        let mut app = picker_app_at("fixtures/picker_test");
        handle_picker_event(&ctrl_f_key(), &mut app);
        type_picker_chars(&mut app, "sub");
        assert!(app.picker_filter_active);
        app.picker_index = picker_index_of(&app, "subdir");
        handle_picker_event(&key(KeyCode::Enter), &mut app);

        assert!(
            app.showing_picker,
            "directory navigation keeps the picker open"
        );
        assert_eq!(
            app.picker_dir,
            std::path::PathBuf::from("fixtures/picker_test/subdir")
        );
        assert!(!app.picker_filter_active, "navigating in clears the latch");
        assert!(app.picker_filter.is_empty());
        assert_eq!(app.status_message, "Filter: off (directory changed)");
        assert_eq!(app.picker_index, 0, "highlight re-anchors at the top");
        let names: Vec<String> = app
            .picker_entries
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        assert!(
            names.iter().any(|n| n.ends_with("patch_b.ini")),
            "the new listing is unfiltered: {names:?}"
        );
        assert!(!names.iter().any(|n| n.ends_with("patch_a.ini")));
    }

    #[test]
    fn picker_parent_entry_resets_filter() {
        let mut app = picker_app_at("fixtures/picker_test");
        handle_picker_event(&ctrl_f_key(), &mut app);
        type_picker_chars(&mut app, "patch");
        assert!(app.picker_filter_active);
        app.picker_index = app
            .picker_entries
            .iter()
            .position(|p| is_picker_parent_entry(p))
            .expect("parent entry present below the filesystem root");
        handle_picker_event(&key(KeyCode::Enter), &mut app);

        assert_eq!(app.picker_dir, std::path::PathBuf::from("fixtures"));
        assert!(!app.picker_filter_active, "navigating up clears the latch");
        assert!(app.picker_filter.is_empty());
        assert_eq!(app.picker_index, 0);
        assert!(
            app.picker_entries
                .iter()
                .any(|p| p.file_name().is_some_and(|n| n == "picker_test")),
            "the parent listing is unfiltered"
        );
    }

    #[test]
    fn picker_digit_favourite_directory_resets_filter() {
        let mut app = picker_app_at("fixtures/picker_test");
        app.favorites = crate::favorites::FavoritesStore {
            favourites: vec![String::from("fixtures/picker_test/subdir")],
        };
        app.refresh_picker_entries();
        handle_picker_event(&ctrl_f_key(), &mut app);
        type_picker_chars(&mut app, "patch");
        assert!(app.picker_filter_active);
        // Slot 0 fast-selects the favourited directory; the digit never lands in
        // the filter string and the directory change resets it.
        handle_picker_event(&key(KeyCode::Char('0')), &mut app);

        assert!(
            app.showing_picker,
            "a favourite directory navigates in place"
        );
        assert_eq!(
            app.picker_dir,
            std::path::PathBuf::from("fixtures/picker_test/subdir")
        );
        assert!(!app.picker_filter_active);
        assert!(app.picker_filter.is_empty());
    }

    #[test]
    fn picker_frame_click_directory_resets_filter() {
        let mut app = picker_app_at("fixtures/picker_test");
        handle_picker_event(&ctrl_f_key(), &mut app);
        type_picker_chars(&mut app, "sub");
        assert!(app.picker_filter_active);
        let idx = picker_index_of(&app, "subdir");
        handle_picker_frame(
            &PickerFrame {
                clicked: Some(idx),
                ..PickerFrame::default()
            },
            &mut app,
        );

        assert!(app.showing_picker);
        assert_eq!(
            app.picker_dir,
            std::path::PathBuf::from("fixtures/picker_test/subdir")
        );
        assert!(
            !app.picker_filter_active,
            "a mouse click into a directory clears the latch"
        );
        assert!(app.picker_filter.is_empty());
    }

    #[test]
    fn picker_esc_resets_filter_and_closes() {
        let mut app = picker_app_at("fixtures/picker_test");
        handle_picker_event(&ctrl_f_key(), &mut app);
        type_picker_chars(&mut app, "abba");
        assert!(app.picker_filter_active);
        let quit = handle_picker_event(&key(KeyCode::Esc), &mut app);
        assert!(!quit);
        assert!(!app.showing_picker);
        assert!(!app.picker_filter_active);
        assert!(app.picker_filter.is_empty());
    }

    #[test]
    fn picker_enter_resets_filter_on_patch_load() {
        let mut app = picker_app_at("fixtures/picker_test");
        handle_picker_event(&ctrl_f_key(), &mut app);
        type_picker_chars(&mut app, "patch_a");
        app.picker_index = picker_index_of(&app, "patch_a.ini");
        handle_picker_event(&key(KeyCode::Enter), &mut app);
        assert!(!app.showing_picker);
        assert_eq!(app.patch.as_ref().unwrap().name, "patch_a");
        assert!(!app.picker_filter_active);
        assert!(app.picker_filter.is_empty());
    }

    #[test]
    fn picker_jk_bounds_hold_on_filtered_list() {
        let mut app = picker_app_at("fixtures/picker_test");
        handle_picker_event(&ctrl_f_key(), &mut app);
        type_picker_chars(&mut app, "subdir");
        let len = app.picker_entries.len();
        assert_eq!(
            len, 2,
            "sentinel + matching dir only: {:?}",
            app.picker_entries
        );
        // j stops at the bottom bound; k stops at the top bound.
        handle_picker_event(&key(KeyCode::Char('j')), &mut app);
        handle_picker_event(&key(KeyCode::Char('j')), &mut app);
        assert_eq!(app.picker_index, len - 1);
        handle_picker_event(&key(KeyCode::Char('k')), &mut app);
        handle_picker_event(&key(KeyCode::Char('k')), &mut app);
        assert_eq!(app.picker_index, 0);
    }

    #[test]
    fn picker_ctrl_f_re_latch_clears_the_string() {
        let mut app = picker_app_at("fixtures/picker_test");
        handle_picker_event(&ctrl_f_key(), &mut app);
        type_picker_chars(&mut app, "abba");
        // Second Ctrl+f toggles off per spec (filter latching toggles on/off).
        handle_picker_event(&ctrl_f_key(), &mut app);
        assert!(!app.picker_filter_active);
        assert!(app.picker_filter.is_empty());
        assert_eq!(app.status_message, "Filter: off");
    }

    #[test]
    fn picker_esc_cancels() {
        let mut app = picker_app_at("fixtures/picker_test");
        let quit = handle_picker_event(&key(KeyCode::Esc), &mut app);
        assert!(!quit);
        assert!(!app.showing_picker);
    }

    #[test]
    fn picker_enter_on_ini_loads_and_closes() {
        let mut app = picker_app_at("fixtures/picker_test");
        app.picker_index = picker_index_of(&app, "patch_a.ini");
        handle_picker_event(&key(KeyCode::Enter), &mut app);
        assert!(!app.showing_picker);
        assert_eq!(app.patch.as_ref().unwrap().name, "patch_a");
    }

    #[test]
    fn picker_enter_keys_label_store_path() {
        let mut app = picker_app_at("fixtures/picker_test");
        app.picker_index = picker_index_of(&app, "patch_a.ini");
        handle_picker_event(&key(KeyCode::Enter), &mut app);
        assert!(!app.showing_picker);
        assert!(app.patch.is_some());
        let path = app
            .current_patch_path
            .as_ref()
            .expect("current_patch_path set by picker load");
        assert!(path.ends_with("patch_a.ini"));
        // Validation ran on the picker load; the fixture is clean.
        assert!(app.validation_issues.is_empty());
    }

    #[test]
    fn picker_enter_gates_on_error_when_patch_loaded() {
        let mut app = app_with_fixture();
        app.picker_dir = std::path::PathBuf::from("fixtures/validation");
        app.showing_picker = true;
        app.refresh_picker_entries();
        app.picker_index = picker_index_of(&app, "ram_overflow.ini");
        handle_picker_event(&key(KeyCode::Enter), &mut app);
        // The picker closes on a gated load so the validation modal is reachable.
        assert!(!app.showing_picker);
        // Gate keeps the previously loaded patch.
        assert_eq!(app.patch.as_ref().unwrap().name, "own_buttons");
        assert!(app.showing_validation);
        assert!(app.validation_issues.iter().any(|i| {
            i.severity == crate::validation::Severity::Error && i.code != "unknown_param"
        }));
    }

    #[test]
    fn picker_enter_on_directory_navigates_in_without_closing() {
        let mut app = picker_app_at("fixtures/picker_test");
        app.picker_index = picker_index_of(&app, "subdir");
        handle_picker_event(&key(KeyCode::Enter), &mut app);
        assert!(app.showing_picker);
        assert!(app.picker_dir.ends_with("subdir"));
        assert!(app
            .picker_entries
            .iter()
            .any(|p| p.file_name().is_some_and(|n| n == "patch_b.ini")));
    }

    #[test]
    fn picker_enter_on_non_ini_file_is_ignored() {
        let mut app = picker_app_at("fixtures/picker_test");
        app.picker_index = picker_index_of(&app, "readme.txt");
        handle_picker_event(&key(KeyCode::Enter), &mut app);
        assert!(app.showing_picker);
        assert!(app.patch.is_none());
    }

    #[test]
    fn picker_j_k_navigation_stays_in_bounds() {
        let mut app = picker_app_at("fixtures/picker_test");
        let len = app.picker_entries.len();
        app.picker_index = 0;
        handle_picker_event(&key(KeyCode::Char('k')), &mut app);
        assert_eq!(app.picker_index, 0); // clamped, doesn't go negative

        for _ in 0..len + 2 {
            handle_picker_event(&key(KeyCode::Char('j')), &mut app);
        }
        assert_eq!(app.picker_index, len - 1); // clamped at the end
    }

    #[test]
    fn g_enters_prefix_mode() {
        let mut app = App::new();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(app.prefix.is_some());
    }

    #[test]
    fn g_then_v_opens_viewer_and_clears_prefix() {
        let mut app = App::new();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('v')), &mut app);
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        assert!(app.prefix.is_none());
    }
    #[test]
    fn g_then_v_initial_position_bof_when_no_selection() {
        let mut app = app_with_source_navigation();
        // No selection -> BOF
        app.source_scroll = 99;
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('v')), &mut app);
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        assert_eq!(app.source_scroll, 0);
        assert_eq!(app.occurrence_cursor, 0);
        assert!(app.selected_component.is_none());
    }

    #[test]
    fn g_then_v_jumps_to_first_occurrence_when_selected() {
        let mut app = app_with_source_navigation();
        let first = app.patch.as_ref().unwrap().occurrences_for("B1.1")[0].line;
        app.select_component(String::from("B1.1"));
        // Move scroll away to prove jump
        app.source_scroll = 999;
        if let Some(id) = app.pane_holding(ViewType::SourceViewer) {
            app.layout.pane_mut(id).view = None;
        }
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('v')), &mut app);
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        assert_eq!(app.source_scroll, first);
        assert_eq!(app.occurrence_cursor, 0);
        assert_eq!(app.selected_component, Some(String::from("B1.1")));
    }

    #[test]
    fn g_then_other_key_cancels_prefix_and_processes_key_normally() {
        let mut app = app_with_fixture();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('j')), &mut app);
        assert!(app.prefix.is_none());
        assert_eq!(app.hovered_component, Some(1));
    }

    #[test]
    fn g_then_esc_cancels_prefix_without_other_action() {
        let mut app = App::new();
        app.active_shift = Some(ShiftGroup::Group1);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.prefix.is_none());
        // Esc while a prefix is armed must not also clear the shift group.
        assert_eq!(app.active_shift, Some(ShiftGroup::Group1));
    }

    // `g s` select-state menu (change C 4.1): opens the centered signal list,
    // j/k navigate the cursor, [/] cycle the focused signal's candidate with a
    // live graph rebuild, Esc clears the assumed state and restores the
    // unassumed graph.

    fn app_with_select_patch() -> App {
        let content = "\
[p2b8]\n\
[button]\n    select = S1.1\n    selectat = 0\n    button = B1.1\n\
[button]\n    select = _CABLE\n    button = B1.2\n\
[button]\n    button = B1.3\n";
        let patch = Patch::from_ini_str(content, String::from("select_fixture")).unwrap();
        let mut app = App::new();
        app.patch = Some(patch);
        app
    }

    #[test]
    fn g_then_s_opens_select_menu_and_clears_prefix() {
        let mut app = app_with_select_patch();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(app.prefix.is_some());
        handle_event(&key(KeyCode::Char('s')), &mut app);
        assert!(app.prefix.is_none());
        assert!(app.select_state.is_some(), "g s opens the select menu");
    }

    #[test]
    fn select_menu_jk_navigate_cursor() {
        let mut app = app_with_select_patch();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('s')), &mut app);
        assert_eq!(app.select_state.as_ref().unwrap().cursor, 0);
        handle_event(&key(KeyCode::Char('j')), &mut app);
        assert_eq!(app.select_state.as_ref().unwrap().cursor, 1);
        handle_event(&key(KeyCode::Char('j')), &mut app);
        assert_eq!(
            app.select_state.as_ref().unwrap().cursor,
            1,
            "cursor clamps at last"
        );
        handle_event(&key(KeyCode::Char('k')), &mut app);
        assert_eq!(app.select_state.as_ref().unwrap().cursor, 0);
        handle_event(&key(KeyCode::Char('k')), &mut app);
        assert_eq!(
            app.select_state.as_ref().unwrap().cursor,
            0,
            "cursor clamps at first"
        );
    }

    #[test]
    fn select_menu_brackets_cycle_focused_candidate() {
        let mut app = app_with_select_patch();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('s')), &mut app);
        // Focused signal is the first (register S1.1); default first candidate 0.
        assert_eq!(
            app.select_state.as_ref().unwrap().state.get("S1.1"),
            Some(&0.0)
        );
        handle_event(&key(KeyCode::Char(']')), &mut app);
        assert_eq!(
            app.select_state.as_ref().unwrap().state.get("S1.1"),
            Some(&1.0),
            "] cycles to the next candidate"
        );
        handle_event(&key(KeyCode::Char('[')), &mut app);
        assert_eq!(
            app.select_state.as_ref().unwrap().state.get("S1.1"),
            Some(&0.0),
            "[ cycles back"
        );
    }

    #[test]
    fn select_menu_esc_clears_state_and_restores_default_graph() {
        let mut app = app_with_select_patch();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('s')), &mut app);
        assert!(app.select_state.is_some());
        // A mismatch (S1.1=1 vs selectat 0) drops bar's controller edge.
        handle_event(&key(KeyCode::Char(']')), &mut app);
        let gated = app.graph.as_ref().unwrap();
        assert!(
            gated.not_selected.contains(&1),
            "bar section index 1 is NotSelected under S1.1=1"
        );
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.select_state.is_none());
        let restored = app.graph.as_ref().unwrap();
        assert!(
            restored.not_selected.is_empty(),
            "default build gates nothing"
        );
    }

    #[test]
    fn g_g_opens_graph_tile() {
        let mut app = app_with_fixture();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        let quit = handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(!quit);
        assert!(
            app.pane_holding(ViewType::Graph).is_some(),
            "`g g` opens the graph tile"
        );
    }

    #[test]
    fn g_prefix_times_out_and_next_key_processed_normally() {
        let mut app = app_with_fixture();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        // Simulate an expired timeout window, then a key that should run
        // normally (navigation) instead of acting as a prefix follow-up.
        app.prefix = Some(PrefixState {
            started: Instant::now().checked_sub(Duration::from_secs(2)).unwrap(),
        });
        handle_event(&key(KeyCode::Char('j')), &mut app);
        assert!(app.prefix.is_none());
        assert_eq!(app.hovered_component, Some(1));
    }

    #[test]
    fn g_after_timeout_rearms_prefix() {
        // Non-interference (task 4.3): a `g` whose prefix already timed out
        // clears the stale prefix and re-arms a fresh one rather than acting
        // as a follow-up key.
        let mut app = App::new();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        app.prefix = Some(PrefixState {
            started: Instant::now().checked_sub(Duration::from_secs(2)).unwrap(),
        });
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(app.prefix.is_some());
        assert!(app.prefix.as_ref().unwrap().started.elapsed() < Duration::from_secs(1));
        assert!(
            app.pane_holding(ViewType::Graph).is_none(),
            "timed-out prefix must not open the graph"
        );
    }

    #[test]
    fn g_then_g_opens_graph_for_loaded_patch() {
        // Task 4.3: a second `g` while the prefix is armed opens the graph and
        // runs a full solve, mirroring `g v` (design D7).
        let mut app = app_with_fixture();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(app.prefix.is_some(), "first g arms the prefix");
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(app.pane_holding(ViewType::Graph).is_some());
        assert!(app.prefix.is_none(), "prefix cleared on open");
        let graph = app.graph.as_ref().unwrap();
        assert!(!graph.nodes.is_empty(), "graph holds the patch's circuits");
        assert_eq!(app.graph_positions.len(), graph.nodes.len());
        for (x, y) in &app.graph_positions {
            assert!(x.is_finite() && y.is_finite());
        }
    }

    #[test]
    fn graph_surface_brackets_adjust_cable_tension() {
        // `Alt+[`/`Alt+]` on the focused graph pane lower/raise cable tension
        // and re-solve the layout live; the status reports the current value.
        // Plain brackets now adjust the tiled split instead (task 4.2).
        let mut app = app_with_fixture();
        // Tension is a force-path control: the column arrangement ignores it
        // (graph-column-layout D5), so this test runs the force solver.
        app.layout_mode = crate::config::LayoutMode::Force;
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(app.pane_holding(ViewType::Graph).is_some());
        let default = crate::layout::DEFAULT_TENSION;
        assert_eq!(app.tension, default);
        let before = app.graph_positions.clone();

        handle_event(&alt_key(KeyCode::Char(']')), &mut app);
        assert_eq!(app.tension, default + crate::layout::TENSION_STEP);
        assert_eq!(
            app.status_message,
            format!("Cable tension: {:.2}", app.tension)
        );
        assert_ne!(app.graph_positions, before, "tension change re-solves");

        handle_event(&alt_key(KeyCode::Char('[')), &mut app);
        assert_eq!(app.tension, default);
        assert_eq!(
            app.graph_positions, before,
            "same tension reproduces layout"
        );
    }

    #[test]
    fn column_mode_tension_adjusts_silently_without_rebuild() {
        // Column arrangement ignores spring stiffness: Alt+[/Alt+] still
        // stores the value (it survives a later switch to force mode) but
        // shows no status and never re-solves (cable-tension spec clause).
        let mut app = app_with_fixture();
        app.layout_mode = crate::config::LayoutMode::Column;
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(app.pane_holding(ViewType::Graph).is_some());
        let default = crate::layout::DEFAULT_TENSION;
        let before = app.graph_positions.clone();
        // The fixture sets `patch` directly, so the starter "No patch loaded"
        // status is stale; clear it so the column-mode silence is observable.
        app.status_message = String::new();

        handle_event(&alt_key(KeyCode::Char(']')), &mut app);
        assert_eq!(app.tension, default + crate::layout::TENSION_STEP);
        assert_eq!(app.status_message, String::new(), "no status on column");
        assert_eq!(app.graph_positions, before, "no re-solve on column");
    }

    #[test]
    fn graph_h_toggles_layout_mode_column_to_force_and_resolves() {
        // graph-column-layout 3.1: `h` on the focused graph pane switches the
        // arrangement from the default column path to the force solver. The
        // rebuild re-solves under the new mode and the status names the mode.
        let mut app = app_with_fixture();
        // `h` is the column → force toggle; sections is the out-of-box default
        // since graph-view-aspect-and-zoom 1.7, so start on the column path.
        app.layout_mode = crate::config::LayoutMode::Column;
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Column);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(app.pane_holding(ViewType::Graph).is_some());

        handle_event(&key(KeyCode::Char('h')), &mut app);

        assert_eq!(app.layout_mode, crate::config::LayoutMode::Force);
        assert_eq!(app.status_message, "Layout: force");
        let graph = app.graph.as_ref().unwrap();
        let knobs = crate::layout::SolveKnobs {
            tension: app.tension,
            ..Default::default()
        };
        let expected = crate::layout::solve(graph, &app.pinned_indices(graph), knobs, None);
        assert_eq!(
            app.graph_positions, expected,
            "column→force toggle re-solves with the force solver"
        );
    }

    #[test]
    fn graph_a_applies_arrangement_and_reports_it() {
        // graph-arrange-cycle 2.2 + sections-black-hole-solver 5.2: `a` on the
        // focused graph pane applies the active arrangement (rebuild + refit)
        // and names it in the status; the stored selection advances so repeat
        // presses cycle Column-Strict → Column-Barycenter → Force → Sections.
        let mut app = app_with_fixture();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(app.pane_holding(ViewType::Graph).is_some());
        // The cycle is asserted from its Column-Strict start; sections is the
        // out-of-box default since graph-view-aspect-and-zoom 1.7.
        app.layout_mode = crate::config::LayoutMode::Column;
        app.layout_ordering = crate::config::LayoutOrdering::Strict;

        handle_event(&key(KeyCode::Char('a')), &mut app);

        assert_eq!(app.status_message, "Arrangement: column-strict");
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Column);
        assert_eq!(
            app.layout_ordering,
            crate::config::LayoutOrdering::Barycenter
        );
        assert!(
            app.graph_camera.is_some(),
            "apply refits the camera against the live pane"
        );

        // Repeat presses reach Sections through the user-facing `a` key.
        handle_event(&key(KeyCode::Char('a')), &mut app);
        assert_eq!(app.status_message, "Arrangement: column-barycenter");
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Force);
        handle_event(&key(KeyCode::Char('a')), &mut app);
        assert_eq!(app.status_message, "Arrangement: force");
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Sections);
        handle_event(&key(KeyCode::Char('a')), &mut app);
        assert_eq!(
            app.status_message, "Arrangement: sections",
            "Sections is reachable via the `a` cycle"
        );
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Column);
        assert_eq!(
            app.layout_ordering,
            crate::config::LayoutOrdering::Strict,
            "the sections press wraps the cycle back to column-strict"
        );
    }

    #[test]
    fn graph_upper_a_arranges_sections_from_current_and_reports() {
        // sections-black-hole-solver 3.2 (design D5): `A` on the focused
        // graph pane in sections mode re-anneals from the current positions
        // (not a fresh seed) and reports it; the mode does not advance.
        let mut app = app_with_fixture();
        app.layout_mode = crate::config::LayoutMode::Sections;
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(app.pane_holding(ViewType::Graph).is_some());
        // Perturb one node so an anneal provably starts from here: a
        // reseed would discard the offset, the anneal keeps its influence.
        app.graph_positions[0].0 += 500.0;
        let before = app.graph_positions.clone();
        let graph = app.graph.as_ref().unwrap().clone();
        let pins = app.pinned_indices(&graph);
        let mut expected = before.clone();
        crate::layout::run_iterations(
            &graph,
            &mut expected,
            crate::layout::SOLVE_ITERATIONS,
            None,
            &pins,
            crate::config::LayoutMode::Sections,
            crate::layout::SolveKnobs {
                tension: app.tension,
                ..Default::default()
            },
        );

        handle_event(&key(KeyCode::Char('A')), &mut app);

        assert_eq!(app.status_message, "Arranged (sections)");
        assert_eq!(
            app.graph_positions, expected,
            "A anneals from the current positions"
        );
        assert_eq!(
            app.layout_mode,
            crate::config::LayoutMode::Sections,
            "A re-solves without cycling the arrangement"
        );
        assert!(
            app.graph_camera.is_some(),
            "arrange refits the camera against the live pane"
        );
    }

    #[test]
    fn graph_h_toggles_layout_mode_force_to_column_and_resolves() {
        // Same toggle in reverse: a force-layout graph flips to the column
        // arrangement via Sections mode, re-solved with the active ordering.
        // The tip stays pinned (design D6): it anchors at its force-solve
        // position while the remaining nodes arrange around it.
        let mut app = app_with_fixture();
        app.layout_mode = crate::config::LayoutMode::Force;
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(app.pane_holding(ViewType::Graph).is_some());
        let before = app.graph_positions.clone();

        // Force -> Sections (first h) -> Column (second h)
        handle_event(&key(KeyCode::Char('h')), &mut app);
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Sections);
        handle_event(&key(KeyCode::Char('h')), &mut app);

        assert_eq!(app.layout_mode, crate::config::LayoutMode::Column);
        assert_eq!(app.status_message, "Layout: column");
        let graph = app.graph.as_ref().unwrap();
        let anchored: Vec<(usize, (f32, f32))> = app
            .pinned_indices(graph)
            .into_iter()
            .filter_map(|i| before.get(i).map(|&pos| (i, pos)))
            .collect();
        let expected = crate::layout::solve_columns_pinned(
            graph,
            &crate::layout::estimated_widths(graph),
            app.layout_ordering,
            &anchored,
        );
        assert_eq!(
            app.graph_positions, expected,
            "force->sections->column toggle re-solves with the column solver, tip anchored"
        );
    }

    #[test]
    fn zoom_family_plain_and_shift_route_by_focus() {
        // Graph pane focused: plain `+` zooms the camera, `Shift+`+`` scales
        // the module UI/rack instead.
        let mut app = app_with_fixture();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        seed_graph_camera(&mut app);
        let z0 = app.graph_camera.unwrap().zoom;
        handle_event(&key(KeyCode::Char('+')), &mut app);
        assert!((app.graph_camera.unwrap().zoom - z0 * 1.5).abs() < 1e-2);
        let scale_before = app.scale_factor;
        handle_event(&shift_key(KeyCode::Char('+')), &mut app);
        assert_ne!(app.scale_factor, scale_before, "other pane scales");
        assert!((app.graph_camera.unwrap().zoom - z0 * 1.5).abs() < 1e-2);
        // Focus off the graph (viewer pane): plain `+` scales the module UI,
        // the camera stays put.
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::SmallTop);
        let z1 = app.graph_camera.unwrap().zoom;
        handle_event(&key(KeyCode::Char('+')), &mut app);
        assert!((app.graph_camera.unwrap().zoom - z1).abs() < 1e-9);
    }

    #[test]
    fn brackets_adjust_main_split_ratio() {
        let mut app = app_with_source_navigation();
        open_viewer(&mut app);
        handle_event(&key(KeyCode::Char(']')), &mut app);
        assert_eq!(app.layout.main_split_ratio, 0.6);
        assert_eq!(app.status_message, "Split: 60%/40%");
        handle_event(&key(KeyCode::Char('[')), &mut app);
        assert_eq!(app.layout.main_split_ratio, 0.5);
    }

    #[test]
    fn viewer_esc_closes_keeping_selection_and_scroll() {
        let mut app = app_with_source_navigation();
        app.select_component(String::from("B1.1"));
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('v')), &mut app);
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        let scroll = app.source_scroll;
        let sel = app.selected_component.clone();
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.pane_holding(ViewType::SourceViewer).is_none());
        assert_eq!(app.viewer_focus(), ViewerFocus::Panels);
        assert_eq!(app.selected_component, sel, "selection kept on close");
        assert_eq!(app.source_scroll, scroll, "scroll kept on close");
        assert!(app.prefix.is_none());
    }

    #[test]
    fn viewer_j_k_scroll_when_source_focused() {
        let mut app = app_with_source_navigation();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('v')), &mut app);
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        assert_eq!(app.source_scroll, 0);
        handle_event(&key(KeyCode::Char('j')), &mut app);
        assert_eq!(app.source_scroll, 1);
        handle_event(&key(KeyCode::Char('j')), &mut app);
        handle_event(&key(KeyCode::Char('j')), &mut app);
        assert_eq!(app.source_scroll, 3);
        handle_event(&key(KeyCode::Char('k')), &mut app);
        assert_eq!(app.source_scroll, 2);
        // Saturate at 0
        handle_event(&key(KeyCode::Char('k')), &mut app);
        handle_event(&key(KeyCode::Char('k')), &mut app);
        handle_event(&key(KeyCode::Char('k')), &mut app);
        assert_eq!(app.source_scroll, 0);
    }

    #[test]
    fn t_toggles_view_mode_when_viewer_open() {
        let mut app = app_with_source_navigation();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('v')), &mut app);
        assert_eq!(app.source_view_mode, SourceViewMode::Raw);
        handle_event(&key(KeyCode::Char('t')), &mut app);
        assert_eq!(app.source_view_mode, SourceViewMode::Prettified);
        handle_event(&key(KeyCode::Char('t')), &mut app);
        assert_eq!(app.source_view_mode, SourceViewMode::Raw);
    }

    #[test]
    fn t_noop_when_viewer_closed() {
        let mut app = App::new();
        assert_eq!(app.source_view_mode, SourceViewMode::Raw);
        handle_event(&key(KeyCode::Char('t')), &mut app);
        assert_eq!(app.source_view_mode, SourceViewMode::Raw);
    }

    #[test]
    fn tab_switches_focus_when_viewer_open() {
        let mut app = app_with_source_navigation();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('v')), &mut app);
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(app.viewer_focus(), ViewerFocus::Panels);
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
    }

    #[test]
    fn tab_cycles_focus_in_the_startup_layout() {
        // Startup: module UI in the left big pane (focused), source viewer in
        // the first small pane. Tab moves focus to the viewer pane.
        let mut app = App::new();
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
        assert_eq!(app.viewer_focus(), ViewerFocus::Panels);
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::SmallTop);
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
    }

    // ── Focused-pane dispatch (change `pane-class-layout`) ──

    fn shift_tab() -> KeyEvent {
        KeyEvent::new(KeyCode::BackTab, key_modifiers::SHIFT)
    }

    #[test]
    fn tiled_tab_cycles_focus_across_panes() {
        let mut app = app_with_source_navigation();
        open_viewer(&mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::SmallTop);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(app.pane_holding(ViewType::Graph).is_some());
        // The graph replaced the module UI in the left big pane and took focus.
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Graph));
        // Forward: big graph pane -> viewer pane -> back (empty small skipped).
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::SmallTop);
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
        assert_eq!(app.viewer_focus(), ViewerFocus::Panels);
        // Backward from the big pane lands on the viewer pane.
        handle_event(&shift_tab(), &mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::SmallTop);
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
    }

    #[test]
    fn r_rotates_the_focused_pane_view_within_its_class() {
        // Big pane holding the module UI: `r` cycles the big carousel
        // graph → module UI → graph (module-ui design D1 retires Panels, so
        // BIG_CAROUSEL is [Graph, Physical]). `cycle_view_in_slot` opens the
        // next view in the same pane.
        let mut app = app_with_source_navigation();
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        handle_event(&key(KeyCode::Char('r')), &mut app);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Graph));
        assert!(app.pane_holding(ViewType::Graph).is_some());
        handle_event(&key(KeyCode::Char('r')), &mut app);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        assert!(app.pane_holding(ViewType::Graph).is_none());
        handle_event(&key(KeyCode::Char('r')), &mut app);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Graph));
        assert!(app.pane_holding(ViewType::Graph).is_some());
        // The pane keeps focus through the rotation.
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
    }

    #[test]
    fn r_keeps_tab_focus_cycling_intact() {
        let mut app = app_with_source_navigation();
        open_viewer(&mut app); // focus the viewer (SmallTop)
                               // Small carousel: source viewer -> optimizer in the same pane.
        handle_event(&key(KeyCode::Char('r')), &mut app);
        assert_eq!(app.layout.small_top.view, Some(ViewType::Optimizer));
        // Tab still cycles focus: small -> big -> small (empty pane skipped).
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
        handle_event(&shift_tab(), &mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::SmallTop);
    }

    #[test]
    fn r_on_an_empty_pane_is_a_noop() {
        let mut app = app_with_source_navigation();
        // Focus an empty pane directly: the carousel has no current view.
        app.layout.focus = crate::panes::PaneId::SmallBottom;
        let status = app.status_message.clone();
        handle_event(&key(KeyCode::Char('r')), &mut app);
        assert!(app.layout.small_bottom.view.is_none());
        assert_eq!(app.status_message, status);
    }

    #[test]
    fn r_on_optimizer_pane_restores_instead_of_rotating() {
        let mut app = app_with_fixture();
        open_optimizer(&mut app);
        assert_eq!(app.layout.small_bottom.view, Some(ViewType::Optimizer));
        handle_event(&key(KeyCode::Char('r')), &mut app);
        // The optimizer pane owns `r` (restore) and returns before the
        // carousel arm; the optimizer is never a carousel member.
        assert_eq!(app.layout.small_bottom.view, Some(ViewType::Optimizer));
        assert!(app.optimizer.is_some());
    }

    #[test]
    fn s_opens_and_focuses_the_physical_pane_and_toggles_skeleton_inside() {
        let mut app = app_with_fixture();
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        // `s` toggles the skeleton inside the already-open physical pane.
        assert!(!app.physical_show_skeleton);
        handle_event(&key(KeyCode::Char('s')), &mut app);
        assert!(app.physical_show_skeleton);
        assert_eq!(app.status_message, "Skeleton: on");
        handle_event(&key(KeyCode::Char('s')), &mut app);
        assert!(!app.physical_show_skeleton);
        assert_eq!(app.status_message, "Skeleton: off");
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        // With focus moved away, `s` re-focuses the open physical pane.
        handle_event(&key(KeyCode::Tab), &mut app); // -> viewer pane
        handle_event(&key(KeyCode::Char('s')), &mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
    }

    #[test]
    fn tiled_esc_closes_focused_view_keeps_others() {
        let mut app = app_with_source_navigation();
        open_viewer(&mut app);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(
            app.pane_holding(ViewType::Graph).is_some()
                && app.pane_holding(ViewType::SourceViewer).is_some()
        );
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
        // Graph pane focused: Esc closes it, the viewer survives.
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.pane_holding(ViewType::Graph).is_none());
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        assert_eq!(app.layout.big_left.view, None, "closed pane is empty");
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
    }

    #[test]
    fn esc_closes_the_focused_view_leaving_the_pane_empty() {
        let mut app = app_with_source_navigation();
        app.select_component(String::from("B1.1"));
        open_viewer(&mut app);
        // Back to the module UI pane: Esc closes it, viewer stays open.
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        let sel = app.selected_component.clone();
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        assert_eq!(app.layout.big_left.view, None);
        assert_eq!(app.selected_component, sel, "selection survives a close");
    }

    #[test]
    fn g_q_is_unbound_after_quad_removal() {
        // Quad view is retired with the class layout: `g q` cancels the prefix
        // and leaves the layout untouched.
        let mut app = app_with_source_navigation();
        let layout_before = app.layout.clone();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('q')), &mut app);
        assert!(app.prefix.is_none());
        assert_eq!(app.layout, layout_before);
    }

    #[test]
    fn viewer_focus_source_live_panel_keys() {
        let mut app = app_with_source_navigation();
        open_viewer(&mut app);
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);

        // Shift keys work live while source is focused.
        handle_event(&key(KeyCode::Char('1')), &mut app);
        assert_eq!(app.active_shift, Some(ShiftGroup::Group1));
        assert_eq!(app.status_message, "Shift 1 active");

        // Scale preset cycling works live.
        let scale_before = app.scale_factor;
        handle_event(&key(KeyCode::Char('+')), &mut app);
        assert_ne!(
            app.scale_factor, scale_before,
            "scale live when source focused"
        );

        // Enter toggles the hovered component AND selects it; the selection
        // re-jumps source_scroll to the first occurrence so the visible
        // source view follows the interaction.
        let b11_idx = app
            .patch
            .as_ref()
            .unwrap()
            .hw_components
            .iter()
            .position(|c| c.id == "B1.1")
            .unwrap();
        app.hovered_component = Some(b11_idx);
        let first_b11 = app.patch.as_ref().unwrap().occurrences_for("B1.1")[0].line;
        let state_before = app.patch.as_ref().unwrap().hw_components[b11_idx]
            .state
            .clone();
        handle_event(&key(KeyCode::Enter), &mut app);
        assert_ne!(
            app.patch.as_ref().unwrap().hw_components[b11_idx].state,
            state_before,
            "Enter toggles while source focused"
        );
        assert_eq!(app.selected_component.as_deref(), Some("B1.1"));
        assert_eq!(app.source_scroll, first_b11);
        assert_eq!(app.occurrence_cursor, 0);
        // Space toggles back, still live.
        handle_event(&key(KeyCode::Char(' ')), &mut app);
        assert_eq!(
            app.patch.as_ref().unwrap().hw_components[b11_idx].state,
            state_before,
            "Space toggles while source focused"
        );

        // j/k and Up/Down/Home/End remain routed by focus (they would
        // otherwise conflict with panel navigation).
        let scroll = app.source_scroll;
        handle_event(&key(KeyCode::Char('j')), &mut app);
        assert_eq!(
            app.source_scroll,
            scroll + 1,
            "j scrolls source when focused"
        );
        handle_event(&key(KeyCode::Down), &mut app);
        assert_eq!(app.occurrence_cursor, 1, "Down navigates occurrences");
        handle_event(&key(KeyCode::Up), &mut app);
        assert_eq!(app.occurrence_cursor, 0, "Up navigates occurrences");
    }

    #[test]
    fn viewer_focus_panels_allows_panel_keys() {
        let mut app = app_with_source_navigation();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('v')), &mut app);
        // Switch to panels
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(app.viewer_focus(), ViewerFocus::Panels);
        handle_event(&key(KeyCode::Char('1')), &mut app);
        assert_eq!(app.active_shift, Some(ShiftGroup::Group1));
        let scale_before = app.scale_factor;
        handle_event(&key(KeyCode::Char('+')), &mut app);
        assert_ne!(app.scale_factor, scale_before);
        app.hovered_component = Some(0);
        let state_before = app.patch.as_ref().unwrap().hw_components[0].state.clone();
        handle_event(&key(KeyCode::Enter), &mut app);
        assert_ne!(
            app.patch.as_ref().unwrap().hw_components[0].state,
            state_before
        );
    }

    #[test]
    fn viewer_occurrence_navigation_up_down_home_end() {
        let mut app = app_with_source_navigation();
        let occurrences = app.patch.as_ref().unwrap().occurrences_for("B1.1").to_vec();
        assert!(
            occurrences.len() >= 3,
            "fixture needs at least 3 occurrences"
        );
        app.select_component(String::from("B1.1"));
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('v')), &mut app);
        assert_eq!(app.occurrence_cursor, 0);
        assert_eq!(app.source_scroll, occurrences[0].line);
        // Down -> 1
        handle_event(&key(KeyCode::Down), &mut app);
        assert_eq!(app.occurrence_cursor, 1);
        assert_eq!(app.source_scroll, occurrences[1].line);
        // Down -> 2
        handle_event(&key(KeyCode::Down), &mut app);
        assert_eq!(app.occurrence_cursor, 2);
        // saturate at bounds: press Down many times, should end at last
        for _ in 0..10 {
            handle_event(&key(KeyCode::Down), &mut app);
        }
        assert_eq!(app.occurrence_cursor, occurrences.len() - 1);
        // Up -> back one
        handle_event(&key(KeyCode::Up), &mut app);
        assert_eq!(app.occurrence_cursor, occurrences.len() - 2);
        // Home -> 0
        handle_event(&key(KeyCode::Home), &mut app);
        assert_eq!(app.occurrence_cursor, 0);
        assert_eq!(app.source_scroll, occurrences[0].line);
        // End -> last
        handle_event(&key(KeyCode::End), &mut app);
        assert_eq!(app.occurrence_cursor, occurrences.len() - 1);
        assert_eq!(app.source_scroll, occurrences.last().unwrap().line);
    }

    #[test]
    fn mouse_click_component_works_when_source_focused() {
        let mut app = app_with_source_navigation();
        open_viewer(&mut app);
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        // The module UI occupies the left big pane; the source viewer the first
        // small pane. Publish the pane hit rects the renderer would.
        app.pane_hit_rects = vec![
            (crate::panes::PaneId::BigLeft, Rect::new(0, 0, 40, 40)),
            (crate::panes::PaneId::SmallTop, Rect::new(40, 0, 40, 20)),
        ];
        app.component_rects = vec![(0, Rect::new(0, 0, 16, 2))];
        let state_before = app.patch.as_ref().unwrap().hw_components[0].state.clone();
        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 5, 1),
            &mut app,
        );
        assert_ne!(
            app.patch.as_ref().unwrap().hw_components[0].state,
            state_before,
            "mouse click toggles even when source focused"
        );
        assert_eq!(
            app.viewer_focus(),
            ViewerFocus::Panels,
            "component click hands focus to panels"
        );
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
    }

    #[test]
    fn mouse_click_source_pane_space_focuses_source_without_side_effects() {
        let mut app = app_with_source_navigation();
        app.select_component(String::from("B1.1"));
        open_viewer(&mut app);
        // Start from the module UI pane to prove a bare source click switches it.
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
        app.pane_hit_rects = vec![
            (crate::panes::PaneId::BigLeft, Rect::new(0, 0, 60, 40)),
            (crate::panes::PaneId::SmallTop, Rect::new(60, 0, 40, 20)),
        ];
        app.minimap_rect = None;
        let state_before = app.patch.as_ref().unwrap().hw_components[0].state.clone();
        let scroll_before = app.source_scroll;
        // Click inside the source pane but on no component and no minimap.
        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 80, 10),
            &mut app,
        );
        assert_eq!(
            app.viewer_focus(),
            ViewerFocus::Source,
            "bare source-pane click focuses source"
        );
        assert_eq!(app.layout.focus, crate::panes::PaneId::SmallTop);
        assert_eq!(
            app.selected_component.as_deref(),
            Some("B1.1"),
            "selection kept"
        );
        assert_eq!(
            app.patch.as_ref().unwrap().hw_components[0].state,
            state_before
        );
        assert_eq!(app.source_scroll, scroll_before);
    }

    #[test]
    fn tiled_mouse_click_component_focuses_panels_slot() {
        let mut app = app_with_source_navigation();
        open_viewer(&mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::SmallTop);
        app.pane_hit_rects = vec![
            (crate::panes::PaneId::BigLeft, Rect::new(0, 0, 40, 40)),
            (crate::panes::PaneId::SmallTop, Rect::new(40, 0, 40, 20)),
        ];
        app.component_rects = vec![(0, Rect::new(0, 0, 16, 2))];
        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 5, 1),
            &mut app,
        );
        assert_eq!(
            app.layout.focus,
            crate::panes::PaneId::BigLeft,
            "component click hands focus to the module UI pane"
        );
    }

    #[test]
    fn tiled_mouse_click_source_pane_focuses_source_slot() {
        let mut app = app_with_source_navigation();
        app.select_component(String::from("B1.1"));
        open_viewer(&mut app);
        // Start from the module UI pane to prove a bare source click switches.
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
        app.pane_hit_rects = vec![
            (crate::panes::PaneId::BigLeft, Rect::new(0, 0, 60, 40)),
            (crate::panes::PaneId::SmallTop, Rect::new(60, 0, 40, 20)),
        ];
        app.minimap_rect = None;
        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 80, 10),
            &mut app,
        );
        assert_eq!(
            app.layout.focus,
            crate::panes::PaneId::SmallTop,
            "source-pane click focuses the source pane"
        );
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
    }

    #[test]
    fn tiled_mouse_click_graph_pane_focuses_graph_slot() {
        // Spec "Mouse click sets focus": a click inside the graph pane focuses
        // it.
        let mut app = app_with_source_navigation();
        app.open_view(ViewType::SourceViewer);
        app.open_graph();
        // The graph replaced the module UI in the left big pane; the viewer
        // open above owns focus, so the click must switch it back.
        assert_eq!(app.layout.focus, crate::panes::PaneId::SmallTop);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Graph));
        // Renderer-published hit rects: graph left, viewer right top.
        app.pane_hit_rects = vec![
            (crate::panes::PaneId::BigLeft, Rect::new(0, 0, 40, 40)),
            (crate::panes::PaneId::SmallTop, Rect::new(40, 0, 120, 20)),
        ];
        // Click inside the graph pane (no node): focus moves to it without
        // starting a drag.
        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 5, 5),
            &mut app,
        );
        assert_eq!(
            app.layout.focus,
            crate::panes::PaneId::BigLeft,
            "click inside the graph pane focuses it"
        );
        assert!(app.graph_drag.is_none(), "no node under the click");
    }

    // ---- Task 3.2: selection-into-commit, deselection stability, occurrence bounds ----

    fn idx_for(app: &App, token: &str) -> usize {
        app.patch
            .as_ref()
            .unwrap()
            .hw_components
            .iter()
            .position(|c| c.id == token)
            .unwrap_or_else(|| panic!("no component {token}"))
    }

    #[test]
    fn enter_toggles_and_selects_jumping_to_first_occurrence() {
        let mut app = app_with_source_navigation();
        let token = "B1.1";
        let first = app.patch.as_ref().unwrap().occurrences_for(token)[0].line;
        let idx = idx_for(&app, token);
        app.hovered_component = Some(idx);
        app.source_scroll = 999;
        // Panel focus (viewer closed) -> Enter should toggle + select + jump
        handle_event(&key(KeyCode::Enter), &mut app);
        assert_eq!(app.selected_component, Some(String::from(token)));
        assert_eq!(app.occurrence_cursor, 0);
        assert_eq!(app.source_scroll, first);
        // Toggled state
        assert!(matches!(
            app.patch.as_ref().unwrap().hw_components[idx].state,
            ComponentState::On
        ));
    }

    #[test]
    fn space_toggles_and_selects_jumping_to_first_occurrence() {
        let mut app = app_with_source_navigation();
        let token = "B1.2";
        let first = app.patch.as_ref().unwrap().occurrences_for(token)[0].line;
        let idx = idx_for(&app, token);
        app.hovered_component = Some(idx);
        handle_event(&key(KeyCode::Char(' ')), &mut app);
        assert_eq!(app.selected_component, Some(String::from(token)));
        assert_eq!(app.source_scroll, first);
        assert_eq!(app.occurrence_cursor, 0);
    }

    #[test]
    fn click_toggles_and_selects_jumping_to_first_occurrence() {
        let mut app = app_with_source_navigation();
        let token = "B1.1";
        let first = app.patch.as_ref().unwrap().occurrences_for(token)[0].line;
        let idx = idx_for(&app, token);
        app.component_rects = vec![(idx, Rect::new(10, 10, 16, 2))];
        app.source_scroll = 999;
        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 12, 11),
            &mut app,
        );
        assert_eq!(app.selected_component, Some(String::from(token)));
        assert_eq!(app.source_scroll, first);
        assert_eq!(app.occurrence_cursor, 0);
        assert_eq!(app.hovered_component, Some(idx));
    }

    #[test]
    fn replacement_selection_rejumps_to_new_first_occurrence_via_enter_and_click() {
        let mut app = app_with_source_navigation();
        let b11_first = app.patch.as_ref().unwrap().occurrences_for("B1.1")[0].line;
        let p11_first = app.patch.as_ref().unwrap().occurrences_for("P1.1")[0].line;
        // First selection via Enter on B1.1
        let b_idx = idx_for(&app, "B1.1");
        app.hovered_component = Some(b_idx);
        handle_event(&key(KeyCode::Enter), &mut app);
        assert_eq!(app.source_scroll, b11_first);
        // Replacement via click on P1.1
        let p_idx = idx_for(&app, "P1.1");
        app.component_rects = vec![
            (b_idx, Rect::new(0, 0, 16, 2)),
            (p_idx, Rect::new(20, 0, 16, 2)),
        ];
        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 22, 1),
            &mut app,
        );
        assert_eq!(app.selected_component, Some(String::from("P1.1")));
        assert_eq!(app.source_scroll, p11_first);
        assert_eq!(app.occurrence_cursor, 0);
        // And back to B1.1 via Space
        app.hovered_component = Some(b_idx);
        handle_event(&key(KeyCode::Char(' ')), &mut app);
        assert_eq!(app.selected_component, Some(String::from("B1.1")));
        assert_eq!(app.source_scroll, b11_first);
    }

    #[test]
    fn empty_panel_click_clears_selection_without_moving_scroll() {
        let mut app = app_with_source_navigation();
        app.select_component(String::from("B1.1"));
        let scroll_before = app.source_scroll;
        assert!(app.selected_component.is_some());
        // Rects only cover component 0 at (0,0); click far away is empty panel space
        let idx0 = idx_for(&app, "B1.1");
        app.component_rects = vec![(idx0, Rect::new(0, 0, 16, 2))];
        // Ensure minimap not interfering
        app.minimap_rect = None;
        // Click empty space
        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 100, 50),
            &mut app,
        );
        assert!(app.selected_component.is_none(), "selection cleared");
        assert_eq!(
            app.source_scroll, scroll_before,
            "deselection must not move source_scroll"
        );
        assert_eq!(app.occurrence_cursor, 0);
        // Clicking empty again keeps no-op similarly
        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 99, 49),
            &mut app,
        );
        assert!(app.selected_component.is_none());
        assert_eq!(app.source_scroll, scroll_before);
    }

    #[test]
    fn empty_click_on_minimap_does_not_clear_selection() {
        let mut app = app_with_source_navigation();
        app.select_component(String::from("B1.1"));
        let idx0 = idx_for(&app, "B1.1");
        app.component_rects = vec![(idx0, Rect::new(0, 0, 16, 2))];
        app.minimap_rect = Some(Rect::new(70, 0, 10, 20));
        // Click inside the minimap (empty relative to components); the minimap
        // owns the click, so the selection survives.
        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 75, 5),
            &mut app,
        );
        assert_eq!(app.selected_component, Some(String::from("B1.1")));
    }

    #[test]
    fn occurrence_navigation_no_selection_noop() {
        let mut app = app_with_source_navigation();
        // Ensure no selection, viewer open and source focused
        assert!(app.selected_component.is_none());
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('v')), &mut app);
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        app.source_scroll = 5;
        app.occurrence_cursor = 0;
        handle_event(&key(KeyCode::Up), &mut app);
        assert_eq!(app.source_scroll, 5);
        assert_eq!(app.occurrence_cursor, 0);
        handle_event(&key(KeyCode::Down), &mut app);
        assert_eq!(app.source_scroll, 5);
        handle_event(&key(KeyCode::Home), &mut app);
        assert_eq!(app.source_scroll, 5);
        handle_event(&key(KeyCode::End), &mut app);
        assert_eq!(app.source_scroll, 5);
    }

    #[test]
    fn occurrence_navigation_saturates_at_bounds_via_handler() {
        let mut app = app_with_source_navigation();
        app.select_component(String::from("B1.1"));
        let occurrences = app.patch.as_ref().unwrap().occurrences_for("B1.1").to_vec();
        assert!(occurrences.len() >= 2);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('v')), &mut app);
        // Already at first occurrence after select
        assert_eq!(app.occurrence_cursor, 0);
        assert_eq!(app.source_scroll, occurrences[0].line);
        // Up at first saturates
        handle_event(&key(KeyCode::Up), &mut app);
        assert_eq!(app.occurrence_cursor, 0);
        assert_eq!(app.source_scroll, occurrences[0].line);
        // Down to last saturates
        for _ in 0..occurrences.len() + 5 {
            handle_event(&key(KeyCode::Down), &mut app);
        }
        assert_eq!(app.occurrence_cursor, occurrences.len() - 1);
        assert_eq!(app.source_scroll, occurrences.last().unwrap().line);
        // Down while at last stays
        handle_event(&key(KeyCode::Down), &mut app);
        assert_eq!(app.occurrence_cursor, occurrences.len() - 1);
        // Home -> first, End -> last
        handle_event(&key(KeyCode::Home), &mut app);
        assert_eq!(app.occurrence_cursor, 0);
        handle_event(&key(KeyCode::End), &mut app);
        assert_eq!(app.occurrence_cursor, occurrences.len() - 1);
    }

    #[test]
    fn j_k_scroll_remains_when_viewer_open() {
        let mut app = app_with_source_navigation();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('v')), &mut app);
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        assert_eq!(app.source_scroll, 0);
        handle_event(&key(KeyCode::Char('j')), &mut app);
        assert_eq!(app.source_scroll, 1);
        handle_event(&key(KeyCode::Char('k')), &mut app);
        assert_eq!(app.source_scroll, 0);
        // j/k saturate at 0
        handle_event(&key(KeyCode::Char('k')), &mut app);
        assert_eq!(app.source_scroll, 0);
    }

    #[test]
    fn esc_clears_prefix_when_no_view_is_focused() {
        let mut app = App::new();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(app.prefix.is_some());
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.prefix.is_none());
        // When the source viewer is focused, `g` is live too and arms the prefix.
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('v')), &mut app);
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(app.prefix.is_some(), "g arms even when source focused");
        handle_event(&key(KeyCode::Esc), &mut app);
        // Esc clears the prefix first; the viewer stays open.
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        assert!(app.prefix.is_none());
        // With the module UI pane focused, `g` arms again and Esc clears it.
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
        handle_event(&key(KeyCode::Char('g')), &mut app);
        assert!(app.prefix.is_some());
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        assert!(app.prefix.is_none());
        // Back to the viewer pane: Esc closes the focused view.
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(app.layout.focus, crate::panes::PaneId::SmallTop);
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.pane_holding(ViewType::SourceViewer).is_none());
    }

    #[test]
    fn graph_window_frame_press_selects_circuit() {
        use crate::gui::WindowFrame;
        let mut app = app_with_graph_window();
        let node_id = app.graph.as_ref().unwrap().nodes[0].id.clone();
        let (x, y) = app.graph_positions[0];
        // Window-frame pointers are in window space; the shared camera is
        // pane-relative, so the handler maps them through the pane origin.
        let (ox, oy) = graph_pane_origin(&app);
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((x + 5.0 + ox, y + 5.0 + oy)),
                primary_pressed: true,
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.selected_circuit(), Some(&node_id));
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        assert!(
            app.layout.small_top.view == Some(ViewType::SourceViewer),
            "window press opens the source viewer pane"
        );
    }

    #[test]
    fn graph_window_minimap_click_pans_camera_to_clicked_world_point() {
        use crate::gui::WindowFrame;
        // Build the published minimap geometry exactly as `minimap_layout`
        // does: panel = (px, py, mw, mh), inner = (px+4, py+4, mw-8, mh-8),
        // sx = inner_w / bw, sy = inner_h / bh, and world = bx + (rel-ix)/sx.
        let mut app = app_with_graph_window();
        let (px, py, mw, mh) = (10.0f32, 100.0f32, 180.0f32, 120.0f32);
        let (bx, by, bw, bh) = (0.0f32, 0.0f32, 1000.0f32, 500.0f32);
        let (ix, iy) = (px + 4.0, py + 4.0);
        let (sx, sy) = ((mw - 8.0) / bw, (mh - 8.0) / bh);
        app.graph_minimap_panel_egui = Some(egui::Rect::from_min_size(
            egui::pos2(px, py),
            egui::vec2(mw, mh),
        ));
        app.graph_minimap_transform = Some((bx, by, bw, bh, ix, iy, sx, sy));
        // Canvas (used for centering) and identity camera.
        app.graph_canvas_px = Some((190.0, 400.0));
        app.graph_camera = Some(crate::graph_render::GraphCamera::new());

        // Click the minimap at the world point (500, 250), forward-mapped to
        // canvas space, then shifted into window space by the pane origin.
        let (ox, oy) = graph_pane_origin(&app);
        let click_x = ix + 500.0 * sx + ox;
        let click_y = iy + 250.0 * sy + oy;
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((click_x, click_y)),
                primary_pressed: true,
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        // The press only anchors the marquee; a click is a zero-extent drag, so
        // the pan lands on the release.
        assert!(app.minimap_drag.is_some(), "the press anchors the marquee");
        assert_eq!(
            app.graph_camera.map(|c| (c.zoom, c.pan)),
            Some((
                crate::graph_render::GraphCamera::new().zoom,
                crate::graph_render::GraphCamera::new().pan
            )),
            "nothing pans before the release"
        );
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((click_x, click_y)),
                primary_released: true,
                ..Default::default()
            },
            &mut app,
        );
        assert!(app.minimap_drag.is_none(), "the release ends the gesture");

        // The camera centers that world point in the published canvas:
        // pan = world * zoom - canvas/2 (zoom 1 here).
        let camera = app.graph_camera.expect("camera stays seeded");
        assert!(
            (camera.pan.0 - (500.0 - 190.0 / 2.0)).abs() < 0.5,
            "pan.x: {}",
            camera.pan.0
        );
        assert!(
            (camera.pan.1 - (250.0 - 400.0 / 2.0)).abs() < 0.5,
            "pan.y: {}",
            camera.pan.1
        );
        assert!(
            app.status_message
                .starts_with("Minimap click: pan to (500, 250)"),
            "status: {}",
            app.status_message
        );
        // A minimap click must not start a node drag or change the selection.
        assert!(app.graph_drag.is_none());
        assert!(app.selected_circuit().is_none());
    }

    #[test]
    fn graph_window_right_drag_zooms_to_the_rectangle() {
        use crate::gui::WindowFrame;
        // graph-rect-zoom-and-ctrl-pan: the right button draws a rectangle and
        // the release frames the world under it. The graph pane sits at a
        // non-zero origin so a missing pane-origin subtraction cannot pass.
        let mut app = app_with_graph_window();
        app.graph_canvas_px = Some((800.0, 600.0));
        let pane = app
            .pane_holding(ViewType::Graph)
            .expect("the open graph owns a pane");
        app.pane_hit_rects = vec![(pane, crate::app::Rect::new(120, 60, 800, 600))];
        let (ox, oy) = graph_pane_origin(&app);
        assert_eq!(
            (ox, oy),
            (120.0, 60.0),
            "fixture guard: pane origin is offset"
        );
        let start = (300.0f32, 240.0f32);
        let end = (760.0f32, 540.0f32);
        let camera_before = app.graph_camera.expect("camera seeded");

        app.pointer_mods = crate::app::PointerMods {
            secondary_pressed: true,
            secondary_down: true,
            ..Default::default()
        };
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some(start),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(
            app.graph_zoom_rect,
            Some((start.0, start.1, start.0, start.1)),
            "the press anchors the rectangle"
        );
        assert_eq!(
            app.graph_camera,
            Some(camera_before),
            "the camera cannot jump on the press frame"
        );

        app.pointer_mods = crate::app::PointerMods {
            secondary_down: true,
            ..Default::default()
        };
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some(end),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(
            app.graph_zoom_rect,
            Some((start.0, start.1, end.0, end.1)),
            "the drag tracks the far corner"
        );

        app.pointer_mods = crate::app::PointerMods {
            secondary_released: true,
            ..Default::default()
        };
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some(end),
                ..Default::default()
            },
            &mut app,
        );
        assert!(app.graph_zoom_rect.is_none(), "the release clears the rect");
        let a = camera_before.pixel_to_world(start.0 - ox, start.1 - oy);
        let b = camera_before.pixel_to_world(end.0 - ox, end.1 - oy);
        let expected = crate::graph_render::GraphCamera::fit_to_world_with_nodes(
            crate::graph_render::WorldBounds {
                min_x: a.0.min(b.0),
                min_y: a.1.min(b.1),
                max_x: a.0.max(b.0),
                max_y: a.1.max(b.1),
            },
            app.graph_fit_node_world(),
            (800.0, 600.0),
            0.0,
        );
        assert_eq!(
            app.graph_camera,
            Some(expected),
            "the release frames the world rect under the pane-relative rectangle"
        );
        assert_eq!(
            app.graph_zoom_preset,
            App::GRAPH_ZOOM_FIT_INDEX as u8,
            "the fitted-zoom preset latches so +/- steps from this frame"
        );
        assert!(
            app.status_message.starts_with("Zoom rectangle:"),
            "status: {}",
            app.status_message
        );
    }

    #[test]
    fn graph_window_right_press_on_the_minimap_starts_no_rectangle() {
        use crate::gui::WindowFrame;
        let mut app = app_with_graph_window();
        publish_test_minimap(&mut app);
        let (ox, oy) = graph_pane_origin(&app);
        let (px, py, mw, mh) = (10.0f32, 100.0f32, 180.0f32, 120.0f32);
        app.pointer_mods = crate::app::PointerMods {
            secondary_pressed: true,
            secondary_down: true,
            ..Default::default()
        };
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((px + mw / 2.0 + ox, py + mh / 2.0 + oy)),
                ..Default::default()
            },
            &mut app,
        );
        assert!(
            app.graph_zoom_rect.is_none(),
            "the minimap panel owns its corner: no canvas rectangle starts there"
        );
    }

    #[test]
    fn graph_window_ctrl_primary_drag_pans_without_selecting_or_grabbing() {
        use crate::gui::WindowFrame;
        // graph-rect-zoom-and-ctrl-pan: Ctrl+primary is the mouse pan. The
        // pan_delta reaches the camera, and the same press must not select the
        // node under it or start a node drag.
        let mut app = app_with_graph_window();
        let node_id = app.graph.as_ref().unwrap().nodes[0].id.clone();
        let (x, y) = app.graph_positions[0];
        let (ox, oy) = graph_pane_origin(&app);
        let before = app.graph_camera.expect("camera seeded");
        app.pointer_mods = crate::app::PointerMods {
            ctrl: true,
            ..Default::default()
        };
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((x + ox, y + oy)),
                primary_pressed: true,
                primary_down: true,
                pan_delta: (6.0, -4.0),
                ..Default::default()
            },
            &mut app,
        );
        let after = app.graph_camera.expect("camera stays seeded");
        assert_eq!(
            after.pan,
            (before.pan.0 + 6.0, before.pan.1 - 4.0),
            "the ctrl drag pans by the frame delta"
        );
        assert!(
            app.graph_drag.is_none(),
            "a ctrl+primary press grabs no node"
        );
        assert_ne!(
            app.selected_circuit(),
            Some(&node_id),
            "a ctrl+primary press selects nothing"
        );
    }

    #[test]
    fn graph_window_click_outside_minimap_falls_through_to_node_hit() {
        use crate::gui::WindowFrame;
        // A press outside the published minimap panel must reach node
        // hit-testing: the minimap branch returns early only on a real hit.
        let mut app = app_with_graph_window();
        let (px, py, mw, mh) = (10.0f32, 100.0f32, 180.0f32, 120.0f32);
        app.graph_minimap_panel_egui = Some(egui::Rect::from_min_size(
            egui::pos2(px, py),
            egui::vec2(mw, mh),
        ));
        app.graph_minimap_transform = Some((0.0, 0.0, 1000.0, 500.0, 14.0, 104.0, 0.172, 0.224));
        let node_id = app.graph.as_ref().unwrap().nodes[0].id.clone();
        let (x, y) = app.graph_positions[0];
        let (ox, oy) = graph_pane_origin(&app);
        // Node 0 sits near the world origin, far above the bottom-left panel.
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((x + 5.0 + ox, y + 5.0 + oy)),
                primary_pressed: true,
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.selected_circuit(), Some(&node_id));
        assert!(
            app.graph_drag.is_some(),
            "outside the minimap a node drag starts"
        );
    }

    /// Publish the minimap geometry and world mapping `minimap_layout` would,
    /// for a canvas whose panel sits at `(10, 100, 180, 120)`: the click and
    /// region-zoom paths read nothing else.
    fn publish_test_minimap(app: &mut App) {
        let (px, py, mw, mh) = (10.0f32, 100.0f32, 180.0f32, 120.0f32);
        let (bx, by, bw, bh) = (0.0f32, 0.0f32, 1000.0f32, 500.0f32);
        let (ix, iy) = (px + 4.0, py + 4.0);
        let (sx, sy) = ((mw - 8.0) / bw, (mh - 8.0) / bh);
        app.graph_minimap_panel_egui = Some(egui::Rect::from_min_size(
            egui::pos2(px, py),
            egui::vec2(mw, mh),
        ));
        app.graph_minimap_transform = Some((bx, by, bw, bh, ix, iy, sx, sy));
        app.graph_canvas_px = Some((190.0, 400.0));
        app.graph_camera = Some(crate::graph_render::GraphCamera::new());
    }

    #[test]
    fn graph_window_minimap_drag_zooms_to_the_region() {
        use crate::gui::WindowFrame;
        // Press inside the minimap and drag: nothing moves on the press frame,
        // the marquee tracks the pointer, and the release fits the camera to the
        // world rect under it.
        let mut app = app_with_graph_window();
        publish_test_minimap(&mut app);
        let (_, _, _, _, ix, iy, sx, sy) = app.graph_minimap_transform.unwrap();
        let (ox, oy) = graph_pane_origin(&app);
        let start_world = (200.0f32, 100.0f32);
        let end_world = (600.0f32, 400.0f32);
        let press = (ix + start_world.0 * sx + ox, iy + start_world.1 * sy + oy);
        let end = (ix + end_world.0 * sx + ox, iy + end_world.1 * sy + oy);

        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some(press),
                primary_pressed: true,
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        assert!(
            app.minimap_drag.is_some(),
            "the press anchors a marquee instead of panning"
        );
        assert_eq!(
            app.graph_camera.map(|c| (c.zoom, c.pan)),
            Some((
                crate::graph_render::GraphCamera::new().zoom,
                crate::graph_render::GraphCamera::new().pan
            )),
            "the camera cannot jump on the press frame"
        );
        assert!(
            app.graph_drag.is_none() && app.selected_circuit().is_none(),
            "a minimap press grabs no node"
        );

        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some(end),
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        let marquee = app.minimap_drag.expect("the marquee stays live while held");
        assert!((marquee.2 - end.0).abs() < 0.5 && (marquee.3 - end.1).abs() < 0.5);
        assert_eq!(marquee.0, press.0, "the anchor stays put");

        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some(end),
                primary_released: true,
                ..Default::default()
            },
            &mut app,
        );
        assert!(app.minimap_drag.is_none(), "the release clears the marquee");

        let expected = crate::graph_render::GraphCamera::fit_to_world_with_nodes(
            crate::graph_render::WorldBounds {
                min_x: start_world.0,
                min_y: start_world.1,
                max_x: end_world.0,
                max_y: end_world.1,
            },
            app.graph_fit_node_world(),
            (190.0, 400.0),
            0.0,
        );
        let camera = app.graph_camera.expect("the release fits the camera");
        assert!(
            (camera.zoom - expected.zoom).abs() < 1e-2,
            "zoom {} vs {}",
            camera.zoom,
            expected.zoom
        );
        assert!(
            (camera.pan.0 - expected.pan.0).abs() < 0.5
                && (camera.pan.1 - expected.pan.1).abs() < 0.5,
            "pan {:?} vs {:?}",
            camera.pan,
            expected.pan
        );
        assert_eq!(
            app.graph_zoom_preset,
            App::GRAPH_ZOOM_FIT_INDEX as u8,
            "a region fit latches the zoom preset like a refit"
        );
        assert!(
            app.status_message.starts_with("Minimap zoom: world"),
            "status: {}",
            app.status_message
        );
    }

    #[test]
    fn graph_window_minimap_sub_threshold_drag_still_pans() {
        use crate::gui::WindowFrame;
        // A marquee shorter than the region-zoom threshold on either axis is a
        // click, not a zoom: the camera pans to the anchor's world point, the
        // behaviour the gesture had before dragging existed.
        let mut app = app_with_graph_window();
        publish_test_minimap(&mut app);
        let (ox, oy) = graph_pane_origin(&app);
        let at = (100.0f32, 150.0f32); // canvas point inside the panel
        let press = (at.0 + ox, at.1 + oy);

        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some(press),
                primary_pressed: true,
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        // A 2 px drag stays under MINIMAP_DRAG_MIN_PX on both axes.
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((press.0 + 2.0, press.1 + 2.0)),
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((press.0 + 2.0, press.1 + 2.0)),
                primary_released: true,
                ..Default::default()
            },
            &mut app,
        );

        let transform = app.graph_minimap_transform.unwrap();
        let world = crate::gui::minimap_world_point(transform, (at.0, at.1));
        let camera = app.graph_camera.expect("camera stays seeded");
        assert!(
            (camera.pan.0 - (world.0 - 190.0 / 2.0)).abs() < 0.5
                && (camera.pan.1 - (world.1 - 400.0 / 2.0)).abs() < 0.5,
            "pan {:?} centers {:?}",
            camera.pan,
            world
        );
        assert!(
            app.status_message.starts_with("Minimap click: pan to"),
            "status: {}",
            app.status_message
        );
        assert!(app.minimap_drag.is_none());
    }

    #[test]
    fn graph_window_minimap_drag_clamps_to_the_panel() {
        use crate::gui::WindowFrame;
        // A drag that leaves the map clamps to the map area, so the marquee never
        // names world the panel does not show.
        let mut app = app_with_graph_window();
        publish_test_minimap(&mut app);
        let (ox, oy) = graph_pane_origin(&app);
        let press = (40.0 + ox, 150.0 + oy);
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some(press),
                primary_pressed: true,
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((5000.0, 5000.0)),
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        let (_, _, cx, cy) = app.minimap_drag.expect("marquee live");
        // Inner rect in window space: panel (10, 100, 180, 120) shifted by the
        // pane origin and inset by 4 → max corner (186, 216) canvas + origin.
        assert!((cx - (186.0 + ox)).abs() < 0.5, "cx: {cx}");
        assert!((cy - (216.0 + oy)).abs() < 0.5, "cy: {cy}");
    }

    #[test]
    fn graph_window_release_without_a_minimap_drag_is_a_no_op() {
        use crate::gui::WindowFrame;
        // The release path runs on every frame; without a marquee it must leave
        // the camera alone and fall through to the node release.
        let mut app = app_with_graph_window();
        publish_test_minimap(&mut app);
        let before = app.graph_camera.map(|c| (c.zoom, c.pan));
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((100.0, 150.0)),
                primary_released: true,
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.graph_camera.map(|c| (c.zoom, c.pan)), before);
        assert!(app.minimap_drag.is_none());
        assert!(!app.status_message.starts_with("Minimap"));
    }

    #[test]
    fn graph_esc_and_close_clear_the_minimap_drag() {
        // Esc drops the marquee and keeps the graph open; the next Esc closes it
        // as before. Closing the graph drops any marquee too.
        let mut app = app_with_graph();
        assert_eq!(app.focused_view(), Some(ViewType::Graph));
        app.minimap_drag = Some((10.0, 10.0, 40.0, 40.0));
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.minimap_drag.is_none(), "Esc cancels the marquee");
        assert!(
            app.pane_holding(ViewType::Graph).is_some(),
            "the pane stays open"
        );
        assert_eq!(app.status_message, "Minimap zoom cancelled");
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(app.pane_holding(ViewType::Graph).is_none());

        app.minimap_drag = Some((10.0, 10.0, 40.0, 40.0));
        app.close_graph();
        assert!(app.minimap_drag.is_none(), "closing the graph drops it");
    }

    #[test]
    fn graph_window_frame_marquee_selects_primary_and_opens_viewer() {
        use crate::gui::{MarqueeSelection, WindowFrame};
        let mut app = app_with_graph_window();
        let nodes = &app.graph.as_ref().unwrap().nodes;
        assert!(nodes.len() >= 2, "fixture needs two nodes for a marquee");
        let primary = nodes[1].id.clone();
        handle_graph_window_frame(
            &WindowFrame {
                marquee: Some(MarqueeSelection {
                    rect: (0.0, 0.0, 400.0, 200.0),
                    nodes: vec![1, 0],
                }),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.selected_circuit(), Some(&primary));
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        assert!(
            app.layout.small_top.view == Some(ViewType::SourceViewer),
            "marquee commit opens the source viewer pane"
        );
    }

    #[test]
    fn graph_window_frame_marquee_repeat_is_idempotent() {
        use crate::gui::{MarqueeSelection, WindowFrame};
        let mut app = app_with_graph_window();
        let frame = WindowFrame {
            marquee: Some(MarqueeSelection {
                rect: (0.0, 0.0, 400.0, 200.0),
                nodes: vec![1, 0],
            }),
            ..Default::default()
        };
        handle_graph_window_frame(&frame, &mut app);
        // A held drag must not churn viewer state: perturb the committed
        // scroll/cursor, then repeat the identical frame.
        app.source_scroll = 9999;
        app.occurrence_cursor = 7;
        let selected = app.selected_circuit().cloned();
        handle_graph_window_frame(&frame, &mut app);
        assert_eq!(app.selected_circuit(), selected.as_ref());
        assert_eq!(app.source_scroll, 9999);
        assert_eq!(app.occurrence_cursor, 7);
    }

    #[test]
    fn graph_window_frame_empty_marquee_leaves_selection() {
        use crate::gui::{MarqueeSelection, WindowFrame};
        let mut app = app_with_graph_window();
        assert_eq!(app.selected_circuit(), None);
        handle_graph_window_frame(
            &WindowFrame {
                marquee: Some(MarqueeSelection {
                    rect: (0.0, 0.0, 400.0, 200.0),
                    nodes: Vec::new(),
                }),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.selected_circuit(), None);
        assert_eq!(app.selected_circuit(), None);
    }

    /// graph-view-aspect-and-zoom 2.0: the whole committed marquee set reaches
    /// `App` as model ids in scene order, while the primary still names
    /// `selected_circuit`.
    #[test]
    fn graph_window_frame_publishes_the_whole_committed_selection() {
        use crate::gui::{MarqueeSelection, WindowFrame};
        let mut app = app_with_graph_window();
        // The fixture's repeated buttons collapse into one group body by default;
        // grouping off makes scene index and node index agree, so the assertion
        // can name the three nodes outright. The group body itself is covered by
        // `graph_window_frame_selection_expands_a_collapsed_group`.
        app.toggle_graph_grouping();
        let nodes = &app.graph.as_ref().unwrap().nodes;
        assert!(nodes.len() >= 3, "fixture needs three nodes for a marquee");
        let expected: Vec<NodeId> = nodes.iter().take(3).map(|n| n.id.clone()).collect();
        handle_graph_window_frame(
            &WindowFrame {
                marquee: Some(MarqueeSelection {
                    rect: (0.0, 0.0, 400.0, 200.0),
                    nodes: vec![0, 1, 2],
                }),
                selection: vec![0, 1, 2],
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(
            app.graph_selection(),
            expected.as_slice(),
            "all three enclosed nodes reach the app, in scene order"
        );

        // A fresh press that is not a marquee clears the frame's retained set;
        // the app-side selection follows it rather than going stale.
        handle_graph_window_frame(
            &WindowFrame {
                primary_pressed: true,
                ..Default::default()
            },
            &mut app,
        );
        assert!(
            app.graph_selection().is_empty(),
            "a plain press clears the committed selection"
        );
    }

    /// graph-view-aspect-and-zoom 2.0: a marquee over a collapsed group body
    /// stands for every member it hides, not only the primary. Framing "the
    /// selection" must cover the hidden nodes.
    #[test]
    fn graph_window_frame_selection_expands_a_collapsed_group() {
        use crate::gui::{MarqueeSelection, WindowFrame};
        let mut app = app_with_grouped_graph_window();
        let (scene_index, members) = {
            let view = app.grouped_view().expect("a grouped view");
            let index = view
                .nodes
                .iter()
                .position(|entry| *entry == ViewNode::Group(0))
                .expect("the fixture draws a collapsed group body");
            (index, view.groups[0].members.clone())
        };
        assert!(members.len() > 1, "the fixture's group hides several nodes");
        let expected: Vec<NodeId> = members
            .iter()
            .map(|&member| app.graph.as_ref().unwrap().nodes[member].id.clone())
            .collect();
        handle_graph_window_frame(
            &WindowFrame {
                marquee: Some(MarqueeSelection {
                    rect: (0.0, 0.0, 400.0, 200.0),
                    nodes: vec![scene_index],
                }),
                selection: vec![scene_index],
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(
            app.graph_selection(),
            expected.as_slice(),
            "a group body contributes all its members"
        );
        assert_eq!(
            app.selected_circuit(),
            Some(&expected[0]),
            "the primary stays the group's first member"
        );
    }

    /// graph-view-aspect-and-zoom 2.0: the committed selection is graph-surface
    /// presentation state, so it goes with the surface and with a patch load —
    /// the same events that drop it window-locally.
    #[test]
    fn graph_selection_clears_on_graph_close_and_patch_load() {
        let mut app = app_with_graph_window();
        let id = app.graph.as_ref().unwrap().nodes[0].id.clone();
        app.set_graph_selection(vec![id.clone()]);
        app.close_graph();
        assert!(
            app.graph_selection().is_empty(),
            "closing the graph drops the committed selection"
        );

        app.open_graph();
        app.graph_camera = Some(crate::graph_render::GraphCamera::new());
        app.set_graph_selection(vec![id]);
        let patch = Patch::from_ini_file(std::path::Path::new("fixtures/own_buttons.ini")).unwrap();
        assert!(app.load_patch(patch));
        assert!(
            app.graph_selection().is_empty(),
            "a patch load drops the previous patch's selection"
        );
    }

    /// graph-view-aspect-and-zoom 2.0: ids (not scene indices) are stored, so a
    /// rebuild that keeps a node keeps its selection, and only ids the rebuilt
    /// graph no longer holds disappear.
    #[test]
    fn graph_selection_survives_a_rebuild_and_drops_removed_ids() {
        let mut app = app_with_graph_window();
        let kept = app.graph.as_ref().unwrap().nodes[0].id.clone();
        let gone = NodeId::circuit("not_a_circuit", 7);
        app.set_graph_selection(vec![kept.clone(), gone]);
        app.rebuild_graph();
        assert_eq!(
            app.graph_selection(),
            &[kept],
            "the surviving node's id is kept, the removed one dropped"
        );
    }

    // ── 5.1 regression anchoring inside handler.rs (fixtures/source_navigation.ini) ──
    // Each test below drives real flows end-to-end through handle_event/handle_mouse_event + render
    // so they break if geometry, prefix, or viewer routing drifts. The dedicated
    // src/regression.rs holds the full suite; these smoke tests anchor the
    // same coverage directly in handler.rs per task 5.1 scope requirement.
    #[test]
    fn regression_handler_e2e_initial_bof_and_selected_open() {
        let mut app = app_with_source_navigation();
        app.source_scroll = 77;
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('v')), &mut app);
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        assert_eq!(app.source_scroll, 0, "BOF when no selection");
        // selected-open jumps to first occurrence
        let mut app2 = app_with_source_navigation();
        let first = app2.patch.as_ref().unwrap().occurrences_for("B1.1")[0].line;
        app2.select_component(String::from("B1.1"));
        app2.source_scroll = 999;
        if let Some(id) = app2.pane_holding(ViewType::SourceViewer) {
            app2.layout.pane_mut(id).view = None;
        }
        handle_event(&key(KeyCode::Char('g')), &mut app2);
        handle_event(&key(KeyCode::Char('v')), &mut app2);
        assert_eq!(app2.source_scroll, first);
        assert_eq!(app2.occurrence_cursor, 0);
    }

    #[test]
    fn regression_handler_e2e_t_and_tab_and_picker_and_isolation() {
        let mut app = app_with_source_navigation();
        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('v')), &mut app);
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        // t preserves usable content: toggles but stays in bounds
        let scroll_before = app.source_scroll;
        handle_event(&key(KeyCode::Char('t')), &mut app);
        assert_eq!(app.source_view_mode, crate::app::SourceViewMode::Prettified);
        assert_eq!(app.source_scroll, scroll_before);
        handle_event(&key(KeyCode::Char('t')), &mut app);
        assert_eq!(app.source_view_mode, crate::app::SourceViewMode::Raw);
        // Tab round-trip Source->Panels->Source
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(app.viewer_focus(), ViewerFocus::Panels);
        handle_event(&key(KeyCode::Tab), &mut app);
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        // picker precedence: l opens picker even when source focused
        handle_event(&key(KeyCode::Char('l')), &mut app);
        assert!(app.showing_picker, "picker overlays viewer");
        // while picker open, t is inert
        let mode_before = app.source_view_mode.clone();
        handle_event(&key(KeyCode::Char('t')), &mut app);
        assert_eq!(app.source_view_mode, mode_before);
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(!app.showing_picker);
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        // live interaction: panel keys work even when Source focused
        if app.viewer_focus() != ViewerFocus::Source {
            handle_event(&key(KeyCode::Tab), &mut app);
        }
        let scale_before = app.scale_factor;
        handle_event(&key(KeyCode::Char('+')), &mut app);
        assert_ne!(
            app.scale_factor, scale_before,
            "scale live when Source focused"
        );
        handle_event(&key(KeyCode::Char('1')), &mut app);
        assert_eq!(
            app.active_shift,
            Some(ShiftGroup::Group1),
            "shift live when Source focused"
        );
    }

    // ── Task 2.1: global processing pause (`p`) ──

    #[test]
    fn p_toggles_processing_pause_with_status() {
        let mut app = app_with_fixture();
        // `p` on the Physical pane opens the performance view (change
        // `performance-view`), so pause via `p` from the viewer pane.
        handle_event(&key(KeyCode::Tab), &mut app); // -> viewer pane
        handle_event(&key(KeyCode::Char('p')), &mut app);
        assert!(app.processing_paused);
        assert_eq!(app.status_message, "Processing paused (p to resume)");
        handle_event(&key(KeyCode::Char('p')), &mut app);
        assert!(!app.processing_paused);
        assert_eq!(app.status_message, "Processing enabled (p to pause)");
    }

    #[test]
    fn p_toggles_pin_on_graph_surface() {
        let mut app = app_with_fixture();
        app.open_graph();
        let node_count = app.graph.as_ref().unwrap().nodes.len();
        assert!(node_count >= 2, "fixture needs a non-tip node to toggle");
        let idx = 1; // non-tip node: the tip is pinned by default
        app.hovered_graph_node = Some(idx);
        let node = app.graph.as_ref().unwrap().nodes[idx].clone();
        assert!(
            !app.pinned.contains(&node.id),
            "non-tip node starts unpinned"
        );
        handle_event(&key(KeyCode::Char('p')), &mut app);
        assert!(app.pinned.contains(&node.id), "p pins the hovered node");
        assert!(
            app.pane_holding(ViewType::Graph).is_some(),
            "p must not close the graph"
        );
        assert!(
            !app.processing_paused,
            "p no longer toggles pause on the graph surface"
        );
        assert_eq!(
            app.status_message,
            format!("Pinned: {} {}", node.circuit, node.instance_index)
        );
        handle_event(&key(KeyCode::Char('p')), &mut app);
        assert!(!app.pinned.contains(&node.id), "second p unpins");
        assert_eq!(
            app.status_message,
            format!("Unpinned: {} {}", node.circuit, node.instance_index)
        );
    }

    #[test]
    fn p_noop_while_picker_open() {
        let mut app = picker_app_at("fixtures/picker_test");
        handle_event(&key(KeyCode::Char('p')), &mut app);
        assert!(!app.processing_paused, "picker swallows p");
    }

    #[test]
    fn enter_and_space_do_not_mutate_while_paused() {
        let mut app = app_with_fixture();
        app.hovered_component = Some(0);
        // Focus off the Physical pane: `p` there opens the performance
        // view instead of pausing (change `performance-view`).
        handle_event(&key(KeyCode::Tab), &mut app); // -> viewer pane
        handle_event(&key(KeyCode::Char('p')), &mut app);
        let state_before = app.patch.as_ref().unwrap().hw_components[0].state.clone();
        handle_event(&key(KeyCode::Enter), &mut app);
        assert_eq!(
            app.patch.as_ref().unwrap().hw_components[0].state,
            state_before,
            "Enter must not toggle while paused"
        );
        handle_event(&key(KeyCode::Char(' ')), &mut app);
        assert_eq!(
            app.patch.as_ref().unwrap().hw_components[0].state,
            state_before,
            "Space must not toggle while paused"
        );
        // Selection still works while paused.
        assert_eq!(app.selected_component.as_deref(), Some("B1.1"));
    }

    #[test]
    fn mouse_click_toggle_blocked_while_paused() {
        let mut app = app_with_fixture();
        // Focus off the Physical pane: `p` there opens the performance
        // view instead of pausing (change `performance-view`). The mouse
        // toggle path is focus-independent, so the rest is unchanged.
        handle_event(&key(KeyCode::Tab), &mut app); // -> viewer pane
        handle_event(&key(KeyCode::Char('p')), &mut app);
        let state_before = app.patch.as_ref().unwrap().hw_components[0].state.clone();
        handle_mouse_event(
            mouse(MouseEventKind::Down(MouseButton::Left), 5, 1),
            &mut app,
        );
        assert_eq!(
            app.patch.as_ref().unwrap().hw_components[0].state,
            state_before,
            "mouse toggle blocked while paused"
        );
        // Hover and selection keep working.
        assert_eq!(app.hovered_component, Some(0));
        assert_eq!(app.selected_component.as_deref(), Some("B1.1"));
    }

    #[test]
    fn scroll_adjustment_blocked_while_paused() {
        let content = "[pot]\n    pot = P1.1\n    output = _X\n";
        let patch = Patch::from_ini_str(content, String::from("t")).unwrap();
        let mut app = App::new();
        app.patch = Some(patch);
        app.component_rects = vec![(0, Rect::new(0, 0, 16, 2))];
        // Focus off the Physical pane: `p` there opens the performance
        // view instead of pausing (change `performance-view`).
        handle_event(&key(KeyCode::Tab), &mut app); // -> viewer pane
        handle_event(&key(KeyCode::Char('p')), &mut app);
        handle_mouse_event(mouse(MouseEventKind::ScrollUp, 5, 1), &mut app);
        match app.patch.as_ref().unwrap().hw_components[0].state {
            ComponentState::Value(v) => assert!(v.abs() < 1e-6, "scroll blocked while paused"),
            _ => panic!("expected Value state"),
        }
        handle_mouse_event(mouse(MouseEventKind::ScrollDown, 5, 1), &mut app);
        match app.patch.as_ref().unwrap().hw_components[0].state {
            ComponentState::Value(v) => assert!(v.abs() < 1e-6, "scroll blocked while paused"),
            _ => panic!("expected Value state"),
        }
    }

    #[test]
    fn p_toggles_pause_while_viewer_open_source_focused() {
        let mut app = app_with_source_navigation();
        open_viewer(&mut app);
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        handle_event(&key(KeyCode::Char('p')), &mut app);
        assert!(app.processing_paused, "p live in the source pane");
        assert_eq!(app.status_message, "Processing paused (p to resume)");
    }

    // ── performance-view tasks 1.1 + 1.4 ──

    #[test]
    fn a_cycles_label_presentation_on_the_physical_pane_only() {
        // module-ui-labels D6/spec "Label presentation key on the module UI":
        // while the module UI pane holds focus, `a` cycles off -> auto -> on and
        // reports the mode; every other pane keeps its own `a` meaning.
        let mut app = app_with_fixture();
        assert!(
            app.view_focused(ViewType::Physical),
            "startup focus is the module UI"
        );
        assert_eq!(
            app.label_presentation,
            crate::config::LabelPresentation::Auto,
            "the default presentation is auto"
        );

        handle_event(&key(KeyCode::Char('a')), &mut app);
        assert_eq!(app.label_presentation, crate::config::LabelPresentation::On);
        assert_eq!(app.status_message, "Labels: on");
        handle_event(&key(KeyCode::Char('a')), &mut app);
        assert_eq!(
            app.label_presentation,
            crate::config::LabelPresentation::Off
        );
        assert_eq!(app.status_message, "Labels: off");
        handle_event(&key(KeyCode::Char('a')), &mut app);
        assert_eq!(
            app.label_presentation,
            crate::config::LabelPresentation::Auto,
            "the cycle wraps off -> auto"
        );
        assert_eq!(app.status_message, "Labels: auto");

        // Off the module UI the key is inert (the viewer keeps its own arms).
        handle_event(&key(KeyCode::Tab), &mut app);
        assert!(!app.view_focused(ViewType::Physical));
        let before = app.label_presentation;
        handle_event(&key(KeyCode::Char('a')), &mut app);
        assert_eq!(
            app.label_presentation, before,
            "`a` is inert outside the module UI pane"
        );
    }

    #[test]
    fn p_opens_performance_view_on_physical_pane_only_and_esc_exits() {
        let mut app = app_with_fixture();
        // Startup focus is the Physical pane (BigLeft).
        assert!(app.view_focused(ViewType::Physical));
        assert!(!app.showing_performance);
        handle_event(&key(KeyCode::Char('p')), &mut app);
        assert!(
            app.showing_performance,
            "p opens the performance view on the Physical pane"
        );
        assert!(
            !app.processing_paused,
            "p must not pause on the Physical pane"
        );
        assert_eq!(app.status_message, "Performance view \u{2014} Esc to exit");
        // Esc leaves the view; the pane stays open.
        handle_event(&key(KeyCode::Esc), &mut app);
        assert!(!app.showing_performance);
        assert_eq!(app.status_message, "Performance view closed");
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        // `p` on any other pane keeps its exact meaning: pause on the viewer.
        handle_event(&key(KeyCode::Tab), &mut app); // -> viewer pane
        handle_event(&key(KeyCode::Char('p')), &mut app);
        assert!(
            app.processing_paused,
            "p still pauses off the Physical pane"
        );
        assert!(!app.showing_performance);
        // The flag resets on patch load like other transient view state.
        // A fresh app never gates the first load, so the install path —
        // and its reset — always runs here.
        let mut fresh = App::new();
        fresh.showing_performance = true;
        let content = std::fs::read_to_string("fixtures/own_buttons.ini").unwrap();
        let patch = Patch::from_ini_str(&content, String::from("own_buttons")).unwrap();
        fresh.load_patch(patch);
        assert!(
            !fresh.showing_performance,
            "load_patch resets the performance view"
        );
    }

    #[test]
    fn shift_r_resets_element_states_keeping_selection_focus_shift() {
        let mut app = app_with_fixture();
        // Disturb every component state away from rest.
        {
            let patch = app.patch.as_mut().unwrap();
            assert!(!patch.hw_components.is_empty(), "fixture needs components");
            for comp in &mut patch.hw_components {
                comp.state = match comp.kind {
                    ComponentKind::Button | ComponentKind::Switch | ComponentKind::Led => {
                        ComponentState::On
                    }
                    ComponentKind::Knob
                    | ComponentKind::CvIn
                    | ComponentKind::CvOut
                    | ComponentKind::Encoder => ComponentState::Value(0.9),
                };
            }
        }
        // Navigation state the reset must not touch.
        app.selected_component = Some(String::from("B1.1"));
        let focus_before = app.layout.focus;
        app.active_shift = Some(ShiftGroup::Group2);
        assert!(app.view_focused(ViewType::Physical));
        // `R` is Shift+r: plain `r` stays the class carousel.
        handle_event(&key(KeyCode::Char('R')), &mut app);
        // Every state is back at rest ...
        for comp in &app.patch.as_ref().unwrap().hw_components {
            let expected = match comp.kind {
                ComponentKind::Button | ComponentKind::Switch | ComponentKind::Led => {
                    ComponentState::Off
                }
                ComponentKind::Knob
                | ComponentKind::CvIn
                | ComponentKind::CvOut
                | ComponentKind::Encoder => ComponentState::Value(0.0),
            };
            assert_eq!(comp.state, expected, "reset restores {}", comp.id);
        }
        // ... while navigation state survives.
        assert_eq!(app.selected_component.as_deref(), Some("B1.1"));
        assert_eq!(app.layout.focus, focus_before);
        assert_eq!(app.active_shift, Some(ShiftGroup::Group2));
        assert_eq!(app.status_message, "Element states reset");
        assert!(
            !app.showing_performance,
            "R must not open the performance view"
        );
    }

    fn app_with_graph() -> App {
        let content = std::fs::read_to_string("fixtures/own_buttons.ini").unwrap();
        let patch = Patch::from_ini_str(&content, String::from("own_buttons")).unwrap();
        let mut app = App::new();
        app.load_patch(patch);
        app.open_graph();
        assert!(app.pane_holding(ViewType::Graph).is_some());
        app.pane_hit_rects = vec![
            (crate::panes::PaneId::BigLeft, Rect::new(8, 0, 192, 40)),
            (crate::panes::PaneId::SmallTop, Rect::new(0, 0, 8, 40)),
        ];
        app
    }

    #[test]
    fn graph_x_disables_hovered_node_and_rebuilds() {
        let mut app = app_with_graph();
        let node = app.graph.as_ref().unwrap().nodes[0].clone();
        app.hovered_graph_node = Some(0);
        let before_positions = app.graph_positions.clone();
        handle_event(&key(KeyCode::Char('x')), &mut app);
        assert!(
            app.pane_holding(ViewType::Graph).is_some(),
            "x must not close the graph surface"
        );
        assert!(
            app.disabled_circuits
                .contains(&NodeId::circuit(&node.circuit, node.instance_index)),
            "hovered circuit should be disabled"
        );
        assert_eq!(
            app.status_message,
            format!(
                "Processing disabled: {} {}",
                node.circuit, node.instance_index
            )
        );
        assert!(app.graph.is_some(), "graph rebuilt after toggle");
        assert_eq!(
            app.graph.as_ref().unwrap().nodes.len(),
            before_positions.len(),
            "node count preserved after rebuild"
        );
    }

    #[test]
    fn graph_x_second_press_reenables_hovered_node() {
        let mut app = app_with_graph();
        let node = app.graph.as_ref().unwrap().nodes[0].clone();
        app.hovered_graph_node = Some(0);
        handle_event(&key(KeyCode::Char('x')), &mut app);
        assert!(app
            .disabled_circuits
            .contains(&NodeId::circuit(&node.circuit, node.instance_index)));
        // Second x on same hovered node re-enables.
        handle_event(&key(KeyCode::Char('x')), &mut app);
        assert!(
            !app.disabled_circuits
                .contains(&NodeId::circuit(&node.circuit, node.instance_index)),
            "second x re-enables"
        );
        assert_eq!(
            app.status_message,
            format!(
                "Processing enabled: {} {}",
                node.circuit, node.instance_index
            )
        );
        assert!(app.pane_holding(ViewType::Graph).is_some());
    }

    #[test]
    fn graph_x_no_hover_is_silent_noop() {
        let mut app = app_with_graph();
        app.hovered_graph_node = None;
        let status_before = app.status_message.clone();
        let disabled_before = app.disabled_circuits.clone();
        let positions_before = app.graph_positions.clone();
        handle_event(&key(KeyCode::Char('x')), &mut app);
        assert_eq!(
            app.status_message, status_before,
            "no status change when nothing hovered"
        );
        assert_eq!(app.disabled_circuits, disabled_before);
        assert_eq!(
            app.graph_positions, positions_before,
            "no rebuild when no hover"
        );
        assert!(app.pane_holding(ViewType::Graph).is_some());
    }

    #[test]
    fn graph_p_toggles_pin_not_pause() {
        let mut app = app_with_graph();
        assert!(!app.processing_paused);
        let node_count = app.graph.as_ref().unwrap().nodes.len();
        assert!(node_count >= 2, "fixture needs a non-tip node to toggle");
        let idx = node_count - 1; // non-tip node
        app.hovered_graph_node = Some(idx);
        let node = app.graph.as_ref().unwrap().nodes[idx].clone();
        handle_event(&key(KeyCode::Char('p')), &mut app);
        assert!(app.pinned.contains(&node.id), "p pins the hovered node");
        assert_eq!(
            app.status_message,
            format!("Pinned: {} {}", node.circuit, node.instance_index)
        );
        assert!(
            app.pane_holding(ViewType::Graph).is_some(),
            "p must not close the graph"
        );
        assert!(
            !app.processing_paused,
            "p no longer toggles pause on the graph surface"
        );
        handle_event(&key(KeyCode::Char('p')), &mut app);
        assert!(!app.pinned.contains(&node.id), "second p unpins");
        assert!(!app.processing_paused, "pause untouched throughout");
    }

    // ── graph-same-type-grouping: interaction (task 5.3) ────────────────────

    /// A real fixture whose repeated `copy` circuits form a group under the
    /// default `[graph]` settings, with the graph pane open and focused.
    ///
    /// Mirrors `App`'s own `app_with_grouped_graph`: `influence_outlier.ini`
    /// drives one button into a fan-out of 24 copies, which the column layout
    /// stacks and the grouping pass collapses, so group 0 exists with no setup
    /// beyond loading the patch and opening the graph.
    fn app_with_grouped_graph() -> App {
        let patch =
            Patch::from_ini_file(std::path::Path::new("fixtures/influence_outlier.ini")).unwrap();
        let mut app = App::new();
        app.load_patch(patch);
        app.seed_graph_grouping(&crate::config::Graph::default());
        app.open_graph();
        let view = app
            .grouped_view()
            .expect("a loaded graph has a grouped view");
        assert!(!view.groups.is_empty(), "the fixture must yield a group");
        app
    }

    /// The grouped fixture with a published identity camera, so a window-frame
    /// pointer maps straight to world units and back (zoom 1, pan 0).
    fn app_with_grouped_graph_window() -> App {
        let mut app = app_with_grouped_graph();
        app.graph_camera = Some(crate::graph_render::GraphCamera::new());
        app
    }

    /// Spec "Isolate a group" / keybinding "Graph grouping keys": `o` isolates
    /// the hovered group and a second press restores the previous view.
    ///
    /// The toggle invalidates the grouping answer, which drops the published
    /// hover with it (`App::invalidate_grouped_view`: the index belonged to the
    /// answer that just changed). The hover is republished between the presses
    /// because this test walks the pointer-resolved path the live window takes:
    /// the isolated group's outline answers the hit test on the next frame, which
    /// is what made the second press reachable. `o_restores_the_isolate_without_a_hover`
    /// covers the restore on its own, with nothing resolved at all.
    #[test]
    fn o_isolates_the_hovered_group_and_a_second_press_restores() {
        let mut app = app_with_grouped_graph();
        app.hovered_group = Some(0);
        handle_event(&key(KeyCode::Char('o')), &mut app);
        assert_eq!(app.isolated_group, Some(0), "o isolates the hovered group");
        assert!(
            app.pane_holding(ViewType::Graph).is_some(),
            "isolating must not close the graph pane"
        );

        app.hovered_group = Some(0);
        handle_event(&key(KeyCode::Char('o')), &mut app);
        assert_eq!(app.isolated_group, None, "a second o restores the view");
    }

    /// Spec "Expand and collapse in place": `Enter` over a hovered group opens
    /// it in place, and a repeat press collapses it again.
    ///
    /// The republish between the presses is the next window frame's pointer pass,
    /// not scaffolding: `App` drops the hover when the grouping answer changes,
    /// and it is the expanded group's own outline that publishes the index back
    /// (`window_pointer_over_an_expanded_groups_outline_publishes_the_group`). A
    /// unit test has no frame loop, so it sets the field the frame would have
    /// set.
    #[test]
    fn enter_expands_the_hovered_group_and_a_second_press_collapses() {
        let mut app = app_with_grouped_graph();
        assert!(app.expanded_groups.is_empty());

        app.hovered_group = Some(0);
        handle_event(&key(KeyCode::Enter), &mut app);
        assert!(
            app.expanded_groups.contains(&0),
            "Enter expands the hovered group"
        );

        app.hovered_group = Some(0);
        handle_event(&key(KeyCode::Enter), &mut app);
        assert!(
            !app.expanded_groups.contains(&0),
            "a second Enter collapses it"
        );
    }

    /// Spec "Expand and collapse in place" (task 5.5): an open group stays a
    /// pointer target, so the repeat press has something to land on.
    ///
    /// The band between the group outline and the member bodies is the part of an
    /// open group that is no node: it publishes the group for the hover and
    /// nothing for the node hit test.
    #[test]
    fn window_pointer_over_an_expanded_groups_outline_publishes_the_group() {
        use crate::gui::WindowFrame;
        let mut app = app_with_grouped_graph_window();
        app.toggle_group_expanded(0);
        let bbox = app.grouped_view().expect("a grouped view").groups[0].members_bbox;
        // Just inside the outline's left edge, at the members' top row: every
        // member body starts at or right of `bbox.0`, so the point is outline
        // band and cannot be a body.
        let (wx, wy) = (bbox.0 - GROUP_OUTLINE_PAD / 2.0, bbox.1 + 2.0);
        let (px, py) = app
            .graph_camera
            .expect("the fixture publishes an identity camera")
            .world_to_pixel(wx, wy);
        let (ox, oy) = graph_pane_origin(&app);
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((px + ox, py + oy)),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(
            app.hovered_group,
            Some(0),
            "an expanded group's outline is a group target"
        );
        assert_eq!(
            app.hovered_graph_node, None,
            "the band between the frames is no node"
        );
    }

    /// Spec "Expand and collapse in place" (task 5.5): a press on the outline
    /// band closes the open group again.
    #[test]
    fn window_press_on_an_expanded_groups_outline_collapses_it() {
        use crate::gui::WindowFrame;
        let mut app = app_with_grouped_graph_window();
        app.toggle_group_expanded(0);
        let bbox = app.grouped_view().expect("a grouped view").groups[0].members_bbox;
        let (wx, wy) = (bbox.0 - GROUP_OUTLINE_PAD / 2.0, bbox.1 + 2.0);
        let (px, py) = app
            .graph_camera
            .expect("the fixture publishes an identity camera")
            .world_to_pixel(wx, wy);
        let (ox, oy) = graph_pane_origin(&app);
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((px + ox, py + oy)),
                primary_pressed: true,
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        assert!(
            !app.expanded_groups.contains(&0),
            "the outline press closes the group"
        );
        assert_eq!(
            app.hovered_group, None,
            "the hover goes with the grouping answer it named"
        );
        assert!(
            app.selected_circuit().is_none(),
            "closing a group selects nothing"
        );
    }

    /// Spec "Expand and collapse in place": an open group draws its members as
    /// bodies, so a press on one still selects it and leaves the group open —
    /// only the outline around them closes the group.
    #[test]
    fn window_press_on_an_expanded_group_member_selects_the_member() {
        use crate::gui::WindowFrame;
        let mut app = app_with_grouped_graph_window();
        app.toggle_group_expanded(0);
        let member = app.grouped_view().expect("a grouped view").groups[0].members[0];
        let id = app.graph.as_ref().expect("a graph").nodes[member]
            .id
            .clone();
        let (x, y) = app.graph_display_positions()[member];
        // Interior of the member's body, not its outline-adjacent edge.
        let (px, py) = app
            .graph_camera
            .expect("the fixture publishes an identity camera")
            .world_to_pixel(x + 5.0, y + 5.0);
        let (ox, oy) = graph_pane_origin(&app);
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((px + ox, py + oy)),
                primary_pressed: true,
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(
            app.selected_circuit(),
            Some(&id),
            "a member body keeps its node press"
        );
        assert!(
            app.expanded_groups.contains(&0),
            "selecting a member leaves the group open"
        );
        // Both hovers survive together: the member for its node press and the
        // group for the collapse, which is what keeps `Enter` meaningful over the
        // body the pointer is resting on.
        assert_eq!(
            app.hovered_graph_node,
            Some(member),
            "the member is hovered"
        );
        assert_eq!(app.hovered_group, Some(0), "and so is its open group");
    }

    /// Five `copy` circuits drawn spread over both axes — a synthetic spread `Type`
    /// group (fixture name: `spread_copies_window`) — with an identity camera, so a
    /// window pointer maps straight to world units. Under the default `Type` policy
    /// the members merge into one group whose compacted card stands at their
    /// centroid, away from every member body: the shape that made a press appear to
    /// move the group.
    fn spread_copies_window() -> (App, usize) {
        use crate::graph::{Graph, GraphEdge, GraphNode, NodeKind};
        use crate::patch::NodeId;
        let nodes: Vec<GraphNode> = (0..5)
            .map(|i| GraphNode {
                id: NodeId::circuit("copy", i),
                kind: NodeKind::Circuit,
                circuit: "copy".to_string(),
                instance_index: i,
                section_index: 0,
            })
            .collect();
        let edges: Vec<GraphEdge> = (1..5)
            .map(|i| GraphEdge {
                cable: format!("_CHAIN{i}"),
                source: NodeId::circuit("copy", i - 1),
                sink: NodeId::circuit("copy", i),
            })
            .collect();
        let mut app = App::new();
        app.graph = Some(Graph {
            nodes,
            edges,
            ..Graph::default()
        });
        app.graph_positions = vec![
            (0.0, 0.0),
            (400.0, 0.0),
            (0.0, 400.0),
            (400.0, 400.0),
            (800.0, 200.0),
        ];
        app.graph_camera = Some(crate::graph_render::GraphCamera::new());
        let spread = app
            .grouped_view()
            .expect("a loaded graph has a grouped view")
            .groups
            .iter()
            .position(|group| group.spread)
            .expect("the fixture draws a spread type group");
        (app, spread)
    }

    /// droid_tui-rlr: pressing a collapsed spread group leaves the drawn point under
    /// the pointer inside the group's extent.
    ///
    /// The collapsed card is a compact stand-in at the members' centroid while the
    /// members are spread across the canvas, so opening the card used to replace a
    /// small body with an outline around the graph — the group "jumped away". The
    /// open group gathers its members onto the card it was opened from, and its
    /// outline covers that card, so the pressed point stays inside the group and
    /// nothing is drawn away from the pointer.
    #[test]
    fn window_press_on_a_collapsed_spread_group_keeps_the_point_inside_the_group() {
        use crate::gui::WindowFrame;
        let contains = |extent: (f32, f32, f32, f32), point: (f32, f32)| {
            point.0 >= extent.0 && point.0 < extent.2 && point.1 >= extent.1 && point.1 < extent.3
        };
        let (mut app, group_index) = spread_copies_window();
        let world = graph_world_sizes(&app);
        let card = {
            let group = &app.grouped_view().expect("a grouped view").groups[group_index];
            assert!(group.spread, "fixture guard: a two-dimensional spread");
            assert_ne!(
                group.bbox, group.members_bbox,
                "fixture guard: the members sit away from the card"
            );
            group_world_box(group, &world)
        };
        let press = (card.0.midpoint(card.2), card.1.midpoint(card.3));
        assert!(
            contains(card, press),
            "the collapsed card is under the pointer: {press:?} in {card:?}"
        );

        let camera = app
            .graph_camera
            .expect("the fixture publishes an identity camera");
        let (px, py) = camera.world_to_pixel(press.0, press.1);
        let (ox, oy) = graph_pane_origin(&app);
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((px + ox, py + oy)),
                primary_pressed: true,
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        assert!(
            app.expanded_groups.contains(&group_index),
            "the press on the card opens the group"
        );

        let outline = group_outline_box(
            &app.grouped_view().expect("a grouped view").groups[group_index],
            &world,
        );
        assert!(
            contains(outline, press),
            "the point under the pointer stays inside the open group: {press:?} not in {outline:?}"
        );
        assert!(
            outline.0 <= card.0
                && outline.1 <= card.1
                && outline.2 >= card.2
                && outline.3 >= card.3,
            "the open group keeps the card's extent instead of jumping away: \
             card {card:?}, outline {outline:?}"
        );
        // The measured jump: the collapsed card and the open outline must share one
        // centre. Before the gather they were 80 world units apart on the synthetic
        // fixture (and 184.4 on `source_navigation.ini`), because the outline wrapped
        // the members where the solver left them.
        let centre = |extent: (f32, f32, f32, f32)| {
            (extent.0.midpoint(extent.2), extent.1.midpoint(extent.3))
        };
        let (card_centre, outline_centre) = (centre(card), centre(outline));
        assert!(
            (card_centre.0 - outline_centre.0).abs() < 1.0
                && (card_centre.1 - outline_centre.1).abs() < 1.0,
            "opening the group does not move it: card centre {card_centre:?}, \
             outline centre {outline_centre:?}"
        );
    }

    /// Spec "Isolate a group" (task 5.5): `o` restores the previous view while a
    /// group is isolated, with nothing hovered and nothing selected — the isolate
    /// draws through its members, so the hover that opened it is gone by then.
    #[test]
    fn o_restores_the_isolate_without_a_hover() {
        let mut app = app_with_grouped_graph();
        app.hovered_group = Some(0);
        handle_event(&key(KeyCode::Char('o')), &mut app);
        assert_eq!(
            app.isolated_group,
            Some(0),
            "precondition: a group is isolated"
        );
        // Nothing resolves a group any more: the isolate itself is the target.
        app.hovered_group = None;
        app.hovered_graph_node = None;
        app.selected_circuit = None;
        handle_event(&key(KeyCode::Char('o')), &mut app);
        assert_eq!(
            app.isolated_group, None,
            "a second o restores without a hover"
        );
    }

    /// Spec "Expand and collapse in place": closing an isolated group drops the
    /// isolate, since that is what draws it open — clearing only the expanded set
    /// would leave the press inert.
    #[test]
    fn enter_over_an_isolated_groups_outline_restores_the_view() {
        let mut app = app_with_grouped_graph();
        app.hovered_group = Some(0);
        handle_event(&key(KeyCode::Char('o')), &mut app);
        assert_eq!(app.isolated_group, Some(0));
        app.hovered_group = Some(0);
        handle_event(&key(KeyCode::Enter), &mut app);
        assert_eq!(
            app.isolated_group, None,
            "Enter closes the group the isolate drew open"
        );
        assert!(
            !app.expanded_groups.contains(&0),
            "and leaves no expansion behind"
        );
    }

    /// Spec "Toggle grouping off": `Shift+O` (winit reports `Char('O')`)
    /// flips grouping for the whole graph, and a second press restores it.
    #[test]
    fn shift_o_toggles_grouping_for_the_whole_graph() {
        let mut app = app_with_grouped_graph();
        assert!(app.graph_grouping.group_enabled, "grouping defaults on");

        handle_event(&key(KeyCode::Char('O')), &mut app);
        assert!(!app.graph_grouping.group_enabled, "Shift+O turns it off");

        handle_event(&key(KeyCode::Char('O')), &mut app);
        assert!(
            app.graph_grouping.group_enabled,
            "a second press restores it"
        );
    }

    /// Keybinding "Isolate without a group is inert" / "Expansion without a
    /// group is inert": with neither a hovered group, a hovered node nor a
    /// circuit selection, both keys change no grouping state and report
    /// nothing.
    #[test]
    fn o_and_enter_without_a_group_are_silent_noops() {
        let mut app = app_with_grouped_graph();
        // `o` falls back to the selection's group, so the fixture must have
        // neither a hover nor a selection for this to be the empty case.
        app.hovered_group = None;
        app.hovered_graph_node = None;
        app.hovered_component = None;
        app.selected_circuit = None;
        let status_before = app.status_message.clone();
        let expanded_before = app.expanded_groups.clone();

        for code in [KeyCode::Char('o'), KeyCode::Enter] {
            handle_event(&key(code), &mut app);
            assert_eq!(app.isolated_group, None, "no isolate was recorded");
            assert_eq!(app.expanded_groups, expanded_before, "no group was opened");
            assert_eq!(
                app.status_message, status_before,
                "an inert grouping key must not report anything"
            );
        }
    }

    /// Spec "Isolate a group": the built scene holds only the isolated group's
    /// members plus their immediate cable neighbours — every member drawn on
    /// its own, no group box — under a camera whose viewport frames what is
    /// left.
    #[test]
    fn o_filters_the_scene_to_the_group_and_its_neighbours() {
        let mut app = app_with_grouped_graph();
        let canvas = (1280.0_f32, 800.0_f32);
        let pane = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(canvas.0, canvas.1));
        app.fit_graph_camera(canvas);

        let full_view = app.grouped_view().cloned().expect("grouped view");
        let full = crate::gui::build_scene_spec_with_view(
            &app,
            crate::theme::active(),
            pane,
            Some(&full_view),
        )
        .expect("the loaded graph builds a scene");
        assert!(
            full.nodes.iter().any(|body| body.label.contains('\u{d7}')),
            "guard: the unfiltered scene collapses the group into one box"
        );

        app.hovered_group = Some(0);
        handle_event(&key(KeyCode::Char('o')), &mut app);
        assert_eq!(app.isolated_group, Some(0));

        let view = app.grouped_view().cloned().expect("grouped view");
        assert_eq!(view.groups.len(), 1, "guard: the fixture yields one group");
        let members: HashSet<usize> = view.groups[0].members.iter().copied().collect();
        let graph = app.graph.as_ref().expect("the fixture has a graph");
        // The expected drawn set, derived from the model rather than from the
        // scene: the group's members plus every node one cable away from one.
        let index: HashMap<&NodeId, usize> = graph
            .nodes
            .iter()
            .enumerate()
            .map(|(i, node)| (&node.id, i))
            .collect();
        let mut expected = members.clone();
        for edge in &graph.edges {
            let (Some(&source), Some(&sink)) = (index.get(&edge.source), index.get(&edge.sink))
            else {
                continue;
            };
            match (members.contains(&source), members.contains(&sink)) {
                (true, false) => {
                    expected.insert(sink);
                }
                (false, true) => {
                    expected.insert(source);
                }
                _ => {}
            }
        }
        assert!(
            expected.len() > members.len(),
            "guard: the group must have an immediate neighbour to dim"
        );

        let scene =
            crate::gui::build_scene_spec_with_view(&app, crate::theme::active(), pane, Some(&view))
                .expect("the isolated graph builds a scene");

        // Individual bodies are emitted in model order, so zipping the scene
        // against the ascending expected indices proves both the membership and
        // that no group box stands in for a member (the isolate expands it).
        let mut drawn_order: Vec<usize> = expected.iter().copied().collect();
        drawn_order.sort_unstable();
        assert_eq!(
            scene.nodes.len(),
            drawn_order.len(),
            "the isolate keeps exactly the members and their immediate neighbours"
        );
        for (body, &node_index) in scene.nodes.iter().zip(&drawn_order) {
            let node = &graph.nodes[node_index];
            assert_eq!(
                body.circuit, node.circuit,
                "drawn body order follows the model"
            );
            assert_eq!(body.instance_index, node.instance_index);
        }
        assert!(
            !scene.nodes.iter().any(|body| body.label.contains('\u{d7}')),
            "an isolated group draws its members, not a collapsed box"
        );

        // The camera is fitted and frames every drawn body: the viewport is
        // non-empty and covers the filtered content instead of leaving it off
        // screen now that most of the graph is gone.
        let camera = app.graph_camera.expect("a fitted camera");
        assert!(
            camera.zoom.is_finite() && camera.zoom > 0.0,
            "non-empty viewport: {camera:?}"
        );
        assert!(
            !scene.nodes.is_empty(),
            "the isolated scene draws something"
        );
        for body in &scene.nodes {
            assert!(
                body.x >= -1.0
                    && body.y >= -1.0
                    && body.x + body.w <= canvas.0 + 1.0
                    && body.y + body.h <= canvas.1 + 1.0,
                "drawn body {:?} lies outside the camera viewport {canvas:?}",
                body.label
            );
        }
    }

    /// Spec "The g o chord still opens the optimizer": an armed `g` prefix wins
    /// over the bare `o` isolate binding, even with a group hovered and the
    /// graph pane focused.
    #[test]
    fn g_o_opens_the_optimizer_instead_of_isolating_a_hovered_group() {
        let mut app = app_with_grouped_graph();
        app.hovered_group = Some(0);

        handle_event(&key(KeyCode::Char('g')), &mut app);
        handle_event(&key(KeyCode::Char('o')), &mut app);

        assert!(
            app.optimizer.is_some(),
            "the prefix chord still opens the optimizer"
        );
        assert_eq!(
            app.isolated_group, None,
            "the isolate binding must not fire behind the prefix"
        );
    }

    // --- GPU graph window interaction mapping (task 3.1) --------------------
    // The window hit-tests pointers against the graph layout via the camera;
    // with an identity camera (zoom 1, pan 0) world == pixel, so pointers can
    // be taken straight from `graph_positions`.

    fn app_with_graph_window() -> App {
        let mut app = app_with_graph();
        app.graph_camera = Some(crate::graph_render::GraphCamera::new());
        app
    }

    #[test]
    fn graph_window_hover_surfaces_the_back_edge_status() {
        use crate::gui::WindowFrame;
        // The back-edge hint lived only in the retired terminal mouse path
        // (droid_tui-7e1); this pins the ported wiring on the live path.
        let mut app = App::new();
        let patch =
            Patch::from_ini_file(std::path::Path::new("fixtures/graph_latency_backedge.ini"))
                .unwrap();
        assert!(app.load_patch(patch));
        app.open_graph();
        app.graph_camera = Some(crate::graph_render::GraphCamera::new());
        let graph = app.graph.as_ref().unwrap();
        let contour_idx = graph
            .nodes
            .iter()
            .position(|n| n.circuit == "contour")
            .expect("contour node");
        let sizes = crate::layout::drawn_world_sizes(app.layout_mode, app.graph.as_ref().unwrap());
        let (x, y) = app.graph_positions[contour_idx];
        let (w, h) = sizes[contour_idx];
        let (ox, oy) = graph_pane_origin(&app);
        let center = (x + w / 2.0 + ox, y + h / 2.0 + oy);
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some(center),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.hovered_graph_node, Some(contour_idx));
        assert_eq!(
            app.status_message, "reads _LOOP 1 loop behind",
            "hovering the back-edge sink surfaces its hint"
        );
    }

    /// A fixture app with the pane hit geometry published, so the window-frame
    /// module-UI path can resolve the Physical pane and its cells.
    fn app_with_module_ui() -> App {
        let mut app = app_with_fixture();
        app.refresh_hit_geometry(Rect::new(0, 0, 800, 600));
        app
    }

    #[test]
    fn graph_window_frame_hover_over_module_ui_sets_hovered_component() {
        use crate::gui::WindowFrame;
        let mut app = app_with_module_ui();
        // (12, 1) is inside component 0's rect (0,0)-(16,2) and the left big
        // pane (the module UI).
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((12.0, 1.0)),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.hovered_component, Some(0));
    }

    #[test]
    fn graph_window_frame_press_on_module_ui_selects_without_toggling() {
        // droid_tui-8ia (decided): a module-UI left-click FOCUSES the element —
        // it must not mutate component state. State toggle stays on
        // Enter/Space over the hovered cell.
        use crate::gui::WindowFrame;
        let mut app = app_with_module_ui();
        // Focus the source pane first so the click's focus move is observable.
        app.layout.focus = crate::panes::PaneId::SmallTop;
        let before = app.patch.as_ref().unwrap().hw_components[0].state.clone();
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((12.0, 1.0)),
                primary_pressed: true,
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        let after = app.patch.as_ref().unwrap().hw_components[0].state.clone();
        assert_eq!(before, after, "a focus click must not toggle state");
        assert_eq!(app.selected_component.as_deref(), Some("B1.1"));
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
        assert_eq!(app.status_message, "Focused: B1.1");
    }

    #[test]
    fn graph_window_frame_pointer_outside_module_ui_clears_hover() {
        use crate::gui::WindowFrame;
        let mut app = app_with_module_ui();
        app.hovered_component = Some(1);
        // (500, 10) is in the source-viewer small pane, not the module UI.
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((500.0, 10.0)),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.hovered_component, None);
    }

    /// Pointer just inside `target`'s drawn world box, accepted only when no
    /// earlier node's box also claims it (hit-testing takes the first match),
    /// so the sample deterministically hits `target`.
    fn clean_sample_point(app: &App, target: usize) -> Option<(f32, f32)> {
        let world = node_world_sizes_of(app);
        let (px, py) = app.graph_positions[target];
        let (sx, sy) = (px + 5.0, py + 5.0);
        let (tw, th) = world[target];
        let claims = |i: usize| {
            let (nx, ny) = app.graph_positions[i];
            let (w, h) = world[i];
            let _ = (tw, th);
            sx >= nx && sx < nx + w && sy >= ny && sy < ny + h
        };
        (claims(target) && !(0..target).any(claims)).then_some((sx, sy))
    }

    /// Per-node world extents of the app's current graph (empty without one).
    fn node_world_sizes_of(app: &App) -> Vec<(f32, f32)> {
        app.graph
            .as_ref()
            .map_or_else(Default::default, crate::layout::node_world_sizes)
    }

    #[test]
    fn graph_window_hover_sets_and_clears_hovered_node() {
        use crate::gui::WindowFrame;
        let mut app = app_with_graph_window();
        let (x, y) = app.graph_positions[0];
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((x + 10.0, y + 10.0)),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.hovered_graph_node, Some(0));
        // A pointer beyond every node's drawn right edge misses all boxes.
        let world = node_world_sizes_of(&app);
        let max_right = app
            .graph_positions
            .iter()
            .enumerate()
            .map(|(i, &(nx, _))| nx + world[i].0)
            .fold(f32::MIN, f32::max);
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((max_right + 50.0, 0.0)),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.hovered_graph_node, None);
        // Leaving the window clears hover too.
        handle_graph_window_frame(&WindowFrame::default(), &mut app);
        assert_eq!(app.hovered_graph_node, None);
    }

    #[test]
    fn graph_window_hover_uses_animated_positions_during_settle() {
        // While a settle runs the drawn nodes are the interpolated positions,
        // so hover must hit-test the same positions. Build a wide solved layout
        // whose compact seed sits far from every solved node: a pointer at the
        // animated node can only land if the handler reads the display list.
        use crate::gui::WindowFrame;
        let mut app = app_with_graph_window();
        let n = app.graph_positions.len();
        app.graph_positions = (0..n).map(|i| (i as f32 * 500.0, 0.0)).collect();
        let seed = vec![(5000.0_f32, 0.0_f32); n];
        // Start the settle in the future so progress clamps to exactly 0: the
        // drawn positions are the seed, deterministic and drift-free for the
        // duration of the test (a real clock would move between the snapshot
        // below and the handler's own display computation).
        app.graph_settle = Some(crate::graph_anim::GraphSettle::with_started_at(
            seed,
            std::time::Instant::now() + std::time::Duration::from_secs(10),
        ));
        assert!(app.graph_settle_active());
        let display = app.graph_display_positions();
        let (ox, oy) = graph_pane_origin(&app);
        let (ax, ay) = display[0];
        let (w, h) = node_world_sizes_of(&app)[0];
        // The animated node 0 is far from its solved position (0, 0).
        assert!((ax - app.graph_positions[0].0).abs() > 1000.0);
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((ax + w / 2.0 + ox, ay + h / 2.0 + oy)),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.hovered_graph_node, Some(0));
    }

    #[test]
    fn graph_window_hit_test_uses_world_extents_at_zoom_2() {
        // At zoom 2 the minimum hit size does not bind: a click inside the
        // drawn frame selects the node, a click in the gap selects nothing.
        use crate::gui::WindowFrame;
        let mut app = app_with_graph();
        let (ox, oy) = graph_pane_origin(&app);
        app.graph_camera = Some(crate::graph_render::GraphCamera {
            zoom: 2.0,
            pan: (0.0, 0.0),
        });
        app.graph_canvas_px = Some((960.0, 480.0));
        let world = node_world_sizes_of(&app);
        let (x, y) = app.graph_positions[0];
        let (w, h) = world[0];
        // World point just inside the frame → pixel = world * 2, plus the pane
        // origin for the window-space pointer.
        let (px, py) = ((x + w / 2.0) * 2.0 + ox, (y + h / 2.0) * 2.0 + oy);
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((px, py)),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.hovered_graph_node, Some(0));
        // A point half a node height below the box is outside every drawn
        // frame: the world height is 80 > GRAPH_MIN_HIT_PX / zoom (6), so no
        // node claims it.
        let gap_y = ((y + h + 20.0) * 2.0) + oy;
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((px, gap_y)),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(
            app.hovered_graph_node, None,
            "a click in the gap between frames selects nothing"
        );
    }

    #[test]
    fn graph_window_hit_test_minimum_size_at_zoom_0_1() {
        // At zoom 0.1 a node's drawn frame is only a few pixels, so the minimum
        // hit size (`GRAPH_MIN_HIT_PX / zoom` in world units) must still make a
        // click near the node's center land on it.
        use crate::gui::WindowFrame;
        let mut app = app_with_graph();
        let (ox, oy) = graph_pane_origin(&app);
        app.graph_camera = Some(crate::graph_render::GraphCamera {
            zoom: 0.1,
            pan: (0.0, 0.0),
        });
        app.graph_canvas_px = Some((960.0, 480.0));
        let world = node_world_sizes_of(&app);
        let (x, y) = app.graph_positions[0];
        let (w, h) = world[0];
        // World point at the node center; with zoom 0.1 the drawn frame is
        // w * 0.1 × h * 0.1 pixels. The minimum hit rect is GRAPH_MIN_HIT_PX
        // (=12) pixels wide in world units = 120 world units, so even a point
        // offset beyond the drawn frame hits centroid proximity. Test the exact
        // center here: it must land, and the node must be selected on press.
        let (wx, wy) = (x + w / 2.0, y + h / 2.0);
        let (px, py) = (wx * 0.1 + ox, wy * 0.1 + oy);
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((px, py)),
                primary_pressed: true,
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.hovered_graph_node, Some(0));
        let expected = app.graph.as_ref().unwrap().nodes[0].id.clone();
        assert_eq!(app.selected_circuit(), Some(&expected));
        // Sanity: the world hit rect is min_h / zoom across — far larger than
        // the drawn frame, which is why a low-zoom click still lands.
        assert!(App::GRAPH_MIN_HIT_PX / 0.1 > w);
    }

    #[test]
    fn graph_window_drag_moves_node_and_auto_pins_on_release() {
        use crate::gui::WindowFrame;
        let mut app = app_with_graph_window();
        let (x, y) = app.graph_positions[0];
        let node_id = app.graph.as_ref().unwrap().nodes[0].id.clone();
        // Window-frame pointers are in window space; the shared camera is
        // pane-relative, so the handler maps them through the pane origin.
        let (ox, oy) = graph_pane_origin(&app);
        // Press on node 0: grabs the node, no move yet (mirrors the terminal
        // Down/Drag split).
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((x + 5.0 + ox, y + 5.0 + oy)),
                primary_pressed: true,
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.hovered_graph_node, Some(0));
        let drag = app.graph_drag.as_ref().expect("press grabs the node");
        assert_eq!(drag.node_index, 0);
        // Drag the pointer +30/+20: the node follows without jumping.
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((x + 35.0 + ox, y + 25.0 + oy)),
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        let (nx, ny) = app.graph_positions[0];
        assert!((nx - (x + 30.0)).abs() < 1e-3, "node x follows the drag");
        assert!((ny - (y + 20.0)).abs() < 1e-3, "node y follows the drag");
        // Release auto-pins the dropped node (design D7).
        handle_graph_window_frame(
            &WindowFrame {
                primary_released: true,
                ..Default::default()
            },
            &mut app,
        );
        assert!(app.graph_drag.is_none());
        assert!(app.pinned.contains(&node_id));
    }

    #[test]
    fn graph_window_drag_emits_node_moved_event() {
        use crate::gui::WindowFrame;
        let mut app = app_with_graph_window();
        let received = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let store = std::rc::Rc::clone(&received);
        app.events.subscribe(move |event| {
            if let Event::NodeMoved(_) = event {
                store.borrow_mut().push(event.clone());
            }
        });
        let (ox, oy) = graph_pane_origin(&app);
        let (x, y) = app.graph_positions[0];
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((x + 5.0 + ox, y + 5.0 + oy)),
                primary_pressed: true,
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((x + 35.0 + ox, y + 25.0 + oy)),
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(received.borrow().len(), 1, "one NodeMoved per drag frame");
        assert!(matches!(received.borrow()[0], Event::NodeMoved(_)));
    }

    #[test]
    fn graph_window_keys_act_on_hovered_node() {
        use crate::gui::{WindowFrame, WindowGraphKey};
        let mut app = app_with_graph_window();
        let (x, y) = app.graph_positions[0];
        let node = app.graph.as_ref().unwrap().nodes[0].clone();
        let (ox, oy) = graph_pane_origin(&app);
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((x + 5.0 + ox, y + 5.0 + oy)),
                keys: vec![WindowGraphKey::ToggleProcessing],
                ..Default::default()
            },
            &mut app,
        );
        assert!(
            app.disabled_circuits
                .contains(&NodeId::circuit(&node.circuit, node.instance_index)),
            "window x disables the hovered circuit"
        );
        assert_eq!(
            app.status_message,
            format!(
                "Processing disabled: {} {}",
                node.circuit, node.instance_index
            )
        );
    }

    // --- GPU graph window camera keys (design D3/D4) -----------------------
    // Mirrors of the terminal `c`/`Shift+c` tests: the window dispatches the
    // same camera mutations through `WindowGraphKey`.

    #[test]
    fn graph_window_c_key_centers_camera() {
        use crate::gui::{WindowFrame, WindowGraphKey};
        let mut app = app_with_graph_window();
        // Seed an off-center camera + canvas, as the renderer publishes them.
        app.graph_camera = Some(crate::graph_render::GraphCamera {
            zoom: 2.0,
            pan: (10.0, 20.0),
        });
        app.graph_canvas_px = Some((640.0, 300.0));

        handle_graph_window_frame(
            &WindowFrame {
                keys: vec![WindowGraphKey::CenterGraph],
                ..Default::default()
            },
            &mut app,
        );

        let cam = app.graph_camera.unwrap();
        assert_eq!(cam.zoom, 2.0, "centering must not change zoom");
        assert_ne!(cam.pan, (10.0, 20.0), "centering must pan");
        assert_eq!(app.status_message, "Graph centered");
    }

    #[test]
    fn graph_window_c_centering_is_noop_without_canvas_size() {
        // Mirror of the app.rs contract: without a published canvas size the
        // center is a silent no-op — no pan, no status change.
        use crate::gui::{WindowFrame, WindowGraphKey};
        let mut app = app_with_graph_window();
        app.graph_camera = Some(crate::graph_render::GraphCamera {
            zoom: 2.0,
            pan: (10.0, 20.0),
        });
        assert!(app.graph_canvas_px.is_none());

        handle_graph_window_frame(
            &WindowFrame {
                keys: vec![WindowGraphKey::CenterGraph],
                ..Default::default()
            },
            &mut app,
        );

        assert_eq!(
            app.graph_camera.unwrap().pan,
            (10.0, 20.0),
            "no-op pan without canvas size"
        );
        assert_ne!(app.status_message, "Graph centered");
    }

    #[test]
    fn graph_window_shift_c_refits_camera_against_published_canvas() {
        // Design D3/D4: Shift+c is a full refit against the published pane
        // size, and the zoom preset resets to the fitted-zoom entry.
        use crate::gui::{WindowFrame, WindowGraphKey};
        let mut app = app_with_graph_window();
        app.graph_camera = Some(crate::graph_render::GraphCamera {
            zoom: 9.0,
            pan: (123.0, 456.0),
        });
        app.graph_zoom_preset = 0;
        app.graph_canvas_px = Some((640.0, 300.0));

        handle_graph_window_frame(
            &WindowFrame {
                keys: vec![WindowGraphKey::FitGraph],
                ..Default::default()
            },
            &mut app,
        );

        assert_eq!(app.graph_zoom_preset, App::GRAPH_ZOOM_FIT_INDEX as u8);
        assert_eq!(app.graph_canvas_px, Some((640.0, 300.0)));
        assert!(
            app.status_message.contains("Graph zoom"),
            "unexpected status: {:?}",
            app.status_message
        );
        let cam = app.graph_camera.unwrap();
        assert!(cam.zoom > 0.0 && cam.zoom.is_finite(), "refit zooms");
    }

    #[test]
    fn graph_window_shift_c_falls_back_to_default_viewport_before_first_publish() {
        // Before the renderer publishes a canvas size the refit uses the
        // default viewport and publishes it, so later keys anchor on it.
        use crate::gui::{WindowFrame, WindowGraphKey};
        let mut app = app_with_graph_window();
        app.graph_camera = Some(crate::graph_render::GraphCamera {
            zoom: 9.0,
            pan: (123.0, 456.0),
        });
        assert!(app.graph_canvas_px.is_none());

        handle_graph_window_frame(
            &WindowFrame {
                keys: vec![WindowGraphKey::FitGraph],
                ..Default::default()
            },
            &mut app,
        );

        assert_eq!(app.graph_canvas_px, Some((1280.0, 800.0)));
        assert_eq!(app.graph_zoom_preset, App::GRAPH_ZOOM_FIT_INDEX as u8);
    }

    #[test]
    fn graph_window_pin_key_toggles_pin_on_hovered_node() {
        use crate::gui::{WindowFrame, WindowGraphKey};
        let mut app = app_with_graph_window();
        let node_count = app.graph.as_ref().unwrap().nodes.len();
        assert!(node_count >= 2, "fixture needs a non-tip node to toggle");
        // Pick the highest non-tip node with a sample point no earlier node
        // overlaps, so the hit deterministically lands on it.
        let (idx, point) = (1..node_count)
            .rev()
            .find_map(|i| clean_sample_point(&app, i).map(|p| (i, p)))
            .expect("fixture has a clean non-tip sample point");
        let node = app.graph.as_ref().unwrap().nodes[idx].clone();
        // `clean_sample_point` is world space; window-frame pointers are
        // window space, offset by the pane origin.
        let (ox, oy) = graph_pane_origin(&app);
        let point = (point.0 + ox, point.1 + oy);
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some(point),
                keys: vec![WindowGraphKey::TogglePin],
                ..Default::default()
            },
            &mut app,
        );
        assert!(
            app.pinned.contains(&node.id),
            "window p pins the hovered node"
        );
        assert_eq!(
            app.status_message,
            format!("Pinned: {} {}", node.circuit, node.instance_index)
        );
    }

    #[test]
    fn graph_window_edit_key_opens_circuit_overlay() {
        use crate::app::EditKind;
        use crate::gui::{WindowFrame, WindowGraphKey};
        let mut app = app_with_graph_window();
        let (x, y) = app.graph_positions[0];
        let node = app.graph.as_ref().unwrap().nodes[0].clone();
        let (ox, oy) = graph_pane_origin(&app);
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((x + 5.0 + ox, y + 5.0 + oy)),
                keys: vec![WindowGraphKey::BeginEdit],
                ..Default::default()
            },
            &mut app,
        );
        let editing = app.editing.as_ref().expect("e opens the edit overlay");
        assert_eq!(editing.kind, EditKind::Circuit { node: node.id });
    }

    #[test]
    fn graph_window_pan_and_zoom_reach_shared_camera() {
        use crate::gui::{camera_pan, camera_zoom_about, WindowFrame};
        let mut app = app_with_graph_window();
        let before = app.graph_camera.unwrap();
        handle_graph_window_frame(
            &WindowFrame {
                pan_delta: (10.0, -5.0),
                ..Default::default()
            },
            &mut app,
        );
        let panned = camera_pan(&before, 10.0, -5.0);
        assert_eq!(
            app.graph_camera.unwrap(),
            panned,
            "window pan reaches the shared camera"
        );
        let anchor = (100.0, 100.0);
        // The wheel-zoom anchor arrives in window coordinates; the handler
        // maps it through the pane origin before reaching the shared camera.
        let (ox, oy) = graph_pane_origin(&app);
        handle_graph_window_frame(
            &WindowFrame {
                zoom: Some((1.5, anchor)),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(
            app.graph_camera.unwrap(),
            camera_zoom_about(&panned, 1.5, (anchor.0 - ox, anchor.1 - oy)),
            "window wheel zoom reaches the shared camera"
        );
    }

    #[test]
    fn graph_window_without_camera_is_inert() {
        use crate::gui::{WindowFrame, WindowGraphKey};
        let mut app = app_with_graph(); // no camera
        app.hovered_graph_node = Some(0);
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((5.0, 5.0)),
                primary_pressed: true,
                keys: vec![WindowGraphKey::ToggleProcessing],
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(
            app.hovered_graph_node, None,
            "hover cleared when no camera can hit-test"
        );
        assert!(app.graph_drag.is_none());
        assert!(app.disabled_circuits.is_empty());
    }

    #[test]
    fn picker_f_toggles_favourite_and_back_preserving_highlight() {
        use tempfile::TempDir;
        let _env_guard = fav_lock().lock().unwrap();
        let xdg_dir = TempDir::new().unwrap();
        let _data_dir = DataDirIsolation::new(xdg_dir.path());
        // Isolate picker dir with a real .ini file on disk.
        let picker_tmp = TempDir::new().unwrap();
        let dummy = picker_tmp.path().join("my_patch.ini");
        std::fs::write(&dummy, "[p2b8]\nbutton1 = B1.1\n").unwrap();
        // A second file so the picker list has more than one entry.
        let other = picker_tmp.path().join("other.ini");
        std::fs::write(&other, "[p2b8]\nbutton1 = B1.2\n").unwrap();

        let mut app = App::new();
        app.favorites = crate::favorites::FavoritesStore::default();
        app.picker_dir = picker_tmp.path().to_path_buf();
        app.showing_picker = true;
        app.refresh_picker_entries();
        let dummy_idx = app
            .picker_entries
            .iter()
            .position(|p| {
                crate::favorites::FavoritesStore::canonical_key(p)
                    == crate::favorites::FavoritesStore::canonical_key(&dummy)
            })
            .expect("dummy must be in picker");
        app.picker_index = dummy_idx;
        assert!(
            !app.favorites.is_favourite(&dummy),
            "precondition: not favourited"
        );

        // First press f -> mark favourite.
        let target_key = crate::favorites::FavoritesStore::canonical_key(&dummy);
        handle_picker_event(&key(KeyCode::Char('f')), &mut app);
        assert!(
            app.favorites.is_favourite(&dummy),
            "f should mark favourite"
        );
        assert!(
            app.status_message.contains("Favourited"),
            "status: {:?}",
            app.status_message
        );
        // Highlight must follow the entry even after refresh re-sorts pinned section.
        let pos = app
            .picker_entries
            .iter()
            .position(|p| crate::favorites::FavoritesStore::canonical_key(p) == target_key)
            .unwrap();
        assert_eq!(
            app.picker_index, pos,
            "highlight preserved via canonical_key"
        );
        // Persisted file exists under the isolated XDG dir.
        let fav_file = xdg_dir.path().join("droid-tui").join("favourites.toml");
        assert!(fav_file.exists(), "save() should write favourites.toml");
        let body = std::fs::read_to_string(&fav_file).unwrap();
        assert!(body.contains("my_patch.ini"), "body: {body}");

        // Second press f -> unmark favourite (toggle back).
        handle_picker_event(&key(KeyCode::Char('f')), &mut app);
        assert!(
            !app.favorites.is_favourite(&dummy),
            "second f should unmark favourite"
        );
        assert!(
            app.status_message.contains("Unfavourited"),
            "status: {:?}",
            app.status_message
        );
        let pos2 = app
            .picker_entries
            .iter()
            .position(|p| crate::favorites::FavoritesStore::canonical_key(p) == target_key)
            .unwrap();
        assert_eq!(
            app.picker_index, pos2,
            "highlight still preserved after unmark"
        );

        // Uppercase F behaves identically (case-insensitive toggle key).
        handle_picker_event(&key(KeyCode::Char('F')), &mut app);
        assert!(
            app.favorites.is_favourite(&dummy),
            "F should also mark favourite"
        );
        handle_picker_event(&key(KeyCode::Char('F')), &mut app);
        assert!(
            !app.favorites.is_favourite(&dummy),
            "second F should unmark"
        );

        // Restore env.
    }

    #[test]
    fn picker_f_ignores_parent_dir_and_ctrl_modifier() {
        use tempfile::TempDir;
        let _env_guard = fav_lock().lock().unwrap();
        let xdg_dir = TempDir::new().unwrap();
        let _data_dir = DataDirIsolation::new(xdg_dir.path());

        let picker_tmp = TempDir::new().unwrap();
        let dummy = picker_tmp.path().join("a.ini");
        std::fs::write(&dummy, "[p2b8]\nbutton1 = B1.1\n").unwrap();

        let mut app = App::new();
        app.favorites = crate::favorites::FavoritesStore::default();
        app.picker_dir = picker_tmp.path().to_path_buf();
        app.showing_picker = true;
        app.refresh_picker_entries();

        // Parent ".." sentinel is always first when picker_dir has a parent.
        assert!(
            is_picker_parent_entry(&app.picker_entries[0]),
            "first entry should be .."
        );
        app.picker_index = 0;
        handle_picker_event(&key(KeyCode::Char('f')), &mut app);
        assert!(
            app.favorites.favourites.is_empty(),
            "f on parent must not toggle"
        );

        // Ctrl+f must be ignored even on a file entry.
        let file_idx = app
            .picker_entries
            .iter()
            .position(|p| {
                crate::favorites::FavoritesStore::canonical_key(p)
                    == crate::favorites::FavoritesStore::canonical_key(&dummy)
            })
            .unwrap();
        app.picker_index = file_idx;
        let ctrl_f = KeyEvent::new(KeyCode::Char('f'), key_modifiers::CONTROL);
        handle_picker_event(&ctrl_f, &mut app);
        assert!(
            app.favorites.favourites.is_empty(),
            "Ctrl+f must not toggle"
        );
        assert!(
            !app.favorites.is_favourite(&dummy),
            "file still not favourited"
        );
    }

    #[test]
    fn picker_favourite_integration_loads_via_enter() {
        use tempfile::TempDir;
        let _env_guard = fav_lock().lock().unwrap();
        let xdg_dir = TempDir::new().unwrap();
        let _data_dir = DataDirIsolation::new(xdg_dir.path());

        let picker_tmp = TempDir::new().unwrap();
        let fav_path = picker_tmp.path().join("alpha.ini");
        let other_path = picker_tmp.path().join("beta.ini");
        std::fs::write(&fav_path, "[p2b8]\nbutton = B1.1\n").unwrap();
        std::fs::write(&other_path, "[p2b8]\nbutton = B1.2\n").unwrap();

        let mut app = App::new();
        app.favorites = crate::favorites::FavoritesStore::default();
        // Favourite alpha via FavoritesStore (canonicalized like the real toggle path).
        assert!(app.favorites.toggle(&fav_path));
        assert!(app.favorites.is_favourite(&fav_path));
        assert!(!app.favorites.is_favourite(&other_path));

        app.picker_dir = picker_tmp.path().to_path_buf();
        app.showing_picker = true;
        app.picker_index = 0;
        app.refresh_picker_entries();

        // Favourite must be pinned at index 0, ahead of parent sentinel and directory listing.
        assert!(!app.picker_entries.is_empty(), "picker should have entries");
        let first = &app.picker_entries[0];
        assert_eq!(
            crate::favorites::FavoritesStore::canonical_key(first),
            crate::favorites::FavoritesStore::canonical_key(&fav_path),
            "favourite should be at index 0, got {first:?}"
        );
        assert!(
            app.is_favourite_entry(first),
            "is_favourite_entry should be true for pinned favourite"
        );
        let label = app.picker_entry_label(first);
        assert!(
            label.contains('★'),
            "favourited label should contain ★, got {label:?}"
        );
        assert!(
            label.contains("alpha.ini"),
            "label should contain leaf name, got {label:?}"
        );
        // Other file remains in listing but not at top; parent ".." follows favourites.
        let other_pos = app
            .picker_entries
            .iter()
            .position(|p| {
                crate::favorites::FavoritesStore::canonical_key(p)
                    == crate::favorites::FavoritesStore::canonical_key(&other_path)
            })
            .expect("other.ini should be in picker");
        assert!(
            other_pos > 0,
            "other.ini should not be at top (pos {other_pos})"
        );
        assert!(
            !app.is_favourite_entry(&other_path),
            "other.ini should not be favourited"
        );
        assert!(
            !app.picker_entry_label(&other_path).contains('★'),
            "non-favourite label should not contain ★"
        );

        // Simulate Enter on the favourited entry to load the patch.
        app.picker_index = 0;
        let quit = handle_picker_event(&key(KeyCode::Enter), &mut app);
        assert!(!quit, "Enter should not quit");
        assert!(
            !app.showing_picker,
            "picker should close after successful load"
        );
        assert!(app.patch.is_some(), "patch should be loaded");
        let patch = app.patch.as_ref().unwrap();
        assert!(
            patch.hw_components.iter().any(|c| c.id == "B1.1"),
            "loaded fav patch should contain B1.1"
        );
        assert!(app.selected_file.is_some(), "selected_file should be set");
        assert_eq!(
            crate::favorites::FavoritesStore::canonical_key(app.selected_file.as_ref().unwrap()),
            crate::favorites::FavoritesStore::canonical_key(&fav_path)
        );
        assert!(
            app.status_message.contains("Loaded") || app.status_message.contains("Ready"),
            "status should indicate load success, got {:?}",
            app.status_message
        );
    }

    #[test]
    fn picker_f_toggles_directory_favourite_and_back() {
        use tempfile::TempDir;
        let _env_guard = fav_lock().lock().unwrap();
        let xdg_dir = TempDir::new().unwrap();
        let _data_dir = DataDirIsolation::new(xdg_dir.path());

        let picker_tmp = TempDir::new().unwrap();
        let subdir = picker_tmp.path().join("subdir");
        std::fs::create_dir(&subdir).unwrap();
        let other = picker_tmp.path().join("other.ini");
        std::fs::write(&other, "[p2b8]\nbutton1 = B1.2\n").unwrap();

        let mut app = App::new();
        app.favorites = crate::favorites::FavoritesStore::default();
        app.picker_dir = picker_tmp.path().to_path_buf();
        app.showing_picker = true;
        app.refresh_picker_entries();
        let dir_idx = app
            .picker_entries
            .iter()
            .position(|p| p == &subdir)
            .expect("subdir in picker");
        app.picker_index = dir_idx;
        assert!(!app.favorites.is_favourite(&subdir));

        // First press f -> mark directory favourite.
        handle_picker_event(&key(KeyCode::Char('f')), &mut app);
        assert!(
            app.favorites.is_favourite(&subdir),
            "f should favourite a directory"
        );
        assert!(
            app.status_message.contains("Favourited"),
            "status: {:?}",
            app.status_message
        );
        // Directory is pinned at the top; highlight follows the re-sorted list.
        let target_key = crate::favorites::FavoritesStore::canonical_key(&subdir);
        let pos = app
            .picker_entries
            .iter()
            .position(|p| crate::favorites::FavoritesStore::canonical_key(p) == target_key)
            .unwrap();
        assert_eq!(app.picker_index, pos, "highlight follows the pinned entry");

        // Second press f -> unmark.
        handle_picker_event(&key(KeyCode::Char('f')), &mut app);
        assert!(
            !app.favorites.is_favourite(&subdir),
            "second f should unfavourite a directory"
        );
        assert!(
            app.status_message.contains("Unfavourited"),
            "status: {:?}",
            app.status_message
        );
    }

    #[test]
    fn picker_digit_on_file_favourite_loads_and_closes() {
        use tempfile::TempDir;
        let _env_guard = fav_lock().lock().unwrap();
        let xdg_dir = TempDir::new().unwrap();
        let _data_dir = DataDirIsolation::new(xdg_dir.path());

        let picker_tmp = TempDir::new().unwrap();
        let alpha = picker_tmp.path().join("alpha.ini");
        std::fs::write(&alpha, "[p2b8]\nbutton = B1.1\n").unwrap();
        let beta = picker_tmp.path().join("beta.ini");
        std::fs::write(&beta, "[p2b8]\nbutton = B1.2\n").unwrap();

        let mut app = App::new();
        app.favorites = crate::favorites::FavoritesStore::default();
        app.favorites.toggle(&alpha);
        app.favorites.toggle(&beta);
        app.picker_dir = picker_tmp.path().to_path_buf();
        app.showing_picker = true;
        app.refresh_picker_entries();

        // Slot order follows the sorted favourites list: alpha.ini (0), beta.ini (1).
        let favs = app.picker_entries_with_favourites();
        assert_eq!(favs.len(), 2);
        assert!(favs[0].ends_with("alpha.ini"));
        assert!(favs[1].ends_with("beta.ini"));

        // '1' opens favourite slot 1: patch loads, picker closes.
        app.picker_index = 0;
        handle_picker_event(&key(KeyCode::Char('1')), &mut app);
        assert!(!app.showing_picker, "digit on file favourite closes picker");
        assert!(app.patch.is_some(), "digit loads the favourite patch");
        assert!(
            app.selected_file
                .as_ref()
                .is_some_and(|p| p.ends_with("beta.ini")),
            "selected_file: {:?}",
            app.selected_file
        );
    }

    #[test]
    fn picker_digit_on_directory_favourite_navigates_in() {
        use tempfile::TempDir;
        let _env_guard = fav_lock().lock().unwrap();
        let xdg_dir = TempDir::new().unwrap();
        let _data_dir = DataDirIsolation::new(xdg_dir.path());

        let picker_tmp = TempDir::new().unwrap();
        let subdir = picker_tmp.path().join("subdir");
        std::fs::create_dir(&subdir).unwrap();
        std::fs::write(subdir.join("inner.ini"), "[p2b8]\nbutton = B1.1\n").unwrap();

        let mut app = App::new();
        app.favorites = crate::favorites::FavoritesStore::default();
        app.favorites.toggle(&subdir);
        app.picker_dir = picker_tmp.path().to_path_buf();
        app.showing_picker = true;
        app.refresh_picker_entries();

        // '0' on slot 0 (the directory favourite) navigates into it.
        handle_picker_event(&key(KeyCode::Char('0')), &mut app);
        assert!(app.showing_picker, "digit on directory keeps picker open");
        assert!(app.picker_dir.ends_with("subdir"));
        assert!(app.patch.is_none());
    }

    #[test]
    fn picker_digit_out_of_range_and_modifiers_are_noop() {
        use tempfile::TempDir;
        let _env_guard = fav_lock().lock().unwrap();
        let xdg_dir = TempDir::new().unwrap();
        let _data_dir = DataDirIsolation::new(xdg_dir.path());

        let picker_tmp = TempDir::new().unwrap();
        let alpha = picker_tmp.path().join("alpha.ini");
        std::fs::write(&alpha, "[p2b8]\nbutton = B1.1\n").unwrap();

        let mut app = App::new();
        app.favorites = crate::favorites::FavoritesStore::default();
        app.favorites.toggle(&alpha);
        app.picker_dir = picker_tmp.path().to_path_buf();
        app.showing_picker = true;
        app.refresh_picker_entries();

        // '9' has no slot: silent no-op, picker stays open.
        handle_picker_event(&key(KeyCode::Char('9')), &mut app);
        assert!(app.showing_picker);
        assert!(app.patch.is_none());
        assert!(app.selected_file.is_none());

        // Ctrl/Alt-held digits never fire (mirrors the f-handler guard).
        let ctrl_zero = KeyEvent::new(KeyCode::Char('0'), key_modifiers::CONTROL);
        handle_picker_event(&ctrl_zero, &mut app);
        assert!(app.showing_picker, "Ctrl+digit must not open a favourite");
        assert!(app.patch.is_none());
        let alt_zero = KeyEvent::new(KeyCode::Char('0'), key_modifiers::ALT);
        handle_picker_event(&alt_zero, &mut app);
        assert!(app.showing_picker, "Alt+digit must not open a favourite");
        assert!(app.patch.is_none());
    }

    // ==== Window keyboard path (task 2.6) ====
    //
    // winit key events convert to the neutral shape and run the same dispatch
    // as the terminal key path. These mirror the terminal tests through
    // `handle_window_key_event` so every binding keeps its meaning in the
    // window: shift groups, g-prefix, p/x, scale/split, s/o, Tab focus, Esc.

    use winit::event::ElementState;
    use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

    fn winit_key(named: NamedKey) -> WinitKey {
        WinitKey::Named(named)
    }

    fn winit_char(ch: &str) -> WinitKey {
        WinitKey::Character(ch.into())
    }

    fn window_press(key: &WinitKey, modifiers: ModifiersState, app: &mut App) -> bool {
        handle_window_key_event(key, ElementState::Pressed, modifiers, app)
    }

    #[test]
    fn from_winit_maps_character_and_named_keys() {
        let mapped = |k: &WinitKey, m: ModifiersState| {
            KeyEvent::from_winit_parts(k, ElementState::Pressed, m)
        };
        // Produced characters: shifted glyphs arrive as their symbol.
        assert_eq!(
            mapped(&winit_char("g"), ModifiersState::empty())
                .unwrap()
                .code,
            KeyCode::Char('g')
        );
        assert_eq!(
            mapped(&winit_char("G"), ModifiersState::SHIFT)
                .unwrap()
                .code,
            KeyCode::Char('G')
        );
        assert_eq!(
            mapped(&winit_char("?"), ModifiersState::SHIFT)
                .unwrap()
                .code,
            KeyCode::Char('?')
        );
        assert_eq!(
            mapped(&winit_char("+"), ModifiersState::SHIFT)
                .unwrap()
                .code,
            KeyCode::Char('+')
        );
        // Named keys map to the matching code; Shift+Tab becomes BackTab.
        for (named, code) in [
            (NamedKey::Enter, KeyCode::Enter),
            (NamedKey::Escape, KeyCode::Esc),
            (NamedKey::Backspace, KeyCode::Backspace),
            (NamedKey::Tab, KeyCode::Tab),
            (NamedKey::Space, KeyCode::Char(' ')),
            (NamedKey::ArrowUp, KeyCode::Up),
            (NamedKey::ArrowDown, KeyCode::Down),
            (NamedKey::ArrowLeft, KeyCode::Left),
            (NamedKey::ArrowRight, KeyCode::Right),
            (NamedKey::Home, KeyCode::Home),
            (NamedKey::End, KeyCode::End),
        ] {
            assert_eq!(
                mapped(&winit_key(named), ModifiersState::empty())
                    .unwrap()
                    .code,
                code
            );
        }
        assert_eq!(
            mapped(&winit_key(NamedKey::Tab), ModifiersState::SHIFT)
                .unwrap()
                .code,
            KeyCode::BackTab
        );
        // Control maps to ctrl+command (the handler treats the pair as one).
        let ctrl = mapped(&winit_char("c"), ModifiersState::CONTROL).unwrap();
        assert_eq!(ctrl.code, KeyCode::Char('c'));
        assert!(ctrl.modifiers.ctrl && ctrl.modifiers.command);
    }

    #[test]
    fn from_winit_filters_release_multi_char_and_unbound() {
        assert!(KeyEvent::from_winit_parts(
            &winit_char("g"),
            ElementState::Released,
            ModifiersState::empty()
        )
        .is_none());
        // Multi-character composition (IME/dead key) is not a binding.
        assert!(KeyEvent::from_winit_parts(
            &winit_char("ab"),
            ElementState::Pressed,
            ModifiersState::empty()
        )
        .is_none());
        // Unbound named keys and unidentified keys map to None.
        assert!(KeyEvent::from_winit_parts(
            &winit_key(NamedKey::PageDown),
            ElementState::Pressed,
            ModifiersState::empty()
        )
        .is_none());
        assert!(KeyEvent::from_winit_parts(
            &winit_key(NamedKey::Delete),
            ElementState::Pressed,
            ModifiersState::empty()
        )
        .is_none());
        assert!(KeyEvent::from_winit_parts(
            &WinitKey::Unidentified(winit::keyboard::NativeKey::Unidentified),
            ElementState::Pressed,
            ModifiersState::empty()
        )
        .is_none());
    }

    #[test]
    fn window_shift_groups_1_through_4() {
        let mut app = App::new();
        for (ch, expected) in [
            ('1', ShiftGroup::Group1),
            ('2', ShiftGroup::Group2),
            ('3', ShiftGroup::Group3),
            ('4', ShiftGroup::Group4),
        ] {
            assert!(!window_press(
                &winit_char(&ch.to_string()),
                ModifiersState::empty(),
                &mut app
            ));
            assert_eq!(app.active_shift, Some(expected));
        }
        assert!(!window_press(
            &winit_key(NamedKey::Escape),
            ModifiersState::empty(),
            &mut app
        ));
        assert_eq!(app.active_shift, None);
    }

    #[test]
    fn window_g_prefix_opens_graph_tile() {
        let mut app = app_with_fixture();
        assert!(!window_press(
            &winit_char("g"),
            ModifiersState::empty(),
            &mut app
        ));
        assert!(app.prefix.is_some(), "first g arms the prefix");
        assert!(!window_press(
            &winit_char("g"),
            ModifiersState::empty(),
            &mut app
        ));
        assert!(app.pane_holding(ViewType::Graph).is_some());
        assert!(app.prefix.is_none(), "prefix cleared on open");
        let graph = app.graph.as_ref().unwrap();
        assert!(!graph.nodes.is_empty(), "graph holds the patch's circuits");
        assert_eq!(app.graph_positions.len(), graph.nodes.len());
    }

    #[test]
    fn window_question_mark_opens_help() {
        let mut app = App::new();
        assert!(!window_press(
            &winit_char("?"),
            ModifiersState::SHIFT,
            &mut app
        ));
        assert!(app.showing_help);
    }

    #[test]
    fn window_plus_minus_cycle_scale() {
        let mut app = App::new();
        assert!(!window_press(
            &winit_char("-"),
            ModifiersState::empty(),
            &mut app
        ));
        assert_eq!(app.scale_factor, 0.75);
        assert_eq!(app.status_message, "Scaling: 75%");
        assert!(!window_press(
            &winit_char("+"),
            ModifiersState::empty(),
            &mut app
        ));
        assert_eq!(app.scale_factor, 1.0);
        assert_eq!(app.status_message, "Scaling: 100%");
        // Shift+plus is the other-pane route (no-op on the panels surface),
        // mirroring the terminal `+`/`-` handler.
        assert!(!window_press(
            &winit_char("+"),
            ModifiersState::SHIFT,
            &mut app
        ));
        assert_eq!(app.scale_factor, 1.0);
    }

    #[test]
    fn window_p_x_toggle_hovered_graph_node() {
        // `x` disables processing on the hovered node (mirrors the terminal
        // graph-surface test, on a fresh app because the rebuild reindexes).
        let mut app = app_with_graph();
        let node = app.graph.as_ref().unwrap().nodes[0].clone();
        app.hovered_graph_node = Some(0);
        assert!(!window_press(
            &winit_char("x"),
            ModifiersState::empty(),
            &mut app
        ));
        assert!(
            app.disabled_circuits
                .contains(&NodeId::circuit(&node.circuit, node.instance_index)),
            "hovered circuit should be disabled"
        );
        // `p` pins the hovered node (mirrors `graph_p_toggles_pin_not_pause`,
        // using the non-tip node so the pin is a real anchor).
        let mut app = app_with_graph();
        let node_count = app.graph.as_ref().unwrap().nodes.len();
        assert!(node_count >= 2, "fixture needs a non-tip node to toggle");
        let idx = node_count - 1;
        app.hovered_graph_node = Some(idx);
        let node = app.graph.as_ref().unwrap().nodes[idx].clone();
        assert!(!window_press(
            &winit_char("p"),
            ModifiersState::empty(),
            &mut app
        ));
        assert!(
            app.pinned.contains(&node.id),
            "hovered node should be pinned"
        );
        assert!(
            !app.processing_paused,
            "p must not pause on the graph surface"
        );
    }

    #[test]
    fn window_ctrl_c_quits() {
        let mut app = App::new();
        assert!(window_press(
            &winit_char("c"),
            ModifiersState::CONTROL,
            &mut app
        ));
    }

    #[test]
    fn window_shift_tab_cycles_focus_backward() {
        let mut app = app_with_source_navigation();
        open_viewer(&mut app);
        assert!(!window_press(
            &winit_char("g"),
            ModifiersState::empty(),
            &mut app
        ));
        assert!(!window_press(
            &winit_char("g"),
            ModifiersState::empty(),
            &mut app
        ));
        assert!(app.pane_holding(ViewType::Graph).is_some());
        // `g g` focuses the graph pane in the left big slot.
        assert_eq!(app.layout.focus, crate::panes::PaneId::BigLeft);
        // Shift+Tab cycles backward to the viewer pane.
        assert!(!window_press(
            &winit_key(NamedKey::Tab),
            ModifiersState::SHIFT,
            &mut app
        ));
        assert_eq!(app.layout.focus, crate::panes::PaneId::SmallTop);
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
    }

    #[test]
    fn window_esc_closes_help() {
        let mut app = App::new();
        window_press(&winit_char("?"), ModifiersState::SHIFT, &mut app);
        assert!(app.showing_help);
        let quit = window_press(
            &winit_key(NamedKey::Escape),
            ModifiersState::empty(),
            &mut app,
        );
        assert!(!quit);
        assert!(!app.showing_help);
    }

    #[test]
    fn window_unbound_keys_are_ignored() {
        let mut app = App::new();
        let before = (app.scale_factor, app.active_shift, app.showing_picker);
        assert!(!window_press(
            &winit_key(NamedKey::PageDown),
            ModifiersState::empty(),
            &mut app
        ));
        assert_eq!(
            (app.scale_factor, app.active_shift, app.showing_picker),
            before,
            "unbound key must not mutate app state"
        );
    }

    #[test]
    fn window_non_keyboard_events_do_not_quit() {
        // Close/redraw/modifier handling lives in main.rs's event loop, never
        // the keyboard quit path; each non-keyboard variant must hit the
        // `_ => false` arm of `handle_window_event`.
        let cases = [
            WindowEvent::CloseRequested,
            WindowEvent::RedrawRequested,
            WindowEvent::ModifiersChanged(winit::event::Modifiers::default()),
        ];
        for event in cases {
            let mut app = App::new();
            assert!(
                !handle_window_event(&event, ModifiersState::empty(), &mut app),
                "non-keyboard window event must not set the quit flag"
            );
        }
    }

    #[test]
    fn window_q_quits() {
        let mut app = App::new();
        assert!(window_press(
            &winit_char("q"),
            ModifiersState::empty(),
            &mut app
        ));
        // A plain `q` press quits and leaves the app unmutated otherwise
        // (the startup source viewer stays open).
        assert!(!app.showing_picker);
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        assert!(app.prefix.is_none());
        assert_eq!(app.active_shift, None);
    }

    #[test]
    fn window_l_opens_picker() {
        let mut app = app_with_fixture();
        assert!(!window_press(
            &winit_char("l"),
            ModifiersState::empty(),
            &mut app
        ));
        assert!(app.showing_picker, "l opens the file picker");
    }

    #[test]
    fn window_g_v_opens_source_viewer() {
        let mut app = app_with_fixture();
        assert!(!window_press(
            &winit_char("g"),
            ModifiersState::empty(),
            &mut app
        ));
        assert!(app.prefix.is_some(), "first g arms the prefix");
        assert!(!window_press(
            &winit_char("v"),
            ModifiersState::empty(),
            &mut app
        ));
        assert!(
            app.pane_holding(ViewType::SourceViewer).is_some(),
            "g v opens the source viewer"
        );
        assert!(
            app.layout.small_top.view == Some(ViewType::SourceViewer),
            "the viewer occupies a pane"
        );
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        assert!(app.prefix.is_none(), "prefix cleared on open");
    }

    #[test]
    fn window_e_opens_label_edit_overlay() {
        let mut app = app_with_fixture();
        app.hovered_component = Some(0);
        assert!(!window_press(
            &winit_char("e"),
            ModifiersState::empty(),
            &mut app
        ));
        assert!(
            app.editing.is_some(),
            "e opens the label edit overlay on the hovered component"
        );
    }

    #[test]
    fn window_esc_clears_armed_prefix() {
        let mut app = app_with_fixture();
        assert!(!window_press(
            &winit_char("g"),
            ModifiersState::empty(),
            &mut app
        ));
        assert!(app.prefix.is_some());
        assert!(!window_press(
            &winit_key(NamedKey::Escape),
            ModifiersState::empty(),
            &mut app
        ));
        assert!(app.prefix.is_none(), "Esc cancels the armed prefix");
    }

    #[test]
    fn physical_frame_toggles_skeleton_and_applies_pan_zoom() {
        let mut app = App::new();
        handle_physical_frame(
            &PhysicalFrame {
                skeleton_toggle: true,
                ..PhysicalFrame::default()
            },
            &mut app,
        );
        assert!(app.physical_show_skeleton);
        assert_eq!(app.status_message, "Skeleton: on");

        handle_physical_frame(
            &PhysicalFrame {
                pan_delta: (2.0, -3.0),
                ..PhysicalFrame::default()
            },
            &mut app,
        );
        assert_eq!(app.physical_offset, (2.0, -3.0));

        let before = app.physical_zoom;
        handle_physical_frame(
            &PhysicalFrame {
                zoom: Some((2.0, (5.0, 5.0))),
                ..PhysicalFrame::default()
            },
            &mut app,
        );
        // The frame clamps the factor by MAX_ZOOM_STEP before applying it and
        // the result by the supported zoom range (D5).
        let factor = 2.0_f32.clamp(1.0 / MAX_ZOOM_STEP, MAX_ZOOM_STEP);
        assert!(
            (app.physical_zoom
                - (before * factor).clamp(
                    crate::physical::ZOOM_MIN as f32,
                    crate::physical::ZOOM_MAX as f32,
                ))
            .abs()
                < 1e-6
        );
        assert_eq!(app.scale_factor, app.physical_zoom);
    }

    #[test]
    fn viewer_frame_scroll_moves_source_scroll() {
        let mut app = app_with_source_navigation();
        handle_viewer_frame(&ViewerFrame { scroll_delta: 3.0 }, &mut app);
        assert_eq!(app.source_scroll, 3);
        handle_viewer_frame(&ViewerFrame { scroll_delta: -2.0 }, &mut app);
        assert_eq!(app.source_scroll, 1);
    }

    #[test]
    fn picker_frame_hover_and_click_map_to_app() {
        let mut app = picker_app_at("fixtures/picker_test");
        handle_picker_frame(
            &PickerFrame {
                hovered: Some(1),
                pointer_moved: true,
                ..PickerFrame::default()
            },
            &mut app,
        );
        assert_eq!(app.picker_index, 1);
        // Clicking the patch_a.ini entry loads it and closes the picker.
        let idx = picker_index_of(&app, "patch_a.ini");
        handle_picker_frame(
            &PickerFrame {
                clicked: Some(idx),
                ..PickerFrame::default()
            },
            &mut app,
        );
        assert!(!app.showing_picker);
        assert_eq!(app.patch.as_ref().unwrap().name, "patch_a");
    }

    #[test]
    fn picker_frame_hover_ignored_while_pointer_is_still() {
        let mut app = picker_app_at("fixtures/picker_test");
        app.picker_index = 0;
        // A resting pointer must not fight keyboard navigation.
        handle_picker_frame(
            &PickerFrame {
                hovered: Some(2),
                pointer_moved: false,
                ..PickerFrame::default()
            },
            &mut app,
        );
        assert_eq!(
            app.picker_index, 0,
            "still pointer does not move the cursor"
        );
        // A moving pointer (or a click) applies the hover.
        handle_picker_frame(
            &PickerFrame {
                hovered: Some(2),
                pointer_moved: true,
                ..PickerFrame::default()
            },
            &mut app,
        );
        assert_eq!(app.picker_index, 2);
    }

    #[test]
    fn picker_frame_scroll_moves_cursor_within_bounds() {
        let mut app = picker_app_at("fixtures/picker_test");
        let len = app.picker_entries.len();
        assert!(len >= 2, "fixture listing: {:?}", app.picker_entries);
        handle_picker_frame(
            &PickerFrame {
                scroll: 1,
                ..PickerFrame::default()
            },
            &mut app,
        );
        assert_eq!(app.picker_index, 1, "wheel down steps the cursor down");
        for _ in 0..len + 3 {
            handle_picker_frame(
                &PickerFrame {
                    scroll: 1,
                    ..PickerFrame::default()
                },
                &mut app,
            );
        }
        assert_eq!(app.picker_index, len - 1, "clamped at the bottom");
        handle_picker_frame(
            &PickerFrame {
                scroll: -1,
                ..PickerFrame::default()
            },
            &mut app,
        );
        assert_eq!(app.picker_index, len - 2);
        for _ in 0..len + 3 {
            handle_picker_frame(
                &PickerFrame {
                    scroll: -1,
                    ..PickerFrame::default()
                },
                &mut app,
            );
        }
        assert_eq!(app.picker_index, 0, "clamped at the top");
    }

    #[test]
    fn picker_f_appends_while_filter_latched_without_touching_favourites() {
        use tempfile::TempDir;
        let _env_guard = fav_lock().lock().unwrap();
        let xdg_dir = TempDir::new().unwrap();
        let _data_dir = DataDirIsolation::new(xdg_dir.path());

        let mut app = picker_app_at("fixtures/picker_test");
        handle_picker_event(&ctrl_f_key(), &mut app);
        // Highlight a real entry so a favourite toggle would have a target.
        app.picker_index = picker_index_of(&app, "patch_a.ini");
        let before = app.favorites.favourites.clone();
        // `fader`/`filter` contain f and F: both must append, never toggle.
        type_picker_chars(&mut app, "fFf");
        assert_eq!(app.picker_filter, "fFf");
        assert!(app.picker_filter_active);
        assert_eq!(
            app.favorites.favourites, before,
            "f while latched must not touch the favourites store"
        );
        assert!(app.showing_picker, "appending never closes the picker");
    }

    #[test]
    fn picker_f_toggles_favourite_while_filter_is_off() {
        use tempfile::TempDir;
        let _env_guard = fav_lock().lock().unwrap();
        let xdg_dir = TempDir::new().unwrap();
        let _data_dir = DataDirIsolation::new(xdg_dir.path());

        let mut app = picker_app_at("fixtures/picker_test");
        assert!(!app.picker_filter_active);
        app.picker_index = picker_index_of(&app, "patch_a.ini");
        handle_picker_event(&key(KeyCode::Char('f')), &mut app);
        assert!(!app.picker_filter_active, "f must not latch while off");
        assert!(app.picker_filter.is_empty(), "f is not appended while off");
        assert_eq!(app.favorites.favourites.len(), 1, "f toggles the entry");
        assert!(
            app.status_message.starts_with("Favourited"),
            "status: {:?}",
            app.status_message
        );
    }

    #[test]
    fn picker_typing_with_filter_off_auto_latches_and_narrows() {
        let mut app = picker_app_at("fixtures/picker_test");
        assert!(!app.picker_filter_active);
        handle_picker_event(&key(KeyCode::Char('p')), &mut app);
        assert!(app.picker_filter_active, "typing auto-latches the filter");
        assert_eq!(app.picker_filter, "p");
        let names: Vec<String> = app
            .picker_entries
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        assert!(
            names.iter().any(|n| n.ends_with("patch_a.ini")),
            "matching entry kept: {names:?}"
        );
        assert!(
            !names.iter().any(|n| n.ends_with("readme.txt")),
            "non-matching file narrowed out: {names:?}"
        );
        assert!(
            !names.iter().any(|n| n.ends_with("subdir")),
            "non-matching dir narrowed out: {names:?}"
        );
        // The `..` sentinel stays visible for up-navigation.
        assert!(app.picker_entries.iter().any(|p| is_picker_parent_entry(p)));
    }

    #[test]
    fn picker_q_with_filter_off_neither_latches_nor_appends() {
        let mut app = picker_app_at("fixtures/picker_test");
        let before = app.picker_entries.clone();
        let quit = handle_picker_event(&key(KeyCode::Char('q')), &mut app);
        assert!(!quit, "q in the picker never quits");
        assert!(!app.picker_filter_active, "q must not auto-latch");
        assert!(app.picker_filter.is_empty(), "q must not be appended");
        assert_eq!(app.picker_entries, before, "listing unchanged");
        assert!(app.showing_picker);
    }
}
