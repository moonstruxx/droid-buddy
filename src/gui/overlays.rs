//! Overlays surface (task 2.5): validation modal, select-state menu,
//! label editor, diff surface, and latency optimizer, ported from
//! `ui.rs::render_validation_modal` / `render_select_menu` / `render_overlay`
//! / `render_optimizer_pane` (and the diff report rendering) to egui draw
//! routines.
//!
//! Each overlay follows the other surface pattern: a fully-resolved pure-data
//! payload built each frame, a draw routine that only paints it, and pure
//! helpers that keep the status/row logic testable headless.

use crate::theme::Color;
use egui::{Context, Painter, Pos2, Rect, Vec2};

use crate::validation::{Severity, ValidationIssue};

// ── Validation modal ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ValidationRow {
    pub location: String,
    pub severity: Severity,
    pub code: String,
    pub message: String,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ValidationSpec {
    pub title: String,
    pub hint: String,
    pub rows: Vec<ValidationRow>,
    pub empty_message: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ValidationFrame {
    pub hovered: Option<usize>,
}

pub(crate) fn validation_spec(issues: &[ValidationIssue], cursor: usize) -> ValidationSpec {
    let count = issues.len();
    let err = issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .count();
    let warn = issues
        .iter()
        .filter(|i| i.severity == Severity::Warning)
        .count();
    let hint = count.saturating_sub(err + warn);
    let title = if count == 0 {
        " Validation (0) ".to_string()
    } else {
        format!(" Validation ({count}) {err}E {warn}W {hint}H ")
    };
    let hint_str = " e:toggle j/k:navigate Enter:jump Esc:close ".to_string();
    if count == 0 {
        return ValidationSpec {
            title,
            hint: hint_str,
            rows: vec![],
            empty_message: Some("No validation issues".to_string()),
        };
    }
    let cursor = cursor.min(count.saturating_sub(1));
    let mut rows = Vec::with_capacity(count);
    for (idx, issue) in issues.iter().enumerate() {
        let loc = format!("L{}:{}", issue.span.line + 1, issue.span.col_start + 1);
        rows.push(ValidationRow {
            location: loc,
            severity: issue.severity,
            code: issue.code.clone(),
            message: issue.message.clone(),
            selected: idx == cursor,
        });
    }
    ValidationSpec {
        title,
        hint: hint_str,
        rows,
        empty_message: None,
    }
}

pub(crate) fn paint_validation_modal(
    painter: &Painter,
    canvas: Vec2,
    _ctx: &Context,
    spec: Option<&ValidationSpec>,
) -> ValidationFrame {
    let Some(spec) = spec else {
        return ValidationFrame::default();
    };
    let theme = crate::theme::active();
    // Canvas-relative centred sizing, the same logic `ui.rs` used.
    let cw = (canvas.x * 0.60).clamp(24.0 * 6.0, 80.0 * 6.0);
    let ch = (canvas.y * 0.70).clamp(10.0 * 12.0, 40.0 * 12.0);
    let rect = Rect::from_center_size(
        Pos2::new(canvas.x / 2.0, canvas.y / 2.0),
        Vec2::new(cw.min(canvas.x - 8.0), ch.min(canvas.y - 8.0)),
    );
    painter.rect_filled(rect, 8.0, rgb(theme.muted));
    painter.rect(
        rect,
        8.0,
        egui::Color32::TRANSPARENT,
        egui::Stroke::new(1.5, rgb(theme.validation_modal_border)),
        egui::StrokeKind::Inside,
    );
    // Title
    painter.text(
        rect.min + egui::vec2(8.0, 6.0),
        egui::Align2::LEFT_TOP,
        &spec.title,
        egui::FontId::proportional(12.0),
        rgb(theme.text),
    );
    painter.text(
        rect.min + egui::vec2(8.0, rect.height() - 14.0),
        egui::Align2::LEFT_TOP,
        &spec.hint,
        egui::FontId::proportional(10.0),
        rgb(theme.text),
    );
    let inner_top = rect.min.y + 24.0;
    let inner_bottom = rect.max.y - 18.0;
    if let Some(msg) = &spec.empty_message {
        paint_empty_message(painter, rect, msg, rgb(theme.text));
        return ValidationFrame::default();
    }
    let row_h = 16.0;
    let mut row_y = inner_top;
    let sev_color = |s: Severity| match s {
        Severity::Error => theme.validation_error,
        Severity::Warning => theme.validation_warning,
        Severity::Hint => theme.validation_hint,
    };
    for row in &spec.rows {
        if row_y + row_h > inner_bottom {
            break;
        }
        if row.selected {
            let row_rect = Rect::from_min_size(
                Pos2::new(rect.min.x + 4.0, row_y),
                Vec2::new(rect.width() - 8.0, row_h),
            );
            painter.rect_filled(row_rect, 2.0, rgb(theme.validation_selected_bg));
        }
        let sev_label = match row.severity {
            Severity::Error => "E",
            Severity::Warning => "W",
            Severity::Hint => "H",
        };
        let text = format!(
            "{} [{}] [{}] {}",
            row.location, sev_label, row.code, row.message
        );
        let fg = if row.selected {
            rgb(theme.text)
        } else {
            rgb(sev_color(row.severity)).gamma_multiply(0.85)
        };
        painter.text(
            Pos2::new(rect.min.x + 8.0, row_y + 1.0),
            egui::Align2::LEFT_TOP,
            text,
            egui::FontId::monospace(11.0),
            fg,
        );
        row_y += row_h;
    }
    ValidationFrame::default()
}

// ── Shared modal frame ───────────────────────────────────────────────────────

/// The centred modal panel the select menu and the help modal share: a muted
/// fill inside the validation-modal border, 70 % of the canvas height (clamped
/// to the row band) and the caller's width, both kept inside the canvas by a
/// 4 pt margin. Returns the panel rect the caller paints its title and rows
/// into.
fn modal_frame(painter: &Painter, canvas: Vec2, width: f32) -> Rect {
    let t = crate::theme::active();
    let ch = (canvas.y * 0.70).clamp(10.0 * 12.0, 40.0 * 12.0);
    let rect = Rect::from_center_size(
        Pos2::new(canvas.x / 2.0, canvas.y / 2.0),
        Vec2::new(width.min(canvas.x - 8.0), ch.min(canvas.y - 8.0)),
    );
    painter.rect_filled(rect, 8.0, rgb(t.muted));
    painter.rect(
        rect,
        8.0,
        egui::Color32::TRANSPARENT,
        egui::Stroke::new(1.5, rgb(t.validation_modal_border)),
        egui::StrokeKind::Inside,
    );
    rect
}

// ── Select-state menu ────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SelectRow {
    pub signal: String,
    pub kind_label: String,
    pub usage: usize,
    pub candidates: String,
    pub current: String,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SelectMenuSpec {
    pub title: String,
    pub hint: String,
    pub rows: Vec<SelectRow>,
    pub empty_message: Option<String>,
}

pub(super) fn paint_select_menu(
    painter: &Painter,
    canvas: Vec2,
    _ctx: &Context,
    spec: Option<&SelectMenuSpec>,
) {
    let Some(spec) = spec else {
        return;
    };
    let t = crate::theme::active();
    let cw = (canvas.x * 0.60).clamp(24.0 * 6.0, 80.0 * 6.0);
    let rect = modal_frame(painter, canvas, cw);
    painter.text(
        rect.min + egui::vec2(8.0, 6.0),
        egui::Align2::LEFT_TOP,
        &spec.title,
        egui::FontId::proportional(12.0),
        rgb(t.text),
    );
    painter.text(
        rect.min + egui::vec2(8.0, rect.height() - 14.0),
        egui::Align2::LEFT_TOP,
        &spec.hint,
        egui::FontId::proportional(10.0),
        rgb(t.text),
    );
    if let Some(msg) = &spec.empty_message {
        paint_empty_message(painter, rect, msg, rgb(t.text));
        return;
    }
    let mut y = rect.min.y + 24.0;
    let bottom = rect.max.y - 18.0;
    for row in &spec.rows {
        if y + 16.0 > bottom {
            break;
        }
        if row.selected {
            let r = Rect::from_min_size(
                Pos2::new(rect.min.x + 4.0, y),
                Vec2::new(rect.width() - 8.0, 16.0),
            );
            painter.rect_filled(r, 2.0, rgb(t.validation_selected_bg));
        }
        let prefix = if row.selected { "▶ " } else { "  " };
        let text = format!(
            "{prefix}{} [{}] x{}  candidates: {}  current: {}",
            row.signal, row.kind_label, row.usage, row.candidates, row.current
        );
        painter.text(
            Pos2::new(rect.min.x + 8.0, y + 1.0),
            egui::Align2::LEFT_TOP,
            text,
            egui::FontId::monospace(10.0),
            rgb(t.text),
        );
        y += 16.0;
    }
}

// ── Help modal ───────────────────────────────────────────────────────────────

pub(super) fn paint_help(painter: &Painter, canvas: Vec2, view: crate::help::HelpView) {
    let t = crate::theme::active();
    let cw = (canvas.x * 0.50).clamp(24.0 * 6.0, 80.0 * 6.0);
    let rect = modal_frame(painter, canvas, cw);
    painter.text(
        rect.min + egui::vec2(8.0, 6.0),
        egui::Align2::LEFT_TOP,
        view.title(),
        egui::FontId::proportional(12.0),
        rgb(t.text),
    );
    let mut y = rect.min.y + 24.0;
    for (key, action) in crate::help::keybindings(view) {
        if y + 14.0 > rect.max.y - 8.0 {
            break;
        }
        painter.text(
            Pos2::new(rect.min.x + 8.0, y),
            egui::Align2::LEFT_TOP,
            format!("{key}  {action}"),
            egui::FontId::monospace(10.0),
            rgb(t.text),
        );
        y += 14.0;
    }
}

// ── Label editor ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LabelEditSpec {
    pub draft: String,
    pub hint: String,
    pub hue: Option<Color>,
}

pub(super) fn paint_label_editor(
    painter: &Painter,
    canvas: Vec2,
    _ctx: &Context,
    spec: Option<&LabelEditSpec>,
) {
    let Some(spec) = spec else {
        return;
    };
    let t = crate::theme::active();
    let hue = spec.hue.map_or_else(|| rgb(t.text), rgb);
    let cw = (canvas.x * 0.60).clamp(40.0 * 6.0, 70.0 * 6.0);
    let rect = Rect::from_center_size(
        Pos2::new(canvas.x / 2.0, canvas.y / 2.0),
        Vec2::new(cw.min(canvas.x - 8.0), 80.0),
    );
    painter.rect_filled(rect, 8.0, rgb(t.muted));
    painter.rect(
        rect,
        8.0,
        egui::Color32::TRANSPARENT,
        egui::Stroke::new(1.5, hue),
        egui::StrokeKind::Inside,
    );
    painter.text(
        rect.min + egui::vec2(8.0, 6.0),
        egui::Align2::LEFT_TOP,
        " Edit Label ",
        egui::FontId::proportional(12.0),
        hue,
    );
    let input = format!("{}▌", spec.draft);
    painter.text(
        rect.min + egui::vec2(8.0, 28.0),
        egui::Align2::LEFT_TOP,
        input,
        egui::FontId::monospace(13.0),
        rgb(t.text),
    );
    painter.text(
        rect.min + egui::vec2(8.0, 52.0),
        egui::Align2::LEFT_TOP,
        &spec.hint,
        egui::FontId::proportional(10.0),
        hue,
    );
}

// ── Diff surface ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DiffSpec {
    pub title: String,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
}

pub(super) fn paint_diff_surface(
    painter: &Painter,
    canvas: Vec2,
    _ctx: &Context,
    spec: Option<&DiffSpec>,
) {
    let Some(spec) = spec else {
        return;
    };
    let t = crate::theme::active();
    let origin = Pos2::ZERO;
    // The dialog paints an opaque card anchored at the window origin. A
    // full-canvas fill would hide the graph this overlay is coloring, and the
    // old translucent wash left the text unreadable over the panels.
    let sections: [(&str, &Vec<String>, Color); 3] = [
        ("Added", &spec.added, t.graph_edge_diff_added),
        ("Removed", &spec.removed, t.graph_edge_diff_removed),
        ("Changed", &spec.changed, t.graph_edge_diff_added),
    ];
    let mut body_h = 0.0;
    for (_, items, _) in &sections {
        if items.is_empty() {
            continue;
        }
        body_h += 16.0 + 14.0 * items.len().min(12) as f32 + 6.0;
    }
    let empty = body_h == 0.0;
    let card_w = (canvas.x - 16.0)
        .clamp(24.0 * 8.0, 80.0 * 8.0)
        .min(canvas.x - 8.0);
    let card_h = (26.0 + if empty { 24.0 } else { body_h } + 8.0).min(canvas.y - 8.0);
    let card = Rect::from_min_size(origin + egui::vec2(4.0, 4.0), Vec2::new(card_w, card_h));
    painter.rect_filled(card, 6.0, rgb(t.muted));
    painter.rect(
        card,
        6.0,
        egui::Color32::TRANSPARENT,
        egui::Stroke::new(1.0, rgb(t.validation_modal_border)),
        egui::StrokeKind::Inside,
    );
    painter.text(
        card.min + egui::vec2(8.0, 6.0),
        egui::Align2::LEFT_TOP,
        &spec.title,
        egui::FontId::proportional(12.0),
        rgb(t.text),
    );
    if empty {
        painter.text(
            card.center(),
            egui::Align2::CENTER_CENTER,
            "No differences",
            egui::FontId::proportional(12.0),
            rgb(t.text),
        );
        return;
    }
    let mut y = card.min.y + 26.0;
    for (label, items, color) in &sections {
        if items.is_empty() {
            continue;
        }
        painter.text(
            Pos2::new(card.min.x + 8.0, y),
            egui::Align2::LEFT_TOP,
            label,
            egui::FontId::proportional(11.0),
            rgb(*color),
        );
        y += 16.0;
        for item in items.iter().take(12) {
            if y + 14.0 > card.max.y - 8.0 {
                break;
            }
            painter.text(
                Pos2::new(card.min.x + 16.0, y),
                egui::Align2::LEFT_TOP,
                item,
                egui::FontId::monospace(10.0),
                rgb(t.text),
            );
            y += 14.0;
        }
        y += 6.0;
    }
}

// ── Latency optimizer ────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OptimizerRow {
    pub label: String,
    pub weighted_obj: f32,
    pub avg_before: f32,
    pub avg_after: f32,
    pub max_before: f32,
    pub max_after: f32,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OptimizerSpec {
    pub header: String,
    pub hint: String,
    pub rows: Vec<OptimizerRow>,
    pub empty_message: Option<String>,
}

pub(super) fn paint_optimizer(painter: &Painter, pane: Rect, spec: Option<&OptimizerSpec>) {
    let Some(spec) = spec else {
        return;
    };
    let t = crate::theme::active();
    // The optimizer owns its pane: fill the whole region rather than floating a
    // card over other panes (spec "No overlay card"). The preview recolors the
    // graph latency ramp in the neighbouring pane, so the fill stays inside
    // this pane's clip.
    painter.rect_filled(pane, 0.0, rgb(t.muted));
    painter.text(
        pane.min + egui::vec2(8.0, 6.0),
        egui::Align2::LEFT_TOP,
        &spec.header,
        egui::FontId::proportional(12.0),
        rgb(t.text),
    );
    if let Some(msg) = &spec.empty_message {
        paint_empty_message(painter, pane, msg, rgb(t.text));
        return;
    }
    let mut y = pane.min.y + 24.0;
    for row in spec.rows.iter().take(12) {
        if y + 16.0 > pane.max.y - 18.0 {
            break;
        }
        if row.selected {
            let r = Rect::from_min_size(
                Pos2::new(pane.min.x + 2.0, y),
                Vec2::new((pane.width() - 4.0).max(0.0), 16.0),
            );
            painter.rect_filled(r, 2.0, rgb(t.optimizer_selected_bg));
        }
        let text = format!(
            "{} obj {:.2} · avg {:.2}→{:.2} · max {:.2}→{:.2}",
            row.label,
            row.weighted_obj,
            row.avg_before,
            row.avg_after,
            row.max_before,
            row.max_after
        );
        let color = t.text;
        painter.text(
            Pos2::new(pane.min.x + 8.0, y + 1.0),
            egui::Align2::LEFT_TOP,
            text,
            egui::FontId::monospace(10.0),
            rgb(color),
        );
        y += 16.0;
    }
    painter.text(
        Pos2::new(pane.min.x + 8.0, pane.max.y - 14.0),
        egui::Align2::LEFT_TOP,
        &spec.hint,
        egui::FontId::proportional(10.0),
        rgb(t.text),
    );
}

fn rgb(color: Color) -> egui::Color32 {
    crate::theme::active().egui_color(color)
}

/// Empty-state message: the surface's body text centered in the region it owns.
/// Shared by every overlay whose row list collapses to a single hint line, so the
/// empty states cannot drift apart.
fn paint_empty_message(painter: &Painter, area: Rect, msg: &str, color: egui::Color32) {
    painter.text(
        area.center(),
        egui::Align2::CENTER_CENTER,
        msg,
        egui::FontId::proportional(12.0),
        color,
    );
}

// ── MIDI upload (confirm modal + waiting bar) ───────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UploadConfirmSpec {
    pub title: String,
    pub bytes_line: String,
    pub transport_line: String,
    pub missing: Vec<String>,
    pub can_send: bool,
    pub hint: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UploadFrame {
    pub hovered: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UploadProgressSpec {
    pub title: String,
    pub status_line: String,
    pub spinner: char,
    pub elapsed: std::time::Duration,
    pub hint: String,
}

/// Indeterminate waiting-bar block position: a triangle wave over `width`
/// cells at 5 cells/s, so the block bounces instead of wrapping (MIDI yields
/// no progress bytes, so a determinate fill would be theater).
pub fn waiting_bar_pos(elapsed: std::time::Duration, width: usize) -> usize {
    if width == 0 {
        return 0;
    }
    let period = (width.max(1) * 2) as u128;
    let phase = (elapsed.as_millis() / 200) % period.max(1);
    let pos = if phase < width as u128 {
        phase
    } else {
        period - 1 - phase
    };
    pos as usize
}

fn upload_card_rect(canvas: Vec2) -> Rect {
    let cw = (canvas.x * 0.60).clamp(24.0 * 6.0, 80.0 * 6.0);
    let ch: f32 = 9.0 * 12.0;
    Rect::from_center_size(
        Pos2::new(canvas.x / 2.0, canvas.y / 2.0),
        Vec2::new(cw.min(canvas.x - 8.0), ch.min(canvas.y - 8.0)),
    )
}

/// Shared chrome for the two upload surfaces (confirm and in-flight progress):
/// the card frame at the fixed size, its fill, its border and the title line.
/// Returns the card rect after painting it, or `None` when there is no spec —
/// the painters then return an empty frame. The two surfaces drew this prologue
/// line for line before, so a chrome change had to be made twice.
fn upload_card(painter: &Painter, canvas: Vec2, title: &str) -> Rect {
    let t = crate::theme::active();
    let rect = upload_card_rect(canvas);
    painter.rect_filled(rect, 8.0, rgb(t.muted));
    painter.rect(
        rect,
        8.0,
        egui::Color32::TRANSPARENT,
        egui::Stroke::new(1.5, rgb(t.validation_modal_border)),
        egui::StrokeKind::Inside,
    );
    painter.text(
        rect.min + egui::vec2(8.0, 6.0),
        egui::Align2::LEFT_TOP,
        title,
        egui::FontId::proportional(12.0),
        rgb(t.text),
    );
    rect
}

pub(crate) fn paint_upload_confirm(
    painter: &Painter,
    canvas: Vec2,
    _ctx: &Context,
    spec: Option<&UploadConfirmSpec>,
) -> UploadFrame {
    let frame = UploadFrame { hovered: None };
    let Some(spec) = spec else {
        return frame;
    };
    let t = crate::theme::active();
    let rect = upload_card(painter, canvas, &spec.title);
    let mut y = rect.min.y + 28.0;
    for line in std::iter::once(&spec.bytes_line)
        .chain(std::iter::once(&spec.transport_line))
        .chain(spec.missing.iter())
    {
        if y + 14.0 > rect.max.y - 18.0 {
            break;
        }
        painter.text(
            Pos2::new(rect.min.x + 8.0, y),
            egui::Align2::LEFT_TOP,
            line,
            egui::FontId::monospace(11.0),
            rgb(t.text),
        );
        y += 14.0;
    }
    painter.text(
        rect.min + egui::vec2(8.0, rect.height() - 14.0),
        egui::Align2::LEFT_TOP,
        &spec.hint,
        egui::FontId::proportional(10.0),
        rgb(t.text),
    );
    frame
}

pub(crate) fn paint_upload_progress(
    painter: &Painter,
    canvas: Vec2,
    _ctx: &Context,
    spec: Option<&UploadProgressSpec>,
) -> UploadFrame {
    let frame = UploadFrame { hovered: None };
    let Some(spec) = spec else {
        return frame;
    };
    let t = crate::theme::active();
    let rect = upload_card(painter, canvas, &spec.title);
    painter.text(
        Pos2::new(rect.min.x + 8.0, rect.min.y + 28.0),
        egui::Align2::LEFT_TOP,
        format!("{} {}", spec.spinner, spec.status_line),
        egui::FontId::monospace(11.0),
        rgb(t.text),
    );
    // Indeterminate waiting bar: outline + one bouncing block.
    let bar = Rect::from_min_size(
        Pos2::new(rect.min.x + 8.0, rect.min.y + 48.0),
        Vec2::new((rect.width() - 16.0).max(24.0), 10.0),
    );
    painter.rect(
        bar,
        2.0,
        egui::Color32::TRANSPARENT,
        egui::Stroke::new(1.0, rgb(t.text)),
        egui::StrokeKind::Inside,
    );
    let cells = ((bar.width() - 4.0) / 8.0).floor().max(1.0) as usize;
    let pos = waiting_bar_pos(spec.elapsed, cells);
    let block = Rect::from_min_size(
        Pos2::new(bar.min.x + 2.0 + pos as f32 * 8.0, bar.min.y + 2.0),
        Vec2::new(6.0, bar.height() - 4.0),
    );
    painter.rect_filled(block, 1.0, rgb(t.text));
    painter.text(
        rect.min + egui::vec2(8.0, rect.height() - 14.0),
        egui::Align2::LEFT_TOP,
        &spec.hint,
        egui::FontId::proportional(10.0),
        rgb(t.text),
    );
    frame
}

// ── App → Spec builders (window-shell dispatch contract) ─────────────────────
//
// These resolve live `App` state into the same fully-formed payloads the
// `paint_*` routines above draw. The window shell's overlay dispatch consumes
// them (follow-up task); until a caller lands, unused warnings are expected.

/// Select-state menu payload, or `None` while the select overlay is closed.
pub(crate) fn select_menu_spec(app: &crate::app::App) -> Option<SelectMenuSpec> {
    let state = app.select_state.as_ref()?;
    let count = state.signals.len();
    let title = format!(" Select state ({count}) ");
    let hint = " j/k:navigate [/]:cycle Esc:clear ".to_string();
    if count == 0 {
        return Some(SelectMenuSpec {
            title,
            hint,
            rows: vec![],
            empty_message: Some("No select signals".to_string()),
        });
    }
    let cursor = state.cursor.min(count.saturating_sub(1));
    let rows = state
        .signals
        .iter()
        .enumerate()
        .map(|(idx, signal)| {
            let kind_label = match signal.kind {
                crate::patch::SelectSignalKind::Register => "register",
                crate::patch::SelectSignalKind::Cable => "cable",
            };
            let candidates = signal
                .candidates
                .iter()
                .map(|c| format!("{}", c.value))
                .collect::<Vec<_>>()
                .join(", ");
            let current = state
                .state
                .get(&signal.signal)
                .copied()
                .map_or_else(|| "-".to_string(), |v| format!("{v}"));
            SelectRow {
                signal: signal.signal.clone(),
                kind_label: kind_label.to_string(),
                usage: signal.usage,
                candidates,
                current,
                selected: idx == cursor,
            }
        })
        .collect();
    Some(SelectMenuSpec {
        title,
        hint,
        rows,
        empty_message: None,
    })
}

/// Label-editor payload, or `None` while no inline edit is open.
pub(crate) fn label_edit_spec(app: &crate::app::App) -> Option<LabelEditSpec> {
    let editing = app.editing.as_ref()?;
    // The window is always wide, so the full status line always fits; the
    // terminal's narrow fallback has no equivalent here.
    let settings = crate::config::load(&crate::theme::canonical_theme_name, crate::theme::THEMES);
    let layers_enabled = settings.labels.layers_enabled;
    let max_shift_layer = settings.labels.max_shift_layer;
    let status = app
        .editing_status_line(layers_enabled, max_shift_layer)
        .unwrap_or_default();
    let max = max_shift_layer.clamp(1, 8);
    let suffix = match &editing.kind {
        crate::app::EditKind::Hw { .. } if layers_enabled => {
            format!(" | 1..{max} layer")
        }
        _ => String::new(),
    };
    let hint = format!("{status} | Enter save | Esc cancel{suffix}");
    let hue = app
        .editing_hue_token()
        .as_deref()
        .map(crate::theme::modifier_hue);
    Some(LabelEditSpec {
        draft: editing.draft.clone(),
        hint,
        hue,
    })
}

/// Latency-optimizer payload, or `None` while the optimizer pane is closed.
pub(crate) fn optimizer_spec(app: &crate::app::App) -> Option<OptimizerSpec> {
    let state = app.optimizer.as_ref()?;
    let count = state.candidates.len();
    let weight_label = if state.weight == 0.0 {
        "w = 0.0 (min-sum)".to_string()
    } else if state.weight == 1.0 {
        "w = 1.0 (min-max)".to_string()
    } else {
        format!("w = {:.1}", state.weight)
    };
    let header = format!(" Optimizer ({count}) · {weight_label} ");
    let hint = " j/k select · Enter preview · r restore · s export · Esc close ".to_string();
    if count == 0 {
        return Some(OptimizerSpec {
            header,
            hint,
            rows: vec![],
            empty_message: Some("No candidate orderings".to_string()),
        });
    }
    let cursor = state.cursor.min(count.saturating_sub(1));
    let rows = state
        .candidates
        .iter()
        .enumerate()
        .map(|(idx, candidate)| {
            let marker = if idx == cursor { "▶ " } else { "   " };
            // Weighted objective `(1-w)*avg + w*max` on the after summary,
            // the same formula `Weighted(w)` sorted the candidates by.
            let weighted_obj =
                (1.0 - state.weight) * candidate.after.avg + state.weight * candidate.after.max;
            OptimizerRow {
                label: format!("{marker}{}", candidate.label),
                weighted_obj,
                avg_before: candidate.before.avg,
                avg_after: candidate.after.avg,
                max_before: candidate.before.max,
                max_after: candidate.after.max,
                selected: idx == cursor,
            }
        })
        .collect();
    Some(OptimizerSpec {
        header,
        hint,
        rows,
        empty_message: None,
    })
}

/// Upload-confirm payload, `None` while the modal is closed. The `y` hint
/// is offered only when the probed transport has a send path; otherwise the
/// spec carries the missing reasons instead.
pub(crate) fn upload_confirm_spec(app: &crate::app::App) -> Option<UploadConfirmSpec> {
    let confirm = app.upload_modal.as_ref()?;
    let can_send = confirm.transport.can_send();
    let hint = if can_send {
        " y:send n/Esc:cancel ".to_string()
    } else {
        " n/Esc:cancel ".to_string()
    };
    Some(UploadConfirmSpec {
        title: " Upload patch to DROID ".to_string(),
        bytes_line: format!(
            "{} bytes (in-memory patch, SysEx framed)",
            confirm.byte_count
        ),
        transport_line: confirm.transport.transport_line(),
        missing: if can_send {
            Vec::new()
        } else {
            confirm.transport.missing_reasons()
        },
        can_send,
        hint,
    })
}

/// Upload-progress payload, `None` while no send is in flight. Elapsed +
/// spinner: `amidi` yields no progress bytes, so the bar stays indeterminate.
pub(crate) fn upload_progress_spec(app: &crate::app::App) -> Option<UploadProgressSpec> {
    let send = app.upload_send.as_ref()?;
    let elapsed = send.started.elapsed();
    Some(UploadProgressSpec {
        title: " Uploading patch \u{2026} ".to_string(),
        status_line: format!(
            "{} bytes via {} ({}) \u{2014} {:.1}s elapsed",
            send.byte_count,
            send.port,
            send.tool,
            elapsed.as_secs_f32()
        ),
        spinner: crate::app::spinner_char(elapsed),
        elapsed,
        hint: " transfer runs in the background \u{2014} keep working ".to_string(),
    })
}

/// Validation-modal payload, `None` while the modal is hidden or has no issues.
pub(crate) fn validation_spec_for(app: &crate::app::App) -> Option<ValidationSpec> {
    if !app.showing_validation || app.validation_issues.is_empty() {
        return None;
    }
    Some(validation_spec(
        &app.validation_issues,
        app.validation_cursor,
    ))
}

pub(super) fn diff_spec_from_report(report: Option<&crate::diff::DiffReport>) -> DiffSpec {
    let Some(report) = report else {
        return DiffSpec {
            title: " Diff (0) ".to_string(),
            added: vec![],
            removed: vec![],
            changed: vec![],
        };
    };
    let added = report.added_cables.clone();
    let removed = report.removed_cables.clone();
    let changed: Vec<String> = report
        .changed_cables
        .iter()
        .map(|c| c.cable.clone())
        .collect();
    let total = added.len() + removed.len() + changed.len();
    DiffSpec {
        title: format!(" Diff ({total}) "),
        added,
        removed,
        changed,
    }
}

/// Diff-surface payload, `None` while the diff overlay is hidden.
pub(crate) fn diff_spec_for(app: &crate::app::App) -> Option<DiffSpec> {
    if !app.diff_showing {
        return None;
    }
    Some(diff_spec_from_report(app.filtered_report().as_ref()))
}

/// Run one paint routine in a headless egui context of `size` and collect the
/// text labels it emitted, in paint order. Both this module's paint tests and the
/// source viewer's assert on what the routine actually drew, so the harness lives
/// at module scope where the viewer can reach it.
#[cfg(test)]
pub(crate) fn painted_labels<F: FnMut(&Painter, Vec2, &Context)>(
    size: Vec2,
    mut f: F,
) -> Vec<String> {
    let ctx = egui::Context::default();
    let raw_input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)),
        ..Default::default()
    };
    let mut full_output = ctx.run_ui(raw_input, |ui| {
        f(ui.painter(), ui.max_rect().size(), ui.ctx());
    });
    let labels: Vec<String> = full_output
        .shapes
        .iter()
        .filter_map(|cs| {
            if let egui::epaint::Shape::Text(t) = &cs.shape {
                Some(t.galley.text().to_string())
            } else {
                None
            }
        })
        .collect();
    full_output.textures_delta.clear();
    labels
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Vec2};

    /// Rect fills (geometry + color) the paint routine emitted, so a test can
    /// assert a dialog paints an opaque backdrop and no translucent wash.
    fn painted_rect_fills<F: FnMut(&egui::Painter, Vec2, &egui::Context)>(
        size: Vec2,
        mut f: F,
    ) -> Vec<(egui::Rect, egui::Color32)> {
        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        };
        let mut full_output = ctx.run_ui(raw_input, |ui| {
            f(ui.painter(), ui.max_rect().size(), ui.ctx());
        });
        let fills: Vec<(egui::Rect, egui::Color32)> = full_output
            .shapes
            .iter()
            .filter_map(|cs| {
                if let egui::epaint::Shape::Rect(r) = &cs.shape {
                    Some((r.rect, r.fill))
                } else {
                    None
                }
            })
            .collect();
        full_output.textures_delta.clear();
        fills
    }

    /// A dialog background must be fully opaque. Alpha 0 is allowed for the
    /// stroke-only border rect; anything between 0 and 255 is the translucent
    /// wash this test guards against.
    fn assert_opaque_card(fills: &[(egui::Rect, egui::Color32)], what: &str) {
        assert!(
            fills.iter().all(|(_, f)| f.a() == 255 || f.a() == 0),
            "{what} must not paint a translucent background: {fills:?}"
        );
        let card = fills
            .iter()
            .find(|(_, f)| f.a() == 255)
            .unwrap_or_else(|| panic!("{what} must paint an opaque card"));
        assert!(
            card.0.contains(Pos2::new(5.0, 5.0)),
            "{what} card must cover the top-left content: {:?}",
            card.0
        );
    }

    /// The one validation issue the modal tests drive: a single error with a
    /// real span, so the modal paints a row and the spec builder has something
    /// to summarise. Shared by the paint, spec and gating tests so all three
    /// assert against the same issue instead of three drifting literals.
    fn sample_validation_issues() -> Vec<ValidationIssue> {
        vec![ValidationIssue {
            span: crate::patch::Span {
                line: 0,
                col_start: 0,
                col_end: 4,
            },
            severity: Severity::Error,
            code: "unknown_circuit".into(),
            message: "unknown circuit foo".into(),
        }]
    }

    #[test]
    fn diff_surface_paints_an_opaque_card() {
        let spec = DiffSpec {
            title: " Diff (1) ".into(),
            added: vec!["_CABLE_A".into()],
            removed: Vec::new(),
            changed: Vec::new(),
        };
        let fills = painted_rect_fills(Vec2::new(400.0, 300.0), |p, c, ctx| {
            paint_diff_surface(p, c, ctx, Some(&spec));
        });
        assert_opaque_card(&fills, "diff surface");
    }

    #[test]
    fn optimizer_paints_an_opaque_pane() {
        let spec = OptimizerSpec {
            header: " Optimizer (1) ".into(),
            hint: " Esc close ".into(),
            rows: vec![OptimizerRow {
                label: "candidate 1".into(),
                weighted_obj: 1.0,
                avg_before: 2.0,
                avg_after: 1.0,
                max_before: 4.0,
                max_after: 2.0,
                selected: true,
            }],
            empty_message: None,
        };
        let fills = painted_rect_fills(Vec2::new(400.0, 300.0), |p, c, _ctx| {
            paint_optimizer(p, Rect::from_min_size(Pos2::ZERO, c), Some(&spec));
        });
        assert_opaque_card(&fills, "optimizer");
    }

    /// Renders a dialog and asserts no text is painted in the card's own fill
    /// color. A dialog background is opaque, so text sharing that color is
    /// invisible (`muted` text on a `muted` card was exactly that).
    fn assert_dialog_text_readable<F>(what: &str, size: Vec2, mut f: F)
    where
        F: FnMut(&egui::Painter, Vec2, &egui::Context),
    {
        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        };
        let mut full_output = ctx.run_ui(raw_input, |ui| {
            f(ui.painter(), ui.max_rect().size(), ui.ctx());
        });
        let mut card_fill = None;
        let mut texts = Vec::new();
        for cs in &full_output.shapes {
            match &cs.shape {
                egui::epaint::Shape::Rect(r) if r.fill.a() == 255 && card_fill.is_none() => {
                    card_fill = Some(r.fill);
                }
                egui::epaint::Shape::Text(t) => {
                    texts.push((t.galley.text().to_string(), t.fallback_color));
                }
                _ => {}
            }
        }
        full_output.textures_delta.clear();
        let card_fill = card_fill.unwrap_or_else(|| panic!("{what}: no opaque card painted"));
        for (label, color) in &texts {
            assert_ne!(
                *color, card_fill,
                "{what}: text {label:?} is painted in the card background color, so it is invisible"
            );
        }
    }

    #[test]
    fn dialog_text_never_matches_its_own_background() {
        let size = Vec2::new(400.0, 300.0);
        let issues = sample_validation_issues();
        let validation = validation_spec(&issues, 0);
        assert_dialog_text_readable("validation modal", size, |p, c, ctx| {
            paint_validation_modal(p, c, ctx, Some(&validation));
        });

        let select = SelectMenuSpec {
            title: " Select state (1) ".into(),
            hint: " Esc:clear ".into(),
            rows: vec![SelectRow {
                signal: "sel".into(),
                kind_label: "register".into(),
                usage: 2,
                candidates: "0, 1".into(),
                current: "1".into(),
                selected: true,
            }],
            empty_message: None,
        };
        assert_dialog_text_readable("select menu", size, |p, c, ctx| {
            paint_select_menu(p, c, ctx, Some(&select));
        });

        let diff = DiffSpec {
            title: " Diff (1) ".into(),
            added: vec!["_A".into()],
            removed: Vec::new(),
            changed: Vec::new(),
        };
        assert_dialog_text_readable("diff surface", size, |p, c, ctx| {
            paint_diff_surface(p, c, ctx, Some(&diff));
        });

        let optimizer = OptimizerSpec {
            header: " Optimizer (2) ".into(),
            hint: " Esc close ".into(),
            rows: vec![
                OptimizerRow {
                    label: "candidate 1".into(),
                    weighted_obj: 1.0,
                    avg_before: 2.0,
                    avg_after: 1.0,
                    max_before: 4.0,
                    max_after: 2.0,
                    selected: true,
                },
                OptimizerRow {
                    label: "candidate 2".into(),
                    weighted_obj: 1.1,
                    avg_before: 2.0,
                    avg_after: 1.2,
                    max_before: 4.0,
                    max_after: 2.5,
                    selected: false,
                },
            ],
            empty_message: None,
        };
        assert_dialog_text_readable("optimizer", size, |p, c, _ctx| {
            paint_optimizer(p, Rect::from_min_size(Pos2::ZERO, c), Some(&optimizer));
        });

        let label = LabelEditSpec {
            draft: "B1.1".into(),
            hint: " Enter save ".into(),
            hue: None,
        };
        assert_dialog_text_readable("label editor", size, |p, c, ctx| {
            paint_label_editor(p, c, ctx, Some(&label));
        });

        assert_dialog_text_readable("help modal", size, |p, c, _ctx| {
            paint_help(p, c, crate::help::HelpView::ModuleUi);
        });
    }

    #[test]
    fn validation_modal_renders_title_and_issue() {
        let issues = sample_validation_issues();
        let spec = validation_spec(&issues, 0);
        let labels = painted_labels(Vec2::new(400.0, 300.0), |p, c, ctx| {
            paint_validation_modal(p, c, ctx, Some(&spec));
        });
        assert!(
            labels.iter().any(|l| l.contains("Validation")),
            "{labels:?}"
        );
        assert!(labels.iter().any(|l| l.contains("L1:1")), "{labels:?}");
        assert!(
            labels.iter().any(|l| l.contains("unknown_circuit")),
            "{labels:?}"
        );
        assert!(
            labels.iter().any(|l| l.contains("unknown circuit foo")),
            "{labels:?}"
        );
    }

    #[test]
    fn validation_modal_empty_state() {
        let spec = validation_spec(&[], 0);
        let labels = painted_labels(Vec2::new(400.0, 300.0), |p, c, ctx| {
            paint_validation_modal(p, c, ctx, Some(&spec));
        });
        assert!(
            labels.iter().any(|l| l.contains("No validation issues")),
            "{labels:?}"
        );
    }

    #[test]
    fn select_menu_renders_signal_row() {
        let spec = SelectMenuSpec {
            title: " Select state (1) ".into(),
            hint: " j/k:navigate [/]:cycle Esc:clear ".into(),
            rows: vec![SelectRow {
                signal: "sel".into(),
                kind_label: "register".into(),
                usage: 2,
                candidates: "0, 1".into(),
                current: "1".into(),
                selected: true,
            }],
            empty_message: None,
        };
        let labels = painted_labels(Vec2::new(400.0, 300.0), |p, c, ctx| {
            paint_select_menu(p, c, ctx, Some(&spec));
        });
        assert!(
            labels.iter().any(|l| l.contains("Select state")),
            "{labels:?}"
        );
        assert!(
            labels.iter().any(|l| l.contains("sel [register]")),
            "{labels:?}"
        );
        assert!(
            labels.iter().any(|l| l.contains("candidates: 0, 1")),
            "{labels:?}"
        );
    }

    #[test]
    fn select_menu_empty_state() {
        let spec = SelectMenuSpec {
            title: " Select state (0) ".into(),
            hint: " j/k:navigate [/]:cycle Esc:clear ".into(),
            rows: vec![],
            empty_message: Some("No select signals".into()),
        };
        let labels = painted_labels(Vec2::new(400.0, 300.0), |p, c, ctx| {
            paint_select_menu(p, c, ctx, Some(&spec));
        });
        assert!(
            labels.iter().any(|l| l.contains("No select signals")),
            "{labels:?}"
        );
    }

    #[test]
    fn label_editor_renders_draft_and_hint() {
        let spec = LabelEditSpec {
            draft: "MyLabel".into(),
            hint: "Enter save | Esc cancel | 1..4 layer".into(),
            hue: Some(crate::theme::active().shift1),
        };
        let labels = painted_labels(Vec2::new(400.0, 300.0), |p, c, ctx| {
            paint_label_editor(p, c, ctx, Some(&spec));
        });
        assert!(
            labels.iter().any(|l| l.contains("Edit Label")),
            "{labels:?}"
        );
        assert!(labels.iter().any(|l| l.contains("MyLabel")), "{labels:?}");
        assert!(
            labels.iter().any(|l| l.contains("Enter save")),
            "{labels:?}"
        );
    }

    #[test]
    fn diff_surface_renders_added_removed_changed() {
        let spec = DiffSpec {
            title: " Diff (3) ".into(),
            added: vec!["_CABLE_A".into()],
            removed: vec!["_CABLE_B".into()],
            changed: vec!["_CABLE_C".into()],
        };
        let labels = painted_labels(Vec2::new(400.0, 300.0), |p, c, ctx| {
            paint_diff_surface(p, c, ctx, Some(&spec));
        });
        assert!(labels.iter().any(|l| l.contains("Diff (3)")), "{labels:?}");
        assert!(labels.iter().any(|l| l.contains("_CABLE_A")), "{labels:?}");
        assert!(labels.iter().any(|l| l.contains("_CABLE_B")), "{labels:?}");
        assert!(labels.iter().any(|l| l.contains("_CABLE_C")), "{labels:?}");
    }

    #[test]
    fn optimizer_renders_weighted_row() {
        let spec = OptimizerSpec {
            header: " Optimizer (1) · w = 0.5 ".into(),
            hint: " j/k select · Enter preview · r restore · s export · Esc close ".into(),
            rows: vec![OptimizerRow {
                label: "candidate 1".into(),
                weighted_obj: 1.23,
                avg_before: 2.0,
                avg_after: 1.5,
                max_before: 5.0,
                max_after: 3.0,
                selected: true,
            }],
            empty_message: None,
        };
        let labels = painted_labels(Vec2::new(400.0, 300.0), |p, c, _ctx| {
            paint_optimizer(p, Rect::from_min_size(Pos2::ZERO, c), Some(&spec));
        });
        assert!(labels.iter().any(|l| l.contains("Optimizer")), "{labels:?}");
        assert!(
            labels.iter().any(|l| l.contains("candidate 1")),
            "{labels:?}"
        );
        assert!(labels.iter().any(|l| l.contains("obj 1.23")), "{labels:?}");
    }

    #[test]
    fn overlays_none_draws_nothing() {
        let ctx = egui::Context::default();
        let raw_input = egui::RawInput::default();
        let mut full_output = ctx.run_ui(raw_input, |ui| {
            paint_validation_modal(ui.painter(), ui.max_rect().size(), ui.ctx(), None);
            paint_select_menu(ui.painter(), ui.max_rect().size(), ui.ctx(), None);
            paint_label_editor(ui.painter(), ui.max_rect().size(), ui.ctx(), None);
            paint_diff_surface(ui.painter(), ui.max_rect().size(), ui.ctx(), None);
            paint_optimizer(ui.painter(), ui.max_rect(), None);
        });
        full_output.textures_delta.clear();
        assert!(full_output.shapes.is_empty());
    }

    #[test]
    fn select_menu_spec_builds_rows_and_marks_cursor() {
        let mut app = crate::app::App::new();
        app.select_state = Some(crate::app::SelectState {
            signals: vec![crate::patch::SelectSignal {
                signal: "sel".into(),
                kind: crate::patch::SelectSignalKind::Register,
                usage: 2,
                candidates: vec![
                    crate::patch::SelectCandidate {
                        value: 0.0,
                        count: 1,
                    },
                    crate::patch::SelectCandidate {
                        value: 1.0,
                        count: 3,
                    },
                ],
            }],
            state: [("sel".to_string(), 1.0)].into_iter().collect(),
            cursor: 0,
            hide_unselected: false,
        });
        let spec = select_menu_spec(&app).expect("menu open");
        assert_eq!(spec.title, " Select state (1) ");
        let row = &spec.rows[0];
        assert!(row.selected);
        assert_eq!(row.signal, "sel");
        assert_eq!(row.kind_label, "register");
        assert_eq!(row.usage, 2);
        assert_eq!(row.candidates, "0, 1");
        assert_eq!(row.current, "1");
    }

    #[test]
    fn select_menu_spec_none_when_closed() {
        let app = crate::app::App::new();
        assert!(select_menu_spec(&app).is_none());
    }

    #[test]
    fn select_menu_spec_empty_state_message() {
        let mut app = crate::app::App::new();
        app.select_state = Some(crate::app::SelectState {
            signals: vec![],
            state: std::collections::HashMap::default(),
            cursor: 0,
            hide_unselected: false,
        });
        let spec = select_menu_spec(&app).expect("menu open");
        assert_eq!(spec.empty_message.as_deref(), Some("No select signals"));
    }

    #[test]
    fn label_edit_spec_builds_draft_status_and_hue() {
        let mut app = crate::app::App::new();
        app.editing = Some(crate::app::EditState::new_hw(
            "B3.17".into(),
            1,
            "MyLabel".into(),
        ));
        let spec = label_edit_spec(&app).expect("editing");
        assert_eq!(spec.draft, "MyLabel");
        assert!(
            spec.hint.contains("Editing B3.17 / Group1"),
            "{}",
            spec.hint
        );
        assert!(
            spec.hint.contains("Enter save | Esc cancel"),
            "{}",
            spec.hint
        );
        assert_eq!(spec.hue, Some(crate::theme::modifier_hue("B3.17")));
    }

    #[test]
    fn label_edit_spec_none_when_not_editing() {
        let app = crate::app::App::new();
        assert!(label_edit_spec(&app).is_none());
    }

    #[test]
    fn optimizer_spec_builds_weighted_rows() {
        let mut app = crate::app::App::new();
        let summary = |avg: f32, max: f32| crate::latency::LatencySummary {
            avg,
            max,
            back_edge_count: 0,
        };
        app.optimizer = Some(crate::app::OptimizerState {
            candidates: vec![crate::optimize::CandidateOrdering {
                label: "banner (default)".into(),
                order: vec![0],
                before: summary(2.0, 5.0),
                after: summary(1.5, 3.0),
            }],
            cursor: 0,
            previewing: None,
            original_order: vec![0],
            weight: 0.5,
        });
        let spec = optimizer_spec(&app).expect("optimizer open");
        assert_eq!(spec.header, " Optimizer (1) · w = 0.5 ");
        let row = &spec.rows[0];
        assert!(row.selected);
        assert!(row.label.starts_with('▶'));
        assert!((row.weighted_obj - 2.25).abs() < 1e-6); // 0.5*1.5 + 0.5*3.0
        assert_eq!(row.avg_before, 2.0);
        assert_eq!(row.avg_after, 1.5);
        assert_eq!(row.max_before, 5.0);
        assert_eq!(row.max_after, 3.0);
    }

    #[test]
    fn optimizer_spec_weight_labels_endpoints() {
        let mut app = crate::app::App::new();
        app.optimizer = Some(crate::app::OptimizerState {
            candidates: vec![],
            cursor: 0,
            previewing: None,
            original_order: vec![],
            weight: 0.0,
        });
        assert!(optimizer_spec(&app)
            .unwrap()
            .header
            .contains("w = 0.0 (min-sum)"));
        app.optimizer.as_mut().unwrap().weight = 1.0;
        assert!(optimizer_spec(&app)
            .unwrap()
            .header
            .contains("w = 1.0 (min-max)"));
    }

    #[test]
    fn validation_spec_for_gates_on_showing_and_issues() {
        let mut app = crate::app::App::new();
        assert!(validation_spec_for(&app).is_none());
        app.showing_validation = true;
        assert!(validation_spec_for(&app).is_none());
        app.validation_issues = sample_validation_issues();
        assert_eq!(
            validation_spec_for(&app).expect("modal shown").rows.len(),
            1
        );
    }

    // MIDI upload (change `midi-upload`, task 1.2): confirm spec gates on the
    // modal, offers `y` only with a send path, and names what's missing;
    // progress spec gates on the in-flight send with elapsed + spinner; the
    // waiting bar bounces instead of wrapping.

    fn upload_blocked_transport() -> crate::app::UploadTransport {
        crate::app::UploadTransport {
            amidi: false,
            sendmidi: false,
            droid_port: None,
            other_ports: Vec::new(),
        }
    }

    fn upload_good_transport() -> crate::app::UploadTransport {
        crate::app::UploadTransport {
            amidi: true,
            sendmidi: true,
            droid_port: Some("X7 MIDI 1".to_string()),
            other_ports: Vec::new(),
        }
    }

    fn upload_amidi_only_transport() -> crate::app::UploadTransport {
        crate::app::UploadTransport {
            amidi: true,
            sendmidi: false,
            droid_port: Some("hw:2,0,0".to_string()),
            other_ports: Vec::new(),
        }
    }

    #[test]
    fn upload_confirm_spec_gates_on_modal() {
        let app = crate::app::App::new();
        assert!(upload_confirm_spec(&app).is_none());
    }

    #[test]
    fn upload_confirm_spec_offers_send_only_with_path() {
        let mut app = crate::app::App::new();
        app.upload_modal = Some(crate::app::UploadConfirm {
            byte_count: 1234,
            transport: upload_good_transport(),
        });
        let spec = upload_confirm_spec(&app).expect("modal open");
        assert!(spec.can_send);
        assert!(spec.bytes_line.contains("1234"));
        assert!(spec.transport_line.contains("X7 MIDI 1"));
        assert!(spec.transport_line.contains("via sendmidi"));
        assert!(spec.missing.is_empty());
        assert!(spec.hint.contains("y:send"));
    }

    #[test]
    fn upload_confirm_spec_names_amidi_for_amidi_only_machine() {
        let mut app = crate::app::App::new();
        app.upload_modal = Some(crate::app::UploadConfirm {
            byte_count: 1234,
            transport: upload_amidi_only_transport(),
        });
        let spec = upload_confirm_spec(&app).expect("modal open");
        assert!(spec.can_send);
        assert!(spec.transport_line.contains("hw:2,0,0"));
        assert!(spec.transport_line.contains("via amidi"));
        assert!(spec.missing.is_empty());
    }

    #[test]
    fn upload_confirm_spec_blocked_names_missing() {
        let mut app = crate::app::App::new();
        app.upload_modal = Some(crate::app::UploadConfirm {
            byte_count: 64,
            transport: upload_blocked_transport(),
        });
        let spec = upload_confirm_spec(&app).expect("modal open");
        assert!(!spec.can_send);
        assert_eq!(spec.missing.len(), 2);
        assert!(!spec.hint.contains("y:send"));
        assert!(spec.hint.contains("n/Esc"));
    }

    #[test]
    fn upload_progress_spec_gates_on_send() {
        let app = crate::app::App::new();
        assert!(upload_progress_spec(&app).is_none());
    }

    #[test]
    fn upload_progress_spec_carries_elapsed_and_spinner() {
        let mut app = crate::app::App::new();
        // Fork a harmless child: the spec gates on the send state, not on
        // child liveness, so no polling race affects it.
        app.spawn_upload("true", &[], &[0xF0, 0xF7], "hw:2,0,0")
            .expect("spawn true");
        let spec = upload_progress_spec(&app).expect("send in flight");
        assert!(spec.status_line.contains("2 bytes"));
        assert!(spec.status_line.contains("hw:2,0,0"));
        assert!(crate::app::UPLOAD_SPINNER.contains(&spec.spinner));
        app.abort_upload_send();
        assert!(upload_progress_spec(&app).is_none());
    }

    #[test]
    fn waiting_bar_pos_bounces_within_width() {
        use std::time::Duration;
        assert_eq!(waiting_bar_pos(Duration::from_millis(0), 0), 0);
        let w = 10;
        for ms in (0..4000).step_by(200) {
            let pos = waiting_bar_pos(Duration::from_millis(ms), w);
            assert!(pos < w, "pos {pos} within width {w} at {ms}ms");
        }
        // Triangle wave with a doubled peak: climbs 0..w-1, holds the peak
        // one frame, descends back to 0, then repeats.
        assert_eq!(waiting_bar_pos(Duration::from_millis(0), w), 0);
        assert_eq!(waiting_bar_pos(Duration::from_millis(200), w), 1);
        assert_eq!(
            waiting_bar_pos(Duration::from_millis((w as u64 - 1) * 200), w),
            w - 1
        );
        assert_eq!(
            waiting_bar_pos(Duration::from_millis(w as u64 * 200), w),
            w - 1,
            "peak holds one frame"
        );
        assert_eq!(
            waiting_bar_pos(Duration::from_millis((w as u64 * 2 - 1) * 200), w),
            0
        );
        assert_eq!(
            waiting_bar_pos(Duration::from_millis(w as u64 * 2 * 200), w),
            0,
            "wave repeats"
        );
    }

    /// A centered modal card must be fully opaque (no translucent wash), like
    /// `assert_opaque_card` but without its cover-the-top-left rule: centered
    /// modals (validation precedent) paint no full-screen dimmer.
    fn assert_opaque_centered_card(
        fills: &[(egui::Rect, egui::Color32)],
        center: egui::Pos2,
        what: &str,
    ) {
        assert!(
            fills.iter().all(|(_, f)| f.a() == 255 || f.a() == 0),
            "{what} must not paint a translucent background: {fills:?}"
        );
        assert!(
            fills
                .iter()
                .any(|(r, f)| f.a() == 255 && r.contains(center)),
            "{what} must paint an opaque card over the center"
        );
    }

    #[test]
    fn upload_confirm_paints_an_opaque_card() {
        let spec = UploadConfirmSpec {
            title: " Upload patch to DROID ".into(),
            bytes_line: "1234 bytes (in-memory patch, SysEx framed)".into(),
            transport_line: "DROID MIDI device X7 MIDI 1 via sendmidi".into(),
            missing: Vec::new(),
            can_send: true,
            hint: " y:send n/Esc:cancel ".into(),
        };
        let fills = painted_rect_fills(Vec2::new(400.0, 300.0), |p, c, ctx| {
            paint_upload_confirm(p, c, ctx, Some(&spec));
        });
        assert_opaque_centered_card(&fills, Pos2::new(200.0, 150.0), "upload confirm");
        let labels = painted_labels(Vec2::new(400.0, 300.0), |p, c, ctx| {
            paint_upload_confirm(p, c, ctx, Some(&spec));
        });
        assert!(labels.iter().any(|l| l.contains("1234")));
        assert!(labels.iter().any(|l| l.contains("X7 MIDI 1")));
        assert!(labels.iter().any(|l| l.contains("sendmidi")));
    }

    #[test]
    fn upload_confirm_paints_amidi_only_line() {
        let spec = UploadConfirmSpec {
            title: " Upload patch to DROID ".into(),
            bytes_line: "1234 bytes (in-memory patch, SysEx framed)".into(),
            transport_line: "USB-MIDI hw:2,0,0 via amidi".into(),
            missing: Vec::new(),
            can_send: true,
            hint: " y:send n/Esc:cancel ".into(),
        };
        let labels = painted_labels(Vec2::new(400.0, 300.0), |p, c, ctx| {
            paint_upload_confirm(p, c, ctx, Some(&spec));
        });
        assert!(labels.iter().any(|l| l.contains("hw:2,0,0")));
        assert!(labels.iter().any(|l| l.contains("amidi")));
    }

    #[test]
    fn upload_progress_paints_an_opaque_card() {
        let spec = UploadProgressSpec {
            title: " Uploading patch \u{2026} ".into(),
            status_line: "512 bytes via X7 MIDI 1 (sendmidi) \u{2014} 1.5s elapsed".into(),
            spinner: '|',
            elapsed: std::time::Duration::from_millis(1500),
            hint: " transfer runs in the background \u{2014} keep working ".into(),
        };
        let fills = painted_rect_fills(Vec2::new(400.0, 300.0), |p, c, ctx| {
            paint_upload_progress(p, c, ctx, Some(&spec));
        });
        assert_opaque_centered_card(&fills, Pos2::new(200.0, 150.0), "upload progress");
        let labels = painted_labels(Vec2::new(400.0, 300.0), |p, c, ctx| {
            paint_upload_progress(p, c, ctx, Some(&spec));
        });
        assert!(labels.iter().any(|l| l.contains("512")));
        assert!(labels.iter().any(|l| l.contains("sendmidi")));
    }

    #[test]
    fn diff_spec_for_gates_on_diff_showing() {
        let mut app = crate::app::App::new();
        assert!(diff_spec_for(&app).is_none());
        app.diff_showing = true;
        app.diff_report = Some(crate::diff::DiffReport {
            added_cables: vec!["_CABLE_A".into()],
            removed_cables: vec![],
            changed_cables: vec![],
            added_nodes: vec![],
            removed_nodes: vec![],
            changed_nodes: vec![],
        });
        let spec = diff_spec_for(&app).expect("diff shown");
        assert_eq!(spec.title, " Diff (1) ");
        assert_eq!(spec.added, vec!["_CABLE_A".to_string()]);
    }
}
