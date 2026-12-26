use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
#[cfg(test)]
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};

#[cfg(test)]
thread_local! {
    /// Aspect the rebuild path last handed to the layout solver
    /// (`graph-view-aspect-and-zoom` 1.5 test seam).
    static LAST_SOLVER_ASPECT: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
    /// `live_graph_viewport` reads on this test thread: proves one pane read
    /// serves both the seed aspect and the camera fit.
    static LIVE_VIEWPORT_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// File name of the per-patch label store inside the platform data directory.
const LABELS_FILE_NAME: &str = "labels.toml";

/// Per-patch buckets: `hw` (token → layer → label) + `circuits` (`NodeId` `"name:idx"` → label).
/// Empty-string labels are treated as absent by `Patch::display_label` / `circuit_label`
/// and may be pruned on save; deserialization supplies empty maps when absent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchLabels {
    #[serde(default)]
    pub hw: HashMap<String, BTreeMap<u8, String>>,
    #[serde(default)]
    pub circuits: HashMap<String, String>,
}

/// Label store for `<platform data dir>/labels.toml`.
///
/// File shape mirrors the spec:
/// ```toml
/// [patches."/abs/path"]
/// hw."B3.17" = {1="...",2="..."}
/// circuits."motorfader:12" = "..."
/// ```
/// Keyed by canonicalized absolute path strings (canonicalize via
/// `Path::canonicalize` fallback to absolute, not content hash).
/// Warn-once on corrupt TOML (fallback empty store), atomic tmp→rename,
/// same contract as `config.rs`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelStore {
    #[serde(default)]
    pub patches: HashMap<String, PatchLabels>,
}

impl LabelStore {
    /// Canonicalize `path` to an absolute string key: real canonical path when
    /// the file exists, otherwise an absolute join against `current_dir`.
    pub fn canonical_key(path: &Path) -> String {
        crate::store::canonical_key(path)
    }

    /// Encode a `(circuit, instance)` pair as the TOML key `"circuit:instance"`.
    pub fn encode_node_id(name: &str, instance: usize) -> String {
        format!("{name}:{instance}")
    }

    /// Decode a `"circuit:instance"` key. Returns `None` on malformed suffix.
    pub fn decode_node_id(key: &str) -> Option<(String, usize)> {
        let (name, idx) = key.rsplit_once(':')?;
        let instance = idx.parse::<usize>().ok()?;
        Some((name.to_string(), instance))
    }

    /// Bucket for `patch_path`, if present.
    pub fn patch_labels(&self, patch_path: &Path) -> Option<&PatchLabels> {
        let key = Self::canonical_key(patch_path);
        self.patches.get(&key)
    }

    /// Mutable bucket for `patch_path`, creating it when absent.
    pub fn patch_labels_mut(&mut self, patch_path: &Path) -> &mut PatchLabels {
        let key = Self::canonical_key(patch_path);
        self.patches.entry(key).or_default()
    }

    /// Load the XDG store. Missing file yields empty store; malformed TOML
    /// warns once on stderr and yields empty store (mirrors `config.rs`).
    pub fn load() -> Self {
        match labels_file_path() {
            Some(path) => Self::load_from(&path),
            None => Self::default(),
        }
    }

    /// Load from an explicit file path (test injection point). Warn-once
    /// contract: each call emits at most one stderr warning.
    pub fn load_from(path: &Path) -> Self {
        crate::store::load_toml(path, "labels")
    }

    /// Save to the discovered platform path.
    pub fn save(&self) -> io::Result<()> {
        self.save_to_dir(&crate::store::data_dir_or_error()?)
    }

    /// Atomically write as `labels.toml` inside `dir` (tmp→rename), creating
    /// the directory tree on demand. Empty/whitespace entries are pruned so
    /// `I4:`-style empty slots do not persist and `display_label` can fall
    /// through to derived.
    pub fn save_to_dir(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        // Prune empty/whitespace-only labels and empty buckets so the file
        // stays minimal and empty-slot coverage (`I4:`) is preserved on round-trip.
        let mut pruned = Self {
            patches: HashMap::new(),
        };
        for (k, bucket) in &self.patches {
            let mut hw: HashMap<String, BTreeMap<u8, String>> = HashMap::new();
            for (token, layers) in &bucket.hw {
                let kept: BTreeMap<u8, String> = layers
                    .iter()
                    .filter_map(|(layer, label)| {
                        let trimmed = label.trim();
                        if trimmed.is_empty() {
                            None
                        } else {
                            Some((*layer, trimmed.to_string()))
                        }
                    })
                    .collect();
                if !kept.is_empty() {
                    hw.insert(token.clone(), kept);
                }
            }
            let circuits: HashMap<String, String> = bucket
                .circuits
                .iter()
                .filter_map(|(key, label)| {
                    let trimmed = label.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        Some((key.clone(), trimmed.to_string()))
                    }
                })
                .collect();
            if hw.is_empty() && circuits.is_empty() {
                continue;
            }
            pruned
                .patches
                .insert(k.clone(), PatchLabels { hw, circuits });
        }
        let body = crate::store::to_toml_string(&pruned)?;
        crate::store::write_in_dir(dir, LABELS_FILE_NAME, &body)
    }

    /// Convenience: save to an explicit file path (atomic tmp→rename beside the file).
    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            // Delegate to dir-based writer when path is inside an XDG-style dir;
            // otherwise write beside `path` atomically.
            if path.file_name().is_some_and(|n| n == LABELS_FILE_NAME) {
                return self.save_to_dir(dir);
            }
        }
        let body = crate::store::to_toml_string(self)?;
        crate::store::write_beside_file(path, &body)
    }

    /// Convenience for HW: get label for `(patch, token, layer)` respecting
    /// trimmed emptiness (None = absent/fall through).
    pub fn hw_label(&self, patch_path: &Path, token: &str, layer: u8) -> Option<String> {
        self.patch_labels(patch_path)
            .and_then(|b| b.hw.get(token))
            .and_then(|m| m.get(&layer))
            .and_then(|s| {
                let t = s.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(t.to_string())
                }
            })
    }

    /// Convenience for circuits: get label for `(patch, NodeId)`.
    pub fn circuit_label(&self, patch_path: &Path, node: &NodeId) -> Option<String> {
        let key = Self::encode_node_id(node.name(), node.instance());
        self.patch_labels(patch_path)
            .and_then(|b| b.circuits.get(&key))
            .and_then(|s| {
                let t = s.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(t.to_string())
                }
            })
    }
}

fn labels_file_path() -> Option<PathBuf> {
    Some(crate::platform::config_dir()?.join(LABELS_FILE_NAME))
}

/// Resolve the label-store file from injected environment values. The
/// directory rule lives in [`crate::platform::config_dir_from`].
#[cfg(test)]
pub(crate) fn labels_file_path_from(
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
    appdata: Option<&OsStr>,
) -> Option<PathBuf> {
    Some(crate::platform::config_dir_from(xdg_config_home, home, appdata)?.join(LABELS_FILE_NAME))
}

use crate::diff::DiffReport;
use crate::events::{Event, EventBus};
use crate::favorites::FavoritesStore;
use crate::graph::{clusters_from_patch, Graph, GraphOptions, NodeId, NodeKind};
use crate::graph_render::{GraphCamera, WorldBounds};
use crate::latency::CostModel;

/// Cell-grid rectangle (u16 columns/rows), the geometry handoff between the
/// renderer and the handler's hit-testing (replaces the terminal stack's `Rect` after
/// the native teardown). The egui surfaces work in pixels via `egui::Rect`;
/// this is the app-level cell geometry `component_rects`/`pane_hit_rects` carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

/// Pointer modifiers and the non-primary button edges for the current window
/// frame, published by the window loop before the handler runs.
///
/// They live on `App` rather than in [`crate::gui::WindowFrame`] because every
/// consumer is handler-side (`handle_graph_window_frame`) and the frame struct
/// is built as a full literal in a hundred tests; one state slot keeps the
/// input contract in one place without that churn.
///
/// `ctrl` covers Control **and** Command (egui reports both as "command" on
/// macOS), the same pairing [`crate::handler::winit_modifiers`] applies. A
/// Ctrl+primary drag is the mouse pan gesture and must not select, marquee or
/// drag a node; the secondary button owns the zoom-to-rectangle drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PointerMods {
    /// Control or Command is held during this frame.
    pub ctrl: bool,
    /// The secondary (right) button went down on this frame.
    pub secondary_pressed: bool,
    /// The secondary button is held during this frame.
    pub secondary_down: bool,
    /// The secondary button went up on this frame.
    pub secondary_released: bool,
}

impl Rect {
    pub const fn new(x: u16, y: u16, width: u16, height: u16) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}
use crate::layout;
use crate::optimize::{CandidateOrdering, OptimizeScope};
use crate::panes::{PaneClass, PaneId, PaneLayout};
use crate::patch::ComponentKind;
use crate::patch::ComponentState;
use crate::patch::Patch;
use crate::patch::ShiftGroup;
use crate::schema::load_schema;
use crate::validation::{validate_patch, Severity, ValidationIssue};

/// Which datum is being relabeled in the inline single-field overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditKind {
    /// HW token at a specific shift layer (`1..=max_shift_layer`, clamped on read).
    Hw { token: String, layer: u8 },
    /// Circuit instance identified by `(circuit name, instance index)`.
    Circuit { node: NodeId },
}

/// Inline edit overlay state for the label overlay (`e` to enter, `Enter`/`Esc`).
///
/// For `Hw` edits `layer_drafts` preserves per-layer unsaved drafts while
/// the overlay is open so `1..N` layer cycling does not lose typed text
/// (spec: map layer->draft). Only meaningful for `Hw`; empty for `Circuit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditState {
    pub kind: EditKind,
    pub draft: String,
    pub layer_drafts: BTreeMap<u8, String>,
}

impl EditState {
    /// Create a new HW edit state with an empty per-layer draft map.
    pub fn new_hw(token: String, layer: u8, draft: String) -> Self {
        Self {
            kind: EditKind::Hw { token, layer },
            draft,
            layer_drafts: BTreeMap::new(),
        }
    }

    /// Create a new circuit edit state.
    pub fn new_circuit(node: NodeId, draft: String) -> Self {
        Self {
            kind: EditKind::Circuit { node },
            draft,
            layer_drafts: BTreeMap::new(),
        }
    }
}

/// State of an armed vim-style prefix key (`g` pressed, awaiting the
/// follow-up key). `started` drives the lazy timeout check performed when
/// the next event arrives.
pub struct PrefixState {
    pub started: Instant,
}

/// Open `g o` optimizer menu state: the candidate orderings plus the menu
/// cursor and preview bookkeeping. `previewing` holds the candidate index
/// whose order is currently applied to `Patch.sections` (reordering happens
/// in place); `original_order` is the identity permutation captured when the
/// menu opened, used to restore.
#[derive(Debug, Clone)]
pub struct OptimizerState {
    /// Up to three candidate orderings, best first (design D1/D5).
    pub candidates: Vec<CandidateOrdering>,
    /// Menu cursor into `candidates`.
    pub cursor: usize,
    /// Index of the candidate currently previewed (its order is applied to
    /// `Patch.sections`), if any.
    pub previewing: Option<usize>,
    /// Identity permutation `0..n` captured when the menu opened; applying it
    /// to `Patch.sections` restores the file order.
    pub original_order: Vec<usize>,
    /// Current weight `w` in `[0,1]` for the weighted objective `(1−w)·Sum + w·max` (D2/D5).
    pub weight: f32,
}

/// Optimizer-preview diff baseline (change `optimizer-click-focus`): the
/// per-edge forward-loop latency captured in file (before) order when the menu
/// opens. A section *reorder* keeps the same node set, so a per-node
/// before/after membership diff is a no-op — the meaningful signal is the
/// *latency* change the reorder produces. The renderer compares each edge's
/// current latency against its baseline here to color it red (worse) or blue
/// (better). `before_cable`/`before_latency` are parallel to the file-order
/// edge vector (edges sort deterministically by cable/source/sink, so a pure
/// reorder keeps the same order); the cable-name guard makes the diff robust
/// if that invariant ever breaks.
#[derive(Debug, Clone)]
pub(crate) struct OptimizerDiffState {
    /// Cable name per before-order edge index.
    pub(crate) before_cable: Vec<String>,
    /// Forward-loop latency per before-order edge index.
    pub(crate) before_latency: Vec<f32>,
}

/// Select-state assumed values for `select` signals (change C 4.1).
#[derive(Debug, Clone)]
pub struct SelectState {
    pub signals: Vec<crate::patch::SelectSignal>,
    pub state: HashMap<String, f64>,
    pub cursor: usize,
    pub hide_unselected: bool,
}

/// First entry value stored under `key`, matched case-insensitively.
fn entry_value<'a>(section: &'a crate::patch::IniSection, key: &str) -> Option<&'a str> {
    section
        .entries
        .iter()
        .find(|(k, _)| k.to_lowercase() == key)
        .map(|(_, v)| v.as_str())
}

/// Root signal a `select` value names: the whole value must be exactly one
/// hardware register reference, or one `_cable` internal token.
fn select_root(trimmed: &str) -> Option<String> {
    let regs = crate::patch::scan_register_refs(trimmed);
    if regs.len() == 1 && regs[0].0 == trimmed {
        return Some(regs[0].0.clone());
    }
    if trimmed.starts_with('_') {
        let cables = crate::patch::scan_internal_tokens(trimmed);
        if cables.len() == 1 && cables[0] == trimmed {
            return Some(cables[0].clone());
        }
    }
    None
}

/// Status of a resolved `select` value against the assumed state: 0 selected,
/// 1 unselected, 2 unknown.
fn status_for_value(state: &HashMap<String, f64>, root: &str, value: f64) -> u8 {
    match state.get(root) {
        Some(assumed) if (value - assumed).abs() < 1e-9 => 0,
        Some(_) => 1,
        None => 2,
    }
}

fn classify_for_status(section: &crate::patch::IniSection, opts: &GraphOptions) -> u8 {
    let Some(raw) = entry_value(section, "select") else {
        return 0;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return 2;
    }
    let Some(root) = select_root(trimmed) else {
        return 2;
    };
    if let Some(selectat_raw) = entry_value(section, "selectat").map(str::trim) {
        let selectat = crate::expression::evaluate_droid_expr(selectat_raw, &HashMap::new())
            .or_else(|| selectat_raw.parse::<f64>().ok());
        if let Some(value) = selectat {
            return status_for_value(&opts.state, &root, value);
        }
    }
    let Some(eval) = crate::expression::evaluate_droid_expr(trimmed, &opts.state) else {
        return 2;
    };
    status_for_value(&opts.state, &root, eval)
}

/// Grabbed-node state for a graph drag (design D1/D7). Holds the index of the
/// dragged node in `graph.nodes` plus the grab offset (node position minus the
/// Down point) so the node follows the pointer without jumping on the first
/// drag delta. `Some` only between a left-button Down on a node rect and the
/// matching Up.
pub struct GraphDrag {
    pub node_index: usize,
    pub offset_x: f32,
    pub offset_y: f32,
}

/// Graph-minimap world↔panel mapping published by the renderer for
/// click-to-navigate: `(bx, by, bw, bh, ix, iy, sx, sy)` — world bounds
/// origin/size, the inner-panel origin in canvas points, and the per-axis
/// scale factors (see `gui::graph::minimap_layout`). The handler inverts it
/// as `world = bx + (rel - ix) / sx`.
pub type GraphMinimapTransform = (f32, f32, f32, f32, f32, f32, f32, f32);

/// Cached influence-induced subgraph solve (influence FILTERED view): the
/// influenced nodes and their internal edges solved as their own compact
/// layout, recomputed whenever influence recomputes so the pane never
/// re-solves per frame. `nodes`/`edges` are full-graph indices (subset order),
/// `positions` the subset-space `layout::solve` output parallel to `nodes`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InfluenceSubset {
    pub nodes: Vec<usize>,
    pub edges: Vec<usize>,
    pub positions: Vec<(f32, f32)>,
}

/// Which pane receives keyboard input while the embedded source pane is open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ViewerFocus {
    #[default]
    Panels,
    Source,
}

/// View mode for the embedded source pane.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SourceViewMode {
    #[default]
    Raw,
    Prettified,
}

/// View kind occupying a pane (change `pane-class-layout`); the module UI is a
/// view too (D2). Panels is retired (change `module-ui-physical`); Physical is
/// the module UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewType {
    Graph,
    SourceViewer,
    Physical,
    Optimizer,
}

/// Carousel order for `cycle_view_in_slot` per pane class (change
/// `pane-class-layout`, 1.4): big panes cycle graph and physical;
/// small panes cycle source viewer and the optimizer.
const BIG_CAROUSEL: [ViewType; 2] = [ViewType::Graph, ViewType::Physical];
const SMALL_CAROUSEL: [ViewType; 2] = [ViewType::SourceViewer, ViewType::Optimizer];

/// A pending native-window action: queued at startup by
/// `main.rs::queue_startup_window_open` and consumed (with reset) by the
/// windowed run-loop on its next frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GraphWindowRequest {
    /// Nothing pending; the windowed loop only acts on a non-default value.
    #[default]
    None,
    /// Open the window if closed (idempotent).
    Open,
}

/// MIDI upload transport probe result (change `midi-upload`, task 1.2).
///
/// `droid_port` is the listed entry whose line names the DROID (USB-MIDI/X7):
/// an ALSA `hw:N,M` token from `amidi -l`, or a device name from
/// `sendmidi list`. `other_ports` are the remaining listed entries (DIN MIDI
/// candidates). `amidi`/`sendmidi` record tool presence on `PATH`; discovery
/// prefers `sendmidi` whenever it exists and falls back to `amidi`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UploadTransport {
    pub amidi: bool,
    pub sendmidi: bool,
    pub droid_port: Option<String>,
    pub other_ports: Vec<String>,
}

impl UploadTransport {
    /// A send path exists when a tool AND a port are both present: without a
    /// listed port there is nothing to address, without a tool nothing to
    /// send with. The modal offers `y` only under this gate.
    pub fn can_send(&self) -> bool {
        (self.amidi || self.sendmidi) && (self.droid_port.is_some() || !self.other_ports.is_empty())
    }

    /// Human reasons shown when [`UploadTransport::can_send`] is false, so a
    /// blocked modal names what's missing instead of failing silently.
    pub fn missing_reasons(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.amidi && !self.sendmidi {
            out.push("no MIDI tool found (need `amidi` or `sendmidi`)".to_string());
        }
        if self.droid_port.is_none() && self.other_ports.is_empty() {
            // Name the listing command that actually ran (or would run): a
            // sendmidi device list is not an `amidi -l` port list.
            if self.sendmidi {
                out.push("no MIDI port detected (`sendmidi list` is empty)".to_string());
            } else if self.amidi {
                out.push("no MIDI port detected (`amidi -l` is empty)".to_string());
            } else {
                out.push("no MIDI port detected (no MIDI tool to list ports)".to_string());
            }
        }
        out
    }

    /// Program and argument prefix for one send. `sendmidi` addresses a
    /// device name (`dev <name> syf <file>`), `amidi` an ALSA port
    /// (`-p <port> -s <file>`). `sendmidi` wins when both tools are present
    /// (matching the listing command that ran); an `amidi`-only machine is
    /// unchanged. Callers gate on [`Self::can_send`] first.
    pub fn send_command(&self, port: &str) -> (&'static str, Vec<String>) {
        if self.sendmidi {
            (
                "sendmidi",
                vec!["dev".to_string(), port.to_string(), "syf".to_string()],
            )
        } else {
            (
                "amidi",
                vec!["-p".to_string(), port.to_string(), "-s".to_string()],
            )
        }
    }

    /// One-line transport description for the confirm modal.
    pub fn transport_line(&self) -> String {
        let Some(port) = self
            .droid_port
            .as_deref()
            .or_else(|| self.other_ports.first().map(String::as_str))
        else {
            return String::from("no transport detected");
        };
        if self.sendmidi {
            // `sendmidi list` yields device names, not ALSA `hw:` port tokens.
            let kind = if self.droid_port.is_some() {
                "DROID MIDI device"
            } else {
                "MIDI device"
            };
            return format!("{kind} {port} via sendmidi");
        }
        if self.amidi {
            let kind = if self.droid_port.is_some() {
                "USB-MIDI"
            } else {
                "DIN MIDI"
            };
            return format!("{kind} {port} via amidi");
        }
        let kind = if self.droid_port.is_some() {
            "USB-MIDI"
        } else {
            "DIN MIDI"
        };
        format!("{kind} {port} (no MIDI tool installed)")
    }
}

/// Parse `amidi -l` output into `(droid_port, other_ports)` (pure seam: the
/// impure [`detect_upload_transport`] runs the command, tests inject
/// fixtures here). A port is the leading `hw:` token of a device line; the
/// DROID matches when the line names it (`droid`/`x7`, case-insensitive —
/// the USB-MIDI/X7 interface). Header lines carry no `hw:` token and are
/// skipped; the first DROID match wins, extras fall through to others.
pub fn parse_amidi_list(output: &str) -> (Option<String>, Vec<String>) {
    let mut droid = None;
    let mut others = Vec::new();
    for line in output.lines() {
        let Some(hw) = line
            .split_whitespace()
            .find_map(|tok| tok.strip_prefix("hw:"))
        else {
            continue;
        };
        let port = format!("hw:{hw}");
        let lower = line.to_lowercase();
        if droid.is_none() && (lower.contains("droid") || lower.contains("x7")) {
            droid = Some(port);
        } else {
            others.push(port);
        }
    }
    (droid, others)
}

/// Parse `sendmidi list` output into `(droid_port, other_ports)` (pure seam:
/// the impure [`detect_upload_transport`] runs the command, tests inject
/// fixtures here). One device name per line; surrounding whitespace is
/// trimmed, blank lines and exact duplicates are skipped, and the first line
/// naming the DROID (`droid`/`x7`, case-insensitive — the USB-MIDI/X7
/// interface) wins. Unlike [`parse_amidi_list`], the entries are device names
/// the tool passes verbatim to `sendmidi dev <device>`, not `hw:` tokens.
pub fn parse_sendmidi_list(output: &str) -> (Option<String>, Vec<String>) {
    let mut droid = None;
    let mut others: Vec<String> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for line in output.lines() {
        let name = line.trim();
        if name.is_empty() || seen.contains(&name) {
            continue;
        }
        seen.push(name);
        let lower = name.to_lowercase();
        if droid.is_none() && (lower.contains("droid") || lower.contains("x7")) {
            droid = Some(name.to_string());
        } else {
            others.push(name.to_string());
        }
    }
    (droid, others)
}

/// Build the transport from probe parts (pure seam for tests: `amidi_list`
/// is the stdout of `amidi -l`, `sendmidi_list` the stdout of `sendmidi
/// list`, and the bools are tool presence on `PATH`). A caller normally runs
/// only one listing command; when both outputs are supplied the `sendmidi`
/// list wins, matching [`detect_upload_transport`]'s preference.
pub fn probe_upload_transport(
    amidi_list: Option<&str>,
    sendmidi_list: Option<&str>,
    has_amidi: bool,
    has_sendmidi: bool,
) -> UploadTransport {
    let (droid_port, other_ports) = match (amidi_list, sendmidi_list) {
        (_, Some(out)) => parse_sendmidi_list(out),
        (Some(out), None) => parse_amidi_list(out),
        (None, None) => (None, Vec::new()),
    };
    UploadTransport {
        amidi: has_amidi,
        sendmidi: has_sendmidi,
        droid_port,
        other_ports,
    }
}

/// Tool presence on `PATH` (no `which` dependency). On Windows an executable
/// may carry `.exe`, `.cmd` or `.bat`, so the bare name alone is not enough;
/// other platforms keep the bare-name check.
fn command_present(cmd: &str) -> bool {
    #[cfg(windows)]
    const SUFFIXES: &[&str] = &["", ".exe", ".cmd", ".bat"];
    #[cfg(not(windows))]
    const SUFFIXES: &[&str] = &[""];

    env::var_os("PATH").is_some_and(|paths| {
        env::split_paths(&paths).any(|dir| {
            SUFFIXES
                .iter()
                .any(|suffix| dir.join(format!("{cmd}{suffix}")).is_file())
        })
    })
}

/// Run one listing command and return its stdout, or `None` when it is absent
/// or fails (a probe never propagates an error).
fn command_stdout(cmd: &str, args: &[&str]) -> Option<String> {
    std::process::Command::new(cmd)
        .args(args)
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
}

/// Run the preflight probe: `sendmidi list` when `sendmidi` is present,
/// otherwise `amidi -l` when `amidi` is present, plus tool presence. Never runs
/// a MIDI command when neither tool exists, and never fails — an absent tool
/// or command just yields `false`/`None`, which the modal reports as missing
/// reasons.
pub fn detect_upload_transport() -> UploadTransport {
    let has_amidi = command_present("amidi");
    let has_sendmidi = command_present("sendmidi");
    let sendmidi_list = if has_sendmidi {
        command_stdout("sendmidi", &["list"])
    } else {
        None
    };
    let amidi_list = if !has_sendmidi && has_amidi {
        command_stdout("amidi", &["-l"])
    } else {
        None
    };
    probe_upload_transport(
        amidi_list.as_deref(),
        sendmidi_list.as_deref(),
        has_amidi,
        has_sendmidi,
    )
}

/// Open confirm-modal state (change `midi-upload`, task 1.2): the framed byte
/// count over the in-memory patch plus the preflight transport probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadConfirm {
    pub byte_count: usize,
    pub transport: UploadTransport,
}

/// In-flight background send: the forked sender plus its snapshot metadata.
/// `Drop` kills and reaps a still-running child and removes the staged
/// payload file, so quitting on any path (`q`, Ctrl+C, window close) never
/// orphans the sender or litters `/tmp`: the verdict simply never lands on
/// a dead transfer.
pub struct UploadSend {
    pub started: Instant,
    pub byte_count: usize,
    pub port: String,
    pub tool: String,
    tmpfile: PathBuf,
    child: Option<std::process::Child>,
}

impl Drop for UploadSend {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_file(&self.tmpfile);
    }
}

/// Spinner frames for the indeterminate waiting bar (elapsed-driven: MIDI
/// yields no progress bytes through `amidi`, so a determinate bar would be
/// theater).
pub const UPLOAD_SPINNER: [char; 4] = ['|', '/', '-', '\\'];

/// Spinner frame for an elapsed in-flight duration (200 ms per frame).
pub fn spinner_char(elapsed: std::time::Duration) -> char {
    let step = elapsed.as_millis() / 200;
    UPLOAD_SPINNER[(step % UPLOAD_SPINNER.len() as u128) as usize]
}

/// Which fit a physical-view fit request performed (module-ui-label-fit D8).
///
/// Recorded alongside [`App::physical_fit_zoom`] so the status hint and the
/// module-UI pane title can name the fit that ran: `Shift+F` performs
/// [`FitMode::Labels`], `g f` performs [`FitMode::Rack`]. Session state
/// only — never persisted, so a restart fits labels again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FitMode {
    /// `Shift+F`: readable by default. The greater of the whole-rack fit and the
    /// zoom every written label needs, clamped to the supported range — so the
    /// rack may exceed the pane and pan, by design. `g f` is the overview.
    Labels,
    /// `g f`: the whole rack in the pane, centring it, with no label lift
    /// (labels that no longer fit shrink away to annotations and hover).
    Rack,
}

impl FitMode {
    /// The status/pane-title segment naming this fit (`fit(labels)` /
    /// `fit(rack)`, D8).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Labels => "fit(labels)",
            Self::Rack => "fit(rack)",
        }
    }
}

/// The load status's master clause: which model the patch is drawn for and
/// where that answer came from (`master-module-resolution` D3). The wording
/// lives here only, so the status cannot disagree with the plan every other
/// consumer reads.
fn master_status_segment(plan: &crate::rack::MasterPlan) -> String {
    let source = match plan.source {
        crate::rack::MasterSource::Declared => "declared",
        crate::rack::MasterSource::Inferred => "inferred",
        crate::rack::MasterSource::Default => "default",
    };
    format!("{} ({source})", plan.model.label())
}

/// The physical-view label-fit claim of one written label (module-ui-label-fit
/// D7): the paint path the painter will use for that cell, mirrored here so the
/// fit measures the same text box the paint does.
///
/// This mirrors `gui::physical`'s two private rules — `fold_shape_for_controller`
/// with the button-kind test that sets `CellSpec::shape`, and the shape-to-path
/// match in `cell_label_box` — because `app` must not depend on `gui`. The two
/// must not drift: a controller that folds its LED into a button face paints
/// through the composed path (the label takes the band beneath the shape), a pot,
/// encoder or CV jack paints a hardware face and its label takes the band
/// `h − FACE_HEIGHT_FRACTION · w` beneath it (faceplate-pot-jack-symbols D2), and
/// the fit has to measure that band rather than the whole cell.
///
/// `label_fit_path_agrees_with_the_painters_label_box_per_kind` pins the
/// agreement against `gui::physical::cell_label_box` for one cell of each kind.
fn label_fit_path(
    comp: &crate::patch::HwComponent,
    cell: &crate::physical::ElementCell,
) -> crate::physical::CellTextPath {
    use crate::physical::CellTextPath;
    if cell.family == "F" {
        // Faders (P8S8, M4): the label column beside the narrowed track, stacked
        // when it is too narrow for a line (D5). A fader carries no face, so this
        // stays ahead of the kind match.
        return CellTextPath::Fader;
    }
    match comp.kind {
        // A rotary outside the fader family paints `CellShape::Pot`/`Encoder`,
        // and a CV in/out paints `CellShape::Jack`; `cell_label_box` routes all
        // three to `Face` (D2).
        ComponentKind::Knob
        | ComponentKind::Encoder
        | ComponentKind::CvIn
        | ComponentKind::CvOut => CellTextPath::Face,
        // A button keeps the per-controller fold rule: on a folding controller
        // its LED composes into a face and the label takes the band beneath the
        // shape, everywhere else the cell stays compact.
        ComponentKind::Button => match comp.controller.to_ascii_lowercase().as_str() {
            "p2b8" | "p4b2" | "b32" | "notebuttons" | "m4" | "motorfader" => CellTextPath::Composed,
            _ => CellTextPath::Compact,
        },
        // Everything else (switch, LED) has no face: the whole cell is the box.
        _ => CellTextPath::Compact,
    }
}

/// Application state
pub struct App {
    pub patch: Option<Patch>,
    /// The master resolution verdict for `patch` (design D3): computed once by
    /// `load_patch_impl` through `crate::rack::resolve`, then read by every
    /// consumer — [`App::master_model`] feeds the module UI's chain, and the
    /// stored plan keeps the RAM/conflict verdicts and the drawn faceplate on
    /// the same answer. `None` until a patch installs.
    pub master_plan: Option<crate::rack::MasterPlan>,
    pub active_shift: Option<ShiftGroup>,
    pub hovered_component: Option<usize>,
    pub status_message: String,
    /// File picker state
    pub showing_picker: bool,
    pub picker_dir: PathBuf,
    pub selected_file: Option<PathBuf>,
    pub picker_entries: Vec<PathBuf>,
    pub picker_index: usize,
    /// Latching file filter (bead t9g): Ctrl+F latches it on, typed
    /// characters accumulate in `picker_filter`, and the directory listing
    /// narrows. Favourites and the `..` sentinel stay unfiltered so 0-9
    /// fast-select and up-navigation survive while the filter is latched.
    pub picker_filter_active: bool,
    pub picker_filter: String,
    /// Screen rects the last render pass drew each component into, keyed by
    /// its index into `patch.hw_components`. Rebuilt every frame (layout is
    /// recomputed fresh each draw), and used for mouse hit-testing since the
    /// renderer — not the event handler — knows where things actually ended
    /// up on screen.
    pub component_rects: Vec<(usize, Rect)>,
    /// Class-based pane layout (change `pane-class-layout`): the single
    /// representation of what is open and which pane has focus (ADR 37).
    pub layout: PaneLayout,
    /// Pane rects the renderer drew this frame, keyed by pane id (ADR 35:
    /// drawn geometry and hit geometry share one source). Written each frame
    /// by `refresh_hit_geometry` from `pane_geometry`.
    pub pane_hit_rects: Vec<(PaneId, Rect)>,
    /// The signal-flow graph built from the current patch. `None` until a
    /// patch is loaded and the graph is opened.
    pub graph: Option<Graph>,
    /// Tree-derived circuit labels, cached per graph build
    /// (label-guess-and-screen-scale 1.2): circuit nodes without a stored
    /// label map to the nearest explicit upstream label (see
    /// `Graph::guess_labels`). Recomputed in `build_graph_state` /
    /// `rebuild_graph` and on label save; cleared with the graph state.
    /// Painters read only this cache — never walk the graph per frame.
    pub guessed_labels: HashMap<NodeId, String>,
    /// Frozen node positions from the last full solve, parallel to
    /// `graph.nodes` (index `i` ↔ `graph.nodes[i]`). Re-solved on open and on
    /// node move; never mutated by a continuous tick (design D1).
    pub graph_positions: Vec<(f32, f32)>,
    /// In-progress graph drag (`g g`). `Some` from a left-button press on a
    /// node's world extent until the matching release; drives node repositioning
    /// and a damped local re-settle (design D1). Hit-testing is world space
    /// through the shared camera, not a published rect list (ADR 40).
    pub graph_drag: Option<GraphDrag>,
    /// Hovered graph node index while the graph surface is open, updated on each
    /// window frame by the camera's world-space hit test. `None` when the pointer
    /// is not over a node or the graph is closed.
    pub hovered_graph_node: Option<usize>,
    /// Group whose drawn extent the pointer is over (graph-same-type-grouping
    /// design D4), by index into [`crate::graph_group::GroupedView::groups`].
    /// A group draws either as one collapsed box or, once open, as its members
    /// inside a group outline (design D5), and the graph pane's pointer path
    /// publishes the index for both — the box it can be opened from and the
    /// outline it can be closed by. `hovered_graph_node` stays independent of it
    /// and may name a member under the pointer at the same time; a press then
    /// gives the member priority for selection and the group for a collapse.
    /// The painter reads it for the group hover peek and the pane's grouping
    /// keys act on it, so it is cleared wherever `hovered_graph_node` is: the
    /// pointer leaving the group's extent, the graph closing, and any grouping
    /// answer invalidated (`invalidate_grouped_view`: the index names a group in
    /// the answer that is going away). `None` otherwise, and while grouping is
    /// off, when no group is drawn at all.
    pub hovered_group: Option<usize>,
    /// Persistent world→pixel camera of the graph surface (task 2.3). Seeded by
    /// both renderers (kitty image path and box-drawing fallback) to a
    /// frame-the-graph `fit_to_world` on the first frame after open, then
    /// mutated by `+`/`-` (zoom presets) and arrow/wheel (pan).
    /// `None` until the graph has been rendered; reset on open and on patch
    /// load so a new graph re-fits.
    pub graph_camera: Option<GraphCamera>,
    /// Index into `GRAPH_ZOOM_PRESETS`; `+`/`-` cycle it with wrap-around.
    /// Default `5` (100% of the fitted zoom). The deep zoom-out steps exist so
    /// a fitted-then-zoomed camera can always reach back down to (and below)
    /// the frame-the-graph fit of a large patch.
    pub graph_zoom_preset: u8,
    /// The kitty image's pixel size `(pw, ph)` at the last graph render, so the
    /// handler can anchor zoom and gate pan on overflow. `None` until rendered.
    pub graph_canvas_px: Option<(f32, f32)>,
    /// Display-time settle animation of the drawn graph (`None` = draw the
    /// solved positions directly). Started by the window loop's
    /// [`App::begin_graph_settle`] after a fresh open; the renderer and pointer
    /// hit-tester read [`App::graph_display_positions`], which interpolates the
    /// seed toward `graph_positions` without ever mutating them.
    pub graph_settle: Option<crate::graph_anim::GraphSettle>,
    /// Set by a fresh solve (`build_graph_state`) and consumed by
    /// [`App::begin_graph_settle`] in the window loop. Kept separate from
    /// `graph_settle` so the animation starts on a painted frame with a real
    /// clock, not inside the solve.
    graph_settle_pending: bool,
    /// Set by a solve that ran without a live pane aspect (patch load, `open_graph`,
    /// a rebuild before the first paint published geometry) and consumed by
    /// [`App::adopt_pending_seed_aspect`] in the window loop as soon as a graph pane
    /// rect exists (`graph-view-aspect-and-zoom` 1.7). Without it the first solve
    /// always used the fixed pre-aspect row target, so a Sections default still
    /// opened at the 4000-unit ribbon shape until the user pressed an arrangement key.
    graph_aspect_pending: bool,
    /// Pending native-window request: queued at startup, consumed by the
    /// windowed run-loop in `main.rs` via [`App::take_graph_window_request`]
    /// each frame. See [`GraphWindowRequest`].
    graph_window_request: GraphWindowRequest,
    /// Cable tension of the graph surface: the force-directed solver's spring
    /// stiffness (`layout::SPRING_K`). `[`/`]` on the graph surface step it by
    /// `layout::TENSION_STEP` within `[TENSION_MIN, TENSION_MAX]` and re-solve
    /// the layout live. Persists across patch loads (a view preference, like
    /// the band split ratio); determinism holds per value (same patch + same
    /// machine + same tension → same layout).
    pub tension: f32,
    /// Graph-arrangement mode (graph-column-layout D5): the deterministic
    /// column solver or the force-directed solver. Seeded from `[layout] mode`
    /// at startup by `seed_app`; `build_graph_state` dispatches the solve by
    /// this value. A view preference like `tension` (persists across
    /// `load_patch`).
    pub layout_mode: crate::config::LayoutMode,
    /// Within-column ordering on the column path (graph-column-layout D5):
    /// strict slot order or barycenter crossing-minimization sweeps. Seeded
    /// from `[layout] ordering` at startup.
    pub layout_ordering: crate::config::LayoutOrdering,
    /// Slice spring stiffness for sections mode (sections-black-hole-solver 5.1):
    /// controls the horizontal pull of each circuit toward its slice column.
    /// Seeded from `[layout] slice_force` at startup; keyboard-adjustable via
    /// the sliders panel (task 5.2). Persists across patch loads.
    pub layout_slice_force: f32,
    /// Section-hole spring stiffness for sections mode (sections-black-hole-solver 5.1):
    /// controls the pull of each banner-group member toward its fixed hole anchor.
    /// Seeded from `[layout] section_force` at startup; keyboard-adjustable via
    /// the sliders panel (task 5.2). Persists across patch loads.
    pub layout_section_force: f32,
    /// Repulsion gain for force mode (design D6/D7): scales the size-aware
    /// penetration ramp the force solver applies, `1.0` being the tuned default.
    /// Unlike the sections sliders this is **session-only** — no `[layout]` key
    /// carries it — and it is seeded from [`layout::SolveKnobs::default`] so the
    /// solver keeps ownership of the tuned value. Drives the panel's Repulsion
    /// row in force mode.
    pub layout_repulsion_force: f32,
    /// Per-cluster cohesion strength for force mode (design D6/D7): the pull on
    /// each banner-group member toward its group centroid. Session-only like
    /// [`App::layout_repulsion_force`], and likewise seeded from
    /// [`layout::SolveKnobs::default`] so a retuned default reaches the panel
    /// without a second literal. Drives the panel's Cohesion row in force mode.
    pub layout_cohesion_force: f32,
    /// Whether the sliders panel is visible in the graph pane (sections-black-hole-solver 5.2).
    /// Toggled by `S` in the two arrangements that have forces (`Force` and
    /// `Sections`); the column arrangement has no forces, so it lays out no
    /// panel and reports that in the status line instead (design D7).
    pub showing_sliders: bool,
    /// Vim-style prefix mode: `g` was pressed and the app waits for a
    /// follow-up key within `PREFIX_TIMEOUT`; `None` when none is armed.
    pub prefix: Option<PrefixState>,
    /// Which component is explicitly selected (distinct from hover). Holds the
    /// hardware token id (e.g. "B1.1") so it can be looked up directly in
    /// `Patch::occurrence_index`.
    pub selected_component: Option<String>,
    /// The currently selected circuit node (circuit name + instance index), set
    /// by clicking a node in the graph window or the terminal graph tile (design
    /// D4). Drives the source-viewer jump, the panel hardware highlight, and the
    /// terminal tile node highlight. Lives here, not in the window, so selection
    /// survives surface switches and a window close.
    pub selected_circuit: Option<NodeId>,
    /// The committed graph node selection, in scene order and deduplicated
    /// (graph-view-aspect-and-zoom 2.0): the window's retained marquee set
    /// resolved to model ids, so a rebuild that reorders nodes cannot leave a
    /// stale scene index behind. The primary node stays in
    /// [`Self::selected_circuit`]. Presentation state of the graph surface:
    /// cleared with it and on patch load, filtered to the nodes a rebuild kept.
    pub graph_selection: Vec<NodeId>,
    /// Raw vs prettified rendering for the source pane. Defaults to Raw.
    pub source_view_mode: SourceViewMode,
    /// Index into `occurrences_for(selected_component)` for Up/Down/Home/End
    /// navigation. Saturates at bounds.
    pub occurrence_cursor: usize,
    /// Line offset of the source view (0-based).
    pub source_scroll: usize,
    /// Geometry of the minimap column published by the renderer each frame
    /// (like `component_rects`). Used for click-to-scroll hit testing.
    pub minimap_rect: Option<Rect>,
    /// Geometry of the graph minimap panel published by the renderer each frame
    /// (like `component_rects`). Used for click-to-navigate hit testing (terminal cells).
    pub graph_minimap_rect: Option<Rect>,
    /// Graph minimap panel rect in egui points (canvas-relative), for native window hit testing.
    pub graph_minimap_panel_egui: Option<egui::Rect>,
    /// Graph minimap transform for click-to-world conversion: (bx, by, bw, bh, ix, iy, sx, sy)
    /// Published by renderer each frame alongside `graph_minimap_rect`.
    pub graph_minimap_transform: Option<GraphMinimapTransform>,
    /// Live minimap region-zoom marquee as `(anchor_x, anchor_y, current_x,
    /// current_y)` in window points — the space window pointers arrive in. `Some`
    /// only between a press inside the minimap panel and the matching release: a
    /// click (a zero-extent marquee) still pans to the anchor's world point, a
    /// drag fits the camera to the world rect under the marquee, and the painter
    /// draws the marquee from these same corners. Cleared on Esc, on graph close,
    /// and wherever the graph camera is reset, so a stale marquee can never
    /// outlive the view it was drawn over.
    pub minimap_drag: Option<(f32, f32, f32, f32)>,
    /// Live zoom-to-rectangle drag on the graph canvas, as window-space corners
    /// `(ax, ay, cx, cy)`.
    ///
    /// The right button anchors it on the press frame (ignored when the press
    /// lands on the minimap panel, which owns its own gestures), each frame
    /// extends the far corner, and the release fits the camera to the world rect
    /// under it through the same `fit_to_world_with_nodes` path the minimap
    /// region zoom and `Shift+Z` use. Cleared on release, on graph close and
    /// wherever the camera is reset, so a stale rectangle never outlives the
    /// view it was drawn over.
    pub graph_zoom_rect: Option<(f32, f32, f32, f32)>,
    /// This frame's pointer modifiers and secondary-button edges, written by the
    /// window loop from egui's input before the handler runs (`PointerMods`).
    pub pointer_mods: PointerMods,
    /// Full geometry of the embedded source pane published by the renderer
    /// each frame while the viewer is open. Used to route bare source-pane
    /// clicks to `ViewerFocus::Source` without side effects.
    pub source_pane_rect: Option<Rect>,
    /// Scale factor for rendering (1.0 = default). Used for progressive scaling.
    pub scale_factor: f32,
    /// Synchronous observer event bus (design D6). Re-solve triggers and
    /// topology errors are emitted here for subscribers (renderer, status).
    pub events: EventBus,
    /// Global processing pause (`p`): while true, state-mutating actions are
    /// blocked and selection-driven influence is cleared (never computed).
    pub processing_paused: bool,
    /// True when the main panel shows the geometry-only physical skeleton
    /// (design D7) instead of the physical full render. Presentation switch
    /// of the main view, default OFF — the physical full render is the
    /// default main view since 4.2. Reset on patch load like
    /// `processing_paused`.
    pub physical_show_skeleton: bool,
    /// Label presentation for the module UI (module-ui-labels D10/D12): `off`
    /// draws in-cell labels only, `auto` annotates exactly the elements whose
    /// in-cell label is clipped, `on` annotates every addressed label. Cycled by
    /// `a` while the module UI pane holds focus and persisted as
    /// `[physical] labels`; seeded from that setting at startup.
    pub label_presentation: crate::config::LabelPresentation,
    /// True when the Physical pane shows the performance view (change
    /// `performance-view`): the rack renders compact and centered while
    /// every element label renders big in the field around it. Presentation
    /// switch of the Physical pane, default OFF. Reset on patch load like
    /// `physical_show_skeleton`.
    pub showing_performance: bool,
    /// Base size multiplier for the performance view's callouts
    /// (`[labels] performance_scale`, view-maximize-and-performance-labels
    /// D4/D6): stepped by `Shift`+`+`/`-` and read by
    /// `gui::physical::performance_overlay`, which combines it with the zoom's
    /// relative factor to size the callout text. Seeded from config once at
    /// startup by `seed_app`; 1.0 out of the box. `f32` because the size feeds
    /// egui's `FontId`.
    pub performance_label_scale: f32,
    /// Screen rects the skeleton renderer published last frame, keyed by
    /// (module index, cell index = position of the element in the module's
    /// `components` in declaration order). Rebuilt every frame; the D5
    /// coincidence contract — 5.1 compares full-view element rects 1:1
    /// against these at the same scale/offset.
    pub physical_skeleton_rects: Vec<(usize, usize, Rect)>,
    /// Screen rects the physical full renderer published last frame — the
    /// same (module index, cell index, screen Rect) shape and order as
    /// `physical_skeleton_rects`, computed from the same mapping and
    /// geometry, so the D5 coincidence contract holds by construction
    /// (5.1 compares the two vectors 1:1). Rebuilt every frame.
    pub physical_full_rects: Vec<(usize, usize, Rect)>,
    /// Viewport state of the physical presentation (design D5): pan offset in
    /// screen cells and zoom. `physical_zoom` is derived from the `+`/`-`
    /// scale presets (ratio 0.75–2.0, linked by the renderers);
    /// `physical_offset` is mutated by panning (4.3's wheel wiring). Both
    /// reset on patch load like `physical_show_skeleton`.
    pub physical_offset: (f32, f32),
    pub physical_zoom: f32,
    /// Last fitted zoom (module-ui-labels D4/D12), `None` until a fit runs and
    /// after any manual navigation. The status hint appends its
    /// `fit(labels)`/`fit(rack)` segment only while the live zoom still equals
    /// it.
    pub physical_fit_zoom: Option<f32>,
    /// Which fit `physical_fit_zoom` came from (module-ui-label-fit D8): set
    /// and cleared together with it, never persisted. `None` while no fit is
    /// current (before the first fit and after a manual navigation).
    pub physical_fit_mode: Option<FitMode>,
    /// Manual-navigation latch (D4): set by any manual zoom or pan, cleared by
    /// the fit key. While set, the automatic fit triggers stay suppressed.
    pub physical_nav_latched: bool,
    /// Pending automatic fit request (view open, patch load, rack change). The
    /// pane dispatch consumes it once the pane size is known.
    pub physical_fit_pending: bool,
    /// The module-UI pane rect as last drawn (D4's resize trigger, the `f`
    /// key's fit target, and the overflow/pan judge), in cell coordinates.
    /// Published by the pane dispatch every frame (`paint_panes`) through
    /// `note_physical_pane_rect`, so overflow and pan judge the pane actually
    /// on screen (D8). `None` before the first painted frame and in headless
    /// tests that never render. Not reset on patch load — pane geometry is a
    /// property of the window arrangement, not the patch.
    pub physical_pane_rect: Option<Rect>,
    /// The module UI's minimap as last painted (module-ui-navigation D2): the
    /// panel it occupies, one rect per module, the viewport box, the focused
    /// module, and — the part the pointer path reads — the transform from rack
    /// points into the panel. Published whole so the handler inverts the
    /// painter's own answer instead of re-deriving a scale (D2: painter and
    /// pointer read one answer). Republished every frame from the pane dispatch
    /// (`gui::paint_panes`) and left `None` whenever no map is drawn — before the
    /// first frame, in the performance view, and with no rack — so a stale map
    /// can never claim a press over a surface that is not there. Window
    /// geometry, so it is not reset on patch load, like `physical_pane_rect`.
    pub physical_minimap: Option<crate::physical::MiniMap>,
    /// The live minimap marquee, `(anchor_x, anchor_y, current_x, current_y)` in
    /// window points, or `None` while no drag on the map is down
    /// (module-ui-navigation D2/D5). The handler owns it — a press inside the
    /// published panel starts it, the pointer moves its current corner, release
    /// or `Esc` ends it — and the painter only reads it, so the marquee the user
    /// sees is always the gesture the handler is tracking. Not reset on patch
    /// load: the next frame's pointer state owns it.
    pub physical_minimap_drag: Option<(f32, f32, f32, f32)>,
    /// The case/rack definition the physical view packs into (design D12).
    /// Seeded from `[physical.rack]` at startup (main.rs); empty rows mean
    /// "no rack configured" and `RackLayout::pack` materializes the default
    /// single-row case. Not reset on patch load — the rack is a property of
    /// the environment, not the patch.
    pub physical_rack_spec: crate::physical::RackSpec,
    /// Primary `_VAR` derived from the selected hardware token (`hw_token_to_vars` first element).
    pub active_modifier_var: Option<String>,
    /// Hardware token of the component currently being held with the mouse (mouse Down on
    /// a modifier-eligible component without keyboard modifiers). Cleared on mouse Up or
    /// Leave. Drives the modifier wash rendering in panels and the status bar hint.
    pub hold_component: Option<String>,
    /// Hardware token of the latched modifier (`m`, Ctrl+Click, or Ctrl+Shift+Click).
    /// Persists after release until Esc or a second toggle on the same token (single-var
    /// latch; additive unions are aspirational). Unions with `hold_component` for the
    /// active-modifier wash and the MOD status hint.
    pub latched_component: Option<String>,
    /// Influence subtree of the active modifier (latched ∪ held), independent of
    /// `selected_component` so the wash/graph keep the modifier's own set after
    /// the selection moves. `None` when no modifier is active.
    pub modifier_influence: Option<crate::patch::InfluenceSubtree>,
    /// Forward influence result for the active modifier, if any.
    pub influence: Option<crate::patch::InfluenceSubtree>,
    /// Cached induced-subgraph solve of the influence set (influence FILTERED
    /// view). `None` with no influence or no graph; recomputed by
    /// `recompute_influence`, cleared with the influence state.
    pub influence_subset: Option<InfluenceSubset>,
    /// Circuits whose processing is disabled, keyed by `(circuit name,
    /// instance index)`. Disabled circuits stay influenced but act as a dead
    /// end in the influence walk: nothing downstream of them is reached.
    /// Cleared on every `load_patch`.
    pub disabled_circuits: HashSet<NodeId>,
    /// Circuits pinned as fixed layout anchors, keyed by `NodeId` (circuit
    /// name, instance index). Pinned nodes are fixed anchors the solver never
    /// moves (design D3). The graph's tip — the first circuit in `.ini` order
    /// — is seeded by default on open; `p` toggles membership on the hovered
    /// node; dragging a node auto-pins it at the dropped position (design
    /// D7). Cleared on every `load_patch`.
    pub pinned: HashSet<NodeId>,
    /// Same-type node grouping preference (graph-same-type-grouping D6),
    /// mirrored from the `[graph]` table and seeded at startup by `seed_app`.
    /// Held as the config type rather than the pass's own
    /// [`crate::graph_group::GroupSettings`] because the file is the persisted
    /// source of truth: seeding is then a plain clone, and the single
    /// conversion to the pass's settings happens in `compute_grouped_view`. A
    /// view preference like `tension`, so it survives `load_patch`.
    pub graph_grouping: crate::config::Graph,
    /// Groups the user opened, by index into [`crate::graph_group::GroupedView::groups`].
    /// An expanded group keeps its entry but draws its members individually.
    ///
    /// The indices address the view that produced them, so the set is cleared
    /// whenever the clustering inputs change (a settings change, a patch load)
    /// rather than carried into a different clustering.
    pub expanded_groups: HashSet<usize>,
    /// The group drawn as its own subset (design D4), by index into
    /// [`crate::graph_group::GroupedView::groups`]; `None` when nothing is
    /// isolated. Presentation-only and one group at a time, cleared with the
    /// other per-patch view state.
    pub isolated_group: Option<usize>,
    /// Cached grouping answer (design D1): `None` means "must recompute". The
    /// pass is quadratic over same-type candidates and the painter reads the
    /// view every frame, so the answer is computed once per invalidation —
    /// every input invalidates it: the graph or its positions, the settings, an
    /// expand, an isolate, and a patch load. Read it through
    /// [`App::grouped_view`], never by field.
    grouped_view: Option<crate::graph_group::GroupedView>,
    /// Select-state filtering (`g s` menu, change C task 4.1). `None` with no
    /// menu open; the assumed values feed the graph build's `GraphOptions`.
    /// Reset on patch load via `reset_graph_state`.
    /// Upstream dependency filter (change D task 2.1): the frozen root node
    /// while the `f` filter is active. Cleared by a second `f`, Esc, a patch
    /// load, and graph close; presentation-only, never mutates the graph.
    pub dependency_root: Option<NodeId>,
    /// Node indices (into `graph.nodes`) of the dependency set, BFS order root
    /// first; empty when the filter is inactive.
    pub dependency_nodes: Vec<usize>,
    /// Edge indices (into `graph.edges`) with both endpoints in the set;
    /// empty when the filter is inactive.
    pub dependency_edges: Vec<usize>,
    /// Influence-filtered induced subgraph (change D task 2.1): the frozen
    /// influence root node while the `i` filter is active. Cleared by a second
    /// `i`, Esc, a patch load, and graph close; presentation-only, never
    /// mutates the graph.
    pub influence_root: Option<NodeId>,
    /// Node indices (into `graph.nodes`) of the influence subset, sorted;
    /// empty when the filter is inactive.
    pub influence_nodes: Vec<usize>,
    /// Edge indices (into `graph.edges`) with both endpoints in the set;
    /// empty when the filter is inactive.
    pub influence_edges: Vec<usize>,
    /// Whether the influence-filtered view is active.
    pub influence_filter_active: bool,
    /// Per-patch XDG label store (`~/.config/droid-tui/labels.toml`), keyed by
    /// canonicalized absolute patch path. Loaded once at `App::new` via
    /// `LabelStore::load()` (warn-once, empty fallback) and persisted atomically
    /// on edit save.
    pub label_store: LabelStore,
    /// XDG favourites store (`~/.config/droid-tui/favourites.toml`), loaded once
    /// at `App::new` via `FavoritesStore::load()` (warn-once, empty fallback)
    /// and persisted via `favorites.save()` on toggle (mirrors `LabelStore`).
    pub favorites: FavoritesStore,
    /// `[labels]` config section (`layers_enabled` / `max_shift_layer`), seeded
    /// at startup by `seed_app` (ADR 13: config loads once, before the window
    /// opens) and defaulted in `App::new`; label resolution in painters and the
    /// label overlay reads it from App state instead of re-reading the config
    /// file per frame/event.
    pub labels: crate::config::Labels,
    /// Inline single-field label-edit overlay state. `None` when not editing.
    pub editing: Option<EditState>,
    /// Canonical absolute path of the currently loaded patch, if any. Drives
    /// per-patch bucket lookup (`LabelStore::canonical_key`) without content hashing.
    pub current_patch_path: Option<PathBuf>,
    /// Second patch for structural diff (`g d` picker). `None` until a B patch is loaded.
    pub diff_patch: Option<Patch>,
    /// Structural diff report between `patch` (A) and `diff_patch` (B).
    pub diff_report: Option<DiffReport>,
    /// Whether the diff overlay is currently shown (`d` toggles).
    pub diff_showing: bool,
    /// Per-circuit processing-cost provider feeding the latency ramp (design
    /// D2). One instance is built from `[latency]` config at startup and passed
    /// into every graph build, so a config change recolors and re-optimizes
    /// coherently.
    pub cost_model: CostModel,
    /// Whether cable edges are colored by the forward-loop latency ramp on the
    /// graph surface (`c` toggles). A view preference: like the band split
    /// ratio (`layout.main_split_ratio`) it persists across `load_patch`
    /// (unlike `processing_paused`/`disabled_circuits`, which reset because
    /// they describe transient processing state).
    pub latency_coloring: bool,
    /// Optional component-scoped filter token (`None` = patch-wide).
    pub diff_scope: Option<String>,
    /// True while the picker was opened via `g d` to load the B patch.
    pub diff_picker_active: bool,
    /// Sorted validation findings for the last load attempt.
    pub validation_issues: Vec<ValidationIssue>,
    /// True when the validation modal is shown (errors or warnings present).
    pub showing_validation: bool,
    /// Cursor into `validation_issues` while the modal is open.
    pub validation_cursor: usize,
    /// Open `g o` optimizer menu state. `None` when the menu is closed.
    pub optimizer: Option<OptimizerState>,
    /// Baseline per-edge forward-loop latency (file order) for the
    /// optimizer-preview diff (change `optimizer-click-focus`). Captured when
    /// the menu opens, cleared on restore/close/load. `None` = no diff.
    pub(crate) optimizer_diff_state: Option<OptimizerDiffState>,
    /// True when the `?` help modal is shown.
    pub showing_help: bool,
    /// Renderer-published rect of the help modal, for click-outside hit-testing.
    /// Cleared per frame like `component_rects`.
    pub help_modal_rect: Option<Rect>,
    /// Select-state assumed values (change C 4.1). `None` when no assumed
    /// state is active; reset on `load_patch`.
    pub select_state: Option<SelectState>,
    /// Open upload confirm modal (`U`, change `midi-upload` task 1.2). `None`
    /// when closed; cleared on patch load (the byte count snapshots the old
    /// patch) and on send/cancel.
    pub upload_modal: Option<UploadConfirm>,
    /// In-flight background send. `Some` from `y` in the modal until the
    /// verdict lands via [`App::poll_upload`] or the send is aborted.
    /// Survives patch loads (the payload is snapshotted to a temp file).
    pub upload_send: Option<UploadSend>,
}

/// Minimum world span [`GraphCamera::fit_to_world_with_nodes`] frames — the
/// `MIN_SPAN` degenerate guard the minimap region zoom and the zoom-to-selection
/// fit both go through. Read back from the fit itself (a zero-extent rect on a
/// unit viewport fits to `1 / floor`) instead of restating the literal in a
/// second constant that could drift from the fit it is meant to mirror.
fn graph_min_fit_span() -> f32 {
    let probe = GraphCamera::fit_to_world_with_nodes(
        WorldBounds {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 0.0,
            max_y: 0.0,
        },
        (0.0, 0.0),
        (1.0, 1.0),
        0.0,
    );
    1.0 / probe.zoom
}

/// World rect `(min_x, min_y, max_x, max_y)` framing `selection`
/// (graph-view-aspect-and-zoom 2.2/D4): the union of the selected nodes' world
/// bodies, padded by `margin` on every side, then floored per axis at
/// [`graph_min_fit_span`] so it can never name a span the camera fit refuses to
/// frame. `None` when nothing in `selection` resolves to a placed node, so a
/// caller never frames an invented rect. Pure: the camera fit is task 2.3's job,
/// so nothing here touches the camera, positions or pins.
fn selection_world_rect(
    graph: &Graph,
    positions: &[(f32, f32)],
    sizes: &[(f32, f32)],
    selection: &[NodeId],
    margin: f32,
) -> Option<(f32, f32, f32, f32)> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for (i, node) in graph.nodes.iter().enumerate() {
        if !selection.contains(&node.id) {
            continue;
        }
        let (Some(&(x, y)), Some(&(w, h))) = (positions.get(i), sizes.get(i)) else {
            continue;
        };
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x + w);
        max_y = max_y.max(y + h);
    }
    if !min_x.is_finite() || !min_y.is_finite() {
        return None;
    }
    let (min_x, min_y) = (min_x - margin, min_y - margin);
    let (max_x, max_y) = (max_x + margin, max_y + margin);
    let floor = graph_min_fit_span();
    let span_x = (max_x - min_x).max(floor);
    let span_y = (max_y - min_y).max(floor);
    let (cx, cy) = (f32::midpoint(min_x, max_x), f32::midpoint(min_y, max_y));
    Some((
        cx - span_x / 2.0,
        cy - span_y / 2.0,
        cx + span_x / 2.0,
        cy + span_y / 2.0,
    ))
}

impl App {
    pub fn new() -> Self {
        // Session-only force knobs (design D6/D7): the solver's own knob tuple
        // is the single source of truth for their defaults, so retuning
        // `COHESION_K` never leaves a stale literal behind here.
        let force_knobs = crate::layout::SolveKnobs::default();
        Self {
            patch: None,
            master_plan: None,
            active_shift: None,
            hovered_component: None,
            status_message: String::from("No patch loaded. Press 'l' to load."),
            showing_picker: false,
            picker_dir: std::env::current_dir().unwrap_or_default(),
            selected_file: None,
            picker_entries: Vec::new(),
            picker_index: 0,
            picker_filter_active: false,
            picker_filter: String::new(),
            component_rects: Vec::new(),
            layout: PaneLayout::default(),
            pane_hit_rects: Vec::new(),
            graph: None,
            guessed_labels: HashMap::new(),
            graph_positions: Vec::new(),
            graph_drag: None,
            hovered_graph_node: None,
            hovered_group: None,
            graph_camera: None,
            graph_zoom_preset: Self::GRAPH_ZOOM_FIT_INDEX as u8,
            graph_canvas_px: None,
            graph_settle: None,
            graph_settle_pending: false,
            graph_aspect_pending: false,
            tension: crate::layout::DEFAULT_TENSION,
            layout_mode: crate::config::DEFAULT_LAYOUT_MODE,
            layout_ordering: crate::config::DEFAULT_LAYOUT_ORDERING,
            layout_slice_force: crate::config::DEFAULT_SLICE_FORCE,
            layout_section_force: crate::config::DEFAULT_SECTION_FORCE,
            layout_repulsion_force: force_knobs.repulsion,
            layout_cohesion_force: force_knobs.cohesion,
            showing_sliders: false,
            prefix: None,
            selected_component: None,
            selected_circuit: None,
            graph_selection: Vec::new(),
            source_view_mode: SourceViewMode::Raw,
            occurrence_cursor: 0,
            source_scroll: 0,
            minimap_rect: None,
            graph_minimap_rect: None,
            graph_minimap_panel_egui: None,
            graph_minimap_transform: None,
            minimap_drag: None,
            graph_zoom_rect: None,
            pointer_mods: PointerMods::default(),
            source_pane_rect: None,
            scale_factor: 1.0,
            events: EventBus::default(),
            processing_paused: false,
            physical_show_skeleton: false,
            label_presentation: crate::config::LabelPresentation::default(),
            showing_performance: false,
            performance_label_scale: 1.0,
            physical_skeleton_rects: Vec::new(),
            physical_full_rects: Vec::new(),
            physical_offset: (0.0, 0.0),
            physical_zoom: 1.0,
            physical_fit_zoom: None,
            physical_fit_mode: None,
            physical_nav_latched: false,
            physical_fit_pending: true,
            physical_pane_rect: None,
            physical_minimap: None,
            physical_minimap_drag: None,
            physical_rack_spec: crate::physical::RackSpec::default(),
            graph_window_request: GraphWindowRequest::default(),
            active_modifier_var: None,
            hold_component: None,
            latched_component: None,
            modifier_influence: None,
            influence: None,
            influence_subset: None,
            disabled_circuits: HashSet::new(),
            pinned: HashSet::new(),
            graph_grouping: crate::config::Graph::default(),
            expanded_groups: HashSet::new(),
            isolated_group: None,
            grouped_view: None,
            dependency_root: None,
            dependency_nodes: Vec::new(),
            dependency_edges: Vec::new(),
            influence_root: None,
            influence_nodes: Vec::new(),
            influence_edges: Vec::new(),
            influence_filter_active: false,
            label_store: LabelStore::load(),
            labels: crate::config::Labels::default(),
            favorites: FavoritesStore::load(),
            editing: None,
            current_patch_path: None,
            diff_patch: None,
            diff_report: None,
            diff_showing: false,
            latency_coloring: true,
            cost_model: CostModel::default(),
            diff_scope: None,
            diff_picker_active: false,
            validation_issues: Vec::new(),
            showing_validation: false,
            validation_cursor: 0,
            optimizer: None,
            optimizer_diff_state: None,
            showing_help: false,
            help_modal_rect: None,
            select_state: None,
            upload_modal: None,
            upload_send: None,
        }
    }

    /// Favourited `.ini` files and directories as sorted absolute `PathBuf`s
    /// (pinned section). Filters `favorites.favourites` to entries that are a
    /// directory on disk or carry the `.ini` extension, then sorts for stable
    /// picker ordering. Uses stored absolute strings directly — canonicalization
    /// is handled at toggle time via `FavoritesStore::canonical_key`.
    pub fn picker_entries_with_favourites(&self) -> Vec<PathBuf> {
        let mut favs: Vec<PathBuf> = self
            .favorites
            .favourites
            .iter()
            .map(PathBuf::from)
            .filter(|p| {
                p.metadata().is_ok_and(|m| m.is_dir()) || p.extension().is_some_and(|e| e == "ini")
            })
            .collect();
        favs.sort();
        favs
    }

    /// Whether `path` is in the favourites store (canonicalized comparison).
    pub fn is_favourite_entry(&self, path: &Path) -> bool {
        self.favorites.is_favourite(path)
    }

    /// Display label for a picker entry: favourited files keep their leaf name
    /// with `★ `, favourited directories add a trailing `/`. The parent sentinel
    /// `..` is never considered favourited. A filesystem root (a Windows drive
    /// root such as `D:\`) has no leaf name, so it keeps [`picker_entry_display_name`]'s
    /// root spelling.
    pub fn picker_entry_label(&self, path: &Path) -> String {
        let base = picker_entry_display_name(path);
        if !is_picker_parent_entry(path) && self.is_favourite_entry(path) {
            if path.metadata().is_ok_and(|m| m.is_dir()) {
                format!("★ {base}/")
            } else {
                format!("★ {base}")
            }
        } else {
            base
        }
    }

    /// Clear the latching picker filter. Callers that keep the picker open
    /// re-run `refresh_picker_entries` afterwards to restore the full listing.
    pub fn reset_picker_filter(&mut self) {
        self.picker_filter_active = false;
        self.picker_filter.clear();
    }

    /// Move the picker to `dir` and reset its listing state for the new
    /// directory: the latching filter is cleared (a string typed against the
    /// old listing describes nothing in the new one), the highlight returns to
    /// the first entry, and the listing is refreshed. Every directory-change
    /// path routes through here so none can leave a stale filter behind. A
    /// filter that was latched reports `Filter: off (directory changed)`, so
    /// the reset is not silent when it discards an active string.
    pub fn enter_picker_dir(&mut self, dir: PathBuf) {
        let had_filter = self.picker_filter_active || !self.picker_filter.is_empty();
        self.picker_dir = dir;
        self.reset_picker_filter();
        if had_filter {
            self.status_message = String::from("Filter: off (directory changed)");
        }
        self.picker_index = 0;
        self.refresh_picker_entries();
    }

    pub fn refresh_picker_entries(&mut self) {
        // Other drives are only meaningful at a Windows drive root; the seam
        // injects the list so the listing logic stays testable on any host.
        let drives = crate::platform::drive_roots(&self.picker_dir);
        self.refresh_picker_entries_with_drives(&drives);
    }

    /// Listing builder with the drive list injected. `drives` is appended after
    /// the `..` sentinel and before the directory listing, and is left out
    /// entirely when `picker_dir` has a parent (the same rule that drops `..`).
    /// The latching filter needs no drive special case: it narrows the
    /// `read_dir` groups, never the entries already collected here.
    fn refresh_picker_entries_with_drives(&mut self, drives: &[PathBuf]) {
        self.picker_entries.clear();
        // Pinned favourites section at the top. Favourited `.ini` files and
        // directories are prepended even when not in `picker_dir`, sorted for
        // stable order. They use absolute paths from the store, so `file_name()`
        // still renders the leaf name and `is_favourite_entry` marks them with ★.
        let favs = self.picker_entries_with_favourites();
        // Deduplicate directory listing against favourites (compare canonical keys)
        // so a favourited file in the current directory appears only in the
        // pinned section, not duplicated below.
        let fav_keys: HashSet<String> = favs
            .iter()
            .map(|p| crate::favorites::FavoritesStore::canonical_key(p))
            // also insert raw stored string for absolute-path direct match
            .collect();
        // Also include raw strings to handle canonical mismatch for missing files
        let raw_fav_set: HashSet<String> = self.favorites.favourites.iter().cloned().collect();
        self.picker_entries.extend(favs);
        // Parent-directory entry rendered as "..", only when there is a real
        // parent to navigate up into (the filesystem root has none). The
        // sentinel is a bare ".." path, which `file_name()` reports as `None`,
        // so consumers detect it via `is_picker_parent_entry`.
        if self
            .picker_dir
            .parent()
            .is_some_and(|p| !p.as_os_str().is_empty())
        {
            self.picker_entries.push(PathBuf::from(".."));
        } else {
            // Drive roots are directory rows too: they follow the `..` slot and
            // precede every `read_dir` group, so they read as the first
            // directories and survive the filter below. A favourited drive
            // already sits in the pinned section, so it is skipped here.
            self.picker_entries
                .extend(unpinned_drives(drives, &fav_keys, &raw_fav_set));
        }
        // Read directory entries. `read_dir` order is arbitrary, so collect
        // into groups and sort directories first, then `.ini` files, then any
        // remaining files. Entries already present as favourites are skipped
        // to avoid duplication across sections.
        if let Ok(entries) = std::fs::read_dir(&self.picker_dir) {
            let mut dirs = Vec::new();
            let mut inis = Vec::new();
            let mut others = Vec::new();
            for entry in entries.flatten() {
                let path = entry.path();
                // Skip entries that are already in the favourites pinned section.
                let key = crate::favorites::FavoritesStore::canonical_key(&path);
                if fav_keys.contains(&key) || raw_fav_set.contains(&key) {
                    continue;
                }
                if path.metadata().is_ok_and(|m| m.is_dir()) {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "ini") {
                    inis.push(path);
                } else {
                    others.push(path);
                }
            }
            dirs.sort();
            inis.sort();
            others.sort();
            // The latching filter narrows only the directory listing; pinned
            // favourites and the `..` sentinel stay visible so digit slots and
            // up-navigation keep working while the filter is on.
            if self.picker_filter_active && !self.picker_filter.is_empty() {
                let keep = |p: &Path| {
                    p.file_name().is_some_and(|n| {
                        picker_filter_matches(&self.picker_filter, &n.to_string_lossy())
                    })
                };
                dirs.retain(|p| keep(p));
                inis.retain(|p| keep(p));
                others.retain(|p| keep(p));
            }
            self.picker_entries.extend(dirs);
            self.picker_entries.extend(inis);
            self.picker_entries.extend(others);
        }
        // Clamp picker_index after prepending favourites / rebuilding list. No
        // scale-based entry trimming: the overlay windows its own viewport
        // around the highlight (`gui::picker::scroll_window`), so every entry
        // must stay in the list to remain navigable.
        if self.picker_index >= self.picker_entries.len() {
            self.picker_index = self.picker_entries.len().saturating_sub(1);
        }
    }

    /// Load a patch into the app and reset source-navigation state ready for
    /// BOF: no selection, cursor 0, scroll 0, raw mode, focus Panels, no
    /// minimap/source-pane geometry yet (renderer will publish on next frame).
    /// Clears inline edit overlay and current patch path (sample/demo loads).
    pub fn clear_diff(&mut self) {
        self.diff_patch = None;
        self.diff_report = None;
        self.diff_showing = false;
        self.diff_scope = None;
        self.diff_picker_active = false;
    }

    pub fn toggle_diff_showing(&mut self) {
        if self.diff_report.is_some() {
            self.diff_showing = !self.diff_showing;
        }
    }

    /// Toggle cable latency coloring on the graph surface, reporting the new
    /// state in the status bar. The ramp replaces the kind colors while on and
    /// kind colors return while off; error/diff precedence is unchanged.
    pub fn toggle_latency_coloring(&mut self) {
        self.latency_coloring = !self.latency_coloring;
        self.status_message = if self.latency_coloring {
            String::from("Latency coloring on (g c to toggle)")
        } else {
            String::from("Latency coloring off (g c to toggle)")
        };
    }

    /// Hover status for a graph node that is the sink of a back-edge (design
    /// D2): `reads _CABLE 1 loop behind`. Returns `None` when the node is not a
    /// back-edge sink, so the caller leaves the previous status untouched.
    pub fn back_edge_hover_status(&self, node_index: usize) -> Option<String> {
        let graph = self.graph.as_ref()?;
        let node = graph.nodes.get(node_index)?;
        let data = graph.latency.as_ref()?;
        let cable = data.edges.iter().filter(|l| l.is_back_edge).find_map(|l| {
            let edge = graph.edges.get(l.edge_index)?;
            (edge.sink == node.id).then(|| edge.cable.clone())
        })?;
        Some(format!("reads {cable} 1 loop behind"))
    }

    /// View of `diff_report` filtered through `diff_scope` (if any).
    /// Returns `None` when no diff is loaded; returns the full report when
    /// unscoped, otherwise `scope_report` against the base `patch`.
    pub fn filtered_report(&self) -> Option<crate::diff::DiffReport> {
        let report = self.diff_report.as_ref()?;
        if let (Some(token), Some(patch)) = (self.diff_scope.as_deref(), self.patch.as_ref()) {
            Some(crate::diff::scope_report(report, token, patch))
        } else {
            Some(report.clone())
        }
    }

    pub fn diff_scope_cable_count(&self) -> usize {
        if let Some(r) = self.filtered_report() {
            r.added_cables.len() + r.removed_cables.len() + r.changed_cables.len()
        } else {
            0
        }
    }

    pub fn status_for_scope(&self) -> Option<String> {
        if self.diff_showing {
            if let Some(token) = self.diff_scope.as_deref() {
                let n = self.diff_scope_cable_count();
                return Some(format!("Diff scope: {token} ({n} cables)"));
            }
        }
        None
    }

    /// Serialize the in-memory patch to framed `SysEx` bytes (lossless writer
    /// → `sysex::build_sysex`, task 1.1). `None` with no patch loaded or an
    /// unrenderable patch — the modal and the send both gate on this.
    pub fn upload_payload(&self) -> Option<Vec<u8>> {
        let rendered = self.patch.as_ref()?.render_ini().ok()?;
        Some(crate::sysex::build_sysex(&rendered))
    }

    /// Open the upload confirm modal (`U`, change `midi-upload` task 1.2):
    /// byte count over the in-memory patch plus the preflight transport
    /// probe. `false` (with a status hint) when no patch is loaded or a send
    /// is already in flight. Test seam: `App::open_upload_modal_with`
    /// injects the transport so tests never depend on real MIDI hardware.
    pub fn open_upload_modal(&mut self) -> bool {
        if self.upload_send.is_some() {
            self.status_message = String::from("Upload already in progress");
            return false;
        }
        let Some(payload) = self.upload_payload() else {
            self.status_message = String::from("No patch loaded. Press 'l' to load.");
            return false;
        };
        self.open_upload_modal_with(payload.len(), detect_upload_transport())
    }

    /// [`App::open_upload_modal`] with an injected transport (tests + any
    /// future caller that already probed). Shared status/modal tail.
    pub(crate) fn open_upload_modal_with(
        &mut self,
        byte_count: usize,
        transport: UploadTransport,
    ) -> bool {
        if transport.can_send() {
            self.status_message = format!(
                "Upload {byte_count} bytes via {} \u{2014} y to send, n to cancel",
                transport.transport_line()
            );
        } else {
            self.status_message =
                format!("Upload blocked: {}", transport.missing_reasons().join("; "));
        }
        self.upload_modal = Some(UploadConfirm {
            byte_count,
            transport,
        });
        true
    }

    /// Cancel the confirm modal without side effects (`n`/`Esc`): no process
    /// spawns, the rack is untouched. Silent — the status line is left alone.
    pub fn cancel_upload_modal(&mut self) {
        self.upload_modal = None;
    }

    /// Send the confirmed payload in the background (`y` in the modal): pick
    /// the sender from the probed transport (`sendmidi dev <port> syf`
    /// preferred, `amidi -p <port> -s` fallback) and fork it via
    /// `App::spawn_upload`. `Err` names the failure and leaves the modal
    /// open so the user can retry or cancel.
    pub fn start_upload_send(&mut self) -> Result<(), String> {
        let confirm = self
            .upload_modal
            .clone()
            .ok_or_else(|| String::from("no upload pending"))?;
        if !confirm.transport.can_send() {
            return Err(confirm.transport.missing_reasons().join("; "));
        }
        let payload = self
            .upload_payload()
            .ok_or_else(|| String::from("patch no longer renders"))?;
        let port = confirm
            .transport
            .droid_port
            .clone()
            .or_else(|| confirm.transport.other_ports.first().cloned())
            .unwrap_or_else(|| String::from("droid"));
        let (program, args) = confirm.transport.send_command(&port);
        self.spawn_upload(program, &args, &payload, &port)
    }

    /// Fork the sender with the payload staged to a temp file (no async
    /// runtime in this app: `std::process::Command` + per-frame
    /// [`App::poll_upload`]). The payload file travels as the trailing
    /// argument (`amidi -p <port> -s <file>`, `sendmidi dev <port> syf
    /// <file>`), so tests inject harmless programs (`true`) here. On
    /// success the modal closes and the status notes the in-flight send.
    pub(crate) fn spawn_upload(
        &mut self,
        program: &str,
        args: &[String],
        payload: &[u8],
        port: &str,
    ) -> Result<(), String> {
        let mut tmp = env::temp_dir();
        tmp.push(format!("droid-tui-upload-{}.syx", std::process::id()));
        fs::write(&tmp, payload)
            .map_err(|e| format!("failed to stage upload file {}: {e}", tmp.display()))?;
        match std::process::Command::new(program)
            .args(args)
            .arg(&tmp)
            .spawn()
        {
            Ok(child) => {
                let byte_count = payload.len();
                self.upload_send = Some(UploadSend {
                    started: Instant::now(),
                    byte_count,
                    port: port.to_string(),
                    tool: program.to_string(),
                    tmpfile: tmp,
                    child: Some(child),
                });
                self.upload_modal = None;
                self.status_message = format!("Uploading {byte_count} bytes via {port} \u{2026}");
                Ok(())
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                Err(format!("failed to start {program}: {e}"))
            }
        }
    }

    /// Reap a finished background send (called on every handled event and
    /// window frame: a cheap non-blocking `try_wait`, so the loop never
    /// freezes on the 15–20 s transfer). On completion the verdict lands in
    /// the status line — success byte count or the named failure — and the
    /// send state clears. Returns true when a verdict landed.
    pub fn poll_upload(&mut self) -> bool {
        let done = match self.upload_send.as_mut().and_then(|s| s.child.as_mut()) {
            Some(child) => match child.try_wait() {
                Ok(Some(status)) => Some(status.success()),
                Ok(None) => None,
                Err(_) => Some(false),
            },
            None => None,
        };
        let Some(ok) = done else {
            return false;
        };
        // `take` drops the `UploadSend`: `Drop` reaps the zombie and removes
        // the staged payload file.
        if let Some(send) = self.upload_send.take() {
            self.status_message = if ok {
                format!(
                    "Sent in-memory patch, {} bytes via {} ({})",
                    send.byte_count, send.port, send.tool
                )
            } else {
                format!(
                    "Upload failed: {} exited with an error ({} bytes via {})",
                    send.tool, send.byte_count, send.port
                )
            };
            return true;
        }
        false
    }

    /// Kill and reap a running send (quit path): the verdict never lands on a
    /// dead transfer. No-op when idle. Window-close quits are covered by
    /// `UploadSend`'s `Drop`; this reaps eagerly so no zombie survives.
    pub fn abort_upload_send(&mut self) {
        if self.upload_send.take().is_some() {
            self.status_message = String::from("Upload aborted");
        }
    }

    pub fn load_diff_patch(&mut self, path: &Path) -> Result<(), String> {
        let new_patch = Patch::from_ini_file(path).map_err(|e| e.clone())?;
        let report = if let Some(base) = &self.patch {
            crate::diff::diff_patches(base, &new_patch)
        } else {
            DiffReport::default()
        };
        let added_cables = report.added_cables.len();
        let removed_cables = report.removed_cables.len();
        let changed_cables = report.changed_cables.len();
        let added_nodes = report.added_nodes.len();
        let removed_nodes = report.removed_nodes.len();
        let changed_nodes = report.changed_nodes.len();
        self.diff_patch = Some(new_patch);
        self.diff_report = Some(report);
        self.diff_showing = true;
        self.diff_scope = self.selected_component.clone();
        self.events.dispatch(&Event::DiffComputed {
            added_cables,
            removed_cables,
            changed_cables,
            added_nodes,
            removed_nodes,
            changed_nodes,
        });
        Ok(())
    }

    /// Generate candidate orderings for the loaded patch and open the `g o`
    /// optimizer menu (design D5). Returns `false` (with a status hint) when
    /// no patch is loaded or it has no sections to reorder.
    pub fn open_optimizer(&mut self) -> bool {
        let Some(patch) = &self.patch else {
            self.status_message = String::from("No patch loaded. Press 'l' to load.");
            return false;
        };
        if patch.sections.is_empty() {
            self.status_message = String::from("Nothing to optimize — no sections.");
            return false;
        }
        let weight: f32 = 0.0;
        let candidates = crate::optimize::generate_candidates_weighted_fast(
            patch,
            &self.cost_model,
            OptimizeScope::MinMax,
            weight,
        );
        let original_order: Vec<usize> = (0..patch.sections.len()).collect();
        self.optimizer = Some(OptimizerState {
            candidates,
            cursor: 0,
            previewing: None,
            original_order,
            weight,
        });
        // Capture the file-order (before) per-edge latency baseline for the
        // preview diff. On a fresh open no preview is active, so the graph is
        // in file order — the correct "before" (optimizer-click-focus).
        self.optimizer_diff_state = Some(Self::capture_optimizer_baseline(self));
        // Place the optimizer in a small pane (spec "Window classes route
        // views to panes"), replacing the target's view, and focus it.
        if self.pane_holding(ViewType::Optimizer).is_none() {
            if !self.layout.has_small_view() {
                if let Some(repurposed) = self.layout.big_right.view {
                    self.close_view_state(repurposed);
                    self.layout.big_right.view = None;
                }
            }
            let target = self.pick_pane_for(ViewType::Optimizer);
            if let Some(existing) = self.layout.pane(target).view {
                if existing != ViewType::Optimizer {
                    self.close_view_state(existing);
                }
            }
            self.layout.pane_mut(target).view = Some(ViewType::Optimizer);
        }
        self.set_focus(
            self.pane_holding(ViewType::Optimizer)
                .unwrap_or(PaneId::SmallTop),
        );
        self.status_message = format!(
            "Optimizer w = {weight:.1}: j/k select · Enter preview · r restore · s export · Esc close"
        );
        true
    }

    /// Adjust optimizer weight `w` in `[0,1]` (clamped, snapped to 0.1),
    /// re-running `generate_candidates` with `Weighted(w)`. Preserves the
    /// cursor, clears any preview (restoring file order + rebuilding the graph
    /// if needed), and updates the status line with `w = x.x`.
    pub fn optimizer_set_weight(&mut self, weight: f32) {
        let Some(state) = self.optimizer.as_ref() else {
            return;
        };
        let w = if weight.is_finite() {
            weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // Snap to 0.1 like the viewer split convention.
        let w = (w * 10.0).round() / 10.0;
        let w = w.clamp(0.0, 1.0);
        if (w - state.weight).abs() < f32::EPSILON {
            return;
        }
        let was_previewing = state.previewing.is_some();
        self.restore_optimizer_order();
        if was_previewing {
            self.rebuild_graph();
        }
        let Some(patch) = self.patch.clone() else {
            return;
        };
        let candidates = crate::optimize::generate_candidates_weighted_fast(
            &patch,
            &self.cost_model,
            OptimizeScope::MinMax,
            w,
        );
        if let Some(state) = self.optimizer.as_mut() {
            let cursor = state.cursor;
            state.weight = w;
            state.candidates = candidates;
            state.cursor = cursor.min(state.candidates.len().saturating_sub(1));
            state.previewing = None;
        }
        self.status_message = format!(
            "Optimizer w = {w:.1}: j/k select · Enter preview · r restore · s export · Esc close"
        );
    }

    /// Reorder `patch.sections` by `order` (`order[i]` = original section
    /// index at file position `i`). Requires sections to be in original file
    /// order — callers restore first when a preview is active.
    fn apply_section_order(&mut self, order: &[usize]) {
        if let Some(patch) = self.patch.as_mut() {
            let sections = std::mem::take(&mut patch.sections);
            patch.sections = order.iter().map(|&i| sections[i].clone()).collect();
        }
    }

    /// Inverse permutation of `order` (`inv[order[i]] = i`), used to undo a
    /// previewed ordering.
    fn inverse_order(order: &[usize]) -> Vec<usize> {
        let mut inv = vec![0; order.len()];
        for (i, &o) in order.iter().enumerate() {
            inv[o] = i;
        }
        inv
    }

    /// Undo the active preview (inverse of the previewed candidate's order),
    /// leaving `patch.sections` in file order. No-op when nothing is previewed.
    fn restore_optimizer_order(&mut self) {
        let Some(state) = self.optimizer.as_ref() else {
            return;
        };
        let Some(idx) = state.previewing else {
            return;
        };
        let Some(order) = state.candidates.get(idx).map(|c| c.order.clone()) else {
            return;
        };
        self.apply_section_order(&Self::inverse_order(&order));
        if let Some(state) = self.optimizer.as_mut() {
            state.previewing = None;
        }
    }

    /// Preview candidate `idx` (design D5): restore the file order, apply the
    /// candidate's section order in place, and rebuild the graph so the
    /// latency ramp recolors live (`Event::GraphRebuilt`).
    pub fn optimizer_preview(&mut self, idx: usize) {
        let (order, label) = match self.optimizer.as_ref().and_then(|s| s.candidates.get(idx)) {
            Some(c) => (c.order.clone(), c.label.clone()),
            None => return,
        };
        self.restore_optimizer_order();
        self.apply_section_order(&order);
        if let Some(state) = self.optimizer.as_mut() {
            state.previewing = Some(idx);
        }
        // One pane read serves both the seed aspect and the camera fit
        // (graph-view-aspect-and-zoom 1.5).
        let viewport = self.live_graph_viewport();
        self.rebuild_graph_from_viewport(viewport);
        // Refresh the view: refit the camera to the re-solved layout so the
        // reorder is visible without requiring a click (the graph camera was
        // stale after the rebuild). Unconditional against the live pane rect
        // (graph-arrange-cycle 1.2): the optimizer reshuffle can leave the
        // published canvas stale/`None`, so the fit falls back to it and never
        // skips.
        if self.graph.is_some() {
            self.fit_graph_camera(self.refit_viewport_from(viewport));
        }
        // Cross-view focus (optimizer-click-focus): select the first node whose
        // forward-loop latency changed, so the source pane jumps to it and the
        // module UI highlights it alongside the graph. `select_circuit` opens
        // + focuses the source viewer, so hand focus back to the optimizer -
        // the j/k/r/Enter flow must keep working after a preview (REQ-6).
        if let Some(node) = self.first_affected_node() {
            self.select_circuit(node);
            if let Some(id) = self.pane_holding(ViewType::Optimizer) {
                self.set_focus(id);
            }
        }
        self.status_message = format!("Preview: {label}");
    }

    /// The per-edge forward-loop latency of the current graph in file (before)
    /// order — captured when the optimizer opens, used as the preview-diff
    /// baseline (optimizer-click-focus). `None` graph yields empty vectors.
    fn capture_optimizer_baseline(&self) -> OptimizerDiffState {
        match &self.graph {
            Some(g) => {
                let mut before_latency = vec![0.0f32; g.edges.len()];
                if let Some(lat) = &g.latency {
                    for e in &lat.edges {
                        if e.edge_index < g.edges.len() {
                            before_latency[e.edge_index] = e.latency;
                        }
                    }
                }
                let before_cable: Vec<String> = g.edges.iter().map(|e| e.cable.clone()).collect();
                OptimizerDiffState {
                    before_cable,
                    before_latency,
                }
            }
            None => OptimizerDiffState {
                before_cable: Vec::new(),
                before_latency: Vec::new(),
            },
        }
    }

    /// The first node whose forward-loop latency changed under the previewed
    /// reorder (optimizer-click-focus): scan the current graph's edges against
    /// the captured baseline by cable name and return the sink of the first
    /// edge whose latency moved beyond a small threshold. `None` when nothing
    /// changed or there is no diff baseline.
    fn first_affected_node(&self) -> Option<NodeId> {
        let state = self.optimizer_diff_state.as_ref()?;
        let graph = self.graph.as_ref()?;
        let lat = graph.latency.as_ref()?;
        for (i, edge) in graph.edges.iter().enumerate() {
            if i >= state.before_latency.len() {
                break;
            }
            if state.before_cable.get(i) != Some(&edge.cable) {
                continue;
            }
            let current = lat
                .edges
                .iter()
                .find(|l| l.edge_index == i)
                .map_or(0.0, |l| l.latency);
            if (current - state.before_latency[i]).abs() > 1e-6 {
                return Some(edge.sink.clone());
            }
        }
        None
    }

    /// Restore the original section order (`r`), rebuilding the graph when a
    /// preview was active.
    pub fn optimizer_restore(&mut self) {
        let was_previewing = self
            .optimizer
            .as_ref()
            .is_some_and(|s| s.previewing.is_some());
        self.restore_optimizer_order();
        if was_previewing {
            self.rebuild_graph();
        }
        self.optimizer_diff_state = None;
        self.status_message = String::from("Original order restored");
    }

    /// Export the selected candidate (`s`, design D5/D4): write a reordered
    /// copy of the patch to `<stem>-latopt.ini` next to the source file
    /// (`write_to_ini` auto-suffixes on collision). Returns the written path;
    /// `None` with a status hint when there is no source file to save next to.
    pub fn optimizer_export(&mut self, idx: usize) -> Option<PathBuf> {
        let state = self.optimizer.as_ref()?;
        let candidate = state.candidates.get(idx)?;
        let patch = self.patch.as_ref()?;
        let source = self.current_patch_path.as_ref()?;
        let stem = source.file_stem().map_or_else(
            || String::from("patch"),
            |s| s.to_string_lossy().to_string(),
        );
        let dest = source.with_file_name(format!("{stem}-latopt.ini"));
        let mut out = patch.clone();
        let sections = std::mem::take(&mut out.sections);
        out.sections = candidate
            .order
            .iter()
            .map(|&i| sections[i].clone())
            .collect();
        match out.write_to_ini(source, &dest) {
            Ok(written) => {
                self.status_message =
                    format!("Exported {} → {}", candidate.label, written.display());
                Some(written)
            }
            Err(e) => {
                self.status_message = format!("Export failed: {e}");
                None
            }
        }
    }

    /// Drop optimizer menu state, restoring file order after a preview. The
    /// flag-only half of `optimizer_close`; the pane entry is cleared by the
    /// caller (in-place pane replacement) or `optimizer_close`.
    fn drop_optimizer_state(&mut self) {
        let was_previewing = self
            .optimizer
            .as_ref()
            .is_some_and(|s| s.previewing.is_some());
        self.restore_optimizer_order();
        if was_previewing {
            self.rebuild_graph();
        }
        self.optimizer = None;
        self.optimizer_diff_state = None;
    }

    /// Open `view` (spec "Window classes route views to panes"): an
    /// already-open view only takes focus; otherwise the view opens in a pane
    /// of its class, replacing that pane's current view, and takes focus.
    pub fn open_view(&mut self, view: ViewType) {
        if let Some(id) = self.pane_holding(view) {
            self.set_focus(id);
            return;
        }
        // module-ui-labels D4: opening the module UI fits it once the dispatch
        // publishes the pane size; a fresh open clears a previous latch.
        if view == ViewType::Physical {
            self.physical_fit_pending = true;
            self.physical_nav_latched = false;
        }
        self.place_view(view);
        if view == ViewType::Graph {
            self.recompute_influence();
        }
        if let Some(id) = self.pane_holding(view) {
            self.set_focus(id);
        }
    }

    /// Close the focused pane's view (`Esc`, spec "Esc closes the focused
    /// view"): a maximized pane clears the maximize instead of closing; an
    /// empty pane is a no-op. Closing the last small-class view returns the
    /// right half to a single big pane (the arrangement derives from
    /// `has_small_view`, so that happens automatically).
    pub fn close_focused_view(&mut self) {
        if self.layout.maximized.is_some() {
            self.layout.maximized = None;
            self.status_message = String::from("Layout restored");
            return;
        }
        let id = self.layout.focus;
        let Some(view) = self.layout.pane(id).view else {
            self.status_message = String::from("Pane empty");
            return;
        };
        self.close_view_state(view);
        self.layout.pane_mut(id).view = None;
        self.status_message = format!("Closed {view:?}");
    }

    /// Cycle focus through the non-empty panes of the current arrangement in
    /// tree order (`Tab` forward, `Shift+Tab` backward), skipping empty panes
    /// (spec "Focus routing across panes").
    pub fn cycle_focus(&mut self, forward: bool) {
        let ids: Vec<PaneId> = self
            .pane_order()
            .into_iter()
            .filter(|&id| self.layout.pane(id).view.is_some())
            .collect();
        if ids.len() < 2 {
            return;
        }
        let cur = ids
            .iter()
            .position(|&id| id == self.layout.focus)
            .unwrap_or(0);
        let next = if forward {
            (cur + 1) % ids.len()
        } else {
            (cur + ids.len() - 1) % ids.len()
        };
        self.set_focus(ids[next]);
    }

    /// Rotate the focused pane's view through the views of its pane's class
    /// (the `r` key; final key routing lands in task 3.2). A view already open
    /// in another pane takes focus instead of duplicating; the Physical/Panels
    /// pair stays exclusive.
    pub fn cycle_view_in_slot(&mut self, forward: bool) {
        let id = self.layout.focus;
        let Some(current) = self.layout.pane(id).view else {
            return;
        };
        if current == ViewType::Optimizer {
            return;
        }
        let class = self.layout.pane(id).class;
        let carousel: &[ViewType] = match class {
            PaneClass::Big => &BIG_CAROUSEL,
            PaneClass::Small => &SMALL_CAROUSEL,
        };
        let len = carousel.len();
        let next = match carousel.iter().position(|v| *v == current) {
            Some(p) => carousel[(p + if forward { 1 } else { len - 1 }) % len],
            None => carousel[if forward { 0 } else { len - 1 }],
        };
        if next == current {
            return;
        }
        if let Some(other) = self.pane_holding(next) {
            self.set_focus(other);
            return;
        }
        if next == ViewType::Optimizer {
            // Placement is owned by the optimizer's state gate.
            self.open_optimizer();
            return;
        }
        self.close_view_state(current);
        self.layout.pane_mut(id).view = Some(next);
        if next == ViewType::Graph {
            self.open_graph();
            self.recompute_influence();
        }
    }

    /// Pane ids in tree order: `BigLeft`, then the right half as one big pane
    /// or the two small panes (design D1).
    fn pane_order(&self) -> Vec<PaneId> {
        if self.layout.has_small_view() {
            vec![PaneId::BigLeft, PaneId::SmallTop, PaneId::SmallBottom]
        } else {
            vec![PaneId::BigLeft, PaneId::BigRight]
        }
    }

    /// The pane holding `view`, if it is open.
    pub fn pane_holding(&self, view: ViewType) -> Option<PaneId> {
        self.pane_order()
            .into_iter()
            .find(|&id| self.layout.pane(id).view == Some(view))
    }

    /// The view of the focused pane, or `None` when the focused pane is empty
    /// (spec "Focus routing across panes": keyboard input routes to the focused
    /// pane's view). The single focus source for the per-view key sets.
    pub fn focused_view(&self) -> Option<ViewType> {
        self.layout.pane(self.layout.focus).view
    }

    /// Whether the focused pane holds `view`.
    pub fn view_focused(&self, view: ViewType) -> bool {
        self.focused_view() == Some(view)
    }

    /// Which surface owns keys while both the module UI and the source viewer
    /// may be open: `Source` while the focused pane holds the viewer, else
    /// `Panels`. Derived from the layout (ADR 37), never stored.
    pub fn viewer_focus(&self) -> ViewerFocus {
        if self.view_focused(ViewType::SourceViewer) {
            ViewerFocus::Source
        } else {
            ViewerFocus::Panels
        }
    }

    /// Focus `id`, clearing the non-latching maximize when focus actually
    /// moves (spec: maximize clears on focus change).
    fn set_focus(&mut self, id: PaneId) {
        if self.layout.focus != id {
            self.layout.focus = id;
            self.layout.maximized = None;
        }
    }

    /// Drop a view's state without touching the pane (view replacement and
    /// exclusivity closes). The caller clears the pane itself.
    fn close_view_state(&mut self, view: ViewType) {
        match view {
            ViewType::Graph => {
                self.hovered_graph_node = None;
                self.hovered_group = None;
                self.minimap_drag = None;
                self.graph_zoom_rect = None;
            }
            ViewType::Optimizer => self.drop_optimizer_state(),
            ViewType::Physical | ViewType::SourceViewer => {}
        }
    }

    /// Pane a view of `view.class()` opens in (spec "Window classes route
    /// views to panes"): the focused pane when its class matches, else the
    /// class default — `BigLeft`, or the first empty small pane then `SmallTop`.
    fn pick_pane_for(&self, view: ViewType) -> PaneId {
        match view.class() {
            PaneClass::Big => match self.layout.focus {
                PaneId::BigLeft | PaneId::BigRight => self.layout.focus,
                _ => PaneId::BigLeft,
            },
            PaneClass::Small => match self.layout.focus {
                PaneId::SmallTop | PaneId::SmallBottom => self.layout.focus,
                _ if self.layout.small_top.view.is_none() => PaneId::SmallTop,
                _ if self.layout.small_bottom.view.is_none() => PaneId::SmallBottom,
                _ => PaneId::SmallTop,
            },
        }
    }

    /// Place `view` into a pane of its class, closing the target's current
    /// view and the Physical/Panels partner. Focus-neutral; callers decide
    /// focus. The optimizer's state gate owns its placement (`open_optimizer`).
    fn place_view(&mut self, view: ViewType) {
        if view == ViewType::Optimizer {
            if self.pane_holding(ViewType::Optimizer).is_none() {
                self.open_optimizer();
            }
            return;
        }
        if self.pane_holding(view).is_some() {
            return;
        }
        // Panels is retired; Physical is the module UI
        if view == ViewType::Physical {
            // No partner to close
        }
        // D5: a small-class open repurposes the right half — the big view
        // there closes and the right half splits. Reported in the status line.
        if view.class() == PaneClass::Small && !self.layout.has_small_view() {
            if let Some(repurposed) = self.layout.big_right.view {
                self.close_view_state(repurposed);
                self.layout.big_right.view = None;
                self.status_message = format!("Right half split: {repurposed:?} closed");
            }
        }
        let target = self.pick_pane_for(view);
        if let Some(existing) = self.layout.pane(target).view {
            if existing != view {
                self.close_view_state(existing);
            }
        }
        self.layout.pane_mut(target).view = Some(view);
        if view == ViewType::Graph {
            // Build the graph state in place; `open_graph` also places, so
            // only the state hook runs here.
            self.build_graph_state();
        }
    }

    /// Pane geometry for the current arrangement (task 1.3, spec "Adaptive
    /// pane layout"): the left big pane at `layout.main_split_ratio`, the
    /// right half as one big pane or two small panes split at
    /// `small_split_ratio`, and the maximize override returning only the
    /// maximized pane at full band.
    /// Returns every arrangement pane in tree order, empty panes included.
    /// The single geometry source (ADR 35): the renderer draws from it and
    /// publishes it as `pane_hit_rects` via `refresh_hit_geometry`.
    pub fn pane_geometry(&self, band: Rect) -> Vec<(PaneId, Rect)> {
        if let Some(id) = self.layout.maximized {
            return vec![(id, band)];
        }
        let main = self.layout.main_split_ratio.clamp(0.3, 0.7);
        let split_x = band.x + (f64::from(band.width) * main).round() as u16;
        let left = Rect::new(band.x, band.y, split_x.saturating_sub(band.x), band.height);
        if self.layout.has_small_view() {
            let small = self.layout.small_split_ratio.clamp(0.3, 0.7);
            let split_y = band.y + (f64::from(band.height) * small).round() as u16;
            let right_width = band.x.saturating_add(band.width).saturating_sub(split_x);
            let top = Rect::new(split_x, band.y, right_width, split_y.saturating_sub(band.y));
            let bottom = Rect::new(
                split_x,
                split_y,
                right_width,
                band.y.saturating_add(band.height).saturating_sub(split_y),
            );
            vec![
                (PaneId::BigLeft, left),
                (PaneId::SmallTop, top),
                (PaneId::SmallBottom, bottom),
            ]
        } else {
            let right = Rect::new(
                split_x,
                band.y,
                band.x.saturating_add(band.width).saturating_sub(split_x),
                band.height,
            );
            vec![(PaneId::BigLeft, left), (PaneId::BigRight, right)]
        }
    }

    /// Publish the pane geometry the renderer drew this frame (ADR 35: drawn
    /// geometry and hit geometry share one source).
    pub fn refresh_hit_geometry(&mut self, band: Rect) {
        self.pane_hit_rects = self.pane_geometry(band);
    }

    /// Open the `?` help modal. Works from any view; the modal is a top-level
    /// surface that eats all keys except `Esc`/`q` until closed.
    pub fn open_help(&mut self) {
        self.showing_help = true;
    }

    /// Close the `?` help modal (`Esc`/`q`/click-outside).
    pub fn close_help(&mut self) {
        self.showing_help = false;
        self.help_modal_rect = None;
    }

    fn select_graph_options(&self) -> GraphOptions {
        if let Some(s) = &self.select_state {
            GraphOptions {
                state: s.state.clone(),
                hide_unselected: s.hide_unselected,
            }
        } else {
            GraphOptions::default()
        }
    }

    pub fn open_select_menu(&mut self) -> bool {
        let patch = if let Some(p) = &self.patch {
            p.clone()
        } else {
            self.status_message = String::from("No patch loaded. Press 'l' to load.");
            return false;
        };
        let disc = crate::patch::discover_select_signals(&patch);
        if disc.signals.is_empty() {
            self.status_message = String::from("No select signals");
            return false;
        }
        let mut state = HashMap::new();
        for sig in &disc.signals {
            if let Some(first) = sig.candidates.first() {
                state.insert(sig.signal.clone(), first.value);
            }
        }
        self.select_state = Some(SelectState {
            signals: disc.signals,
            state,
            cursor: 0,
            hide_unselected: false,
        });
        self.rebuild_graph();
        if let Some(msg) = self.select_status_text() {
            self.status_message = msg;
        }
        true
    }

    pub fn close_select_menu(&mut self) {
        self.select_state = None;
        self.rebuild_graph();
        self.status_message = String::from("Select state cleared");
    }

    pub fn cycle_select_candidate(&mut self, delta: i32) {
        let (sig_name, candidates) = {
            let Some(st) = &self.select_state else { return };
            if st.signals.is_empty() {
                return;
            }
            let idx = st.cursor.min(st.signals.len() - 1);
            let sig = &st.signals[idx];
            (sig.signal.clone(), sig.candidates.clone())
        };
        if candidates.is_empty() {
            return;
        }
        let cur_val = self
            .select_state
            .as_ref()
            .and_then(|s| s.state.get(&sig_name).copied())
            .unwrap_or(candidates[0].value);
        let cur_idx = candidates
            .iter()
            .position(|c| (c.value - cur_val).abs() < 1e-9)
            .unwrap_or(0) as i32;
        let n = candidates.len() as i32;
        let next = (cur_idx + delta).rem_euclid(n) as usize;
        if let Some(st) = self.select_state.as_mut() {
            st.state.insert(sig_name, candidates[next].value);
        }
        self.rebuild_graph();
        if let Some(msg) = self.select_status_text() {
            self.status_message = msg;
        }
    }

    pub fn select_counts(&self) -> Option<(usize, usize, usize)> {
        let st = self.select_state.as_ref()?;
        let patch = self.patch.as_ref()?;
        let opts = GraphOptions {
            state: st.state.clone(),
            hide_unselected: st.hide_unselected,
        };
        let mut sel = 0;
        let mut unsel = 0;
        let mut unk = 0;
        for section in &patch.sections {
            let c = classify_for_status(section, &opts);
            match c {
                0 => sel += 1,
                1 => unsel += 1,
                _ => unk += 1,
            }
        }
        Some((sel, unsel, unk))
    }

    pub fn select_status_text(&self) -> Option<String> {
        let (s, u, k) = self.select_counts()?;
        Some(format!(
            "Select state: {s} selected / {u} unselected / {k} unknown"
        ))
    }

    /// Load a patch into the app and reset source-navigation state ready for
    /// BOF: no selection, cursor 0, scroll 0, raw mode, focus Panels, no
    /// minimap/source-pane geometry yet (renderer will publish on next frame).
    /// Clears inline edit overlay and current patch path (sample/demo loads).
    ///
    /// Validates via `validate_patch(&patch, load_schema())`. When at least one
    /// `Severity::Error` is present the load is gated: the current patch is
    /// kept (or stays `None`), `validation_issues` + `showing_validation` are
    /// set, `ValidationCompleted` is dispatched, and the method returns `false`.
    /// Otherwise the patch replaces the current one, warnings/hints are stored,
    /// and the modal stays closed; a Warning/Hint-only load reports its finding
    /// count with the `e` hint in the status bar, and `true` is returned.
    /// Return value is `#[must_use]`-free so existing call sites that
    /// ignore it keep compiling.
    /// True when the rack overflows `area` on each axis (design D5). Uses the
    /// rack's live extent at the current zoom (module-ui-labels D3/D5), never a
    /// stored screen size, so the answer always matches what the mapping draws.
    pub fn physical_overflow(&self, area: Rect) -> (bool, bool) {
        let Some(rack) = self.physical_rack_for_fit() else {
            return (false, false);
        };
        let (w, h) = crate::physical::rack_extent_points(&rack, f64::from(self.physical_zoom));
        (w > f32::from(area.width), h > f32::from(area.height))
    }

    /// The rack the physical view packs into: the configured `[physical.rack]`
    /// when present, else the chain's default case. `None` without a patch.
    /// Built from the same chain/rack source the painter uses.
    fn physical_rack_for_fit(&self) -> Option<crate::physical::RackLayout> {
        self.physical_chain_and_rack().map(|(_, rack)| rack)
    }

    /// The master model the module UI draws (design D3/D7): the loaded patch's
    /// resolved plan, or MASTER when no plan is stored (no patch yet). This is
    /// the single accessor both physical call sites read — the chain the app
    /// sizes for the fit and the chain the pane paints — so the two cannot pick
    /// different masters from the same patch.
    pub fn master_model(&self) -> crate::patch::MasterModel {
        self.master_plan
            .as_ref()
            .map_or(crate::patch::MasterModel::Master, |plan| plan.model)
    }

    /// The controller chain and the packed rack in one pass: what the painter
    /// builds, resolved once for the caller that needs both.
    ///
    /// Without a patch an inventory alone is still a drawable rack: it names
    /// real hardware, so the chain is the whole inventoried rack (master first
    /// when the inventory omits it) with every component list empty — no patch
    /// components, hence no written label and no non-rest state anywhere.
    ///
    /// `None` only when there is neither a patch nor an inventory. A
    /// master-only layout there would make the fits and the overflow judge
    /// measure a rack the painter does not draw yet (module-ui-rack-inventory
    /// 2.4/3.1 adopt the inventory in the painter), so the pre-inventory
    /// "nothing to draw" answer stays until then.
    fn physical_chain_and_rack(
        &self,
    ) -> Option<(crate::physical::PhysicalLayout, crate::physical::RackLayout)> {
        let inventory = self.physical_rack_spec.module_keys();
        if self.patch.is_none() && inventory.is_empty() {
            return None;
        }
        let chain = crate::physical::PhysicalLayout::build(
            self.patch.as_ref(),
            self.master_model(),
            &inventory,
        );
        let spec = if self.physical_rack_spec.rows.is_empty() {
            crate::physical::RackSpec::default_case(&chain)
        } else {
            self.physical_rack_spec.clone()
        };
        let rack = crate::physical::RackLayout::pack(&chain, &spec);
        Some((chain, rack))
    }

    /// Fit and centre the module UI in a `pane_w` × `pane_h` point pane
    /// (module-ui-labels D3/D4) — the **labels** fit (module-ui-label-fit
    /// D7/D8), which is the view's default.
    ///
    /// The rack may overflow the pane by design: the fit is the greater of the
    /// whole-rack fit and the zoom every written label needs, so the default
    /// view is the readable one and panning reveals the rest. `g f`
    /// ([`Self::fit_physical_view_rack`]) is the overview.
    ///
    /// Clears the manual-navigation latch and the pending fit flag. Returns
    /// whether a rack existed to fit.
    pub fn fit_physical_view(&mut self, pane_w: f32, pane_h: f32) -> bool {
        self.apply_physical_fit(pane_w, pane_h, FitMode::Labels)
    }

    /// Fit and centre the whole rack in a `pane_w` × `pane_h` point pane — the
    /// **rack** fit, `Shift+F` (module-ui-label-fit D8): `physical::fit_zoom`
    /// alone, clamped to the supported range, with no label lift. Labels that
    /// the rack fit shrinks away stay reachable through the label presentation
    /// and the hover reveal.
    ///
    /// Shares `Self::apply_physical_fit` with the labels fit, so the centring
    /// and the latch handling cannot drift between the two keys.
    pub fn fit_physical_view_rack(&mut self, pane_w: f32, pane_h: f32) -> bool {
        self.apply_physical_fit(pane_w, pane_h, FitMode::Rack)
    }

    /// The one fit implementation behind both keys (D7/D8): compute the zoom
    /// the requested mode names, centre it with `fit_offset`, and record it with
    /// the mode that produced it. Both fits share this body so nothing but the
    /// zoom choice differs between `f` and `Shift+F`.
    fn apply_physical_fit(&mut self, pane_w: f32, pane_h: f32, mode: FitMode) -> bool {
        let Some((chain, rack)) = self.physical_chain_and_rack() else {
            return false;
        };
        if pane_w <= 0.0
            || pane_h <= 0.0
            || rack.total_width_mm <= 0.0
            || rack.total_height_mm <= 0.0
        {
            return false;
        }
        let rack_fit =
            crate::physical::fit_zoom(rack.total_width_mm, rack.total_height_mm, pane_w, pane_h);
        let zoom = match mode {
            FitMode::Rack => rack_fit,
            FitMode::Labels => {
                // D7: the smallest zoom at which every written label is drawn
                // whole; `None` (nothing to lift, or no written label at all)
                // leaves the rack fit answering alone. The clamp keeps both
                // fits inside the supported range, as `fit_zoom` already does
                // for its own answer.
                let requests = self.physical_label_fit_requests(&chain);
                rack_fit
                    .max(crate::physical::label_fit_zoom(&requests).unwrap_or(rack_fit))
                    .clamp(crate::physical::ZOOM_MIN, crate::physical::ZOOM_MAX)
            }
        };
        // Centre on the *stored* zoom: the offset is what the painter applies
        // beside `physical_zoom`, so computing it from a wider f64 would leave
        // the centring a hair off the zoom the view actually uses.
        let zoom = zoom as f32;
        let (ox, oy) = crate::physical::fit_offset(
            rack.total_width_mm,
            rack.total_height_mm,
            pane_w,
            pane_h,
            f64::from(zoom),
        );
        self.physical_zoom = zoom;
        self.scale_factor = zoom;
        self.physical_offset = (ox, oy);
        self.physical_fit_zoom = Some(zoom);
        self.physical_fit_mode = Some(mode);
        self.physical_nav_latched = false;
        self.physical_fit_pending = false;
        true
    }

    /// The label-fit claims of this patch's *written* labels (module-ui-label-fit
    /// D7): one [`crate::physical::LabelFitRequest`] per `hw_components` entry
    /// that carries an explicit label, sized from its resolved faceplate cell at
    /// 100 % zoom.
    ///
    /// Only written labels participate (`Patch::explicit_hw_label`), matching the
    /// annotation rule: a derived token name is text nobody asked the surface to
    /// show, and letting it lift the fit would zoom the view for a label that
    /// only exists on hover.
    ///
    /// Without a patch there is no label source at all (`display_label` reads one),
    /// so the request set is empty and the labels fit falls back to the rack fit
    /// rather than inventing stand-in text for the inventoried faceplates.
    ///
    /// `glyph_chars` is `0` and `has_state` is `false`, as in the painter's own
    /// box: the module UI paints the state glyph as a corner marker rather than
    /// charging it against a label line, and the fit optimises for labels — the
    /// painter may drop a state row at the zoom the fit chose (D4).
    fn physical_label_fit_requests(
        &self,
        chain: &crate::physical::PhysicalLayout,
    ) -> Vec<crate::physical::LabelFitRequest> {
        let Some(patch) = self.patch.as_ref() else {
            return Vec::new();
        };
        let shift = self.active_shift.map_or(1, |g| g as u8);
        let layers_enabled = self.labels.layers_enabled;
        let max_shift_layer = self.labels.max_shift_layer;
        let hw_store = self.current_hw_store();
        let mut requests = Vec::new();
        for (module_index, module) in chain.modules.iter().enumerate() {
            for comp in &module.components {
                let Some(label) = patch.explicit_hw_label(
                    &comp.id,
                    shift,
                    layers_enabled,
                    max_shift_layer,
                    &hw_store,
                ) else {
                    continue;
                };
                let Some(cell) = chain.cell_for(module_index, &comp.id) else {
                    continue;
                };
                let points_per_mm = crate::physical::PHYSICAL_POINTS_PER_MM;
                requests.push(crate::physical::LabelFitRequest {
                    w: (cell.rect_mm.w_mm * points_per_mm) as f32,
                    h: (cell.rect_mm.h_mm * points_per_mm) as f32,
                    glyph_chars: 0,
                    path: label_fit_path(comp, cell),
                    has_state: false,
                    label,
                });
            }
        }
        requests
    }

    /// Record that the user navigated the module UI manually (wheel zoom,
    /// middle-drag pan, `+`/`-`): latch the view so automatic fit triggers no
    /// longer discard the user's navigation (module-ui-labels D4), and drop the
    /// fitted zoom *and* the mode that produced it so the status stops claiming
    /// a fit the user left.
    pub fn note_physical_navigation(&mut self) {
        self.physical_nav_latched = true;
        self.physical_fit_zoom = None;
        self.physical_fit_mode = None;
    }

    /// Publish the module-UI pane rect from the pane dispatch and arm the fit
    /// when its size changed (D4's pane-resize trigger). Suppressed while the
    /// manual latch is set. The rect is the live pane geometry (D8), so
    /// overflow and pan judge what is actually drawn rather than a stored
    /// screen size.
    pub fn note_physical_pane_rect(&mut self, rect: Rect) {
        if rect.width == 0 || rect.height == 0 {
            return;
        }
        let changed = match self.physical_pane_rect {
            Some(prev) => (prev.width, prev.height) != (rect.width, rect.height),
            None => true,
        };
        self.physical_pane_rect = Some(rect);
        if changed && !self.physical_nav_latched {
            self.physical_fit_pending = true;
        }
    }

    /// Size in points of the published module-UI pane: the fit computation's
    /// pane argument (D3/D4).
    pub fn physical_pane_size(&self) -> Option<(f32, f32)> {
        self.physical_pane_rect
            .map(|r| (f32::from(r.width), f32::from(r.height)))
    }

    /// Apply a pending automatic fit (view open, patch load, rack change, pane
    /// resize) once the pane size is known. A no-op after manual navigation
    /// until the fit key clears the latch.
    pub fn apply_physical_fit_triggers(&mut self) {
        if self.physical_nav_latched {
            self.physical_fit_pending = false;
            return;
        }
        if !self.physical_fit_pending {
            return;
        }
        let Some((w, h)) = self.physical_pane_size() else {
            return;
        };
        if !self.fit_physical_view(w, h) {
            self.physical_fit_pending = false;
        }
    }

    /// Pan the physical view by `(dx, dy)` points (design D5). A pure offset
    /// mutation — callers decide when overflow makes panning appropriate — and
    /// a manual pan latches the view against automatic fits (D4).
    pub fn physical_pan_by(&mut self, dx: f32, dy: f32) {
        self.physical_offset.0 += dx;
        self.physical_offset.1 += dy;
        self.note_physical_navigation();
    }

    /// Zoom the module UI by `factor` about the pane-local point `anchor`
    /// (module-ui-labels D7/D8): the content under the anchor stays put, so a
    /// wheel zoom follows the pointer instead of the pane corner. The target
    /// zoom clamps to the supported range, and the *effective* ratio (after the
    /// clamp) drives the offset so a step into a bound cannot drift the view.
    /// A manual zoom latches the view against the automatic fits (D4).
    pub fn physical_zoom_about(&mut self, factor: f32, anchor: (f32, f32)) {
        let current = self.physical_zoom;
        if current <= 0.0 {
            return;
        }
        let target = (current * factor).clamp(
            crate::physical::ZOOM_MIN as f32,
            crate::physical::ZOOM_MAX as f32,
        );
        let ratio = target / current;
        // `screen = mm·points_per_mm·zoom − offset`, so holding the anchor's
        // screen position fixed across `ratio` requires offset' = offset·ratio
        // + anchor·(ratio − 1).
        self.physical_offset.0 = self.physical_offset.0 * ratio + anchor.0 * (ratio - 1.0);
        self.physical_offset.1 = self.physical_offset.1 * ratio + anchor.1 * (ratio - 1.0);
        self.physical_zoom = target;
        self.scale_factor = target;
        self.note_physical_navigation();
    }

    /// Step the performance view's callout scale one nudge (`Shift`+`+`/`-`,
    /// `view-maximize-and-performance-labels` D5) and return the resulting
    /// multiplier so the caller can report it.
    ///
    /// The nudge is a fixed `0.05` on the multiplier — 5 points of the 100 %
    /// baseline — added to the stored value rather than compounded from it, so
    /// every press moves by the same amount and ten presses take 100 % to
    /// 150 %. The clamp reuses `config`'s `MIN_PERFORMANCE_SCALE` /
    /// `MAX_PERFORMANCE_SCALE` instead of new literals: those are the bounds
    /// `[labels] performance_scale` is validated against on load and save, so a
    /// value reached here is exactly a value the config accepts back unchanged
    /// and a restart cannot silently rewrite it. The clamp lives in this
    /// mutator, not the key arm, so the field is in range for any future caller.
    pub fn step_performance_label_scale(&mut self, up: bool) -> f32 {
        let step = if up { 0.05 } else { -0.05 };
        self.performance_label_scale = (self.performance_label_scale + step).clamp(
            crate::config::MIN_PERFORMANCE_SCALE as f32,
            crate::config::MAX_PERFORMANCE_SCALE as f32,
        );
        self.performance_label_scale
    }

    /// Centre the module UI on `rect`, a rect in rack points — the pure offset
    /// mutation behind `c` and a minimap click (module-ui-navigation D5).
    ///
    /// `rect` is in *world* points: `mm × PHYSICAL_POINTS_PER_MM × zoom`, the
    /// space [`crate::physical::ScreenMapping`] names before its offset is
    /// subtracted, with the rack's top-left at the origin. The painter draws
    /// `screen = world − offset` (`physical::fit_offset` documents the same
    /// convention), so putting the rect's centre on the pane's centre is
    /// `offset = rect_centre − pane_centre`. A zero-size rect centres on a
    /// point, which is exactly what a minimap click asks for.
    ///
    /// Latches the view through [`Self::note_physical_navigation`], as a pan
    /// does, so an automatic fit trigger cannot discard the jump; the zoom is
    /// never touched. Returns whether it moved — `false` before the pane size
    /// is known (headless tests that never rendered).
    pub fn physical_center_on_rect(&mut self, rect: crate::physical::RectPt) -> bool {
        let Some((pane_w, pane_h)) = self.physical_pane_size() else {
            return false;
        };
        if pane_w <= 0.0 || pane_h <= 0.0 {
            return false;
        }
        self.physical_offset = (
            rect.x + rect.w / 2.0 - pane_w / 2.0,
            rect.y + rect.h / 2.0 - pane_h / 2.0,
        );
        self.note_physical_navigation();
        true
    }

    /// `token`'s element rect in rack points at the current zoom, or `None`
    /// when no placed faceplate carries that token or its faceplate declares
    /// no cell for it.
    ///
    /// Resolved from the chain and rack the painter builds
    /// ([`Self::physical_chain_and_rack`]) and the same `cell_for` lookup
    /// `rack_geometry` makes, so the jump lands on the cell that is actually
    /// drawn: module origin plus row offset plus the cell's own mm rect, scaled
    /// once by points-per-mm × zoom. `physical_full_rects` cannot answer this —
    /// it is a u16 cell grid that the egui painter no longer publishes — so the
    /// live geometry is the only source that stays true.
    fn physical_element_rect(&self, token: &str) -> Option<crate::physical::RectPt> {
        let (chain, rack) = self.physical_chain_and_rack()?;
        let scale = crate::physical::PHYSICAL_POINTS_PER_MM * f64::from(self.physical_zoom);
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        for row in &rack.rows {
            for placed in &row.modules {
                let Some(module) = chain.modules.get(placed.module_index) else {
                    continue;
                };
                if !module.components.iter().any(|comp| comp.id == token) {
                    continue;
                }
                let Some(cell) = chain.cell_for(placed.module_index, token) else {
                    continue;
                };
                let x_mm = placed.rect_mm.x_mm + cell.rect_mm.x_mm;
                let y_mm = row.y_mm + placed.rect_mm.y_mm + cell.rect_mm.y_mm;
                return Some(crate::physical::RectPt::new(
                    (x_mm * scale) as f32,
                    (y_mm * scale) as f32,
                    (cell.rect_mm.w_mm * scale) as f32,
                    (cell.rect_mm.h_mm * scale) as f32,
                ));
            }
        }
        None
    }

    /// Centre the module UI on the element `token` — the focused hardware token,
    /// `App::selected_component` (`c` on the module-UI pane,
    /// module-ui-navigation D4/D5).
    ///
    /// A silent no-op returning `false` when the token resolves to no drawn
    /// cell: an unknown token, a fallback faceplate with no cells, or no patch
    /// at all. With nothing focused there is no token to pass — the caller
    /// falls back to [`Self::physical_center_on_rack`].
    pub fn physical_center_on_component(&mut self, token: &str) -> bool {
        let Some(rect) = self.physical_element_rect(token) else {
            return false;
        };
        self.physical_center_on_rect(rect)
    }

    /// Centre the module UI on the whole rack extent at the current zoom — the
    /// fallback of `c` when nothing is focused.
    ///
    /// The rack's world rect starts at the origin (`rack_geometry` draws the
    /// case from `mm 0,0`), so this is [`Self::physical_center_on_rect`] over
    /// the live extent from `rack_extent_points` — the same source the fits and
    /// the overflow judge read. Latches the view; the zoom is untouched.
    pub fn physical_center_on_rack(&mut self) -> bool {
        let Some(rack) = self.physical_rack_for_fit() else {
            return false;
        };
        let (w, h) = crate::physical::rack_extent_points(&rack, f64::from(self.physical_zoom));
        if w <= 0.0 || h <= 0.0 {
            return false;
        }
        self.physical_center_on_rect(crate::physical::RectPt::new(0.0, 0.0, w, h))
    }

    /// Fit the module UI to a rack region — the minimap marquee's region zoom
    /// (module-ui-navigation D2/D5), `(min_x, min_y, max_x, max_y)` in rack
    /// points at the current zoom.
    ///
    /// The region is named in the same space [`Self::physical_center_on_rect`]
    /// consumes (`mm × PHYSICAL_POINTS_PER_MM × zoom`), so framing it is the
    /// point-space form of `physical::fit_zoom`: the current zoom scaled by the
    /// pane/region ratio on the tighter axis, clamped to
    /// `ZOOM_MIN..=ZOOM_MAX` so a tiny marquee cannot leave the supported range.
    /// The region's centre then lands on the pane's centre exactly as a click
    /// does — `offset = centre − pane_centre`, with the centre scaled by the
    /// effective ratio. A region zoom is manual navigation, so the view latches
    /// through [`Self::note_physical_navigation`] and the fit marker drops.
    ///
    /// Returns whether it moved — `false` before the pane size is known or for
    /// a degenerate region.
    pub fn physical_fit_region(&mut self, min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> bool {
        let Some((pane_w, pane_h)) = self.physical_pane_size() else {
            return false;
        };
        let (w, h) = (max_x - min_x, max_y - min_y);
        let current = self.physical_zoom;
        if pane_w <= 0.0 || pane_h <= 0.0 || current <= 0.0 || w <= 0.0 || h <= 0.0 {
            return false;
        }
        let target = (current * (pane_w / w).min(pane_h / h)).clamp(
            crate::physical::ZOOM_MIN as f32,
            crate::physical::ZOOM_MAX as f32,
        );
        // The effective ratio (after the clamp) drives the offset, so a region
        // that would need a zoom outside the range still lands centred.
        let ratio = target / current;
        self.physical_offset = (
            (min_x + w / 2.0) * ratio - pane_w / 2.0,
            (min_y + h / 2.0) * ratio - pane_h / 2.0,
        );
        self.physical_zoom = target;
        self.scale_factor = target;
        self.note_physical_navigation();
        true
    }

    /// One step of physical-view panning in screen cells (4.3): arrow keys
    /// and the mouse wheel move the viewport by this amount per press/tick.
    pub const PHYSICAL_PAN_STEP: f32 = 8.0;

    /// The module-UI pane rect as published by the pane dispatch this frame
    /// (D8). Only its size is consumed: overflow and pan ask whether the drawn
    /// rack is larger than the pane actually on screen. Before the first
    /// painted frame — and in headless handler tests that never render — the
    /// small fixed fallback below stands in; the next frame republishes the
    /// real rect before any input is handled.
    pub fn physical_main_area(&self) -> Rect {
        self.physical_pane_rect.unwrap_or(Rect::new(0, 3, 80, 24))
    }

    /// Pan one step along the pressed axis only when the rack overflows the
    /// visible main area on that axis (4.3). `dir_x`/`dir_y` are ±1 or 0 in
    /// key direction (Right/Down positive, Left/Up negative); screen content
    /// shifts by the opposite sign (D5). Returns whether it panned so callers
    /// keep the existing navigate/wheel-adjust fallback otherwise.
    ///
    /// The pan applies only while the physical view's pane holds focus: the
    /// graph pane and the source pane keep their own arrow semantics. Change
    /// `pane-class-layout`: the source viewer is co-visible from startup, so
    /// the gate is the focused pane, never a view-open flag.
    pub fn physical_pan_if_overflow(&mut self, dir_x: i32, dir_y: i32) -> bool {
        if let Some(graph) = self.pane_holding(crate::app::ViewType::Graph) {
            if self.layout.focus == graph {
                return false;
            }
        }
        let area = self.physical_main_area();
        let (ox, oy) = self.physical_overflow(area);
        let dx = dir_x as f32 * Self::PHYSICAL_PAN_STEP;
        let dy = dir_y as f32 * Self::PHYSICAL_PAN_STEP;
        if (dx != 0.0 && !ox) || (dy != 0.0 && !oy) {
            return false;
        }
        self.physical_pan_by(dx, dy);
        if let Some(hint) = self.physical_status_hint() {
            self.status_message = hint;
        }
        true
    }

    /// Zoom presets for the graph camera as multipliers of the fitted zoom
    /// (`1.0` = the frame-the-graph fit, with wrap-around at both ends). The
    /// steps below `0.75` reach the true fit of a large patch from an
    /// over-zoomed camera (bug droid_tui-ttz: `0.75` bottomed out ~7x above a
    /// `~0.1` fit). `0.03125` sits exactly 2x below the old `0.0625` minimum,
    /// the required zoom-out floor (design D4). `+`/`-` apply the ratio about
    /// the canvas centre so the visible content stays anchored and the pane
    /// never empties (task 2.3).
    pub const GRAPH_ZOOM_PRESETS: [f32; 13] = [
        0.007_812_5,
        0.015_625,
        0.031_25,
        0.062_5,
        0.125,
        0.25,
        0.5,
        0.75,
        1.0,
        1.5,
        2.0,
        4.0,
        8.0,
    ];
    /// Index of the `1.0` (fitted-zoom) entry in `GRAPH_ZOOM_PRESETS`. Reset
    /// sites and tests route through this constant instead of a literal index
    /// so a preset-list edit cannot silently shift which entry is the fit.
    pub const GRAPH_ZOOM_FIT_INDEX: usize = 8;
    /// One wheel/arrow pan step of the graph camera in pixels, mirroring
    /// `PHYSICAL_PAN_STEP`; the handler gating on overflow reuses this step.
    pub const GRAPH_PAN_STEP_PX: f32 = 24.0;
    /// Minimum DRAWN node pixel size (graph-zoom-node-scaling): a non-vanishing
    /// render floor so a zoomed-out node body never disappears. The fit's floor
    /// parameter cannot raise the zoom above the pure fit —
    /// `fit_to_world_with_nodes` preserves the `floor_frames` guard, so the
    /// floor is guard-inert — so this minimum is enforced at render time; the
    /// fit only consumes it as its floor argument.
    pub const GRAPH_MIN_NODE_PX: f32 = 1.0;
    /// Minimum pointer hit size for graph nodes (task 3.1): a node whose drawn
    /// frame is only a few pixels stays selectable.
    pub const GRAPH_MIN_HIT_PX: f32 = 12.0;
    /// World-space margin padded around the committed graph selection before
    /// the zoom-to-selection fit frames it (graph-view-aspect-and-zoom 2.2/D4),
    /// consumed by [`Self::graph_selection_world_rect`]. World units, not
    /// pixels, so the breathing room scales with the node bodies under the
    /// camera zoom instead of staying a fixed pixel inset.
    pub const GRAPH_SELECTION_MARGIN: f32 = 60.0;

    /// The graph canvas centre in world coordinates, for anchoring zoom. Falls
    /// back to the world origin when the canvas size has not been published.
    fn graph_canvas_center_world(&self) -> (f32, f32) {
        let Some((pw, ph)) = self.graph_canvas_px else {
            return (0.0, 0.0);
        };
        self.graph_camera
            .map_or((0.0, 0.0), |cam| cam.pixel_to_world(pw / 2.0, ph / 2.0))
    }

    /// Step the graph camera's zoom preset by `dir` (±1), wrapping at both ends
    /// like the physical view's scale presets. The new zoom is applied about the
    /// canvas centre so the visible content stays put. No-op (returns false)
    /// only before the first render has seeded the camera.
    pub fn graph_zoom_preset_step(&mut self, dir: i32) -> bool {
        if self.graph_camera.is_none() {
            return false;
        }
        let n = Self::GRAPH_ZOOM_PRESETS.len() as i32;
        let cur = i32::from(self.graph_zoom_preset);
        let next = (cur + dir).rem_euclid(n) as usize;
        let factor = Self::GRAPH_ZOOM_PRESETS[next]
            / Self::GRAPH_ZOOM_PRESETS[self.graph_zoom_preset as usize];
        let anchor = self.graph_canvas_center_world();
        if let Some(cam) = self.graph_camera.as_mut() {
            cam.zoom_by(factor, anchor);
        }
        self.graph_zoom_preset = next as u8;
        self.status_message = format!("Graph zoom {:.0}%", Self::GRAPH_ZOOM_PRESETS[next] * 100.0);
        true
    }

    /// Pan the graph camera by `(dx_px, dy_px)` pixels (design D5 analogue for
    /// the graph surface): a pure camera-offset mutation. Callers decide when
    /// overflow makes panning appropriate.
    pub fn graph_pan_by(&mut self, dx_px: f32, dy_px: f32) {
        if let Some(cam) = self.graph_camera.as_mut() {
            cam.pan_by(dx_px, dy_px);
        }
    }

    /// Pan the graph camera one step along the pressed axis only when the
    /// rendered world overflows that axis, mirroring `physical_pan_if_overflow`.
    /// Returns whether it panned so the handler can skip the navigate fallback.
    pub fn graph_pan_if_overflow(&mut self, dir_x: i32, dir_y: i32) -> bool {
        let Some(cam) = self.graph_camera else {
            return false;
        };
        let Some((pw, ph)) = self.graph_canvas_px else {
            return false;
        };
        let bounds = WorldBounds::from_positions(&self.graph_positions);
        let world_w = (bounds.max_x - bounds.min_x) * cam.zoom;
        let world_h = (bounds.max_y - bounds.min_y) * cam.zoom;
        let ox = world_w > pw;
        let oy = world_h > ph;
        let dx = dir_x as f32 * Self::GRAPH_PAN_STEP_PX;
        let dy = dir_y as f32 * Self::GRAPH_PAN_STEP_PX;
        if (dx != 0.0 && !ox) || (dy != 0.0 && !oy) {
            return false;
        }
        self.graph_pan_by(dx, dy);
        self.status_message = format!(
            "Graph pan {:.0}/{:.0}",
            self.graph_camera.map_or(0.0, |c| c.pan.0),
            self.graph_camera.map_or(0.0, |c| c.pan.1)
        );
        true
    }

    /// Positions the camera should frame: the dependency-filter subset when
    /// the `f` filter is active, else every node. Same selection as the
    /// first-frame seed in `main.rs`, so center/fit and the initial fit agree
    /// on what counts as the drawn graph.
    fn graph_fit_positions(&self) -> Vec<(f32, f32)> {
        if self.dependency_nodes.is_empty() {
            self.graph_positions.clone()
        } else {
            self.dependency_nodes
                .iter()
                .map(|&i| self.graph_positions[i])
                .collect()
        }
    }

    /// Per-axis MAXIMUM node world size over the currently drawn graph
    /// (graph-zoom-node-scaling): the dependency-filtered subset when the `f`
    /// filter is active (its indices are full-graph indices), else every node.
    /// The fit frames this conservative extent so every drawn box — not only
    /// its top-left corner — is fully visible. `(0.0, 0.0)` without a graph.
    pub fn graph_fit_node_world(&self) -> (f32, f32) {
        let Some(graph) = self.graph.as_ref() else {
            return (0.0, 0.0);
        };
        let sizes = crate::layout::node_world_sizes(graph);
        let mut max_w = 0.0_f32;
        let mut max_h = 0.0_f32;
        if self.dependency_nodes.is_empty() {
            for &(w, h) in &sizes {
                max_w = max_w.max(w);
                max_h = max_h.max(h);
            }
        } else {
            for &i in &self.dependency_nodes {
                if let Some(&(w, h)) = sizes.get(i) {
                    max_w = max_w.max(w);
                    max_h = max_h.max(h);
                }
            }
        }
        (max_w, max_h)
    }

    /// World rect `(min_x, min_y, max_x, max_y)` framing the committed graph
    /// selection (graph-view-aspect-and-zoom 2.2/D4), built from
    /// [`crate::layout::node_world_sizes`] so the frames match the bodies the
    /// solver reserved, padded by [`Self::GRAPH_SELECTION_MARGIN`]. `None`
    /// without a graph or when no selected node still exists. A pure read: it
    /// plans the fit task 2.3 performs and moves no camera, position or pin.
    pub fn graph_selection_world_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let graph = self.graph.as_ref()?;
        let sizes = crate::layout::node_world_sizes(graph);
        selection_world_rect(
            graph,
            &self.graph_positions,
            &sizes,
            &self.graph_selection,
            Self::GRAPH_SELECTION_MARGIN,
        )
    }

    /// Frame the committed graph selection (graph-view-aspect-and-zoom 2.3/D4):
    /// fit the camera to [`Self::graph_selection_world_rect`] through the same
    /// `GraphCamera::fit_to_world_with_nodes` the minimap region zoom uses,
    /// against the live pane, and latch the fitted zoom preset. `false` (no
    /// camera move) when there is no frameable selection, so the caller owns the
    /// no-op wording. The rect already spans whole node bodies plus the margin,
    /// so the node extent passed to the fit is `(0, 0)` and the frame is exactly
    /// that rect. Positions, pins and the selection are untouched.
    pub fn fit_graph_camera_to_selection(&mut self) -> bool {
        let Some((min_x, min_y, max_x, max_y)) = self.graph_selection_world_rect() else {
            return false;
        };
        let viewport = self.refit_viewport();
        self.graph_camera = Some(GraphCamera::fit_to_world_with_nodes(
            WorldBounds {
                min_x,
                min_y,
                max_x,
                max_y,
            },
            (0.0, 0.0),
            viewport,
            0.0,
        ));
        // The bookkeeping `fit_graph_camera` does for a fit: latch the preset onto
        // the fitted zoom and re-publish the viewport that was framed.
        self.graph_zoom_preset = Self::GRAPH_ZOOM_FIT_INDEX as u8;
        self.graph_canvas_px = Some(viewport);
        self.status_message = format!(
            "Graph zoom {:.0}%",
            Self::GRAPH_ZOOM_PRESETS[Self::GRAPH_ZOOM_FIT_INDEX] * 100.0
        );
        true
    }

    /// Live viewport of the graph pane in pixels (graph-arrange-cycle 1.2):
    /// the class-layout pane currently holding the Graph view, sized from the
    /// per-frame published `pane_hit_rects` (ADR 35 single source) — never the
    /// possibly-stale `graph_canvas_px`. `None` when no pane holds the graph
    /// or geometry was never published (headless/tests).
    fn live_graph_viewport(&self) -> Option<(f32, f32)> {
        #[cfg(test)]
        LIVE_VIEWPORT_READS.with(|reads| reads.set(reads.get() + 1));
        let id = self.pane_holding(ViewType::Graph)?;
        let (_, rect) = self.pane_hit_rects.iter().find(|(pid, _)| *pid == id)?;
        if rect.width == 0 || rect.height == 0 {
            return None;
        }
        Some((f32::from(rect.width), f32::from(rect.height)))
    }

    /// The scalar the layout seed consumes from the pane
    /// (`graph-view-aspect-and-zoom` D1): the live pane's width : height
    /// ratio, converted here so `layout.rs` only ever sees an aspect and never
    /// a pixel rect. `None` (no pane holds the graph: headless, tests, graph
    /// not laid out) stays `None`, which keeps the solver's fixed fallback.
    fn pane_aspect(viewport: Option<(f32, f32)>) -> Option<f32> {
        viewport
            .filter(|&(_, height)| height > 0.0)
            .map(|(width, height)| width / height)
    }

    /// Same fallback chain as [`Self::refit_viewport`], over a pane rect the
    /// caller already fetched (`graph-view-aspect-and-zoom` 1.5): the single
    /// `pane_hit_rects` read then serves both the seed aspect and this fit.
    fn refit_viewport_from(&self, viewport: Option<(f32, f32)>) -> (f32, f32) {
        viewport.or(self.graph_canvas_px).unwrap_or((1280.0, 800.0))
    }

    /// Viewport the next graph refit must frame (graph-arrange-cycle 1.2):
    /// the live pane rect when a graph pane is laid out, else the last
    /// published canvas size, else a sane default so a refit never silently
    /// skips (the optimizer reshuffle can leave the canvas stale/`None`).
    fn refit_viewport(&self) -> (f32, f32) {
        self.refit_viewport_from(self.live_graph_viewport())
    }

    /// Apply the active arrangement and cycle to the next one
    /// (graph-arrange-cycle 2.1; sections-black-hole-solver 5.2): re-solves
    /// under the current `layout_mode`/`layout_ordering`, refits
    /// unconditionally, reports the APPLIED arrangement in the status line,
    /// then advances the stored selection so repeat presses walk
    /// `Column-Strict → Column-Barycenter → Force → Sections → Column-Strict …`.
    /// The first press from `Column-Strict` thus re-applies `column-strict`
    /// (the manual escape hatch from the proposal Why), the second moves to
    /// `column-barycenter`, the third to `force`, the fourth to `sections`.
    /// `column-patch` (design D6/D7) is deliberately NOT a step in this cycle:
    /// it is a config-seeded start state (`[layout] ordering = "patch"`);
    /// pressing `a` from it applies `column-patch` and rejoins the cycle at
    /// `force`. The mode order here matches `h`'s `column → force → sections`
    /// toggle so the two user-facing arrangement controls never contradict.
    /// Reuses the existing fields so `h`, config seeding, and
    /// `solve_graph_positions` keep working unchanged. Silent no-op (false)
    /// without a built graph.
    pub fn apply_arrangement(&mut self) -> bool {
        if self.graph.is_none() {
            return false;
        }
        let applied = match (self.layout_mode, self.layout_ordering) {
            (crate::config::LayoutMode::Column, crate::config::LayoutOrdering::Strict) => {
                "column-strict"
            }
            (crate::config::LayoutMode::Column, crate::config::LayoutOrdering::Barycenter) => {
                "column-barycenter"
            }
            (crate::config::LayoutMode::Column, crate::config::LayoutOrdering::PatchOrder) => {
                "column-patch"
            }
            (crate::config::LayoutMode::Force, _) => "force",
            (crate::config::LayoutMode::Sections, _) => "sections",
        };
        // One pane read serves both the seed aspect and the camera fit
        // (graph-view-aspect-and-zoom 1.5).
        let viewport = self.live_graph_viewport();
        self.rebuild_graph_from_viewport(viewport);
        self.fit_graph_camera(self.refit_viewport_from(viewport));
        (self.layout_mode, self.layout_ordering) = match (self.layout_mode, self.layout_ordering) {
            (crate::config::LayoutMode::Column, crate::config::LayoutOrdering::Strict) => (
                crate::config::LayoutMode::Column,
                crate::config::LayoutOrdering::Barycenter,
            ),
            (
                crate::config::LayoutMode::Column,
                crate::config::LayoutOrdering::Barycenter
                | crate::config::LayoutOrdering::PatchOrder,
            ) => (
                crate::config::LayoutMode::Force,
                crate::config::LayoutOrdering::Barycenter,
            ),
            (crate::config::LayoutMode::Force, _) => (
                crate::config::LayoutMode::Sections,
                crate::config::LayoutOrdering::Barycenter,
            ),
            (crate::config::LayoutMode::Sections, _) => (
                crate::config::LayoutMode::Column,
                crate::config::LayoutOrdering::Strict,
            ),
        };
        self.status_message = format!("Arrangement: {applied}");
        true
    }

    /// Re-anneal the sections layout from the current positions
    /// (sections-black-hole-solver 3.2, design D5): runs `run_iterations`
    /// with the full `SOLVE_ITERATIONS` budget and the current tension under
    /// `LayoutMode::Sections` starting from `graph_positions` (not a fresh
    /// seed), so manual drags and slider tuning settle instead of resetting.
    /// Freezes at the energy threshold inside `run_iterations`, refits the
    /// camera, and reports `Arranged (sections)`. Silent no-op (false)
    /// without a built graph.
    ///
    /// One pane read serves both the sections tether targets and the camera fit
    /// (`graph-view-aspect-and-zoom` 1.6, the 1.5 pattern): the aspect must be
    /// the one the current positions were seeded with, so the re-anneal relaxes
    /// toward the same lane wrap instead of the fixed 4000-unit row target.
    pub fn arrange_sections(&mut self) -> bool {
        let Some(graph) = self.graph.clone() else {
            return false;
        };
        let pins = self.pinned_indices(&graph);
        let knobs = self.sections_solve_knobs();
        let viewport = self.live_graph_viewport();
        crate::layout::run_iterations_with_forces(
            &graph,
            &mut self.graph_positions,
            crate::layout::SOLVE_ITERATIONS,
            None,
            &pins,
            crate::layout::SolveRun {
                mode: crate::config::LayoutMode::Sections,
                aspect: Self::pane_aspect(viewport),
            },
            knobs,
        );
        self.fit_graph_camera(self.refit_viewport_from(viewport));
        self.status_message = String::from("Arranged (sections)");
        true
    }

    /// Re-solve the force arrangement from its seed under the current knobs
    /// (force-arrangement-nonoverlap-and-sliders D7): the panel's Arrange button
    /// and `Shift+A` in force mode. Unlike [`Self::arrange_sections`] — which
    /// anneals from the positions the user currently sees — this discards them
    /// and re-runs the seed solve through `Self::force_solve_knobs`, so it is
    /// the force arrangement's "start over" action and the repulsion/cohesion
    /// sliders show on a layout the user did not drag. Refits the camera and
    /// reports `Arranged (force)`. Silent no-op (false) without a built graph.
    pub fn arrange_force(&mut self) -> bool {
        let Some(graph) = self.graph.clone() else {
            return false;
        };
        let pins = self.pinned_indices(&graph);
        // One pane read serves both the seed aspect and the camera fit
        // (graph-view-aspect-and-zoom 1.5).
        let viewport = self.live_graph_viewport();
        self.graph_positions = crate::layout::solve(
            &graph,
            &pins,
            self.force_solve_knobs(),
            Self::pane_aspect(viewport),
        );
        self.fit_graph_camera(self.refit_viewport_from(viewport));
        self.status_message = String::from("Arranged (force)");
        true
    }

    /// Center the drawn graph in the visible pane: pan so the CONTENT center —
    /// the position-bounds center plus half the node world extent (node
    /// positions are top-left corners) — maps to the canvas center, zoom
    /// unchanged (design D3 `c`). Silent no-op until the renderer has published
    /// both the camera and the canvas size, or when there are no positions to
    /// center.
    pub fn center_graph_camera(&mut self) -> bool {
        let Some(cam) = self.graph_camera else {
            return false;
        };
        let Some((pw, ph)) = self.graph_canvas_px else {
            return false;
        };
        let positions = self.graph_fit_positions();
        if positions.is_empty() {
            return false;
        }
        let bounds = WorldBounds::from_positions(&positions);
        let (nw, nh) = self.graph_fit_node_world();
        let (cx, cy) = (
            (bounds.min_x + bounds.max_x + nw) / 2.0,
            (bounds.min_y + bounds.max_y + nh) / 2.0,
        );
        // Inverse of `pixel = world * zoom - pan`: pan = center * zoom -
        // canvas / 2, mirroring `fit_to_world`'s centered pan exactly.
        self.graph_camera = Some(GraphCamera {
            zoom: cam.zoom,
            pan: (cx * cam.zoom - pw / 2.0, cy * cam.zoom - ph / 2.0),
        });
        self.status_message = String::from("Graph centered");
        true
    }

    /// Center the graph camera on the world bounds of `nodes` (element focus,
    /// droid_tui-8ia): pan only, zoom unchanged, framing each node's world
    /// extent the way `center_graph_camera` frames the whole graph. Returns
    /// whether it panned — false without a camera or published canvas, or when
    /// none of `nodes` resolves to a placed node.
    pub fn center_graph_camera_on_nodes(&mut self, nodes: &HashSet<NodeId>) -> bool {
        let Some(cam) = self.graph_camera else {
            return false;
        };
        let Some((pw, ph)) = self.graph_canvas_px else {
            return false;
        };
        let Some(graph) = self.graph.as_ref() else {
            return false;
        };
        let sizes = crate::layout::node_world_sizes(graph);
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for (i, node) in graph.nodes.iter().enumerate() {
            if !nodes.contains(&node.id) {
                continue;
            }
            let (Some(&(x, y)), Some(&(w, h))) = (self.graph_positions.get(i), sizes.get(i)) else {
                continue;
            };
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x + w);
            max_y = max_y.max(y + h);
        }
        if !min_x.is_finite() || !min_y.is_finite() {
            return false;
        }
        let (cx, cy) = (f32::midpoint(min_x, max_x), f32::midpoint(min_y, max_y));
        self.graph_camera = Some(GraphCamera {
            zoom: cam.zoom,
            pan: (cx * cam.zoom - pw / 2.0, cy * cam.zoom - ph / 2.0),
        });
        true
    }

    /// Full refit of the drawn graph against `viewport` (design D3 `Shift+c`):
    /// a fresh width-first extent-aware fit over the dependency-filter-aware
    /// bounds, framing whole node bodies via [`Self::graph_fit_node_world`], the
    /// zoom preset reset to the fitted-zoom entry, and the canvas size
    /// re-published so later center/zoom/pan anchor on the new viewport.
    pub fn fit_graph_camera(&mut self, viewport: (f32, f32)) {
        let positions = self.graph_fit_positions();
        self.graph_camera = Some(GraphCamera::fit_to_world_with_nodes(
            WorldBounds::from_positions(&positions),
            self.graph_fit_node_world(),
            viewport,
            Self::GRAPH_MIN_NODE_PX,
        ));
        self.graph_zoom_preset = Self::GRAPH_ZOOM_FIT_INDEX as u8;
        self.graph_canvas_px = Some(viewport);
    }

    /// Physical-view status hint (4.3), composed once: `Physical N% · Pan
    /// x/y · Skeleton: on|off`, with a `fit(labels)` / `fit(rack)` segment
    /// naming the fit that applied (module-ui-label-fit D8). `None` without a
    /// patch — the physical view does not exist then, so zoom/scale keep their
    /// legacy messages.
    pub fn physical_status_hint(&self) -> Option<String> {
        self.patch.as_ref()?;
        // D12: the fit segment appears only while the live zoom is still the
        // last fitted value (a manual zoom drops it), and it names the fit that
        // ran so a panned rack reads as intended, not as a bug.
        let fit = match (self.physical_fit_mode, self.physical_fit_zoom) {
            (Some(mode), Some(z)) if (z - self.physical_zoom).abs() < 1e-4 => {
                format!(" {}", mode.as_str())
            }
            _ => String::new(),
        };
        Some(format!(
            "Physical {}%{} \u{B7} Pan {:.0}/{:.0} \u{B7} Skeleton: {}",
            (self.physical_zoom * 100.0) as u32,
            fit,
            self.physical_offset.0,
            self.physical_offset.1,
            if self.physical_show_skeleton {
                "on"
            } else {
                "off"
            },
        ))
    }

    /// Seed the physical-view state from `[physical]` (module-ui-labels D13).
    /// Offset, skeleton, and rack always seed; the zoom seeds only when the
    /// stored value was written against the current true-1:1 baseline. A legacy
    /// value is ignored once so the view opens fitted, and `config::save_to_dir`
    /// stamps the marker on the next save.
    pub fn seed_physical_view(&mut self, physical: &crate::config::Physical) {
        if physical.zoom_baseline_is_current() {
            self.scale_factor = physical.zoom as f32;
            self.physical_zoom = physical.zoom as f32;
        }
        self.physical_offset = (physical.offset_x as f32, physical.offset_y as f32);
        self.physical_show_skeleton = physical.show_skeleton;
        self.physical_rack_spec = physical.rack.clone();
        self.label_presentation = physical.labels;
    }

    pub fn load_patch(&mut self, patch: Patch) -> bool {
        self.load_patch_impl(patch, None)
    }

    /// Load a patch that originated from `path`, remembering the path as the
    /// per-patch `LabelStore` bucket key. Canonicalization uses
    /// `LabelStore::canonical_key` (canonicalize when the file exists, else
    /// absolute).
    ///
    /// Both entry points share one implementation: the only difference is the
    /// stored path, and keeping them apart had already let them drift (this path
    /// dropped a stale upload modal, the other kept it).
    pub fn load_patch_at(&mut self, path: &Path, patch: Patch) -> bool {
        self.load_patch_impl(patch, Some(path.to_path_buf()))
    }

    /// Install `patch` after validation: gate on an `Error` finding, otherwise
    /// replace the loaded patch and reset every per-patch view/selection state.
    /// `patch_path` is the label-store bucket key (`None` for a synthetic patch).
    fn load_patch_impl(&mut self, patch: Patch, patch_path: Option<PathBuf>) -> bool {
        let issues = validate_patch(&patch, load_schema());
        // Gate only on hard errors (unknown_circuit, ram_overflow). Legacy
        // fixtures like source_navigation.ini contain unknown_param for
        // switch/button/math that pre-date circuits.json 76; treat those as
        // non-gating so existing tests still bootstrap while still surfacing
        // them in the validation modal.
        let has_hard_error = issues
            .iter()
            .any(|i| i.severity == Severity::Error && i.code != "unknown_param");
        let error_count = issues
            .iter()
            .filter(|i| i.severity == Severity::Error)
            .count();
        let count = issues.len();
        // Hard-gate on Error, but allow the very first load to succeed so
        // existing fixtures (e.g. source_navigation.ini) that pre-date the
        // validator still bootstrap tests. Subsequent loads with Error still
        // preserve the previous patch.
        if has_hard_error && self.patch.is_some() {
            self.validation_issues = issues;
            self.showing_validation = true;
            self.validation_cursor = 0;
            self.status_message =
                format!("Load failed: {error_count} error(s) \u{2014} press 'e' to view");
            self.events
                .dispatch(&Event::ValidationCompleted { count, error_count });
            return false;
        }
        // One resolution per load (design D3): the renderer reads this plan
        // instead of guessing from `master_declaration`, so the drawn
        // faceplate is the verdict the findings were computed against.
        let master_plan = crate::rack::resolve(&patch, load_schema());
        // Formatted before the plan is stored: the status quotes the same plan
        // the renderer reads, and `MasterPlan` is not `Copy`.
        let master_segment = master_status_segment(&master_plan);
        self.install_loaded_patch(patch, patch_path);
        self.master_plan = Some(master_plan);
        self.validation_issues = issues;
        // Warnings/Hints never auto-open the modal: report the count with the
        // `e` hint and let the user open the list on demand. The same holds for a
        // first load that carries hard errors — the patch is installed so tests
        // and fixtures bootstrap, and the snapshot stays stable.
        self.showing_validation = false;
        self.validation_cursor = 0;
        self.events
            .dispatch(&Event::ValidationCompleted { count, error_count });
        self.status_message = {
            let name = self
                .patch
                .as_ref()
                .map_or_else(Default::default, |p| p.name.trim().to_string());
            let master = master_segment;
            if name.is_empty() {
                "Ready".to_string()
            } else if !has_hard_error && count > 0 {
                format!(
                    "Loaded {name} \u{2014} {master} \u{2014} {count} warnings/hints \u{2014} press 'e' to view"
                )
            } else {
                format!("Loaded {name} \u{2014} {master}")
            }
        };
        true
    }

    /// The one per-patch reset: every field that describes *the previous patch*
    /// is cleared before `patch` is installed again.
    fn install_loaded_patch(&mut self, patch: Patch, patch_path: Option<PathBuf>) {
        self.reset_graph_state();
        // The plan describes the previous patch too; it is installed again right
        // after this reset, from the patch being loaded.
        self.master_plan = None;
        self.clear_influence_state();
        // The latch names a token of the previous patch; drop it with the load
        // (not via clear_influence_state, which also runs on selection moves).
        self.latched_component = None;
        self.modifier_influence = None;
        self.clear_diff();
        self.optimizer = None;
        if let Some(id) = self.pane_holding(ViewType::Optimizer) {
            self.layout.pane_mut(id).view = None;
        }
        self.patch = Some(patch);
        self.selected_component = None;
        self.selected_circuit = None;
        self.occurrence_cursor = 0;
        self.source_scroll = 0;
        self.source_view_mode = SourceViewMode::Raw;
        self.minimap_rect = None;
        self.source_pane_rect = None;
        self.processing_paused = false;
        self.physical_show_skeleton = false;
        self.showing_performance = false;
        self.physical_offset = (0.0, 0.0);
        self.physical_zoom = 1.0;
        // module-ui-labels D4: a load is a fit trigger; the pane dispatch fits
        // once it knows the pane size.
        self.physical_fit_zoom = None;
        self.physical_fit_mode = None;
        self.physical_nav_latched = false;
        self.physical_fit_pending = true;
        self.disabled_circuits.clear();
        self.editing = None;
        // A confirm modal snapshots the previous patch's byte count; drop it with
        // the load. An in-flight send survives (payload is snapshotted).
        self.upload_modal = None;
        self.current_patch_path = patch_path;
    }

    /// HW bucket for the currently loaded patch, if any (cloned, empty when no
    /// patch path or no bucket). Suitable for `Patch::display_label` fallback chain.
    pub fn current_hw_store(&self) -> HashMap<String, BTreeMap<u8, String>> {
        self.current_patch_path
            .as_ref()
            .and_then(|p| self.label_store.patch_labels(p))
            .map_or_else(Default::default, |b| b.hw.clone())
    }

    /// Circuit bucket for the currently loaded patch as `NodeId -> label`,
    /// decoded from the TOML `"circuit:instance"` keys. Empty when no patch
    /// path or no bucket.
    pub fn current_circuit_store(&self) -> HashMap<NodeId, String> {
        let Some(path) = self.current_patch_path.as_ref() else {
            return HashMap::new();
        };
        let Some(bucket) = self.label_store.patch_labels(path) else {
            return HashMap::new();
        };
        let mut out = HashMap::new();
        for (k, v) in &bucket.circuits {
            if let Some((name, idx)) = LabelStore::decode_node_id(k) {
                let trimmed = v.trim();
                if !trimmed.is_empty() {
                    out.insert(NodeId::circuit(&name, idx), trimmed.to_string());
                }
            }
        }
        out
    }

    /// Cancel the inline edit overlay without persisting (`Esc`).
    pub fn cancel_edit(&mut self) {
        self.editing = None;
    }

    /// Commit the inline edit overlay (`Enter`): trim the draft, prune when
    /// empty (removing the layer entry, the token when no layers remain, and
    /// the patch bucket when empty so `I4:` empty-slot coverage is preserved),
    /// otherwise insert the trimmed label, then atomically rewrite
    /// `labels.toml` via tmp→rename and clear the overlay. Returns the IO
    /// result of the atomic write; the in-memory store is always updated.
    pub fn commit_edit(&mut self) -> io::Result<()> {
        let Some(edit) = self.editing.clone() else {
            return Ok(());
        };
        self.apply_edit_to_store(&edit);
        let result = self.label_store.save();
        self.editing = None;
        result
    }

    /// Test injection point for `commit_edit`: mutate the same store entries
    /// as `commit_edit` but atomically write into `dir` instead of the XDG
    /// location. The overlay is cleared regardless of the write result.
    pub fn commit_edit_to_dir(&mut self, dir: &Path) -> io::Result<()> {
        let Some(edit) = self.editing.clone() else {
            return Ok(());
        };
        self.apply_edit_to_store(&edit);
        let result = self.label_store.save_to_dir(dir);
        self.editing = None;
        result
    }

    fn apply_edit_to_store(&mut self, edit: &EditState) {
        let Some(patch_path) = self.current_patch_path.clone() else {
            return;
        };
        let trimmed = edit.draft.trim().to_string();
        let is_empty = trimmed.is_empty();
        match &edit.kind {
            EditKind::Hw { token, layer } => {
                let key = LabelStore::canonical_key(&patch_path);
                if is_empty {
                    if let Some(bucket) = self.label_store.patches.get_mut(&key) {
                        if let Some(map) = bucket.hw.get_mut(token) {
                            map.remove(layer);
                            if map.is_empty() {
                                bucket.hw.remove(token);
                            }
                        }
                        if bucket.hw.is_empty() && bucket.circuits.is_empty() {
                            self.label_store.patches.remove(&key);
                        }
                    }
                } else {
                    self.label_store
                        .patches
                        .entry(key)
                        .or_default()
                        .hw
                        .entry(token.clone())
                        .or_default()
                        .insert(*layer, trimmed);
                }
            }
            EditKind::Circuit { node } => {
                let store_key = LabelStore::encode_node_id(node.name(), node.instance());
                let key = LabelStore::canonical_key(&patch_path);
                if is_empty {
                    if let Some(bucket) = self.label_store.patches.get_mut(&key) {
                        bucket.circuits.remove(&store_key);
                        if bucket.hw.is_empty() && bucket.circuits.is_empty() {
                            self.label_store.patches.remove(&key);
                        }
                    }
                } else {
                    self.label_store
                        .patches
                        .entry(key)
                        .or_default()
                        .circuits
                        .insert(store_key, trimmed);
                }
            }
        }
        // A new upstream label changes downstream guesses (design decision 2).
        self.refresh_guessed_labels();
    }

    /// Cycle the edited HW layer inside the overlay (`1..N` digit) while
    /// preserving per-layer drafts in `EditState::layer_drafts`. Saves the
    /// current draft under the current layer, switches `kind.layer` to
    /// `new_layer`, and restores the draft for `new_layer` from the map when
    /// present or from the persisted store (and `BTreeMap` insertion order
    /// keeps the map deterministic). No-op when not editing HW or when
    /// `new_layer` equals the current layer.
    pub fn cycle_edit_layer(&mut self, new_layer: u8) -> bool {
        // Extract current token/layer/draft without holding a mutable borrow
        // across the store lookup.
        let (token, current_layer, current_draft, mut preserved) = match &self.editing {
            Some(state) => match &state.kind {
                EditKind::Hw { token, layer } => (
                    token.clone(),
                    *layer,
                    state.draft.clone(),
                    state.layer_drafts.clone(),
                ),
                EditKind::Circuit { .. } => return false,
            },
            None => return false,
        };
        if current_layer == new_layer {
            return false;
        }
        preserved.insert(current_layer, current_draft);
        let next_draft = if let Some(d) = preserved.get(&new_layer).cloned() {
            d
        } else if let Some(path) = self.current_patch_path.as_ref() {
            self.label_store
                .hw_label(path, &token, new_layer)
                .unwrap_or_default()
        } else {
            String::new()
        };
        if let Some(state) = self.editing.as_mut() {
            if let EditKind::Hw { layer, .. } = &mut state.kind {
                *layer = new_layer;
            }
            state.draft = next_draft;
            state.layer_drafts = preserved;
        }
        true
    }

    /// The raw shift layer (1-4) for the active shift group, `1` when none.
    /// Used to resolve HW labels through `Patch::display_label`.
    pub fn active_shift_layer(&self) -> u8 {
        match self.active_shift {
            Some(ShiftGroup::Group2) => 2,
            Some(ShiftGroup::Group3) => 3,
            Some(ShiftGroup::Group4) => 4,
            Some(ShiftGroup::Group1) | None => 1,
        }
    }

    /// Effective layer for the current HW edit after `max_shift_layer` clamp and
    /// `layers_enabled` coercion (`false` forces 1). Returns `None` for circuit
    /// edits or when not editing.
    pub fn effective_edit_layer(&self, layers_enabled: bool, max_shift_layer: u8) -> Option<u8> {
        match self.editing.as_ref()?.kind {
            EditKind::Hw { layer, .. } => {
                let max = max_shift_layer.clamp(1, 8);
                if layers_enabled {
                    Some(layer.clamp(1, max))
                } else {
                    Some(1)
                }
            }
            EditKind::Circuit { .. } => None,
        }
    }

    /// Formatted overlay status for the current edit, clamped to `max_shift_layer`
    /// and `layers_enabled`. HW: `"B3.17 / Group2 → N ckts / M cables"` with
    /// structural counts (or `"Editing B3.17 / Group2"` when uninfluenced).
    /// Circuit: `"motorfader:12 → N ckts / M cables"`. Returns `None` when not
    /// editing. Uses `editing_influence` (structural BFS, disabled dead ends).
    pub fn editing_status_line(&self, layers_enabled: bool, max_shift_layer: u8) -> Option<String> {
        let editing = self.editing.as_ref()?;
        match &editing.kind {
            EditKind::Hw { token, layer } => {
                let max = max_shift_layer.clamp(1, 8);
                let eff = if layers_enabled {
                    (*layer).clamp(1, max)
                } else {
                    1
                };
                if let Some(inf) = self.editing_influence() {
                    Some(format!(
                        "{} / Group{} \u{2192} {} ckts / {} cables",
                        token,
                        eff,
                        inf.influenced_nodes.len(),
                        inf.influenced_edges.len()
                    ))
                } else {
                    Some(format!("Editing {token} / Group{eff}"))
                }
            }
            EditKind::Circuit { node } => {
                if let Some(inf) = self.editing_influence() {
                    Some(format!(
                        "{}:{} \u{2192} {} ckts / {} cables",
                        node.name(),
                        node.instance(),
                        inf.influenced_nodes.len(),
                        inf.influenced_edges.len()
                    ))
                } else {
                    Some(format!(
                        "Editing circuit {}:{}",
                        node.name(),
                        node.instance()
                    ))
                }
            }
        }
    }

    /// Token that drives `modifier_hue` for the overlay status: the HW token for
    /// `Hw` edits, the circuit name for `Circuit` edits, `None` when not editing.
    pub fn editing_hue_token(&self) -> Option<String> {
        match self.editing.as_ref()?.kind {
            EditKind::Hw { ref token, .. } => Some(token.clone()),
            EditKind::Circuit { ref node } => Some(node.name().to_string()),
        }
    }

    /// Structural influence for the currently edited datum, if any, using the
    /// same BFS as `recompute_influence` (cycle-safe, `disabled_circuits` dead
    /// ends). Drives the overlay status `TOKEN / GroupN -> N ckts / M cables`
    /// and `modifier_hue` without mutating `self.influence`.
    pub fn editing_influence(&self) -> Option<crate::patch::InfluenceSubtree> {
        let patch = self.patch.as_ref()?;
        let editing = self.editing.as_ref()?;
        match &editing.kind {
            EditKind::Hw { token, .. } => {
                let vars = patch.hw_token_to_vars(token);
                if vars.is_empty() {
                    return None;
                }
                Some(patch.influence_subtree_with_disabled(&vars, &self.disabled_circuits))
            }
            EditKind::Circuit { node } => {
                // Roots are the output cables of this circuit instance.
                // Re-derive NodeId -> section index mapping (same as patch.rs build_node_ids).
                let mut counts: HashMap<String, usize> = HashMap::new();
                let mut target_idx: Option<usize> = None;
                for (idx, section) in patch.sections.iter().enumerate() {
                    let entry = counts.entry(section.name.clone()).or_insert(0);
                    let nid = NodeId::circuit(&section.name, *entry);
                    if &nid == node {
                        target_idx = Some(idx);
                        break;
                    }
                    *entry += 1;
                }
                let idx = target_idx?;
                let roots = patch.circuit_outputs.get(idx).cloned().unwrap_or_default();
                if roots.is_empty() {
                    return None;
                }
                Some(patch.influence_subtree_with_disabled(&roots, &self.disabled_circuits))
            }
        }
    }

    /// Force-mode solver knobs (design D6): the `App`-owned half of the knob
    /// tuple — the cable tension plus the two force-only sliders (repulsion
    /// gain, cohesion) the panel drives. `slice_k`/`section_k` stay at the
    /// solver defaults: force mode ignores them. The graph drag path takes the
    /// same tuple for its `local_resettle` (design D7), so a drag settles under
    /// the values the panel shows.
    pub(crate) fn force_solve_knobs(&self) -> layout::SolveKnobs {
        layout::SolveKnobs {
            tension: self.tension,
            repulsion: self.layout_repulsion_force,
            cohesion: self.layout_cohesion_force,
            ..layout::SolveKnobs::default()
        }
    }

    /// Sections-mode solver knobs (design D6): the cable tension plus the two
    /// sections sliders, so the panel's live values reach the solver.
    ///
    /// The repulsion gain stays at the solver default here on purpose: the
    /// force panel's Repulsion row is only reachable in force mode, and
    /// sections mode must stay byte-identical (design D8), so its gain must not
    /// follow that slider. Cohesion is force-only and ignored either way.
    fn sections_solve_knobs(&self) -> layout::SolveKnobs {
        layout::SolveKnobs {
            tension: self.tension,
            slice_k: self.layout_slice_force,
            section_k: self.layout_section_force,
            ..layout::SolveKnobs::default()
        }
    }

    /// Solve the full graph's node positions by the active layout mode
    /// (graph-column-layout D5): column mode places nodes via
    /// `layout::solve_columns` (width-aware, deterministic, no force
    /// relaxation; pins are fixed-position anchors, design D6), force mode
    /// runs the spring solver with the current pins and tension, sections mode
    /// the joint black-hole solver.
    ///
    /// `aspect` is the live graph-pane width : height ratio, or `None` when no
    /// pane holds the graph (`graph-view-aspect-and-zoom` D1). It reaches the
    /// force and sections seeds; the column arrangement does not consume it.
    fn solve_graph_positions(
        &self,
        g: &Graph,
        pins: &[usize],
        aspect: Option<f32>,
    ) -> Vec<(f32, f32)> {
        #[cfg(test)]
        LAST_SOLVER_ASPECT.with(|slot| slot.set(aspect));
        match self.layout_mode {
            crate::config::LayoutMode::Column => {
                // Pins anchor by circuit identity (graph-arrange-cycle 1.1):
                // `pins` are indices into the NEW graph `g`, but
                // `self.graph_positions` parallels the PREVIOUS graph
                // (`self.graph`, still unreplaced at every call site), so a
                // same-index lookup scrambles anchors across section reorders
                // (optimizer preview). Map each pinned new index to its
                // NodeId, find that id in the previous graph, and anchor at
                // ITS previous position. Pins whose id vanished (or a first
                // solve with no previous graph) simply anchor nothing.
                let anchored: Vec<(usize, (f32, f32))> = pins
                    .iter()
                    .filter_map(|&new_idx| {
                        let id = g.nodes.get(new_idx)?.id.clone();
                        let old_idx = self.graph.as_ref()?.nodes.iter().position(|n| n.id == id)?;
                        let pos = *self.graph_positions.get(old_idx)?;
                        Some((new_idx, pos))
                    })
                    .collect();
                layout::solve_columns_pinned(
                    g,
                    &layout::estimated_widths(g),
                    self.layout_ordering,
                    &anchored,
                )
            }
            crate::config::LayoutMode::Force => {
                layout::solve(g, pins, self.force_solve_knobs(), aspect)
            }
            crate::config::LayoutMode::Sections => {
                layout::solve_sections(g, pins, self.sections_solve_knobs(), aspect)
            }
        }
    }

    /// Start a settle animation for a freshly opened graph, if one is pending.
    /// Called once per painted frame by the window loop before the scene build.
    /// No-op unless [`App::build_graph_state`] queued one; a degenerate layout
    /// (< 2 nodes, or a sub-unit extent) skips the animation rather than
    /// collapsing a single point.
    pub fn begin_graph_settle(&mut self) {
        if !self.graph_settle_pending {
            return;
        }
        self.graph_settle_pending = false;
        if self.graph_positions.len() < 2 {
            return;
        }
        let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
        let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
        for &(x, y) in &self.graph_positions {
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        if (max_x - min_x).max(max_y - min_y) < 1.0 {
            return;
        }
        let seed = crate::graph_anim::compact_seed(
            &self.graph_positions,
            crate::graph_anim::SETTLE_SEED_SCALE,
        );
        self.graph_settle = Some(crate::graph_anim::GraphSettle::new(seed));
    }

    /// Re-solve once with the live pane aspect that the first paint published
    /// (`graph-view-aspect-and-zoom` 1.7).
    ///
    /// A patch load and [`App::open_graph`] solve before any frame has published
    /// `pane_hit_rects`, so the aspect is `None` there and the seed falls back to
    /// the fixed pre-aspect row target — on the default sections arrangement that
    /// opened a 4000-unit-wide ribbon in an upright pane until the user pressed an
    /// arrangement key. This runs once, from the window loop right after
    /// [`App::begin_graph_settle`], and no-ops for every later frame: the flag is
    /// cleared on the first adoption, so a pane resize still does not re-solve
    /// (design D3).
    ///
    /// Returns whether a re-solve happened.
    pub fn adopt_pending_seed_aspect(&mut self) -> bool {
        if !self.graph_aspect_pending {
            return false;
        }
        let Some(aspect) = Self::pane_aspect(self.live_graph_viewport()) else {
            return false;
        };
        let Some(graph) = self.graph.clone() else {
            return false;
        };
        self.graph_aspect_pending = false;
        let pins = self.pinned_indices(&graph);
        self.graph_positions = self.solve_graph_positions(&graph, &pins, Some(aspect));
        self.invalidate_grouped_view();
        self.fit_graph_camera(self.refit_viewport());
        // The queued settle was seeded from the aspect-less solve; re-arm it so the
        // animation plays from the adopted arrangement instead of the ribbon.
        self.graph_settle = None;
        self.graph_settle_pending = true;
        true
    }

    /// Whether a settle animation is running and still relevant to the current
    /// layout (a length change invalidates it). The window loop keeps
    /// requesting redraws while this is true.
    pub fn graph_settle_active(&self) -> bool {
        match &self.graph_settle {
            Some(settle) => {
                settle.from().len() == self.graph_positions.len() && !settle.is_done(Instant::now())
            }
            None => false,
        }
    }

    /// Drop any running settle, restoring direct rendering of the solved
    /// positions. Called when the user grabs a node mid-settle so the drag
    /// starts from the final layout, not the animated one.
    pub fn cancel_graph_settle(&mut self) {
        self.graph_settle = None;
    }

    /// The positions the renderer and pointer hit-tester must use: the animated
    /// interpolation while a length-matched settle is running, otherwise the
    /// solved `graph_positions` unchanged. Never mutates the layout.
    pub fn graph_display_positions(&self) -> Vec<(f32, f32)> {
        match &self.graph_settle {
            Some(settle) if settle.from().len() == self.graph_positions.len() => {
                settle.positions(&self.graph_positions, Instant::now())
            }
            _ => self.graph_positions.clone(),
        }
    }

    /// The current grouping answer, recomputed on the first read after an
    /// invalidation.
    ///
    /// `None` with no graph loaded. The cache exists because grouping is a
    /// quadratic pass over same-type candidates while the painter reads the
    /// view every frame: the answer is computed once per input change, not per
    /// frame (design D1). A running settle defeats that deliberately — its
    /// interpolated display positions change every frame, so the cache is
    /// dropped and rebuilt while it runs instead of freezing group boxes
    /// mid-animation. Because this recomputes, a caller holding `&App` cannot
    /// use it; pre-warm the cache before painting.
    pub fn grouped_view(&mut self) -> Option<&crate::graph_group::GroupedView> {
        if self.graph_settle_active() {
            self.grouped_view = None;
        }
        if self.grouped_view.is_none() {
            self.grouped_view = self.compute_grouped_view();
        }
        self.grouped_view.as_ref()
    }

    /// One grouping pass over the loaded graph. The drawn centres and the
    /// per-node world extents (ADR 40) are its only geometric inputs, so the
    /// answer never depends on the painter (design D1).
    fn compute_grouped_view(&self) -> Option<crate::graph_group::GroupedView> {
        let graph = self.graph.as_ref()?;
        let positions = self.graph_display_positions();
        // The grouping pass sizes and centres a group card from the bodies the
        // painter draws, so it reads the mode-aware extents (ADR 40).
        let sizes = crate::layout::drawn_world_sizes(self.layout_mode, graph);
        // An isolated group always draws through its members (design D4), so the
        // isolate folds into the expanded set here instead of each consumer
        // compensating for it — the painter, the pointer hit test and the
        // marquee mapping then read one answer.
        let mut expanded = self.expanded_groups.clone();
        if let Some(group) = self.isolated_group {
            expanded.insert(group);
        }
        Some(crate::graph_group::group_nodes(
            graph,
            &positions,
            &sizes,
            &self.group_settings(),
            &expanded,
        ))
    }

    /// The `[graph]` preference in the shape the grouping pass takes it: the one
    /// place the config file's names are translated into the pass's own types.
    pub(crate) fn group_settings(&self) -> crate::graph_group::GroupSettings {
        crate::graph_group::GroupSettings {
            enabled: self.graph_grouping.group_enabled,
            min_size: self.graph_grouping.min_group_size,
            policy: match self.graph_grouping.group_by {
                crate::config::GroupBy::Type => crate::graph_group::GroupPolicy::Type,
                crate::config::GroupBy::Run => crate::graph_group::GroupPolicy::Run,
            },
        }
    }

    /// Mark the cached grouping answer stale. One helper rather than field
    /// writes at each site, so every mutation path reads as "this changed the
    /// grouping inputs". The hovered group index belongs to the answer that is
    /// going away, so it goes with it.
    fn invalidate_grouped_view(&mut self) {
        self.grouped_view = None;
        self.hovered_group = None;
    }

    /// Seed the grouping preference from `[graph]` at startup (ADR 13: the
    /// config loads once, before the window opens), and the settings-change
    /// mutator. `min_group_size` decides the clustering itself, so the
    /// expand/isolate indices recorded against the previous settings no longer
    /// name the same groups and are dropped with the cache.
    pub fn seed_graph_grouping(&mut self, graph: &crate::config::Graph) {
        self.graph_grouping = graph.clone();
        self.expanded_groups.clear();
        self.isolated_group = None;
        self.invalidate_grouped_view();
    }

    /// Open or close group `group`; returns whether it is expanded now. The
    /// collapsed/expanded choice changes the drawn mapping, so it invalidates
    /// the cache before flipping.
    pub fn toggle_group_expanded(&mut self, group: usize) -> bool {
        self.invalidate_grouped_view();
        if self.expanded_groups.remove(&group) {
            false
        } else {
            self.expanded_groups.insert(group);
            true
        }
    }

    /// Isolate group `group`, or clear the isolate when it is already the
    /// isolated one; returns whether a group is isolated now.
    pub fn toggle_group_isolated(&mut self, group: usize) -> bool {
        self.invalidate_grouped_view();
        self.isolated_group = if self.isolated_group == Some(group) {
            None
        } else {
            Some(group)
        };
        self.isolated_group.is_some()
    }

    /// The group holding the shared circuit selection, if any — the fallback
    /// the graph pane's isolate key reads when nothing is hovered (design D4).
    /// `None` without a graph or a selection, and for a selected node no group
    /// owns (a controller, a jack, or a circuit drawn on its own).
    pub fn selected_group(&mut self) -> Option<usize> {
        let index = {
            let graph = self.graph.as_ref()?;
            let id = self.selected_circuit()?;
            graph.nodes.iter().position(|node| node.id == *id)?
        };
        self.grouped_view()?.group_of(index)
    }

    /// Turn the grouping pass on or off (`Shift+O`, design D7); returns the new
    /// state. The expand/isolate indices are kept: with unchanged graph,
    /// positions and settings the clustering is deterministic (design D2), so
    /// the same indices name the same groups when it is switched back on, which
    /// is what makes the toggle reversible at runtime.
    pub fn toggle_graph_grouping(&mut self) -> bool {
        self.graph_grouping.group_enabled = !self.graph_grouping.group_enabled;
        self.invalidate_grouped_view();
        self.graph_grouping.group_enabled
    }

    /// Build the graph from the current patch and solve it with the current
    /// pin set, ready to store on `self`. `seed_tip` anchors the tip before the
    /// solve: an open seeds it so it never drifts (design D3), a rebuild must
    /// not, so an explicit unpin of the tip survives until the next open
    /// (design D7). Otherwise the two paths are the same build-and-solve.
    /// `aspect` is the live graph-pane aspect the seed consumes, or `None`
    /// when no pane holds the graph (`graph-view-aspect-and-zoom` 1.5).
    fn build_and_solve_graph(
        &mut self,
        seed_tip: bool,
        aspect: Option<f32>,
    ) -> (Option<Graph>, Vec<(f32, f32)>) {
        let graph = match &self.patch {
            Some(patch) => {
                let clusters = clusters_from_patch(patch);
                Some(Graph::build_from_patch(
                    patch,
                    &clusters,
                    &self.cost_model,
                    &self.select_graph_options(),
                ))
            }
            None => Some(Graph::default()),
        };
        let positions = match graph.as_ref() {
            Some(g) => {
                if seed_tip {
                    self.seed_tip_pin(g);
                }
                let pins = self.pinned_indices(g);
                self.solve_graph_positions(g, &pins, aspect)
            }
            None => Vec::new(),
        };
        // A solve with no live pane rect used the pre-aspect fallback target;
        // remember it so the window loop can adopt the real aspect once the
        // first paint has published the pane geometry
        // (`graph-view-aspect-and-zoom` 1.7).
        self.graph_aspect_pending = aspect.is_none();
        (graph, positions)
    }

    pub fn build_graph_state(&mut self) {
        let aspect = Self::pane_aspect(self.live_graph_viewport());
        let (graph, positions) = self.build_and_solve_graph(true, aspect);
        self.graph = graph;
        self.graph_positions = positions;
        // A fresh solve is a new graph: keep only committed-selection ids it
        // still holds (graph-view-aspect-and-zoom 2.0).
        self.retain_graph_selection();
        // The grouping answer is derived from this graph and these positions, so
        // a solve invalidates it (this covers `open_graph` and `place_view`).
        self.invalidate_grouped_view();
        self.graph_drag = None;
        self.minimap_drag = None;
        self.graph_zoom_rect = None;
        self.hovered_graph_node = None;
        self.hovered_group = None;
        // Task 2.3: a newly opened (or re-solved) graph re-fits its camera. The
        // renderer seeds a legible `fit_to_world` on the next kitty frame; a
        // previously-zoomed/panned camera must not linger across a new solve.
        self.graph_camera = None;
        self.graph_zoom_preset = Self::GRAPH_ZOOM_FIT_INDEX as u8;
        self.graph_canvas_px = None;
        self.emit_graph_built();
        // A fresh open animates: clear any prior settle and let the window loop
        // start one on its next painted frame (`begin_graph_settle`). Rebuilds
        // and resets stay instant, so only an open settles.
        self.graph_settle = None;
        self.graph_settle_pending = true;
        self.refresh_guessed_labels();
    }

    /// Recompute the cached tree-derived circuit labels from the current
    /// patch, graph, label stores, and shift policy (label-guess-and-
    /// screen-scale 1.2). Clears the cache when no graph is built, so
    /// labels resolve store → raw name until the first `g g` (design
    /// decision 3). Runs per graph build and per label save — never per
    /// frame (design decision 2).
    pub fn refresh_guessed_labels(&mut self) {
        let shift = self.active_shift_layer();
        let (layers_enabled, max_shift_layer) =
            (self.labels.layers_enabled, self.labels.max_shift_layer);
        let guessed = match (self.patch.as_ref(), self.graph.as_ref()) {
            (Some(patch), Some(graph)) => {
                let circuit_store = self.current_circuit_store();
                let hw_store = self.current_hw_store();
                graph.guess_labels(
                    patch,
                    &circuit_store,
                    &hw_store,
                    shift,
                    layers_enabled,
                    max_shift_layer,
                )
            }
            _ => HashMap::new(),
        };
        self.guessed_labels = guessed;
    }

    /// Build the graph state and place the graph in a big pane
    /// (class-routed), replacing the target's view. Focus-neutral: a caller
    /// that wants the graph to own keys opens it through `open_view`, which
    /// focuses the pane it already occupies.
    pub fn open_graph(&mut self) {
        self.build_graph_state();
        if self.pane_holding(ViewType::Graph).is_none() {
            let target = self.pick_pane_for(ViewType::Graph);
            if let Some(existing) = self.layout.pane(target).view {
                if existing != ViewType::Graph {
                    self.close_view_state(existing);
                }
            }
            self.layout.pane_mut(target).view = Some(ViewType::Graph);
        }
    }

    /// Queue a native-window action for the windowed run-loop. The handler
    /// cannot reach `GraphWindow` (owned by the windowed loop in `main.rs`),
    /// so it records the request here and the loop opens the window on its
    /// next frame.
    pub fn request_graph_window(&mut self, request: GraphWindowRequest) {
        self.graph_window_request = request;
    }

    /// Poll-and-clear the pending native-window request. The windowed
    /// run-loop in `main.rs` calls this every frame and opens the window on
    /// `Open`. A failed open (headless display) leaves it closed; the app
    /// keeps running.
    pub fn take_graph_window_request(&mut self) -> GraphWindowRequest {
        std::mem::take(&mut self.graph_window_request)
    }

    /// Publish `GraphRebuilt`, plus a `TopologyError` per validation finding,
    /// so subscribers re-render and surface topology problems (design D6).
    fn emit_graph_built(&mut self) {
        if let Some(graph) = &self.graph {
            for issue in &graph.validation {
                self.events.dispatch(&Event::TopologyError(issue.clone()));
            }
            self.events.dispatch(&Event::GraphRebuilt);
        }
    }

    /// Emit `NodeMoved` so subscribers (renderer, status) can react. Task 4.3
    /// (handler.rs) calls this after re-settling layout around a dragged node.
    pub fn notify_node_moved(&mut self, node: &NodeId) {
        self.events.dispatch(&Event::NodeMoved(node.clone()));
    }

    /// Close the graph view, leaving panel/source-viewer state untouched.
    pub fn close_graph(&mut self) {
        if let Some(id) = self.pane_holding(ViewType::Graph) {
            self.layout.pane_mut(id).view = None;
        }
        self.hovered_graph_node = None;
        self.hovered_group = None;
        self.minimap_drag = None;
        self.graph_zoom_rect = None;
        // The committed selection is presentation state of the surface that just
        // went away (graph-view-aspect-and-zoom 2.0); `selected_circuit` survives.
        self.graph_selection.clear();
    }

    /// Rebuild the graph from the current patch without closing the graph
    /// pane. Used after a per-circuit toggle so the renderer reflects the new
    /// disabled state while staying on the surface.
    pub fn rebuild_graph(&mut self) {
        let viewport = self.live_graph_viewport();
        self.rebuild_graph_from_viewport(viewport);
    }

    /// [`Self::rebuild_graph`] over a pane rect the caller already fetched, so
    /// the seed aspect and a following camera fit share one `pane_hit_rects`
    /// read (`graph-view-aspect-and-zoom` 1.5). `None` (no graph pane) keeps
    /// the headless seed.
    fn rebuild_graph_from_viewport(&mut self, viewport: Option<(f32, f32)>) {
        let (graph, positions) = self.build_and_solve_graph(false, Self::pane_aspect(viewport));
        self.graph = graph;
        self.graph_positions = positions;
        // The committed selection names nodes of the graph that was just
        // replaced: ids still present survive a reorder, removed ones cannot
        // (graph-view-aspect-and-zoom 2.0).
        self.retain_graph_selection();
        // A rebuild is a new graph and a new solve: the cached grouping names
        // nodes that no longer line up.
        self.invalidate_grouped_view();
        self.graph_drag = None;
        // A marquee in flight names corners of the graph that is going away.
        self.minimap_drag = None;
        self.graph_zoom_rect = None;
        // Rebuilds (tension/pin/select/processing) stay instant: no settle is
        // started and any running one is dropped.
        self.graph_settle = None;
        self.graph_settle_pending = false;
        // hover stays as-is (still valid index) but will be re-resolved
        // on next mouse move; keep it so `x` status can reference it.
        self.emit_graph_built();
        // Re-apply influence highlights after rebuild so the graph pane stays
        // in sync with the current modifier selection.
        if let Some(sub) = self.influence.clone() {
            if let Some(graph) = self.graph.as_mut() {
                graph.highlighted_nodes.clone_from(&sub.influenced_nodes);
                graph.highlighted_edges.clone_from(&sub.influenced_edges);
            }
        }
        // A rebuild keeps the influence FILTERED-view subset in sync with the
        // fresh graph; no influence means no subset.
        if self.influence.is_some() {
            self.recompute_influence_subset();
        } else {
            self.influence_subset = None;
        }
        // A rebuild (tension, select-state cycle) keeps an active dependency
        // filter applied: recompute the subset over the fresh graph and solve
        // it as its own layout. If the frozen root no longer exists (e.g. a
        // hide_unselected build dropped it), the filter clears.
        if let Some(root) = self.dependency_root.clone() {
            let root_present = self
                .graph
                .as_ref()
                .is_some_and(|g| g.nodes.iter().any(|n| n.id == root));
            if root_present {
                self.apply_dependency_subset();
            } else {
                self.dependency_root = None;
                self.dependency_nodes.clear();
                self.dependency_edges.clear();
            }
        }
        // Re-apply influence filter (change D task 2.2): same root-vanished
        // clearing rule as the dependency filter.
        if self.influence_filter_active {
            let Some(root) = self.influence_root.clone() else {
                return;
            };
            let root_present = self
                .graph
                .as_ref()
                .is_some_and(|g| g.nodes.iter().any(|n| n.id == root));
            if root_present {
                self.apply_influence_subset();
            } else {
                self.influence_root = None;
                self.influence_nodes.clear();
                self.influence_edges.clear();
                self.influence_filter_active = false;
            }
        }
        self.refresh_guessed_labels();
    }

    /// Step cable tension by `dir` (±1) on the graph surface: `[` lowers it,
    /// `]` raises it, each step `layout::TENSION_STEP`, clamped to
    /// `[TENSION_MIN, TENSION_MAX]`. A real change re-solves the layout live
    /// so the graph re-flows under the new spring stiffness; the status always
    /// reports the (possibly clamped) value. Determinism contract: same patch
    /// + same machine + same tension → same layout.
    pub fn adjust_tension(&mut self, dir: i32) {
        let next = (self.tension + dir as f32 * crate::layout::TENSION_STEP)
            .clamp(crate::layout::TENSION_MIN, crate::layout::TENSION_MAX);
        // Column arrangement ignores spring stiffness: adjust the stored value
        // silently (it survives a later switch to force mode) but show no
        // status and never rebuild, per the cable-tension spec clause.
        if self.layout_mode != crate::config::LayoutMode::Force {
            self.tension = next;
            return;
        }
        self.status_message = format!("Cable tension: {next:.2}");
        if (next - self.tension).abs() < f32::EPSILON {
            return; // already at the clamp; keep the layout untouched
        }
        self.tension = next;
        self.rebuild_graph();
    }

    /// Toggle the upstream dependency filter rooted at the hovered graph node,
    /// falling back to the shared circuit selection; a second `f` clears it
    /// (change D task 2.1). With neither root available the view is unchanged
    /// and the status hints.
    pub fn toggle_dependency_filter(&mut self) {
        if self.dependency_root.is_some() {
            self.clear_dependency_filter();
            return;
        }
        let Some(graph) = &self.graph else {
            self.status_message = String::from("Open the graph first");
            return;
        };
        let root_idx = self.hovered_graph_node.or_else(|| {
            self.selected_circuit()
                .and_then(|id| graph.nodes.iter().position(|n| n.id == *id))
        });
        let Some(root_idx) = root_idx else {
            self.status_message = String::from("No graph node selected");
            return;
        };
        let root = graph.nodes[root_idx].id.clone();
        self.dependency_root = Some(root);
        self.apply_dependency_subset();
        let label = self.dependency_root_label();
        self.status_message = format!(
            "Dependencies of {label}: {} nodes",
            self.dependency_nodes.len()
        );
    }

    /// Toggle the influence-filtered induced subgraph rooted at the hovered
    /// graph node, falling back to the shared circuit selection; a second `i`
    /// clears it (change D task 2.1). With neither root available the view is
    /// unchanged and the status hints.
    pub fn toggle_influence_filter(&mut self) {
        if self.influence_filter_active {
            self.clear_influence_filter();
            return;
        }
        let Some(graph) = &self.graph else {
            self.status_message = String::from("Open the graph first");
            return;
        };
        let Some(_influence) = &self.influence else {
            self.status_message = String::from("No influence active");
            return;
        };
        let root_idx = self.hovered_graph_node.or_else(|| {
            self.selected_circuit()
                .and_then(|id| graph.nodes.iter().position(|n| n.id == *id))
        });
        let Some(root_idx) = root_idx else {
            self.status_message = String::from("No graph node selected");
            return;
        };
        let root = graph.nodes[root_idx].id.clone();
        self.influence_root = Some(root);
        self.influence_filter_active = true;
        self.apply_influence_subset();
        let label = self.influence_root_label();
        self.status_message = format!("Influence of {label}: {} nodes", self.influence_nodes.len());
    }

    /// Clear the dependency filter and restore the full graph solve (change D
    /// task 2.1).
    pub fn clear_dependency_filter(&mut self) {
        if self.dependency_root.is_none() {
            return;
        }
        self.dependency_root = None;
        self.dependency_nodes.clear();
        self.dependency_edges.clear();
        self.rebuild_graph();
    }

    /// Build the standalone graph a filtered view solves: the member nodes and
    /// their internal edges cloned out of the full graph (no clusters,
    /// validation, latency or highlights), plus the member-relative pin indices
    /// that mirror `App.pinned` by `NodeId`. `None` without a graph — every
    /// caller is a filter path with nothing to solve then.
    fn subset_graph(
        &self,
        member_nodes: &[usize],
        member_edges: &[usize],
    ) -> Option<(Graph, Vec<usize>)> {
        let graph = self.graph.as_ref()?;
        let subset = Graph::from_parts(
            member_nodes
                .iter()
                .map(|&i| graph.nodes[i].clone())
                .collect(),
            member_edges
                .iter()
                .map(|&i| graph.edges[i].clone())
                .collect(),
        );
        let pins: Vec<usize> = member_nodes
            .iter()
            .enumerate()
            .filter(|(_, &fi)| self.pinned.contains(&graph.nodes[fi].id))
            .map(|(pi, _)| pi)
            .collect();
        Some((subset, pins))
    }

    /// Recompute the dependency subset from the frozen root over the current
    /// graph and solve it as its own layout, writing the subset positions back
    /// into the full-length array (change D tasks 2.1/3.1). Deterministic per
    /// root: same patch + same tension + same pins → same subset layout.
    fn apply_dependency_subset(&mut self) {
        let (deps, edges) = {
            let Some(root) = &self.dependency_root else {
                return;
            };
            let Some(graph) = &self.graph else {
                return;
            };
            let Some(root_idx) = graph.nodes.iter().position(|n| n.id == *root) else {
                return;
            };
            let deps = graph.upstream_dependencies(&graph.nodes[root_idx].id);
            let members: HashSet<usize> = deps.iter().copied().collect();
            let edges = graph.internal_edges(&members);
            (deps, edges)
        };
        self.dependency_nodes = deps;
        self.dependency_edges = edges;

        let Some((subset, pins)) =
            self.subset_graph(&self.dependency_nodes, &self.dependency_edges)
        else {
            return;
        };
        let sub_pos = crate::layout::solve(&subset, &pins, self.force_solve_knobs(), None);
        let mut positions = vec![(0.0, 0.0); self.graph.as_ref().map_or(0, |g| g.nodes.len())];
        for (pi, &fi) in self.dependency_nodes.iter().enumerate() {
            positions[fi] = sub_pos[pi];
        }
        self.graph_positions = positions;
    }

    /// Display label of the frozen dependency root for the status line.
    fn dependency_root_label(&self) -> String {
        self.root_label(self.dependency_root.as_ref())
    }

    /// Clear the influence filter and restore the full graph solve (change D
    /// task 2.1).
    pub fn clear_influence_filter(&mut self) {
        if !self.influence_filter_active {
            return;
        }
        self.influence_root = None;
        self.influence_nodes.clear();
        self.influence_edges.clear();
        self.influence_filter_active = false;
        self.rebuild_graph();
    }

    /// Recompute the influence-induced subgraph from the frozen root over the
    /// current graph and solve it as its own layout, writing the subset
    /// positions back into the full-length array (change D task 2.1).
    /// Mirrors `apply_dependency_subset` but uses `Graph::induced_subgraph`
    /// with the influence subtree's influenced nodes. Deterministic per root:
    /// same patch + same tension + same pins -> same subset layout.
    fn apply_influence_subset(&mut self) {
        let (members, edges) = {
            let Some(root) = &self.influence_root else {
                return;
            };
            let Some(graph) = &self.graph else {
                return;
            };
            let Some(influence) = &self.influence else {
                return;
            };
            let Some(root_idx) = graph.nodes.iter().position(|n| n.id == *root) else {
                return;
            };
            // Use the influence subtree's influenced nodes as the member set
            let member_set: HashSet<usize> = graph
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| influence.influenced_nodes.contains(&n.id))
                .map(|(i, _)| i)
                .collect();
            // Ensure the root is included even if not in influence (shouldn't happen)
            let mut member_set = member_set;
            member_set.insert(root_idx);
            let edges = graph.internal_edges(&member_set);
            let mut member_vec: Vec<usize> = member_set.into_iter().collect();
            member_vec.sort_unstable();
            (member_vec, edges)
        };
        self.influence_nodes = members;
        self.influence_edges = edges;

        let Some((subset, pins)) = self.subset_graph(&self.influence_nodes, &self.influence_edges)
        else {
            return;
        };
        let sub_pos = crate::layout::solve(&subset, &pins, self.force_solve_knobs(), None);
        let mut positions = vec![(0.0, 0.0); self.graph.as_ref().map_or(0, |g| g.nodes.len())];
        for (pi, &fi) in self.influence_nodes.iter().enumerate() {
            positions[fi] = sub_pos[pi];
        }
        self.graph_positions = positions;
    }

    /// Display label of the frozen influence root for the status line.
    fn influence_root_label(&self) -> String {
        self.root_label(self.influence_root.as_ref())
    }

    /// Shared root-label rule for both graph filters: the circuit name (+
    /// instance, 1-based), else the jack token, with the raw `NodeId` debug form
    /// when the node is gone from the current graph.
    fn root_label(&self, root: Option<&NodeId>) -> String {
        let Some(graph) = &self.graph else {
            return String::new();
        };
        let Some(root) = root else {
            return String::new();
        };
        let Some(node) = graph.nodes.iter().find(|n| &n.id == root) else {
            return format!("{root:?}");
        };
        match &node.kind {
            NodeKind::Circuit if node.instance_index > 0 => {
                format!("{} {}", node.circuit, node.instance_index + 1)
            }
            _ => node.circuit.clone(),
        }
    }

    /// Reset graph-view state on patch load: the graph is rebuilt from a fresh
    /// solve the next time it opens.
    fn reset_graph_state(&mut self) {
        if let Some(id) = self.pane_holding(ViewType::Graph) {
            self.layout.pane_mut(id).view = None;
        }
        self.graph = None;
        // The optimizer-preview diff baseline is per-patch (optimizer-click-focus).
        self.optimizer_diff_state = None;
        self.graph_positions.clear();
        self.graph_drag = None;
        self.minimap_drag = None;
        self.graph_zoom_rect = None;
        self.hovered_graph_node = None;
        self.hovered_group = None;
        // The committed selection names nodes of the previous patch's graph.
        self.graph_selection.clear();
        self.graph_camera = None;
        self.graph_zoom_preset = Self::GRAPH_ZOOM_FIT_INDEX as u8;
        self.graph_canvas_px = None;
        self.graph_settle = None;
        self.graph_settle_pending = false;
        // Manual pins are per-patch graph state: cleared on every load so a
        // new patch re-seeds its own tip on the next open (design D3/D7).
        self.pinned.clear();
        // Expand and isolate address groups of the previous patch's graph, so
        // view state must not survive a patch swap; they are cleared here with
        // the cache that answered for them.
        self.expanded_groups.clear();
        self.isolated_group = None;
        self.invalidate_grouped_view();
        self.select_state = None;
        self.guessed_labels.clear();
        // The dependency filter is per-patch presentation state: cleared on
        // graph close and patch load (change D task 2.1).
        self.dependency_root = None;
        self.dependency_nodes.clear();
        self.dependency_edges.clear();
        // The influence filter is per-patch presentation state: cleared on
        // graph close and patch load (change D task 2.1).
        self.influence_root = None;
        self.influence_nodes.clear();
        self.influence_edges.clear();
        self.influence_filter_active = false;
    }

    /// Recompute the influence subtree for the currently selected hardware token.
    ///
    /// Derivation follows `Patch::hw_token_to_vars` (boundary-aware scan) and
    /// `Patch::influence_subtree_with_disabled` (structural hops, cycle-safe,
    /// deterministic; circuits in `disabled_circuits` are dead ends).
    /// When a non-empty root set exists the method applies highlights to the
    /// full graph and emits `InfluenceRecomputed`. With no selection or no
    /// derived vars the influence state is cleared.
    pub fn recompute_influence(&mut self) {
        if self.processing_paused {
            self.clear_influence_state();
            return;
        }
        let Some(patch) = self.patch.clone() else {
            self.clear_influence_state();
            return;
        };
        let Some(token) = self.selected_component.clone() else {
            self.clear_influence_state();
            return;
        };
        let vars = patch.hw_token_to_vars(&token);
        self.active_modifier_var = vars.first().cloned();
        let mut subtree = if vars.is_empty() {
            crate::patch::InfluenceSubtree::default()
        } else {
            patch.influence_subtree_with_disabled(&vars, &self.disabled_circuits)
        };
        // Only (re)build full-graph state when a graph already exists or the
        // graph pane is open. Otherwise keep influence without eagerly
        // constructing a graph so plain panel interactions don't emit
        // GraphRebuilt.
        let needs_graph = self.graph.is_some() || self.pane_holding(ViewType::Graph).is_some();
        if needs_graph && self.graph.is_none() {
            let clusters = clusters_from_patch(&patch);
            let graph = Graph::build_from_patch(
                &patch,
                &clusters,
                &self.cost_model,
                &self.select_graph_options(),
            );
            self.seed_tip_pin(&graph);
            let pins = self.pinned_indices(&graph);
            let aspect = Self::pane_aspect(self.live_graph_viewport());
            let positions = self.solve_graph_positions(&graph, &pins, aspect);
            self.graph = Some(graph);
            self.graph_positions = positions;
            self.graph_drag = None;
            self.emit_graph_built();
        }
        // Element focus (droid_tui-8ia): the selected hardware element's own
        // register edge(s) `_REG:<token>` and their endpoints — the controller
        // (or jack) node plus the circuit instance(s) that read/write the
        // register — join the influence subtree. This lights the element's own
        // graph entity alongside its downstream influence, and still focuses a
        // register-bearing element whose root-var influence is empty (e.g. an
        // LED or CV jack with no producing section).
        if let Some(graph) = self.graph.as_ref() {
            extend_with_register_focus(graph, &token, &mut subtree);
        }
        if subtree.influenced_nodes.is_empty() && subtree.influenced_edges.is_empty() {
            self.clear_influence_state();
            return;
        }
        self.influence = Some(subtree.clone());
        if let Some(graph) = self.graph.as_mut() {
            graph
                .highlighted_nodes
                .clone_from(&subtree.influenced_nodes);
            graph
                .highlighted_edges
                .clone_from(&subtree.influenced_edges);
        }
        self.recompute_influence_subset();
        self.events.dispatch(&Event::InfluenceRecomputed(subtree));
    }

    /// Recompute the influence-induced subgraph solve for the FILTERED view:
    /// the influenced nodes plus their internal edges, solved as
    /// their own compact layout with subset-relative pins (mirrors
    /// `apply_dependency_subset`). `None` with no influence or no graph.
    /// Deterministic: node indices sorted, edge indices in graph order.
    fn recompute_influence_subset(&mut self) {
        let Some(influence) = self.influence.as_ref() else {
            self.influence_subset = None;
            return;
        };
        let Some(graph) = self.graph.as_ref() else {
            self.influence_subset = None;
            return;
        };
        let mut members: Vec<usize> = graph
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| influence.influenced_nodes.contains(&n.id))
            .map(|(i, _)| i)
            .collect();
        members.sort_unstable();
        if members.is_empty() {
            self.influence_subset = None;
            return;
        }
        let member_set: HashSet<usize> = members.iter().copied().collect();
        let edges = graph.internal_edges(&member_set);
        let subset = Graph::from_parts(
            members.iter().map(|&i| graph.nodes[i].clone()).collect(),
            edges.iter().map(|&i| graph.edges[i].clone()).collect(),
        );
        let pins: Vec<usize> = members
            .iter()
            .enumerate()
            .filter(|(_, &fi)| self.pinned.contains(&graph.nodes[fi].id))
            .map(|(pi, _)| pi)
            .collect();
        let positions = crate::layout::solve(&subset, &pins, self.force_solve_knobs(), None);
        self.influence_subset = Some(InfluenceSubset {
            nodes: members,
            edges,
            positions,
        });
    }

    fn clear_influence_state(&mut self) {
        self.active_modifier_var = None;
        self.hold_component = None;
        self.influence = None;
        self.influence_subset = None;
        if let Some(graph) = self.graph.as_mut() {
            graph.highlighted_nodes.clear();
            graph.highlighted_edges.clear();
        }
    }

    /// The active modifier token: the latched one (persists after release) or,
    /// while a mouse hold is in progress without a latch, the held one. Drives
    /// the modifier wash, the MOD status hint, and the graph hue override.
    pub fn active_modifier(&self) -> Option<&str> {
        self.latched_component
            .as_deref()
            .or(self.hold_component.as_deref())
    }

    /// The `MOD <token> -> N cells / M cables` status line for the active
    /// modifier (design D status hint), or `None` when no modifier is active.
    /// Cells are the influenced hardware tokens; cables the influenced edges.
    pub fn modifier_status(&self) -> Option<String> {
        let token = self.active_modifier()?;
        let cells = self
            .modifier_influence
            .as_ref()
            .and_then(|inf| {
                self.patch
                    .as_ref()
                    .map(|p| p.influenced_hw_tokens(inf).len())
            })
            .unwrap_or(0);
        let cables = self
            .modifier_influence
            .as_ref()
            .map_or(0, |inf| inf.influenced_edges.len());
        Some(format!(
            "MOD {token} \u{2192} {cells} cells / {cables} cables"
        ))
    }

    /// Recompute the modifier influence subtree for the active (latched ∪
    /// held) token — the set the panels wash, the MOD status, and the graph
    /// hue override share. Cleared when no modifier is active. Never touches
    /// `selected_component`, so the wash survives selection changes.
    pub fn refresh_modifier_influence(&mut self) {
        self.modifier_influence = self.active_modifier().and_then(|token| {
            let patch = self.patch.as_ref()?;
            let vars = patch.hw_token_to_vars(token);
            (!vars.is_empty())
                .then(|| patch.influence_subtree_with_disabled(&vars, &self.disabled_circuits))
        });
    }

    /// Toggle the single-var latch for `token`: latch on when inactive (and
    /// recompute the modifier influence), clear when already latched. Returns
    /// `true` when the latch is now active.
    pub fn toggle_modifier_latch(&mut self, token: &str) -> bool {
        self.latched_component = if self.latched_component.as_deref() == Some(token) {
            None
        } else {
            Some(token.to_string())
        };
        self.refresh_modifier_influence();
        self.latched_component.is_some()
    }

    /// Toggle the global processing pause, reporting the new state in the
    /// status bar and clearing influence on pause so nothing is computed or
    /// shown while paused.
    pub fn toggle_processing_pause(&mut self) {
        self.processing_paused = !self.processing_paused;
        if self.processing_paused {
            self.clear_influence_state();
            self.status_message = String::from("Processing paused (p to resume)");
        } else {
            self.status_message = String::from("Processing enabled (p to pause)");
        }
    }

    /// Restore every hardware component state to rest (change
    /// `performance-view`, task 1.4): discrete kinds (`Button`, `Switch`,
    /// `Led`) return to `Off`, continuous kinds (`Knob`, `CvIn`, `CvOut`,
    /// `Encoder`) to `Value(0.0)` — the same rest values the parser assigns
    /// new components. Touches states only: selection, focus, and shift are
    /// left untouched. The live callouts need no extra state: paint reads
    /// `ComponentState` directly, so the next frame already shows rest.
    pub fn reset_element_states(&mut self) {
        if let Some(patch) = self.patch.as_mut() {
            for comp in &mut patch.hw_components {
                comp.state = match comp.kind {
                    ComponentKind::Button | ComponentKind::Switch | ComponentKind::Led => {
                        ComponentState::Off
                    }
                    ComponentKind::Knob
                    | ComponentKind::CvIn
                    | ComponentKind::CvOut
                    | ComponentKind::Encoder => ComponentState::Value(0.0),
                };
            }
        }
    }

    /// Toggle per-circuit processing for the circuit instance `(name,
    /// instance)`, returning the new disabled state. Influence is recomputed
    /// so the set immediately reflects the dead end. While globally paused
    /// `recompute_influence` keeps influence cleared, so the toggle only
    /// flips the set.
    pub fn toggle_circuit_processing(&mut self, name: &str, instance: usize) -> bool {
        let key = NodeId::circuit(name, instance);
        let now_disabled = if self.disabled_circuits.contains(&key) {
            self.disabled_circuits.remove(&key);
            false
        } else {
            self.disabled_circuits.insert(key);
            true
        };
        self.recompute_influence();
        now_disabled
    }

    /// Map pinned `NodeId`s to solver indices parallel to `graph.nodes`
    /// (design D3). The solver operates on node indices; a pinned id whose
    /// node is absent from the current graph (e.g. after a rebuild) is a
    /// no-op, never a panic. Sorted for determinism — `HashSet` iteration
    /// order is random.
    pub fn pinned_indices(&self, graph: &Graph) -> Vec<usize> {
        let mut indices: Vec<usize> = self
            .pinned
            .iter()
            .filter_map(|id| graph.nodes.iter().position(|n| &n.id == id))
            .collect();
        indices.sort_unstable();
        indices
    }

    /// Toggle pin state for `node` (design D7). Returns `true` when the node
    /// is now pinned. Mirrors `toggle_circuit_processing`: the caller emits
    /// the rebuild + re-solve (`rebuild_graph`).
    pub fn toggle_pin(&mut self, node: &NodeId) -> bool {
        if self.pinned.contains(node) {
            self.pinned.remove(node);
            false
        } else {
            self.pinned.insert(node.clone());
            true
        }
    }

    /// Pin the graph's tip — `graph.nodes[0]`, the first circuit in `.ini`
    /// section order — by default (design D3). Called when a graph is built
    /// from the patch (`open_graph`), NOT on every `rebuild_graph`: an explicit user unpin (`p` on the tip) must survive
    /// re-solves and re-flow until the graph reopens or the patch reloads.
    fn seed_tip_pin(&mut self, graph: &Graph) {
        if let Some(tip) = graph.nodes.first() {
            self.pinned.insert(tip.id.clone());
        }
    }

    /// Adjust the left/right split by `delta`, clamped to [0.3, 0.7] (spec
    /// "Adaptive pane layout": even split default, 10 percent steps). The
    /// layout holds the value.
    pub fn adjust_main_split_ratio(&mut self, delta: f32) {
        self.layout.main_split_ratio =
            (self.layout.main_split_ratio + f64::from(delta)).clamp(0.3, 0.7);
    }

    /// Adjust the vertical boundary between the two small panes by `delta`,
    /// clamped to [0.3, 0.7] (spec "Adaptive pane layout", `Alt+[` / `Alt+]`).
    pub fn adjust_small_split_ratio(&mut self, delta: f32) {
        self.layout.small_split_ratio =
            (self.layout.small_split_ratio + f64::from(delta)).clamp(0.3, 0.7);
    }

    /// Toggle the non-latching maximize on the focused pane (the `z` key;
    /// task 3.1 wires it): press again to restore, and focus change or `Esc`
    /// clears it (spec "Non-latching maximize").
    pub fn maximize_toggle(&mut self) {
        let id = self.layout.focus;
        self.layout.maximized = if self.layout.maximized == Some(id) {
            None
        } else {
            Some(id)
        };
        self.status_message = if self.layout.maximized.is_some() {
            String::from("Maximized")
        } else {
            String::from("Layout restored")
        };
    }

    /// Panels is retired; Physical is the module UI. No mutual exclusion.
    fn swap_creates_pair(_a: Option<ViewType>, _b: Option<ViewType>) -> bool {
        false
    }

    /// `Alt+b`: exchange the focused pane's view with the big pane that is not
    /// focused (spec "Same-class swap", design D4). In the small arrangement
    /// that promotes a small-pane view into the left big pane; focusing the
    /// only big pane is a no-op. Focus is preserved; a swap that would leave
    /// Physical and module UI open together is refused.
    pub fn swap_big(&mut self) {
        let focused = self.layout.focus;
        let big_panes: Vec<PaneId> = if self.layout.has_small_view() {
            vec![PaneId::BigLeft]
        } else {
            vec![PaneId::BigLeft, PaneId::BigRight]
        };
        let Some(other) = big_panes.into_iter().find(|&id| id != focused) else {
            self.status_message = String::from("No swap applies");
            return;
        };
        let a = self.layout.pane(focused).view;
        let b = self.layout.pane(other).view;
        if a == b {
            return;
        }
        if Self::swap_creates_pair(a, b) {
            self.status_message =
                String::from("Swap blocked: physical and module UI cannot share the band");
            return;
        }
        self.layout.pane_mut(focused).view = b;
        self.layout.pane_mut(other).view = a;
    }

    /// `Alt+s`: exchange the views of the two small panes (spec "Same-class
    /// swap"). No-op when no small panes are shown; works with an empty pane
    /// (the one view moves across). Focus is preserved; a swap that would
    /// leave Physical and module UI open together is refused.
    pub fn swap_small(&mut self) {
        if !self.layout.has_small_view() {
            self.status_message = String::from("No swap applies");
            return;
        }
        let a = self.layout.small_top.view;
        let b = self.layout.small_bottom.view;
        if Self::swap_creates_pair(a, b) {
            self.status_message =
                String::from("Swap blocked: physical and module UI cannot share the band");
            return;
        }
        self.layout.small_top.view = b;
        self.layout.small_bottom.view = a;
    }

    pub fn load_sample_patch(&mut self) {
        self.load_patch(Patch::sample());
        self.status_message = String::from("Sample patch loaded.");
    }

    /// Select a component by hardware token id and jump `source_scroll` to
    /// its first occurrence line (if any). Resets the occurrence cursor to 0.
    /// Also recomputes modifier influence so graph highlight stays in sync.
    pub fn select_component(&mut self, id: String) {
        let target_line = self
            .patch
            .as_ref()
            .and_then(|p| p.occurrence_index.get(&id))
            .and_then(|spans| spans.first())
            .map(|s| s.line);
        self.selected_component = Some(id);
        self.occurrence_cursor = 0;
        if let Some(line) = target_line {
            self.source_scroll = line;
        }
        self.recompute_influence();
    }

    /// Clear the explicit selection without moving `source_scroll`.
    pub fn clear_selected_component(&mut self) {
        self.selected_component = None;
        self.occurrence_cursor = 0;
        self.recompute_influence();
    }

    pub fn select_circuit(&mut self, node: NodeId) {
        let section_line = self
            .graph
            .as_ref()
            .and_then(|g| g.nodes.iter().find(|n| n.id == node))
            .map(|n| n.section_index)
            .and_then(|si| self.patch.as_ref().and_then(|p| p.sections.get(si)))
            .map(|s| s.header_span.line);
        self.selected_circuit = Some(node);
        if let Some(line) = section_line {
            self.source_scroll = line;
        }
        self.occurrence_cursor = 0;
        // Open + focus the source viewer so the jump is visible (design D4).
        // `open_view` places the viewer in a small pane and focuses it, which
        // is also what makes the source pane own keys (`App::viewer_focus`).
        self.open_view(ViewType::SourceViewer);
    }

    /// Clear the circuit selection without moving `source_scroll`.
    pub fn clear_circuit_selection(&mut self) {
        self.selected_circuit = None;
    }

    /// The currently selected circuit node, if any.
    pub fn selected_circuit(&self) -> Option<&NodeId> {
        self.selected_circuit.as_ref()
    }

    /// Replace the committed graph node selection (see [`Self::graph_selection`]).
    pub fn set_graph_selection(&mut self, nodes: Vec<NodeId>) {
        self.graph_selection = nodes;
    }

    /// The committed graph node selection, in scene order (see
    /// [`Self::graph_selection`]).
    pub fn graph_selection(&self) -> &[NodeId] {
        &self.graph_selection
    }

    /// Drop committed-selection entries whose node the current graph no longer
    /// holds (graph-view-aspect-and-zoom 2.0). Ids are stored rather than scene
    /// indices, so a rebuild that only reorders nodes keeps the selection; a
    /// node the rebuild removed cannot be framed and leaves.
    fn retain_graph_selection(&mut self) {
        let present: Vec<NodeId> = self.graph.as_ref().map_or_else(Vec::new, |graph| {
            graph.nodes.iter().map(|node| node.id.clone()).collect()
        });
        self.graph_selection.retain(|id| present.contains(id));
    }

    /// Global hardware-component indices belonging to the selected circuit's
    /// section, for the panel hardware highlight. Empty when nothing is
    /// selected or the section cannot be resolved. Reuses the hover emphasis
    /// in the physical renderer.
    pub fn circuit_hw_token_indices(&self) -> Vec<usize> {
        let Some(node) = self.selected_circuit.as_ref() else {
            return Vec::new();
        };
        let Some(graph) = self.graph.as_ref() else {
            return Vec::new();
        };
        let Some(section_index) = graph
            .nodes
            .iter()
            .find(|n| n.id == *node)
            .map(|n| n.section_index)
        else {
            return Vec::new();
        };
        let Some(patch) = self.patch.as_ref() else {
            return Vec::new();
        };
        let Some(section) = patch.sections.get(section_index) else {
            return Vec::new();
        };
        let mut ids: HashSet<String> = HashSet::new();
        for (_, value) in &section.entries {
            for token in crate::patch::scan_hw_tokens(value) {
                ids.insert(token);
            }
        }
        patch
            .hw_components
            .iter()
            .enumerate()
            .filter(|(_, c)| ids.contains(&c.id))
            .map(|(i, _)| i)
            .collect()
    }

    /// Move occurrence cursor saturating at bounds and sync `source_scroll`
    /// to that occurrence's line. No-op when nothing is selected.
    pub fn jump_to_occurrence(&mut self, idx: usize) {
        let Some(token) = self.selected_component.clone() else {
            return;
        };
        let Some(patch) = &self.patch else {
            return;
        };
        let Some(spans) = patch.occurrence_index.get(&token) else {
            return;
        };
        if spans.is_empty() {
            return;
        }
        let clamped = idx.min(spans.len() - 1);
        self.occurrence_cursor = clamped;
        self.source_scroll = spans[clamped].line;
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

/// Union the selected hardware element's own register edge(s) into `subtree`
/// (droid_tui-8ia element focus): every `_REG:<token>` edge plus its two
/// endpoint nodes — the controller/jack node and the circuit instance that
/// reads or writes the register — so a module-UI element click lights its own
/// graph entity next to the influence walk. Iterates graph edges in their
/// deterministic (cable, source, sink) order, so the result is reproducible.
fn extend_with_register_focus(
    graph: &Graph,
    token: &str,
    subtree: &mut crate::patch::InfluenceSubtree,
) {
    let cable = format!("_REG:{token}");
    for edge in &graph.edges {
        if edge.cable == cable {
            subtree.influenced_edges.insert(edge.cable.clone());
            subtree.influenced_nodes.insert(edge.source.clone());
            subtree.influenced_nodes.insert(edge.sink.clone());
        }
    }
}

/// Case-aware picker filter match (bead t9g): a lowercase filter character
/// matches the name character in any case, an uppercase filter character
/// matches only that exact character. Matching is substring-style over the
/// leaf file or directory name: "abba" matches "ABBA.ini" and "abba.ini",
/// while "ABBA" matches only "ABBA.ini".
pub fn picker_filter_matches(filter: &str, name: &str) -> bool {
    let filter_chars: Vec<char> = filter.chars().collect();
    if filter_chars.is_empty() {
        return true;
    }
    let name_chars: Vec<char> = name.chars().collect();
    if name_chars.len() < filter_chars.len() {
        return false;
    }
    for start in 0..=(name_chars.len() - filter_chars.len()) {
        if filter_chars.iter().zip(&name_chars[start..]).all(|(f, n)| {
            if (*f).is_uppercase() {
                *f == *n
            } else {
                f.eq_ignore_ascii_case(n)
            }
        }) {
            return true;
        }
    }
    false
}

/// True when `path` is the picker's parent-directory sentinel (a bare `..`
/// component). `Path::file_name()` returns `None` for such paths, so this
/// component check is the single detector used by the picker renderer, the
/// selectability gate, and the Enter-up navigation.
pub fn is_picker_parent_entry(path: &Path) -> bool {
    matches!(
        path.components().next_back(),
        Some(std::path::Component::ParentDir)
    )
}

/// Display name for a picker entry before favourite decoration: the parent
/// sentinel renders as `..`, a normal entry as its leaf name, and a filesystem
/// root (a Windows drive root such as `D:\`) as its full path, because a root
/// has no `file_name`. Shared by the GUI spec and [`App::picker_entry_label`]
/// so the drive rows read the same everywhere.
pub fn picker_entry_display_name(path: &Path) -> String {
    if is_picker_parent_entry(path) {
        return "..".to_string();
    }
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None if is_filesystem_root(path) => path.to_string_lossy().into_owned(),
        None => String::new(),
    }
}

/// True for a filesystem root: no parent and a rooted path. This is what makes
/// a Windows drive root (`D:\`) a navigable picker row despite having no
/// `file_name`.
fn is_filesystem_root(path: &Path) -> bool {
    path.has_root() && path.parent().is_none()
}

/// Drive rows that are not already pinned as favourites: a favourited drive
/// sits in the picker's favourite section, so listing it again in the drive
/// rows would render the same directory twice.
fn unpinned_drives(
    drives: &[PathBuf],
    fav_keys: &HashSet<String>,
    raw_fav_set: &HashSet<String>,
) -> Vec<PathBuf> {
    drives
        .iter()
        .filter(|drive| {
            let key = crate::favorites::FavoritesStore::canonical_key(drive);
            !fav_keys.contains(&key) && !raw_fav_set.contains(&key)
        })
        .cloned()
        .collect()
}

/// Check if a file picker entry is selectable (.ini files or directories).
/// The parent `..` sentinel is always selectable; it carries no file name, so
/// it must be checked before the `file_name` branch.
pub fn is_entry_selectable(path: &Path) -> bool {
    if is_picker_parent_entry(path) {
        return true; // parent directory entry is always selectable
    }
    if path.file_name().is_none() {
        // A filesystem root has no leaf name but is a navigable directory: a
        // Windows drive root such as `D:\` is listed exactly for this.
        return is_filesystem_root(path) && path.metadata().is_ok_and(|m| m.is_dir());
    }
    let is_dir = path.metadata().is_ok_and(|m| m.is_dir());
    if is_dir {
        true
    } else {
        // .ini files are selectable, others are not
        path.extension().is_some_and(|ext| ext == "ini")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph_group::ViewNode;
    use crate::patch::Patch;
    use crate::test_support::{positions_bbox, rack_inventory};

    #[test]
    fn new_app_has_graph_defaults_closed() {
        let app = App::new();
        assert!(app.pane_holding(ViewType::Graph).is_none());
        assert!(app.graph.is_none());
        assert!(app.graph_positions.is_empty());
        assert!(app.graph_settle.is_none());
        assert!(!app.graph_settle_pending);
    }

    /// A fixture app with `own_buttons` loaded and the graph open.
    fn app_with_open_graph() -> App {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        app
    }

    /// Filesystem root for the picker tests: `/` on Unix and a drive root on
    /// Windows, where a bare `/` is drive-relative rather than a root.
    fn filesystem_root() -> PathBuf {
        #[cfg(windows)]
        {
            PathBuf::from(r"C:\")
        }
        #[cfg(not(windows))]
        {
            PathBuf::from("/")
        }
    }

    #[test]
    fn open_graph_queues_settle_without_starting_it() {
        // The pending flag is consumed only by `begin_graph_settle` (window
        // loop), so a test that opens a graph and renders must still see the
        // solved positions.
        let app = app_with_open_graph();
        assert!(app.graph_settle_pending, "a fresh open queues a settle");
        assert!(app.graph_settle.is_none(), "the loop starts the settle");
        assert_eq!(
            app.graph_display_positions(),
            app.graph_positions,
            "display equals solved positions until the settle starts"
        );
    }

    #[test]
    fn begin_graph_settle_starts_compact_animation() {
        let mut app = app_with_open_graph();
        app.begin_graph_settle();
        assert!(!app.graph_settle_pending, "begin consumes the flag");
        let settle = app.graph_settle.as_ref().expect("settle started");
        assert_eq!(settle.from().len(), app.graph_positions.len());
        let display = app.graph_display_positions();
        assert_eq!(display.len(), app.graph_positions.len());
        assert_ne!(
            display, app.graph_positions,
            "at t≈0 the drawn positions are the compact seed, not the solved layout"
        );
        assert!(app.graph_settle_active());
        // The seed is compact: its extent is far smaller than the solved one.
        let extent = |ps: &[(f32, f32)]| {
            let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
            let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
            for &(x, y) in ps {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
            (max_x - min_x).max(max_y - min_y)
        };
        assert!(extent(settle.from()) < extent(&app.graph_positions));
    }

    #[test]
    fn finished_settle_displays_solved_positions_and_is_inactive() {
        let mut app = app_with_open_graph();
        let seed = crate::graph_anim::compact_seed(
            &app.graph_positions,
            crate::graph_anim::SETTLE_SEED_SCALE,
        );
        let started = Instant::now()
            .checked_sub(std::time::Duration::from_millis(
                crate::graph_anim::SETTLE_DURATION_MS + 50,
            ))
            .unwrap();
        app.graph_settle = Some(crate::graph_anim::GraphSettle::with_started_at(
            seed, started,
        ));
        assert!(
            !app.graph_settle_active(),
            "past the duration the settle is done"
        );
        // Sections positions are not grid-snapped, so the settle's interpolation
        // at t >= 1 lands on the solved values to float precision, not exactly.
        let shown = app.graph_display_positions();
        assert_eq!(shown.len(), app.graph_positions.len());
        for (a, b) in shown.iter().zip(&app.graph_positions) {
            assert!(
                (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3,
                "{a:?} vs {b:?}"
            );
        }
    }

    #[test]
    fn cancel_graph_settle_restores_direct_display() {
        let mut app = app_with_open_graph();
        app.begin_graph_settle();
        assert!(app.graph_settle.is_some());
        app.cancel_graph_settle();
        assert!(app.graph_settle.is_none());
        assert_eq!(app.graph_display_positions(), app.graph_positions);
        assert!(!app.graph_settle_active());
    }

    #[test]
    fn rebuild_graph_does_not_start_a_settle() {
        let mut app = app_with_open_graph();
        app.begin_graph_settle();
        assert!(app.graph_settle.is_some());
        app.rebuild_graph();
        assert!(!app.graph_settle_pending, "rebuilds stay instant");
        assert!(app.graph_settle.is_none(), "a running settle is dropped");
        assert_eq!(app.graph_display_positions(), app.graph_positions);
    }

    // ---- graph-view-aspect-and-zoom 1.5: the pane aspect crosses once -------

    fn last_solver_aspect() -> Option<f32> {
        LAST_SOLVER_ASPECT.with(std::cell::Cell::get)
    }

    fn viewport_reads() -> usize {
        LIVE_VIEWPORT_READS.with(std::cell::Cell::get)
    }

    fn reset_viewport_reads() {
        LIVE_VIEWPORT_READS.with(|reads| reads.set(0));
    }

    #[test]
    fn pane_aspect_is_the_pane_width_over_height() {
        assert_eq!(App::pane_aspect(None), None);
        assert_eq!(App::pane_aspect(Some((900.0, 300.0))), Some(3.0));
        assert_eq!(
            App::pane_aspect(Some((400.0, 0.0))),
            None,
            "a zero-height pane has no aspect"
        );
    }

    #[test]
    fn rebuild_without_a_graph_pane_hands_the_solver_no_aspect() {
        let mut app = app_with_open_graph();
        assert!(
            app.live_graph_viewport().is_none(),
            "no pane rect was ever published"
        );
        app.rebuild_graph();
        assert_eq!(
            last_solver_aspect(),
            None,
            "a headless rebuild must seed with no pane aspect"
        );
    }

    #[test]
    fn out_of_box_default_adopts_the_live_pane_aspect_on_the_first_frame() {
        // The real user path of graph-view-aspect-and-zoom 1.7: no `[layout]`
        // table, so the store default applies, and no frame has published a pane
        // rect at load time.
        let mut app = App::new();
        assert_eq!(
            app.layout_mode,
            crate::config::LayoutMode::Sections,
            "the aspect-aware arrangement is the out-of-box default"
        );
        let patch = Patch::from_ini_file(Path::new("fixtures/own_scale.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        assert_eq!(
            last_solver_aspect(),
            None,
            "the load-time solve runs before any pane rect exists"
        );
        assert!(
            app.graph_aspect_pending,
            "the window loop still owes the aspect adoption"
        );
        let (fixed_w, fixed_h) = positions_bbox(&app.graph_positions);

        // The first paint publishes the graph pane: an upright pane, the shape
        // the reported ribbon appeared in.
        let pane = app
            .pane_holding(ViewType::Graph)
            .expect("the open graph owns a pane");
        app.pane_hit_rects = vec![(pane, Rect::new(0, 0, 900, 1100))];
        assert!(
            app.adopt_pending_seed_aspect(),
            "the first frame with geometry adopts the aspect"
        );
        let pane_aspect = 900.0 / 1100.0;
        assert_eq!(last_solver_aspect(), Some(pane_aspect));

        let (w, h) = positions_bbox(&app.graph_positions);
        let aspect = w / h;
        assert!(
            (aspect / pane_aspect - 1.0).abs() < 0.3,
            "the adopted layout must track the upright pane: {w} x {h} is aspect {aspect}, pane {pane_aspect}"
        );
        assert_ne!(
            (w, h),
            (fixed_w, fixed_h),
            "adoption must actually re-solve away from the fixed row target"
        );
        assert!(
            !app.adopt_pending_seed_aspect(),
            "adoption is one-shot: a later pane resize still never re-solves"
        );
    }

    #[test]
    fn arrange_sections_anneals_toward_the_live_pane_aspect_wrap() {
        // A 500-lane patch: wide enough that the aspect-derived row target and
        // the fixed 4000-unit target wrap it differently.
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_scale.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        app.layout_mode = crate::config::LayoutMode::Sections;
        // Publish a graph pane at 1600x500: aspect 3.2, far from the fixed
        // 4000-unit row target's implicit aspect.
        let pane = app
            .pane_holding(ViewType::Graph)
            .expect("the open graph owns a pane");
        app.pane_hit_rects = vec![(pane, Rect::new(0, 0, 1600, 500))];
        let viewport = app
            .live_graph_viewport()
            .expect("the graph pane rect is published");
        let aspect = App::pane_aspect(Some(viewport)).expect("1600x500 has an aspect");

        let graph = app.graph.clone().expect("the graph is open");
        let pins = app.pinned_indices(&graph);
        let knobs = app.sections_solve_knobs();
        let seeded = crate::layout::solve_sections(&graph, &pins, knobs, Some(aspect));
        let fixed = crate::layout::solve_sections(&graph, &pins, knobs, None);

        // The fixture must actually wrap differently under the two targets, or
        // a re-anneal could not tell them apart and the test is vacuous.
        assert_ne!(
            row_bands(&seeded),
            row_bands(&fixed),
            "the fixture must wrap under the pane aspect and not the fixed target"
        );

        app.graph_positions.clone_from(&seeded);
        reset_viewport_reads();
        assert!(app.arrange_sections(), "a built graph re-anneals");
        assert_eq!(
            viewport_reads(),
            1,
            "one pane_hit_rects read serves the tethers and the camera fit"
        );

        let re_annealed = &app.graph_positions;
        assert_eq!(
            row_bands(re_annealed),
            row_bands(&seeded),
            "the re-anneal must stay on the aspect-seeded wrap"
        );
        assert_ne!(
            row_bands(re_annealed),
            row_bands(&fixed),
            "the re-anneal must not fall back to the 4000-unit wrap"
        );
        let (seeded_w, seeded_h) = positions_bbox(&seeded);
        let (re_w, re_h) = positions_bbox(re_annealed);
        assert!(
            (re_w - seeded_w).abs() < seeded_w * 0.01 && (re_h - seeded_h).abs() < seeded_h * 0.01,
            "the re-annealed bounding box {re_w} x {re_h} must match the aspect-seeded {seeded_w} x {seeded_h}"
        );
    }

    /// Row bands a solved sections layout occupies: the number of distinct
    /// wrapped rows, read from the positions' y values (row bands are separated
    /// by `SECTIONS_ROW_GAP` plus a lane's stacked height).
    fn row_bands(positions: &[(f32, f32)]) -> usize {
        let mut bands: Vec<i32> = positions
            .iter()
            .map(|&(_, y)| (y / 100.0).round() as i32)
            .collect();
        bands.sort_unstable();
        bands.dedup();
        bands.len()
    }

    #[test]
    fn apply_arrangement_reads_the_pane_rect_once_for_seed_and_fit() {
        let mut app = app_with_open_graph();
        app.layout_mode = crate::config::LayoutMode::Force;
        app.refresh_hit_geometry(Rect::new(0, 0, 1200, 600));
        let pane = app
            .live_graph_viewport()
            .expect("the graph pane is laid out");
        let expected = pane.0 / pane.1;
        reset_viewport_reads();

        assert!(app.apply_arrangement(), "a built graph re-arranges");

        assert_eq!(
            viewport_reads(),
            1,
            "one pane_hit_rects read serves the seed aspect and the camera fit"
        );
        let got = last_solver_aspect().expect("the solver received the pane aspect");
        assert!(
            (got - expected).abs() < 1e-6,
            "the solver saw the live pane aspect {expected}, got {got}"
        );
    }

    #[test]
    fn reset_graph_state_clears_settle() {
        let mut app = app_with_open_graph();
        app.begin_graph_settle();
        assert!(app.graph_settle.is_some());
        app.reset_graph_state();
        assert!(app.graph_settle.is_none());
        assert!(!app.graph_settle_pending);
        assert!(app.graph_positions.is_empty());
    }

    /// A small real fixture whose repeated `copy` circuits form groups, with
    /// the graph open and the grouping preference seeded from defaults.
    fn app_with_grouped_graph() -> App {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/influence_outlier.ini")).unwrap();
        app.load_patch(patch);
        app.seed_graph_grouping(&crate::config::Graph::default());
        app.open_graph();
        let view = app
            .grouped_view()
            .expect("a loaded graph has a grouped view");
        assert!(
            !view.groups.is_empty(),
            "the fixture must produce at least one group"
        );
        app
    }

    #[test]
    fn seed_graph_grouping_takes_settings_from_config() {
        let mut app = App::new();
        let config = crate::config::Graph {
            group_enabled: false,
            min_group_size: 3,
            group_by: crate::config::GroupBy::Run,
        };
        app.seed_graph_grouping(&config);
        assert!(!app.graph_grouping.group_enabled);
        assert_eq!(app.graph_grouping.min_group_size, 3);
    }

    #[test]
    fn seed_graph_grouping_clears_group_view_state() {
        // The expand/isolate indices address the previous clustering; changing
        // the settings changes the clustering, so they cannot survive it.
        let mut app = app_with_grouped_graph();
        app.toggle_group_expanded(0);
        app.toggle_group_isolated(0);
        app.seed_graph_grouping(&crate::config::Graph::default());
        assert!(app.expanded_groups.is_empty());
        assert!(app.isolated_group.is_none());
        assert!(app.grouped_view.is_none(), "the cache goes with them");
    }

    #[test]
    fn toggle_graph_grouping_flips_and_restores() {
        let mut app = App::new();
        app.seed_graph_grouping(&crate::config::Graph::default());
        let seeded = app.graph_grouping.group_enabled;
        assert_eq!(
            app.toggle_graph_grouping(),
            !seeded,
            "reports the new value"
        );
        assert_eq!(app.graph_grouping.group_enabled, !seeded);
        assert_eq!(
            app.toggle_graph_grouping(),
            seeded,
            "a second toggle restores"
        );
        assert_eq!(app.graph_grouping.group_enabled, seeded);
    }

    #[test]
    fn toggle_group_expanded_flips_and_restores() {
        let mut app = App::new();
        assert!(app.toggle_group_expanded(0), "opens the group");
        assert!(app.expanded_groups.contains(&0));
        assert!(!app.toggle_group_expanded(0), "a second call closes it");
        assert!(!app.expanded_groups.contains(&0));
    }

    #[test]
    fn toggle_group_isolated_flips_and_restores() {
        let mut app = App::new();
        assert!(app.toggle_group_isolated(0), "isolating reports an isolate");
        assert_eq!(app.isolated_group, Some(0));
        assert!(
            app.toggle_group_isolated(1),
            "isolating another group switches the isolate instead of clearing it"
        );
        assert_eq!(app.isolated_group, Some(1));
        assert!(!app.toggle_group_isolated(1), "a second call clears it");
        assert!(app.isolated_group.is_none());
    }

    #[test]
    fn grouped_view_is_none_without_a_graph() {
        let mut app = App::new();
        assert!(app.grouped_view().is_none());
        assert!(
            app.grouped_view.is_none(),
            "with no graph there is nothing to cache"
        );
    }

    #[test]
    fn rebuild_graph_drops_the_cached_grouped_view() {
        let mut app = app_with_grouped_graph();
        let collapsed = app.grouped_view().cloned().expect("first read caches");
        assert!(app.grouped_view.is_some(), "the first read leaves a cache");
        let member = collapsed.groups[0].members[0];
        assert_eq!(
            collapsed.nodes[member],
            ViewNode::Group(0),
            "collapsed by default"
        );

        // Recorded behind the cache's back, exactly as a settings change would:
        // only the invalidation itself can make the next read see it.
        app.expanded_groups.insert(0);
        app.rebuild_graph();
        assert!(
            app.grouped_view.is_none(),
            "a rebuild drops the cached answer rather than keeping it stale"
        );
        let rebuilt = app
            .grouped_view()
            .cloned()
            .expect("recomputed after rebuild");
        assert_eq!(
            rebuilt.nodes[member],
            ViewNode::Individual(member),
            "the next read reflects the expand that happened before the rebuild"
        );
    }

    #[test]
    fn grouping_state_changes_drop_the_cached_view() {
        let mut app = app_with_grouped_graph();
        assert!(app.grouped_view().is_some());
        app.toggle_group_expanded(0);
        assert!(app.grouped_view.is_none(), "an expand invalidates");
        assert!(app.grouped_view().is_some());
        app.toggle_group_isolated(0);
        assert!(app.grouped_view.is_none(), "an isolate invalidates");
        assert!(app.grouped_view().is_some());
        app.toggle_graph_grouping();
        assert!(app.grouped_view.is_none(), "a settings change invalidates");
    }

    #[test]
    fn load_patch_clears_group_view_state() {
        let mut app = app_with_grouped_graph();
        app.toggle_group_expanded(0);
        app.toggle_group_isolated(0);
        assert!(!app.expanded_groups.is_empty());
        assert_eq!(app.isolated_group, Some(0));

        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        assert!(app.expanded_groups.is_empty(), "indices name the old graph");
        assert!(app.isolated_group.is_none());
        assert!(app.grouped_view.is_none());
    }

    #[test]
    fn graph_zoom_presets_have_extreme_zoom_range() {
        // The preset list carries extended zoom range: 0.0078125 is 4x below
        // the old 0.03125 minimum, and 8.0 is 4x above the old 2.0 maximum.
        // The fit index follows the 1.0 entry rather than a hardcoded position.
        assert_eq!(App::GRAPH_ZOOM_PRESETS.len(), 13);
        assert_eq!(App::GRAPH_ZOOM_PRESETS[0], 0.007_812_5);
        assert_eq!(App::GRAPH_ZOOM_PRESETS[1], 0.015_625);
        assert_eq!(App::GRAPH_ZOOM_PRESETS[2], 0.031_25);
        assert_eq!(App::GRAPH_ZOOM_PRESETS[3], 0.062_5);
        // Compile-time invariant: the fit index points at the 1.0 entry.
        const _: () = assert!(App::GRAPH_ZOOM_PRESETS[App::GRAPH_ZOOM_FIT_INDEX] == 1.0);
        assert_eq!(App::GRAPH_ZOOM_PRESETS.last(), Some(&8.0));
        let app = App::new();
        assert_eq!(
            app.graph_zoom_preset as usize,
            App::GRAPH_ZOOM_FIT_INDEX,
            "fresh app starts at the fitted-zoom preset"
        );
    }

    #[test]
    fn center_graph_camera_pans_bounds_center_to_canvas_center() {
        // Seed a camera (zoom 2, arbitrary pan) and a canvas; the bounds of
        // the positions span (0,0)..(100,200), center (50,100). Centering must
        // set pan so that center maps to the canvas center (320,150) via the
        // published transform, leave zoom untouched, and report success.
        let mut app = App::new();
        app.graph_positions = vec![(0.0, 0.0), (100.0, 0.0), (50.0, 200.0)];
        app.graph_camera = Some(GraphCamera {
            zoom: 2.0,
            pan: (10.0, 20.0),
        });
        app.graph_canvas_px = Some((640.0, 300.0));

        assert!(app.center_graph_camera());

        let cam = app.graph_camera.unwrap();
        assert_eq!(cam.zoom, 2.0, "centering must not change zoom");
        let (px, py) = cam.world_to_pixel(50.0, 100.0);
        assert!(
            (px - 320.0).abs() < 1e-2 && (py - 150.0).abs() < 1e-2,
            "bounds center must map to canvas center: ({px},{py})"
        );
        // Pan is the exact inverse transform: center * zoom - canvas / 2.
        assert!((cam.pan.0 - (50.0 * 2.0 - 320.0)).abs() < 1e-3);
        assert!((cam.pan.1 - (100.0 * 2.0 - 150.0)).abs() < 1e-3);
    }

    #[test]
    fn center_graph_camera_is_silent_noop_without_camera_or_canvas() {
        // Fresh app: no camera and no published canvas size, so centering is a
        // no-op that returns false and leaves the camera (and status) alone.
        let mut app = App::new();
        let status_before = app.status_message.clone();
        assert!(!app.center_graph_camera());
        assert!(app.graph_camera.is_none());
        assert_eq!(app.status_message, status_before, "no-op sets no status");

        // Camera present but canvas size unpublished: still a no-op, pan
        // untouched.
        let mut app = App::new();
        app.graph_camera = Some(GraphCamera {
            zoom: 1.5,
            pan: (7.0, 8.0),
        });
        assert!(!app.center_graph_camera());
        let cam = app.graph_camera.unwrap();
        assert_eq!(cam.pan, (7.0, 8.0));
        assert_eq!(cam.zoom, 1.5);
    }

    // ---- graph-view-aspect-and-zoom 2.2: selection → world rect ------------

    #[test]
    fn graph_selection_world_rect_unions_bodies_and_pads_the_margin() {
        let mut app = app_with_open_graph();
        let graph = app.graph.as_ref().expect("graph open");
        let node_count = graph.nodes.len();
        let ids: Vec<NodeId> = graph.nodes.iter().take(3).map(|n| n.id.clone()).collect();
        let sizes = crate::layout::node_world_sizes(graph);
        let mut positions = vec![(0.0, 0.0); node_count];
        positions[1] = (100.0, 50.0);
        positions[2] = (0.0, 200.0);
        app.graph_positions = positions;
        app.set_graph_selection(ids);

        let (min_x, min_y, max_x, max_y) = app
            .graph_selection_world_rect()
            .expect("three placed nodes frame");

        let margin = App::GRAPH_SELECTION_MARGIN;
        // Node positions are top-left corners, so the union adds each body's size.
        let union_max_x = sizes[0].0.max(100.0 + sizes[1].0).max(sizes[2].0);
        let union_max_y = sizes[0].1.max(50.0 + sizes[1].1).max(200.0 + sizes[2].1);
        assert!(
            (min_x - (-margin)).abs() < 1e-3,
            "x min padded by the margin: {min_x}"
        );
        assert!(
            (min_y - (-margin)).abs() < 1e-3,
            "y min padded by the margin: {min_y}"
        );
        assert!(
            (max_x - (union_max_x + margin)).abs() < 1e-3,
            "x max padded by the margin: {max_x}"
        );
        assert!(
            (max_y - (union_max_y + margin)).abs() < 1e-3,
            "y max padded by the margin: {max_y}"
        );
        assert!(
            (max_x - min_x - (union_max_x + 2.0 * margin)).abs() < 1e-3,
            "the margin widens x on both sides"
        );
        assert!(
            (max_y - min_y - (union_max_y + 2.0 * margin)).abs() < 1e-3,
            "the margin widens y on both sides"
        );
    }

    #[test]
    fn graph_selection_world_rect_clamps_to_the_fit_floor() {
        let app = app_with_open_graph();
        let graph = app.graph.as_ref().expect("graph open");
        let ids: Vec<NodeId> = graph.nodes.iter().take(3).map(|n| n.id.clone()).collect();
        let positions = vec![(0.0, 0.0); graph.nodes.len()];
        // Bodies far smaller than the fit's floor, all coincident at the origin.
        let tiny = vec![(0.2, 0.2); graph.nodes.len()];

        let (min_x, min_y, max_x, max_y) =
            selection_world_rect(graph, &positions, &tiny, &ids, 0.0)
                .expect("three coincident nodes still frame");

        let floor = graph_min_fit_span();
        assert!(
            (max_x - min_x - floor).abs() < 1e-3,
            "x span is the floor, not the literal 0.2 bbox: {}",
            max_x - min_x
        );
        assert!(
            (max_y - min_y - floor).abs() < 1e-3,
            "y span is the floor: {}",
            max_y - min_y
        );
        // The floor widens about the bbox centre rather than anchored at a corner.
        assert!((f32::midpoint(min_x, max_x) - 0.1).abs() < 1e-3);
        assert!((f32::midpoint(min_y, max_y) - 0.1).abs() < 1e-3);
    }

    #[test]
    fn graph_selection_world_rect_is_none_without_a_frameable_selection() {
        let mut app = app_with_open_graph();
        app.set_graph_selection(Vec::new());
        assert!(
            app.graph_selection_world_rect().is_none(),
            "an empty selection invents no rect"
        );

        app.set_graph_selection(vec![NodeId::circuit("absent_from_this_patch", 0)]);
        assert!(
            app.graph_selection_world_rect().is_none(),
            "a selection the graph no longer holds yields None"
        );
    }

    #[test]
    fn fit_graph_camera_refits_to_viewport_and_resets_preset() {
        // Fit against a non-1280x800 viewport: the resulting camera must frame
        // the positions' bounds inside (640,300), the preset must reset to the
        // fitted-zoom entry, and the canvas size must be re-published.
        let mut app = App::new();
        app.graph_positions = vec![(0.0, 0.0), (100.0, 0.0), (0.0, 100.0), (100.0, 100.0)];
        app.graph_camera = Some(GraphCamera {
            zoom: 9.0,
            pan: (400.0, 200.0),
        });
        app.graph_zoom_preset = 0;

        let viewport = (640.0, 300.0);
        app.fit_graph_camera(viewport);

        assert_eq!(
            app.graph_zoom_preset as usize,
            App::GRAPH_ZOOM_FIT_INDEX,
            "refit resets the zoom preset to the fitted-zoom entry"
        );
        assert_eq!(app.graph_canvas_px, Some(viewport));
        let cam = app.graph_camera.unwrap();
        assert!(cam.zoom > 0.0 && cam.zoom.is_finite());
        let (x0, y0) = cam.world_to_pixel(0.0, 0.0);
        let (x1, y1) = cam.world_to_pixel(100.0, 100.0);
        assert!(
            x0 >= 0.0 && y0 >= 0.0 && x1 <= viewport.0 && y1 <= viewport.1,
            "bounds must be framed by the viewport: corners ({x0},{y0}) and ({x1},{y1})"
        );
    }

    #[test]
    fn fit_graph_camera_frames_whole_node_boxes() {
        // The extent-aware fit frames the position bounds expanded by the
        // largest node world extent, so every node's full box (position +
        // extent), not only its top-left corner, lands inside the viewport.
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();

        let viewport = (640.0, 300.0);
        app.fit_graph_camera(viewport);
        let cam = app.graph_camera.unwrap();
        let graph = app.graph.as_ref().unwrap();
        let sizes = layout::node_world_sizes(graph);
        assert!(!sizes.is_empty());
        for (i, &(x, y)) in app.graph_positions.iter().enumerate() {
            let (w, h) = sizes[i];
            let (px0, py0) = cam.world_to_pixel(x, y);
            let (px1, py1) = cam.world_to_pixel(x + w, y + h);
            assert!(
                px0 >= -1e-2
                    && py0 >= -1e-2
                    && px1 <= viewport.0 + 1e-2
                    && py1 <= viewport.1 + 1e-2,
                "node {i} box off-canvas: ({px0},{py0})-({px1},{py1})"
            );
        }
    }

    #[test]
    fn center_graph_camera_accounts_for_node_extent() {
        // Centering targets the CONTENT center (position-bounds center + half
        // the node world extent), not the position-bounds center itself.
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        app.graph_camera = Some(GraphCamera {
            zoom: 1.5,
            pan: (0.0, 0.0),
        });
        app.graph_canvas_px = Some((640.0, 300.0));

        assert!(app.center_graph_camera());
        let cam = app.graph_camera.unwrap();
        assert_eq!(cam.zoom, 1.5, "centering must not change zoom");

        let positions = app.graph_fit_positions();
        let bounds = WorldBounds::from_positions(&positions);
        let (nw, nh) = app.graph_fit_node_world();
        assert!(
            nw > 0.0 && nh > 0.0,
            "the fixture graph must have node extents"
        );
        let (ccx, ccy) = (
            (bounds.min_x + bounds.max_x + nw) / 2.0,
            (bounds.min_y + bounds.max_y + nh) / 2.0,
        );
        let (px, py) = cam.world_to_pixel(ccx, ccy);
        assert!(
            (px - 320.0).abs() < 1e-2 && (py - 150.0).abs() < 1e-2,
            "content center must map to the canvas center: ({px},{py})"
        );
        // The position-bounds center is deliberately NOT the canvas center once
        // the extent is non-zero.
        let (bcx, bcy) = (
            f32::midpoint(bounds.min_x, bounds.max_x),
            f32::midpoint(bounds.min_y, bounds.max_y),
        );
        let (bpx, bpy) = cam.world_to_pixel(bcx, bcy);
        assert!(
            (bpx - 320.0).abs() > 1e-3 || (bpy - 150.0).abs() > 1e-3,
            "bounds center must differ from the content center when extent > 0"
        );
    }

    #[test]
    fn sections_mode_center_and_refit_keys_frame_a_wide_graph() {
        // sections-black-hole-solver 3.3 (design D6): `c` and `Shift+c` are
        // mode-agnostic — they read `graph_positions` and the published
        // `graph_canvas_px`, with no `layout_mode` branch — so a graph wider
        // than the pane centers and refits in sections mode exactly as in
        // column/force mode. The section solver must not gate either key.
        use crate::handler::{handle_event, key_modifiers, KeyCode, KeyEvent};

        // A real >20-circuit patch: the section solver spreads its circuits
        // across one patch-order slice each, so the world is far wider than a
        // pane.
        let patch = Patch::from_ini_file(Path::new("fixtures/influence_outlier.ini")).unwrap();
        let mut app = App::new();
        app.load_patch(patch);
        app.layout_mode = crate::config::LayoutMode::Sections;
        let g = KeyEvent::new(KeyCode::Char('g'), key_modifiers::NONE);
        handle_event(&g.clone(), &mut app);
        handle_event(&g, &mut app);
        assert!(
            app.pane_holding(ViewType::Graph).is_some(),
            "`g g` opens the graph pane"
        );
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Sections);
        let nodes = app.graph.as_ref().map_or(0, |gr| gr.nodes.len());
        assert!(nodes > 20, "fixture must span many circuits, got {nodes}");

        let bounds = WorldBounds::from_positions(&app.graph_positions);
        let (nw, nh) = app.graph_fit_node_world();
        let world_w = bounds.max_x - bounds.min_x + nw;
        assert!(
            world_w > 1000.0,
            "the sections solve must span a wide x range: {world_w}"
        );

        // Halve the world width for the pane so the graph genuinely overflows
        // horizontally at zoom 1.0 (the spec's "wider than the pane" premise),
        // and seed the camera + canvas the way the renderer publishes them.
        let canvas = (world_w / 2.0, 400.0_f32);
        let seeded_pan = (0.0, 0.0);
        app.graph_camera = Some(GraphCamera {
            zoom: 1.0,
            pan: seeded_pan,
        });
        app.graph_canvas_px = Some(canvas);

        // `c`: pan-only center. The CONTENT center (bounds center plus half the
        // node extent) maps to the canvas center, horizontally and vertically,
        // while the zoom is untouched.
        handle_event(
            &KeyEvent::new(KeyCode::Char('c'), key_modifiers::NONE),
            &mut app,
        );
        assert_eq!(app.status_message, "Graph centered");
        let cam = app.graph_camera.expect("c keeps the camera");
        assert_eq!(cam.zoom, 1.0, "centering must not change zoom");
        let (ccx, ccy) = (
            (bounds.min_x + bounds.max_x + nw) / 2.0,
            (bounds.min_y + bounds.max_y + nh) / 2.0,
        );
        let (px, py) = cam.world_to_pixel(ccx, ccy);
        assert!(
            (px - canvas.0 / 2.0).abs() < 1e-2 && (py - canvas.1 / 2.0).abs() < 1e-2,
            "content center must map to the canvas center: ({px},{py})"
        );
        assert_ne!(cam.pan, seeded_pan, "a wider-than-pane graph must pan");
        assert!((cam.pan.0 - (ccx * cam.zoom - canvas.0 / 2.0)).abs() < 1e-3);
        assert!((cam.pan.1 - (ccy * cam.zoom - canvas.1 / 2.0)).abs() < 1e-3);

        // `Shift+c`: full refit against the published canvas — the world bounds
        // expanded by one node extent fit inside it and the preset resets.
        handle_event(
            &KeyEvent::new(KeyCode::Char('C'), key_modifiers::SHIFT),
            &mut app,
        );
        assert_eq!(app.graph_zoom_preset, App::GRAPH_ZOOM_FIT_INDEX as u8);
        assert_eq!(app.graph_canvas_px, Some(canvas));
        let cam = app.graph_camera.expect("Shift+c keeps the camera");
        let (x0, y0) = cam.world_to_pixel(bounds.min_x, bounds.min_y);
        let (x1, y1) = cam.world_to_pixel(bounds.max_x + nw, bounds.max_y + nh);
        assert!(
            x0 >= -1e-2 && y0 >= -1e-2 && x1 <= canvas.0 + 1e-2 && y1 <= canvas.1 + 1e-2,
            "refit must frame the world bounds plus one node extent: ({x0},{y0})-({x1},{y1})"
        );
    }

    #[test]
    fn open_graph_builds_and_solves_a_loaded_patch() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();

        assert!(app.pane_holding(ViewType::Graph).is_some());
        let graph = app.graph.as_ref().unwrap();
        assert!(
            !graph.nodes.is_empty(),
            "graph should hold the patch's circuits"
        );
        assert_eq!(app.graph_positions.len(), graph.nodes.len());
        for (x, y) in &app.graph_positions {
            assert!(x.is_finite() && y.is_finite());
        }
    }

    #[test]
    fn default_layout_mode_is_sections_and_column_dispatches_after_load_patch() {
        let mut app = App::new();
        // graph-view-aspect-and-zoom 1.7: the aspect-aware sections arrangement
        // is the out-of-box default (it is the only one whose seed tracks the
        // live pane shape).
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Sections);
        assert_eq!(app.layout_ordering, crate::config::LayoutOrdering::Strict);
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        // load_patch leaves the arrangement preference untouched: a fresh app
        // stays on the default mode after a load.
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Sections);
        assert_eq!(app.layout_ordering, crate::config::LayoutOrdering::Strict);
        app.layout_mode = crate::config::LayoutMode::Column;
        app.open_graph();
        let graph = app.graph.as_ref().unwrap();
        let expected = layout::solve_columns(
            graph,
            &layout::estimated_widths(graph),
            crate::config::LayoutOrdering::Strict,
        );
        assert_eq!(app.graph_positions, expected);
    }

    #[test]
    fn force_layout_mode_dispatches_through_force_solver() {
        let mut app = App::new();
        app.layout_mode = crate::config::LayoutMode::Force;
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        let graph = app.graph.as_ref().unwrap();
        let pins = app.pinned_indices(graph);
        let expected = layout::solve(graph, &pins, app.force_solve_knobs(), None);
        assert_eq!(app.graph_positions, expected);
    }

    #[test]
    fn column_mode_pinned_node_keeps_anchor_across_rebuild() {
        // Design D6 on the column path: a pinned node is a fixed-position
        // anchor. Anchor the tip (seeded pinned) one slot below its natural
        // position, then rebuild: the pin must hold it there instead of the
        // solver re-placing it at its natural slot.
        let mut app = App::new();
        // The column path is the subject: pinned anchors are honored exactly
        // there. Sections is the out-of-box default since 1.7.
        app.layout_mode = crate::config::LayoutMode::Column;
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        let natural = app.graph_positions[0];
        // One vertical slot below natural (VERTICAL_SPACING = 12·GRID_SNAP).
        let anchored = (natural.0, natural.1 + 12.0 * layout::GRID_SNAP);
        app.graph_positions[0] = anchored;
        app.rebuild_graph();
        assert_eq!(
            app.graph_positions[0], anchored,
            "pinned tip must keep its anchored position across a rebuild"
        );
    }

    #[test]
    fn pinned_anchor_follows_node_id_across_section_reorder() {
        // graph-arrange-cycle 1.1: pin anchors are NodeId-based, so an
        // optimizer-style section reorder never maps a pinned node to another
        // node's previous position. Reverse the file order (moving every
        // circuit) and rebuild: the seeded tip pin must hold the tip's OWN
        // previous position at its new index.
        let mut app = App::new();
        // The column path's NodeId-based pin mapping is the subject (the only
        // arm that anchors by id); sections is the out-of-box default since 1.7.
        app.layout_mode = crate::config::LayoutMode::Column;
        app.layout_ordering = crate::config::LayoutOrdering::Strict;
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        let tip_id = app.graph.as_ref().unwrap().nodes[0].id.clone();
        assert!(app.pinned.contains(&tip_id), "the tip is pinned by default");
        let old_pos = app.graph_positions[0];
        let n = app.patch.as_ref().unwrap().sections.len();
        assert!(n > 1, "fixture needs reorderable sections");
        app.apply_section_order(&(0..n).rev().collect::<Vec<_>>());
        app.rebuild_graph();
        let graph = app.graph.as_ref().unwrap();
        let new_idx = graph
            .nodes
            .iter()
            .position(|nd| nd.id == tip_id)
            .expect("pinned circuit survives the reorder");
        assert_ne!(
            new_idx, 0,
            "the reorder must move the pinned node for a meaningful test"
        );
        assert_eq!(
            app.graph_positions[new_idx], old_pos,
            "pinned NodeId keeps its own previous position across a reorder"
        );
    }

    #[test]
    fn optimizer_preview_refits_without_published_canvas() {
        // graph-arrange-cycle 1.2: preview refits unconditionally via
        // `refit_viewport` — a stale/`None` canvas (left by the optimizer pane
        // reshuffle) never skips the fit.
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        assert!(app.open_optimizer(), "optimizer needs sections");
        assert!(
            !app.optimizer.as_ref().unwrap().candidates.is_empty(),
            "optimizer must propose a candidate to preview"
        );
        app.graph_canvas_px = None;
        app.graph_camera = None;
        app.optimizer_preview(0);
        assert!(
            app.graph_camera.is_some(),
            "preview must refit even with canvas None"
        );
        assert!(
            app.graph_canvas_px.is_some(),
            "refit republishes the canvas size"
        );
    }

    #[test]
    fn apply_arrangement_cycles_strict_barycenter_force_sections() {
        // graph-arrange-cycle 2.1 + sections-black-hole-solver 5.2: repeat
        // presses walk Column-Strict → Column-Barycenter → Force → Sections →
        // Column-Strict …, each reporting the APPLIED arrangement in the status
        // line. The first press from Column-Strict re-applies column-strict,
        // the second moves to column-barycenter, the third to force, the fourth
        // to sections, and the fifth wraps back to column-strict. `column-patch`
        // is not a cycle step (config-seeded only) — see the dedicated test.
        let mut app = App::new();
        // Load a patch so apply_arrangement can build a graph
        app.patch = Some(crate::patch::Patch::sample());
        app.layout_mode = crate::config::LayoutMode::Column;
        app.layout_ordering = crate::config::LayoutOrdering::Strict;
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Column);
        assert_eq!(app.layout_ordering, crate::config::LayoutOrdering::Strict);
        assert!(
            !app.apply_arrangement(),
            "silent no-op without a built graph"
        );
        // Build the graph like the real app does
        app.rebuild_graph();
        // First press: re-applies column-strict, advances to Column-Barycenter
        assert!(app.apply_arrangement());
        assert_eq!(app.status_message, "Arrangement: column-strict");
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Column);
        assert_eq!(
            app.layout_ordering,
            crate::config::LayoutOrdering::Barycenter
        );
        // Second press: applies column-barycenter, advances to Force
        assert!(app.apply_arrangement());
        assert_eq!(app.status_message, "Arrangement: column-barycenter");
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Force);
        assert_eq!(
            app.layout_ordering,
            crate::config::LayoutOrdering::Barycenter
        );
        // Third press: applies force, advances to Sections
        assert!(app.apply_arrangement());
        assert_eq!(app.status_message, "Arrangement: force");
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Sections);
        assert_eq!(
            app.layout_ordering,
            crate::config::LayoutOrdering::Barycenter
        );
        // Fourth press: applies sections, advances to Column-Strict
        assert!(app.apply_arrangement());
        assert_eq!(app.status_message, "Arrangement: sections");
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Column);
        assert_eq!(app.layout_ordering, crate::config::LayoutOrdering::Strict);
        // Fifth press: wraps around and re-applies column-strict
        assert!(app.apply_arrangement());
        assert_eq!(app.status_message, "Arrangement: column-strict");
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Column);
        assert_eq!(
            app.layout_ordering,
            crate::config::LayoutOrdering::Barycenter
        );
        let graph = app.graph.as_ref().unwrap();
        assert_eq!(
            app.graph_positions.len(),
            graph.nodes.len(),
            "every cycle step rebuilds positions for the fresh graph"
        );
    }

    #[test]
    fn apply_arrangement_from_patch_order_rejoins_cycle_at_force() {
        // sections-black-hole-solver 5.2 (design D6/D7): `column-patch` is a
        // config-seeded start state, not a cycle step. Pressing `a` from it
        // applies column-patch, then rejoins the cycle at Force, so the cycle
        // stays Column-Strict → Column-Barycenter → Force → Sections.
        let mut app = App::new();
        app.patch = Some(crate::patch::Patch::sample());
        app.layout_mode = crate::config::LayoutMode::Column;
        app.layout_ordering = crate::config::LayoutOrdering::PatchOrder;
        app.rebuild_graph();

        assert!(app.apply_arrangement());
        assert_eq!(app.status_message, "Arrangement: column-patch");
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Force);
        assert_eq!(
            app.layout_ordering,
            crate::config::LayoutOrdering::Barycenter
        );

        assert!(app.apply_arrangement());
        assert_eq!(app.status_message, "Arrangement: force");
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Sections);

        assert!(app.apply_arrangement());
        assert_eq!(app.status_message, "Arrangement: sections");
        assert_eq!(app.layout_mode, crate::config::LayoutMode::Column);
        assert_eq!(app.layout_ordering, crate::config::LayoutOrdering::Strict);
    }

    #[test]
    fn back_edge_hover_status_reports_loop_behind_for_sink() {
        // graph_latency_backedge.ini: `_LOOP` is produced by the later [lfo]
        // and consumed by the earlier [contour] — the one back-edge. Hovering
        // the contour node must surface `reads _LOOP 1 loop behind`; hovering
        // the lfo (a plain forward sink of `_GATE`) must leave status None.
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/graph_latency_backedge.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        let graph = app.graph.as_ref().unwrap();
        let contour_idx = graph
            .nodes
            .iter()
            .position(|n| n.circuit == "contour")
            .expect("contour node");
        let lfo_idx = graph
            .nodes
            .iter()
            .position(|n| n.circuit == "lfo")
            .expect("lfo node");

        assert_eq!(
            app.back_edge_hover_status(contour_idx).as_deref(),
            Some("reads _LOOP 1 loop behind")
        );
        assert_eq!(
            app.back_edge_hover_status(lfo_idx),
            None,
            "a plain forward sink has no back-edge hint"
        );
    }

    #[test]
    fn open_graph_without_patch_yields_empty_graph() {
        let mut app = App::new();
        app.open_graph();
        assert!(app.pane_holding(ViewType::Graph).is_some());
        let graph = app.graph.as_ref().unwrap();
        assert!(graph.nodes.is_empty());
        assert!(app.graph_positions.is_empty());
    }

    #[test]
    fn close_graph_preserves_panel_and_source_viewer_state() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        app.load_patch(patch);
        app.select_component(String::from("B1.1"));
        let viewer_pane = app
            .pane_holding(ViewType::SourceViewer)
            .expect("startup layout holds the viewer");
        app.layout.focus = viewer_pane;
        app.source_view_mode = SourceViewMode::Prettified;
        app.source_scroll = 9;
        app.occurrence_cursor = 2;

        let before_selection = app.selected_component.clone();
        let before_focus = app.viewer_focus().clone();
        let before_mode = app.source_view_mode.clone();
        let before_scroll = app.source_scroll;
        let before_cursor = app.occurrence_cursor;

        app.open_graph();
        app.close_graph();

        assert!(app.pane_holding(ViewType::Graph).is_none());
        assert_eq!(app.selected_component, before_selection);
        assert_eq!(app.viewer_focus(), before_focus);
        assert_eq!(app.source_view_mode, before_mode);
        assert_eq!(app.source_scroll, before_scroll);
        assert_eq!(app.occurrence_cursor, before_cursor);
    }

    #[test]
    fn load_patch_resets_graph_state() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        assert!(app.pane_holding(ViewType::Graph).is_some());
        assert!(app.graph.is_some());
        assert!(!app.graph_positions.is_empty());

        let second = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        app.load_patch(second);
        assert!(app.pane_holding(ViewType::Graph).is_none());
        assert!(app.graph.is_none());
        assert!(app.graph_positions.is_empty());
    }

    #[test]
    fn adjust_tension_steps_resolves_and_reports_status() {
        let mut app = App::new();
        // Tension is a force-path control: the column arrangement ignores it
        // (graph-column-layout D5), so this test runs the force solver.
        app.layout_mode = crate::config::LayoutMode::Force;
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        assert_eq!(app.tension, crate::layout::DEFAULT_TENSION);
        let before = app.graph_positions.clone();

        // `]` raises tension one step and re-solves the layout live.
        app.adjust_tension(1);
        assert_eq!(
            app.tension,
            crate::layout::DEFAULT_TENSION + crate::layout::TENSION_STEP
        );
        assert_eq!(
            app.status_message,
            format!("Cable tension: {:.2}", app.tension)
        );
        assert_ne!(app.graph_positions, before, "tension change must re-solve");

        // `[` back to the default reproduces the original layout (determinism
        // per tension value).
        app.adjust_tension(-1);
        assert_eq!(app.tension, crate::layout::DEFAULT_TENSION);
        assert_eq!(app.graph_positions, before);
    }

    #[test]
    fn adjust_tension_clamps_at_bounds_without_resolving() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        // Clamp/status reporting is force-path behavior; column mode is a
        // silent no-status store (see handler::column_mode_tension_*).
        app.layout_mode = crate::config::LayoutMode::Force;
        app.tension = crate::layout::TENSION_MIN;
        let before = app.graph_positions.clone();

        // Already at the floor: `[` reports the clamped value and leaves the
        // layout untouched (no redundant re-solve).
        app.adjust_tension(-1);
        assert_eq!(app.tension, crate::layout::TENSION_MIN);
        assert_eq!(
            app.status_message,
            format!("Cable tension: {:.2}", app.tension)
        );
        assert_eq!(app.graph_positions, before);

        // Same at the ceiling.
        app.tension = crate::layout::TENSION_MAX;
        app.adjust_tension(1);
        assert_eq!(app.tension, crate::layout::TENSION_MAX);
        assert_eq!(app.graph_positions, before);
    }

    #[test]
    fn new_app_starts_with_no_prefix_and_viewer_open() {
        let app = App::new();
        assert!(app.prefix.is_none());
        // Startup configuration (spec "Startup pane configuration"): module
        // UI in the left big pane, source viewer in a small pane.
        assert!(
            app.pane_holding(ViewType::SourceViewer).is_some(),
            "startup opens the source viewer"
        );
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        assert_eq!(app.layout.small_top.view, Some(ViewType::SourceViewer));
        assert_eq!(app.layout.small_bottom.view, None);
        assert_eq!(app.layout.focus, PaneId::BigLeft);
    }

    #[test]
    fn new_app_has_source_navigation_defaults() {
        let app = App::new();
        assert!(app.selected_component.is_none());
        assert_eq!(app.viewer_focus(), ViewerFocus::Panels);
        assert_eq!(app.source_view_mode, SourceViewMode::Raw);
        assert_eq!(app.occurrence_cursor, 0);
        assert_eq!(app.source_scroll, 0);
        assert!(app.minimap_rect.is_none());
        // hovered stays distinct from selected
        assert!(app.hovered_component.is_none());
    }

    #[test]
    fn load_patch_resets_source_navigation_state_to_bof() {
        let mut app = App::new();
        // Put app into a non-default navigation state first
        app.selected_component = Some(String::from("B1.1"));
        app.source_view_mode = SourceViewMode::Prettified;
        app.occurrence_cursor = 5;
        app.source_scroll = 42;
        app.minimap_rect = Some(Rect::new(0, 0, 10, 10));
        app.hovered_component = Some(2);

        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);

        assert!(
            app.selected_component.is_none(),
            "selection cleared on load"
        );
        assert_eq!(app.occurrence_cursor, 0);
        assert_eq!(app.source_scroll, 0);
        assert_eq!(app.source_view_mode, SourceViewMode::Raw);
        assert_eq!(app.viewer_focus(), ViewerFocus::Panels);
        assert!(app.minimap_rect.is_none());
        // patch itself is set, hover is intentionally not cleared here
        assert!(app.patch.is_some());
        assert_eq!(app.hovered_component, Some(2));
    }

    #[test]
    fn load_sample_patch_inits_new_fields_with_defaults() {
        let mut app = App::new();
        app.load_sample_patch();
        assert!(app.selected_component.is_none());
        assert_eq!(app.source_view_mode, SourceViewMode::Raw);
        assert_eq!(app.viewer_focus(), ViewerFocus::Panels);
        assert_eq!(app.occurrence_cursor, 0);
        assert_eq!(app.source_scroll, 0);
        assert!(app.minimap_rect.is_none());
    }

    #[test]
    fn load_patch_draws_the_resolved_master_model() {
        // The module UI must draw the plan's master, never a fresh guess from
        // `master_declaration`: `App::master_model` is the one accessor both
        // physical call sites read, so this assertion pins the hand-off the
        // two paths could otherwise disagree on.
        let mut path = std::env::temp_dir();
        path.push(format!(
            "droid-tui-master-declaration-{}.ini",
            std::process::id()
        ));
        std::fs::write(
            &path,
            "# LABELS: master=18\n[copy]\n    input = I1\n    output = O1\n",
        )
        .expect("stage the declaring patch");
        let patch = Patch::from_ini_file(&path).expect("parse the temp patch");
        let _ = std::fs::remove_file(&path);

        let mut app = App::new();
        assert!(app.load_patch(patch));
        let plan = app.master_plan.as_ref().expect("a load stores the plan");
        assert_eq!(
            plan.source,
            crate::rack::MasterSource::Declared,
            "a declaration is authoritative"
        );
        assert_eq!(app.master_model(), crate::patch::MasterModel::Master18);
        let (chain, _) = app
            .physical_chain_and_rack()
            .expect("a loaded patch yields a chain");
        assert_eq!(
            chain.modules[0].geometry_key, "master18",
            "the chain the painter builds follows the plan"
        );
    }

    #[test]
    fn physical_pane_rect_survives_patch_load() {
        let mut app = App::new();
        app.physical_offset = (9.0, 7.0);
        app.physical_zoom = 2.0;
        app.note_physical_pane_rect(Rect::new(0, 3, 80, 24));
        // The first load always installs the patch and resets the view state;
        // a gated re-load preserves state by design. Pane geometry belongs to
        // the window arrangement, so it survives the load (D8).
        app.load_sample_patch();
        assert_eq!(app.physical_offset, (0.0, 0.0));
        assert_eq!(app.physical_zoom, 1.0);
        assert_eq!(
            app.physical_pane_rect,
            Some(Rect::new(0, 3, 80, 24)),
            "the published pane is window state, not patch state"
        );
    }

    #[test]
    fn physical_pan_if_overflow_gates_on_the_pressed_axis() {
        let mut app = App::new();
        // The startup viewer is open; panning belongs to the physical pane, so
        // close the viewer to exercise the pan axis itself.
        if let Some(id) = app.pane_holding(ViewType::SourceViewer) {
            app.layout.pane_mut(id).view = None;
        }
        app.patch = Some(Patch::from_ini_str("[a]\n    out1 = B1.1\n", String::from("a")).unwrap());
        app.note_physical_pane_rect(Rect::new(0, 3, 80, 24));
        // Both axes overflow: panning works along each.
        assert!(app.physical_pan_if_overflow(1, 0));
        assert_eq!(app.physical_offset, (8.0, 0.0));
        assert!(app.physical_pan_if_overflow(0, 1));
        assert_eq!(app.physical_offset, (8.0, 8.0));
        // A roomy pane fits the rack horizontally: the horizontal pan is a
        // no-op while the vertical one still overflows (live rack extent and
        // the published pane, D8).
        app.note_physical_pane_rect(Rect::new(0, 3, 1000, 24));
        assert!(!app.physical_pan_if_overflow(1, 0));
        assert_eq!(app.physical_offset, (8.0, 8.0));
        assert!(app.physical_pan_if_overflow(0, 1));
        assert_eq!(app.physical_offset, (8.0, 16.0));
    }

    // ---- module-ui-labels 1.5: the published pane drives overflow and pan ----

    #[test]
    fn pan_judges_the_published_pane() {
        let mut app = App::new();
        // master + S10 + P10: 92.94 mm ≈ 351 pt at 100 %, and 128.5 mm ≈ 486 pt
        // tall — fitting a 640 × 520 pane (design D3) but not a narrow one.
        app.patch = Some(Patch::from_ini_str("[s10]\n[p10]\n", String::from("fit-rack")).unwrap());
        // A pane narrower than the rack pans the pressed axis...
        app.note_physical_pane_rect(Rect::new(0, 0, 200, 520));
        assert!(app.physical_pan_if_overflow(1, 0));
        assert_eq!(app.physical_offset, (8.0, 0.0));
        // ...and republishing a roomy pane (what the next frame does) makes the
        // same key inert instead of moving the camera.
        app.note_physical_pane_rect(Rect::new(0, 0, 640, 520));
        assert!(!app.physical_pan_if_overflow(1, 0));
        assert_eq!(app.physical_offset, (8.0, 0.0));
    }

    #[test]
    fn physical_pan_skipped_under_focused_viewer_graph() {
        let mut app = App::new();
        app.patch = Some(Patch::from_ini_str("[a]\n    out1 = B1.1\n", String::from("a")).unwrap());
        app.note_physical_pane_rect(Rect::new(0, 3, 80, 24));
        // Change `pane-class-layout`: the source viewer is co-visible from
        // startup, so panning is gated on the *focused* pane, not on any open
        // surface. A focused graph pane suppresses panning.
        let graph_pane = app.open_graph_pane_for_test();
        app.layout.focus = graph_pane;
        assert!(!app.physical_pan_if_overflow(1, 0));
        // Focus another pane (the source viewer): the main view pans again
        // even though the graph pane stays open.
        app.layout.focus = crate::panes::PaneId::SmallTop;
        assert!(app.physical_pan_if_overflow(1, 0));
        assert_eq!(app.physical_offset, (8.0, 0.0));
    }

    /// Test helper: place the graph in a big pane without going through the
    /// handler layer, returning the pane that holds it.
    impl App {
        fn open_graph_pane_for_test(&mut self) -> crate::panes::PaneId {
            self.open_view(crate::app::ViewType::Graph);
            self.pane_holding(crate::app::ViewType::Graph)
                .expect("graph open")
        }
    }

    #[test]
    fn physical_status_hint_requires_a_patch_and_reflects_view_state() {
        let mut app = App::new();
        assert_eq!(app.physical_status_hint(), None);
        app.load_sample_patch();
        assert_eq!(
            app.physical_status_hint().as_deref(),
            Some("Physical 100% \u{B7} Pan 0/0 \u{B7} Skeleton: off")
        );
        app.physical_offset = (12.0, -4.0);
        app.physical_zoom = 1.5;
        app.physical_show_skeleton = true;
        assert_eq!(
            app.physical_status_hint().as_deref(),
            Some("Physical 150% \u{B7} Pan 12/-4 \u{B7} Skeleton: on")
        );
    }

    #[test]
    fn performance_label_scale_steps_linearly_and_clamps() {
        let mut app = App::new();
        assert!((app.performance_label_scale - 1.0).abs() < 1e-6);
        // Twenty presses take 100 % to 200 % exactly: the step is a fixed
        // increment on the multiplier, not compounded from the current value.
        for _ in 0..20 {
            app.step_performance_label_scale(true);
        }
        assert!((app.performance_label_scale - 2.0).abs() < 1e-5);
        // The bounds are the config's, so a stepped value reloads unchanged.
        for _ in 0..100 {
            app.step_performance_label_scale(true);
        }
        assert_eq!(
            app.performance_label_scale,
            crate::config::MAX_PERFORMANCE_SCALE as f32
        );
        for _ in 0..200 {
            app.step_performance_label_scale(false);
        }
        assert_eq!(
            app.performance_label_scale,
            crate::config::MIN_PERFORMANCE_SCALE as f32
        );
    }

    #[test]
    fn select_component_jumps_to_first_occurrence_line() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        let first_b11_line = patch.occurrences_for("B1.1").first().unwrap().line;
        app.load_patch(patch);
        app.select_component(String::from("B1.1"));
        assert_eq!(app.selected_component, Some(String::from("B1.1")));
        assert_eq!(app.occurrence_cursor, 0);
        assert_eq!(app.source_scroll, first_b11_line);
    }

    #[test]
    fn select_component_with_unknown_token_keeps_scroll() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.source_scroll = 7;
        app.select_component(String::from("B99.99"));
        assert_eq!(app.selected_component, Some(String::from("B99.99")));
        assert_eq!(app.occurrence_cursor, 0);
        assert_eq!(app.source_scroll, 7, "unknown token must not move scroll");
    }

    #[test]
    fn clear_selected_component_keeps_scroll_and_resets_cursor() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        let first = patch.occurrences_for("B1.1").first().unwrap().line;
        app.load_patch(patch);
        app.select_component(String::from("B1.1"));
        assert_eq!(app.source_scroll, first);
        app.source_scroll = 99;
        app.occurrence_cursor = 2;
        app.clear_selected_component();
        assert!(app.selected_component.is_none());
        assert_eq!(app.occurrence_cursor, 0);
        assert_eq!(app.source_scroll, 99, "deselection must not move scroll");
    }

    #[test]
    fn select_circuit_jumps_source_and_opens_viewer() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        let node = app.graph.as_ref().unwrap().nodes[0].id.clone();
        let section_index = app.graph.as_ref().unwrap().nodes[0].section_index;
        let header_line = app.patch.as_ref().unwrap().sections[section_index]
            .header_span
            .line;
        app.select_circuit(node.clone());
        assert_eq!(app.selected_circuit(), Some(&node));
        assert_eq!(
            app.source_scroll, header_line,
            "jumps to the section header"
        );
        assert_eq!(app.occurrence_cursor, 0);
        assert!(
            app.pane_holding(ViewType::SourceViewer).is_some(),
            "source viewer opens so the jump is visible"
        );
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
        assert_eq!(
            app.layout.focus,
            app.pane_holding(ViewType::SourceViewer).unwrap(),
            "the viewer pane owns focus so the jump renders there"
        );
    }

    #[test]
    fn select_circuit_unknown_node_selects_without_moving_scroll() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        app.source_scroll = 7;
        app.select_circuit(NodeId::circuit("nope", 99));
        assert_eq!(app.selected_circuit(), Some(&NodeId::circuit("nope", 99)));
        assert_eq!(app.source_scroll, 7, "unknown node must not move scroll");
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        // An unknown node still opens the viewer pane.
    }

    #[test]
    fn clear_circuit_selection_keeps_scroll() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        let node = app.graph.as_ref().unwrap().nodes[0].id.clone();
        app.select_circuit(node);
        app.source_scroll = 99;
        app.clear_circuit_selection();
        assert!(app.selected_circuit.is_none());
        assert_eq!(app.source_scroll, 99, "deselection must not move scroll");
    }

    #[test]
    fn select_circuit_re_select_is_idempotent() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        let node = app.graph.as_ref().unwrap().nodes[0].id.clone();
        let section_index = app.graph.as_ref().unwrap().nodes[0].section_index;
        let header_line = app.patch.as_ref().unwrap().sections[section_index]
            .header_span
            .line;
        app.select_circuit(node.clone());
        let first_scroll = app.source_scroll;
        // Re-selecting the same node keeps selection, scroll, cursor, and the
        // open viewer pane put: no re-jump or state churn.
        app.select_circuit(node.clone());
        assert_eq!(app.selected_circuit(), Some(&node));
        assert_eq!(app.source_scroll, first_scroll);
        assert_eq!(app.source_scroll, header_line);
        assert_eq!(app.occurrence_cursor, 0);
        assert!(app.pane_holding(ViewType::SourceViewer).is_some());
        assert_eq!(app.viewer_focus(), ViewerFocus::Source);
    }

    #[test]
    fn circuit_hw_token_indices_covers_section_hardware() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        // A node whose section declares a hardware token in its values
        // (e.g. `button = B1.1`): selecting it must surface that component.
        let node = app
            .graph
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|n| {
                app.patch.as_ref().unwrap().sections[n.section_index]
                    .entries
                    .iter()
                    .any(|(_, v)| v.contains("B1.1"))
            })
            .expect("own_buttons has a button section with B1.1")
            .id
            .clone();
        app.select_circuit(node);
        let indices = app.circuit_hw_token_indices();
        let b11_idx = app
            .patch
            .as_ref()
            .unwrap()
            .hw_components
            .iter()
            .position(|c| c.id == "B1.1")
            .expect("B1.1 is a hardware component");
        assert!(
            indices.contains(&b11_idx),
            "section hardware includes B1.1 ({indices:?})"
        );
    }

    #[test]
    fn circuit_hw_token_indices_empty_without_selection() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        assert!(app.circuit_hw_token_indices().is_empty());
    }

    #[test]
    fn close_graph_keeps_circuit_selection() {
        // Design D4: selection is shared App state, so it survives surface
        // switches (including closing the graph view) instead of living in
        // the window.
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        let node = app.graph.as_ref().unwrap().nodes[0].id.clone();
        app.select_circuit(node.clone());
        app.close_graph();
        assert_eq!(app.selected_circuit(), Some(&node));
    }

    #[test]
    fn load_patch_resets_circuit_selection() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        let node = app.graph.as_ref().unwrap().nodes[0].id.clone();
        app.select_circuit(node);
        assert!(app.selected_circuit.is_some());
        let second = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        app.load_patch(second);
        assert!(
            app.selected_circuit.is_none(),
            "a new patch clears the stale circuit selection"
        );
    }

    #[test]
    fn jump_to_occurrence_saturates_and_is_noop_without_selection() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        app.load_patch(patch);
        // No selection -> no-op
        app.source_scroll = 5;
        app.jump_to_occurrence(1);
        assert_eq!(app.source_scroll, 5);
        assert_eq!(app.occurrence_cursor, 0);

        app.select_component(String::from("B1.1"));
        let occurrences = app.patch.as_ref().unwrap().occurrences_for("B1.1").to_vec();
        assert!(occurrences.len() >= 2);
        app.jump_to_occurrence(1);
        assert_eq!(app.occurrence_cursor, 1);
        assert_eq!(app.source_scroll, occurrences[1].line);
        // Saturate beyond bounds
        app.jump_to_occurrence(999);
        assert_eq!(app.occurrence_cursor, occurrences.len() - 1);
        assert_eq!(app.source_scroll, occurrences.last().unwrap().line);
        // Back to first via 0
        app.jump_to_occurrence(0);
        assert_eq!(app.occurrence_cursor, 0);
        assert_eq!(app.source_scroll, occurrences[0].line);
    }

    #[test]
    fn replacement_selection_rejumps_to_new_first_occurrence() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        let b11_first = patch.occurrences_for("B1.1").first().unwrap().line;
        let p11_first = patch.occurrences_for("P1.1").first().unwrap().line;
        app.load_patch(patch);
        app.select_component(String::from("B1.1"));
        assert_eq!(app.source_scroll, b11_first);
        app.select_component(String::from("P1.1"));
        assert_eq!(app.source_scroll, p11_first);
        assert_eq!(app.occurrence_cursor, 0);
    }

    #[test]
    fn load_patch_populates_patch_name() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        assert_eq!(app.patch.as_ref().unwrap().name, "own_buttons");
    }

    #[test]
    fn main_split_ratio_defaults_to_even_split() {
        let app = App::new();
        assert_eq!(app.layout.main_split_ratio, 0.5);
    }

    #[test]
    fn adjust_main_split_ratio_clamps_from_even_default() {
        let mut app = App::new();

        // +0.2 from 0.5 clamps at 0.7.
        app.adjust_main_split_ratio(0.2);
        assert_eq!(app.layout.main_split_ratio, 0.7);

        // -0.5 from 0.7 clamps at 0.3.
        app.adjust_main_split_ratio(-0.5);
        assert_eq!(app.layout.main_split_ratio, 0.3);

        // Within bounds adjusts in 0.1 steps (f32 deltas carry float error).
        app.adjust_main_split_ratio(0.1);
        assert!(
            (app.layout.main_split_ratio - 0.4).abs() < 1e-6,
            "layout ratio steps by 0.1"
        );

        // Bounds hold under further adjustment.
        app.adjust_main_split_ratio(-0.2);
        assert_eq!(app.layout.main_split_ratio, 0.3);
        app.adjust_main_split_ratio(10.0);
        assert_eq!(app.layout.main_split_ratio, 0.7);
    }

    #[test]
    fn adjust_small_split_ratio_clamps() {
        let mut app = App::new();
        assert_eq!(app.layout.small_split_ratio, 0.5);
        app.adjust_small_split_ratio(0.2);
        assert_eq!(app.layout.small_split_ratio, 0.7);
        app.adjust_small_split_ratio(-0.5);
        assert_eq!(app.layout.small_split_ratio, 0.3);
        app.adjust_small_split_ratio(0.5);
        assert_eq!(app.layout.small_split_ratio, 0.7);
    }

    #[test]
    fn processing_pause_toggles_status_message() {
        let mut app = App::new();
        app.toggle_processing_pause();
        assert!(app.processing_paused);
        assert_eq!(app.status_message, "Processing paused (p to resume)");
        app.toggle_processing_pause();
        assert!(!app.processing_paused);
        assert_eq!(app.status_message, "Processing enabled (p to pause)");
    }

    #[test]
    fn load_patch_resets_processing_pause() {
        let mut app = App::new();
        app.toggle_processing_pause();
        assert!(app.processing_paused);
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        assert!(!app.processing_paused, "pause reset on load");
    }

    #[test]
    fn load_patch_clears_modifier_latch() {
        // The latch names a token of the previous patch: loading a fresh patch
        // drops it, so no stale wash or all-cell dim survives onto the new patch.
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        let token = app
            .patch
            .as_ref()
            .and_then(|p| p.hw_components.first())
            .expect("fixture has hw components")
            .id
            .clone();
        assert!(app.toggle_modifier_latch(&token));
        assert!(app.latched_component.is_some());
        let next = Patch::from_ini_file(Path::new("fixtures/led_pairs.ini")).unwrap();
        app.load_patch(next);
        assert!(app.latched_component.is_none(), "latch cleared on load");
        assert!(
            app.modifier_influence.is_none(),
            "modifier influence cleared on load"
        );
    }

    #[test]
    fn latency_coloring_defaults_to_true() {
        let app = App::new();
        assert!(app.latency_coloring, "latency coloring on by default");
    }

    #[test]
    fn toggle_latency_coloring_flips_flag_and_status() {
        let mut app = App::new();
        app.toggle_latency_coloring();
        assert!(!app.latency_coloring);
        assert_eq!(app.status_message, "Latency coloring off (g c to toggle)");
        app.toggle_latency_coloring();
        assert!(app.latency_coloring);
        assert_eq!(app.status_message, "Latency coloring on (g c to toggle)");
    }

    #[test]
    fn latency_coloring_persists_across_patch_loads() {
        // A view preference like the band split ratio: the choice of how to
        // color the graph surface survives loading a different patch, unlike
        // transient processing state (`processing_paused`/`disabled_circuits`).
        let mut app = App::new();
        app.toggle_latency_coloring();
        assert!(!app.latency_coloring);
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        assert!(!app.latency_coloring, "view preference kept across loads");
    }

    #[test]
    fn pausing_clears_selection_driven_influence() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        app.load_patch(patch);
        app.select_component(String::from("B1.1"));
        assert!(app.influence.is_some());
        assert!(app.active_modifier_var.is_some());
        app.toggle_processing_pause();
        assert!(app.processing_paused);
        assert!(app.influence.is_none(), "influence cleared on pause");
        assert!(app.active_modifier_var.is_none());
    }

    #[test]
    fn recompute_influence_cleared_and_never_computed_while_paused() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        app.load_patch(patch);
        app.toggle_processing_pause();
        app.select_component(String::from("B1.1"));
        assert_eq!(app.selected_component.as_deref(), Some("B1.1"));
        assert!(
            app.influence.is_none(),
            "no influence computed while paused"
        );
        assert!(app.active_modifier_var.is_none());
    }

    #[test]
    fn new_app_has_empty_disabled_circuits() {
        let app = App::new();
        assert!(app.disabled_circuits.is_empty());
    }

    #[test]
    fn load_patch_clears_disabled_circuits() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        assert!(app.toggle_circuit_processing("arpeggio", 0));
        assert_eq!(app.disabled_circuits.len(), 1);

        let second = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        app.load_patch(second);
        assert!(
            app.disabled_circuits.is_empty(),
            "disabled set reset on load"
        );
    }

    #[test]
    fn tip_is_pinned_by_default_on_open() {
        let mut app = App::new();
        // Force-path anchor semantics: the seeded tip stays exactly at its
        // seed position. (The column path anchors it at the block center
        // instead, so this assertion runs the force solver.)
        app.layout_mode = crate::config::LayoutMode::Force;
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        let graph = app.graph.as_ref().unwrap();
        assert!(
            app.pinned.contains(&graph.nodes[0].id),
            "the first circuit in .ini order is the pinned tip"
        );
        // The tip is a fixed anchor: it stays exactly at its seed position.
        let seed = crate::layout::seed_positions(graph, None);
        assert_eq!(app.graph_positions[0], seed[0], "tip never drifts");
    }

    #[test]
    fn load_patch_clears_pinned() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        assert!(!app.pinned.is_empty(), "tip seeded by default");

        let second = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        app.load_patch(second);
        assert!(app.pinned.is_empty(), "pinned set reset on load");
    }

    #[test]
    fn toggle_pin_toggles_membership() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        let (id, tip_id) = {
            let graph = app.graph.as_ref().unwrap();
            let node = graph
                .nodes
                .iter()
                .find(|n| n.id != graph.nodes[0].id)
                .expect("graph has a non-tip node");
            (node.id.clone(), graph.nodes[0].id.clone())
        };
        assert!(!app.pinned.contains(&id), "non-tip node starts unpinned");
        assert!(app.toggle_pin(&id), "first toggle pins");
        assert!(app.pinned.contains(&id));
        assert!(!app.toggle_pin(&id), "second toggle unpins");
        assert!(!app.pinned.contains(&id));
        // Unpinning the tip empties the pin set; the next open re-seeds it.
        app.toggle_pin(&tip_id);
        assert!(app.pinned.is_empty(), "tip unpin empties the pin set");
    }

    #[test]
    fn pinned_indices_skip_ids_not_in_graph() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        app.load_patch(patch);
        app.open_graph();
        let ghost = NodeId::circuit("ghost", 99);
        app.pinned.insert(ghost.clone());
        let graph = app.graph.as_ref().unwrap();
        let pins = app.pinned_indices(graph);
        assert!(
            pins.iter().all(|&i| graph.nodes[i].id != ghost),
            "ghost id is skipped, never a panic"
        );
        assert!(
            pins.iter()
                .all(|&i| app.pinned.contains(&graph.nodes[i].id)),
            "pins map to real pinned nodes"
        );
    }

    #[test]
    fn disabled_circuit_cuts_influence_downstream_but_keeps_own_cells() {
        // B1.1 -> _CHAIN1 -> [copy](9) -> _CHAIN2 -> [switch](5) in
        // source_navigation.ini. Disabling the intermediate copy must leave it
        // (and its hardware cells) influenced while cutting the switch out.
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        app.load_patch(patch);
        app.select_component(String::from("B1.1"));

        let sub = app.influence.as_ref().unwrap();
        assert!(sub.influenced_nodes.contains(&NodeId::circuit("copy", 9)));
        assert!(sub.influenced_nodes.contains(&NodeId::circuit("switch", 5)));
        assert!(sub.influenced_edges.contains("_CHAIN1"));
        assert!(sub.influenced_edges.contains("_CHAIN2"));

        let now_disabled = app.toggle_circuit_processing("copy", 9);
        assert!(now_disabled, "toggle returns the new disabled state");
        assert!(app.disabled_circuits.contains(&NodeId::circuit("copy", 9)));

        let sub = app.influence.as_ref().unwrap();
        assert!(
            sub.influenced_nodes.contains(&NodeId::circuit("copy", 9)),
            "disabled circuit itself stays influenced"
        );
        assert!(
            !sub.influenced_nodes.contains(&NodeId::circuit("switch", 5)),
            "downstream circuit cut from influence"
        );
        assert!(sub.influenced_edges.contains("_CHAIN1"));
        assert!(
            !sub.influenced_edges.contains("_CHAIN2"),
            "produced cable of disabled circuit not propagated"
        );

        let now_disabled = app.toggle_circuit_processing("copy", 9);
        assert!(!now_disabled, "second toggle re-enables");
        assert!(app.disabled_circuits.is_empty());
        let sub = app.influence.as_ref().unwrap();
        assert!(sub.influenced_nodes.contains(&NodeId::circuit("switch", 5)));
        assert!(sub.influenced_edges.contains("_CHAIN2"));
    }

    // ── 2.2 overlay draft lifecycle (Enter/ Esc / 1..N layer cycle) ──

    #[test]
    fn commit_edit_trims_and_prunes_via_atomic_write() {
        use tempfile::TempDir;
        let dir = TempDir::new().unwrap();
        let patch_path = dir.path().join("patch.ini");
        std::fs::write(&patch_path, "[button]\nbutton = B1.1\n").unwrap();
        let patch = Patch::from_ini_str("[button]\nbutton = B1.1\n", "patch".to_string()).unwrap();
        let mut app = App::new();
        app.label_store = LabelStore::default();
        app.load_patch_at(&patch_path, patch);
        app.editing = Some(EditState::new_hw(
            "B1.1".to_string(),
            2,
            "  hello  ".to_string(),
        ));
        app.commit_edit_to_dir(dir.path()).unwrap();
        assert!(app.editing.is_none(), "overlay cleared on Enter");
        assert_eq!(
            app.label_store.hw_label(&patch_path, "B1.1", 2),
            Some("hello".to_string())
        );
        // Atomic write left no stray tmp file.
        assert!(!dir.path().join("labels.toml.tmp").exists());
        let body = std::fs::read_to_string(dir.path().join("labels.toml")).unwrap();
        assert!(
            body.contains("hello"),
            "persisted toml contains trimmed label"
        );
        // Reload round-trips.
        let reloaded = LabelStore::load_from(&dir.path().join("labels.toml"));
        assert_eq!(
            reloaded.hw_label(&patch_path, "B1.1", 2),
            Some("hello".to_string())
        );
    }

    #[test]
    fn commit_edit_empty_prunes_layer_and_token() {
        use tempfile::TempDir;
        let dir = TempDir::new().unwrap();
        let patch_path = dir.path().join("patch.ini");
        std::fs::write(&patch_path, "[button]\nbutton = B1.1\n").unwrap();
        let patch = Patch::from_ini_str("[button]\nbutton = B1.1\n", "patch".to_string()).unwrap();
        let mut app = App::new();
        app.label_store = LabelStore::default();
        app.load_patch_at(&patch_path, patch);
        // Seed two layers.
        app.editing = Some(EditState::new_hw("B1.1".to_string(), 1, "a".to_string()));
        app.commit_edit_to_dir(dir.path()).unwrap();
        app.editing = Some(EditState::new_hw("B1.1".to_string(), 2, "b".to_string()));
        app.commit_edit_to_dir(dir.path()).unwrap();
        // Empty draft on layer 2 prunes that layer; layer 1 stays.
        app.editing = Some(EditState::new_hw("B1.1".to_string(), 2, "   ".to_string()));
        app.commit_edit_to_dir(dir.path()).unwrap();
        assert_eq!(app.label_store.hw_label(&patch_path, "B1.1", 2), None);
        assert_eq!(
            app.label_store.hw_label(&patch_path, "B1.1", 1),
            Some("a".to_string())
        );
        // Empty draft on last layer prunes token entirely.
        app.editing = Some(EditState::new_hw("B1.1".to_string(), 1, String::new()));
        app.commit_edit_to_dir(dir.path()).unwrap();
        assert_eq!(app.label_store.hw_label(&patch_path, "B1.1", 1), None);
        assert!(app.label_store.patch_labels(&patch_path).is_none());
    }

    #[test]
    fn commit_edit_circuit_trim_and_empty_prune() {
        use tempfile::TempDir;
        let dir = TempDir::new().unwrap();
        let patch_path = dir.path().join("patch.ini");
        std::fs::write(&patch_path, "[motorfader]\nled = L1.1\n").unwrap();
        let patch = Patch::from_ini_str("[motorfader]\nled = L1.1\n", "patch".to_string()).unwrap();
        let mut app = App::new();
        app.label_store = LabelStore::default();
        app.load_patch_at(&patch_path, patch);
        app.editing = Some(EditState::new_circuit(
            NodeId::circuit("motorfader", 0),
            "  T1 Accu  ".to_string(),
        ));
        app.commit_edit_to_dir(dir.path()).unwrap();
        assert_eq!(
            app.label_store
                .circuit_label(&patch_path, &NodeId::circuit("motorfader", 0)),
            Some("T1 Accu".to_string())
        );
        app.editing = Some(EditState::new_circuit(
            NodeId::circuit("motorfader", 0),
            "   ".to_string(),
        ));
        app.commit_edit_to_dir(dir.path()).unwrap();
        assert_eq!(
            app.label_store
                .circuit_label(&patch_path, &NodeId::circuit("motorfader", 0)),
            None
        );
    }

    #[test]
    fn cancel_edit_clears_overlay_without_mutating_store() {
        let mut app = App::new();
        app.label_store = LabelStore::default();
        let dir = tempfile::TempDir::new().unwrap();
        let patch_path = dir.path().join("p.ini");
        std::fs::write(&patch_path, "[button]\nbutton = B1.1\n").unwrap();
        let patch = Patch::from_ini_str("[button]\nbutton = B1.1\n", "x".to_string()).unwrap();
        app.load_patch_at(&patch_path, patch);
        app.editing = Some(EditState::new_hw(
            "B1.1".to_string(),
            2,
            "draft".to_string(),
        ));
        app.cancel_edit();
        assert!(app.editing.is_none());
        assert_eq!(app.label_store.hw_label(&patch_path, "B1.1", 2), None);
    }

    #[test]
    fn layer_cycle_preserves_per_layer_drafts() {
        let mut app = App::new();
        app.label_store = LabelStore::default();
        let dir = tempfile::TempDir::new().unwrap();
        let patch_path = dir.path().join("p.ini");
        std::fs::write(&patch_path, "[button]\nbutton = B1.1\n").unwrap();
        let patch = Patch::from_ini_str("[button]\nbutton = B1.1\n", "x".to_string()).unwrap();
        app.load_patch_at(&patch_path, patch);
        // Start editing layer 2 with initial draft "hello2".
        app.editing = Some(EditState::new_hw(
            "B1.1".to_string(),
            2,
            "hello2".to_string(),
        ));
        // Cycle to layer 3: preserves layer 2 draft, layer 3 starts empty (no store).
        assert!(app.cycle_edit_layer(3));
        assert_eq!(app.editing.as_ref().unwrap().draft, "");
        assert_eq!(
            app.editing.as_ref().unwrap().layer_drafts.get(&2).cloned(),
            Some("hello2".to_string())
        );
        // Type in layer 3, cycle back to 2: layer 3 draft preserved, layer 2 restored.
        app.editing.as_mut().unwrap().draft = "hello3".to_string();
        assert!(app.cycle_edit_layer(2));
        assert_eq!(app.editing.as_ref().unwrap().draft, "hello2");
        assert_eq!(
            app.editing.as_ref().unwrap().layer_drafts.get(&3).cloned(),
            Some("hello3".to_string())
        );
        // Cycle to 3 again restores hello3.
        assert!(app.cycle_edit_layer(3));
        assert_eq!(app.editing.as_ref().unwrap().draft, "hello3");
    }

    #[test]
    fn layer_cycle_loads_persisted_store_when_no_preserved_draft() {
        let mut app = App::new();
        let dir = tempfile::TempDir::new().unwrap();
        let patch_path = dir.path().join("p.ini");
        std::fs::write(&patch_path, "[button]\nbutton = B1.1\n").unwrap();
        let patch = Patch::from_ini_str("[button]\nbutton = B1.1\n", "x".to_string()).unwrap();
        app.load_patch_at(&patch_path, patch);
        app.editing = Some(EditState::new_hw(
            "B1.1".to_string(),
            1,
            "ignored".to_string(),
        ));
        app.commit_edit_to_dir(dir.path()).unwrap();
        // Seed layer 2 in store.
        app.editing = Some(EditState::new_hw(
            "B1.1".to_string(),
            2,
            "stored2".to_string(),
        ));
        app.commit_edit_to_dir(dir.path()).unwrap();
        // New overlay on layer 1; cycling to 2 should load stored2 when no preserved draft.
        app.editing = Some(EditState::new_hw("B1.1".to_string(), 1, "cur1".to_string()));
        assert!(app.cycle_edit_layer(2));
        assert_eq!(app.editing.as_ref().unwrap().draft, "stored2");
    }

    #[test]
    fn layer_cycle_noop_for_circuit_and_when_not_editing() {
        let mut app = App::new();
        assert!(!app.cycle_edit_layer(2));
        app.editing = Some(EditState::new_circuit(
            NodeId::circuit("motorfader", 0),
            "x".to_string(),
        ));
        assert!(!app.cycle_edit_layer(2));
        // Same layer is also a no-op.
        app.editing = Some(EditState::new_hw("B1.1".to_string(), 2, "h".to_string()));
        assert!(!app.cycle_edit_layer(2));
    }

    #[test]
    fn commit_without_patch_path_clears_overlay_without_panic() {
        let mut app = App::new();
        app.label_store = LabelStore::default();
        // No load_patch_at -> current_patch_path is None.
        app.editing = Some(EditState::new_hw("B1.1".to_string(), 1, "hi".to_string()));
        let dir = tempfile::TempDir::new().unwrap();
        app.commit_edit_to_dir(dir.path()).unwrap();
        assert!(app.editing.is_none());
        assert!(app.label_store.patches.is_empty());
    }

    // ── label-management 5.1: LabelStore round-trip, canonicalization, circuit override ──

    #[test]
    fn label_store_encode_decode_node_id_round_trips() {
        assert_eq!(
            LabelStore::decode_node_id(&LabelStore::encode_node_id("motorfader", 12)),
            Some(("motorfader".to_string(), 12))
        );
        assert_eq!(
            LabelStore::decode_node_id(&LabelStore::encode_node_id("copy", 0)),
            Some(("copy".to_string(), 0))
        );
        // Malformed.
        assert_eq!(LabelStore::decode_node_id("no_colon"), None);
        assert_eq!(LabelStore::decode_node_id("motorfader:"), None);
        assert_eq!(LabelStore::decode_node_id("motorfader:abc"), None);
        // Circuit names may contain colon? rsplit_once splits last colon.
        assert_eq!(
            LabelStore::decode_node_id("my:circuit:3"),
            Some(("my:circuit".to_string(), 3))
        );
    }

    #[test]
    fn label_store_canonical_key_for_existing_vs_missing() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = dir.path().join("patch.ini");
        std::fs::write(&file, "[button]\nbutton = B1.1\n").unwrap();
        let key_existing = LabelStore::canonical_key(&file);
        // Existing file canonicalizes to absolute canonical path.
        assert!(key_existing.ends_with("patch.ini"));
        assert!(std::path::Path::new(&key_existing).is_absolute());

        // Missing file: still absolute via current_dir join, no panic.
        let missing = dir.path().join("missing.ini");
        let key_missing = LabelStore::canonical_key(&missing);
        assert!(key_missing.ends_with("missing.ini"));
        assert!(std::path::Path::new(&key_missing).is_absolute());

        // Relative path canonicalization branch.
        let rel = std::path::Path::new("relative/patch.ini");
        let key_rel = LabelStore::canonical_key(rel);
        assert!(std::path::Path::new(&key_rel).is_absolute());
    }

    #[test]
    fn label_store_round_trip_hw_and_circuit_atomic_and_pruned() {
        let dir = tempfile::TempDir::new().unwrap();
        let patch_path = dir.path().join("patch.ini");
        std::fs::write(&patch_path, "[button]\nbutton = B1.1\n").unwrap();
        let patch = Patch::from_ini_str("[button]\nbutton = B1.1\n", "patch".to_string()).unwrap();
        let mut app = App::new();
        app.label_store = LabelStore::default();
        app.load_patch_at(&patch_path, patch);

        // HW layer 1 and 2, plus circuit label.
        app.editing = Some(EditState::new_hw(
            "B3.17".to_string(),
            1,
            "  [RATC]  ".to_string(),
        ));
        app.commit_edit_to_dir(dir.path()).unwrap();
        app.editing = Some(EditState::new_hw(
            "B3.17".to_string(),
            2,
            "[RATC2]".to_string(),
        ));
        app.commit_edit_to_dir(dir.path()).unwrap();
        app.editing = Some(EditState::new_circuit(
            NodeId::circuit("motorfader", 12),
            " T1 Accu ".to_string(),
        ));
        app.commit_edit_to_dir(dir.path()).unwrap();

        // Trimmed.
        assert_eq!(
            app.label_store.hw_label(&patch_path, "B3.17", 1),
            Some("[RATC]".to_string())
        );
        assert_eq!(
            app.label_store.hw_label(&patch_path, "B3.17", 2),
            Some("[RATC2]".to_string())
        );
        assert_eq!(
            app.label_store
                .circuit_label(&patch_path, &NodeId::circuit("motorfader", 12)),
            Some("T1 Accu".to_string())
        );
        // Atomic: no stray tmp.
        assert!(!dir.path().join("labels.toml.tmp").exists());
        // Persisted file contains trimmed values.
        let body = std::fs::read_to_string(dir.path().join("labels.toml")).unwrap();
        assert!(body.contains("[RATC]"));
        assert!(body.contains("T1 Accu"));
        assert!(!body.contains("  [RATC]  "), "should be trimmed");

        // Round-trip reload.
        let reloaded = LabelStore::load_from(&dir.path().join("labels.toml"));
        assert_eq!(
            reloaded.hw_label(&patch_path, "B3.17", 1),
            Some("[RATC]".to_string())
        );
        assert_eq!(
            reloaded.circuit_label(&patch_path, &NodeId::circuit("motorfader", 12)),
            Some("T1 Accu".to_string())
        );

        // Empty/whitespace pruning: layer 2 whitespace removed, circuit whitespace pruned.
        let mut with_empty = reloaded.clone();
        with_empty
            .patches
            .get_mut(&LabelStore::canonical_key(&patch_path))
            .unwrap()
            .hw
            .get_mut("B3.17")
            .unwrap()
            .insert(2, "   ".to_string());
        with_empty
            .patches
            .get_mut(&LabelStore::canonical_key(&patch_path))
            .unwrap()
            .circuits
            .insert(
                LabelStore::encode_node_id("motorfader", 12),
                "   ".to_string(),
            );
        with_empty.save_to_dir(dir.path()).unwrap();
        let pruned = LabelStore::load_from(&dir.path().join("labels.toml"));
        assert_eq!(pruned.hw_label(&patch_path, "B3.17", 2), None);
        assert_eq!(
            pruned.hw_label(&patch_path, "B3.17", 1),
            Some("[RATC]".to_string())
        );
        // Circuit pruned -> absent.
        assert_eq!(
            pruned.circuit_label(&patch_path, &NodeId::circuit("motorfader", 12)),
            None
        );
    }

    #[test]
    fn label_store_two_patches_isolated() {
        let dir = tempfile::TempDir::new().unwrap();
        let a_path = dir.path().join("a.ini");
        let b_path = dir.path().join("b.ini");
        std::fs::write(&a_path, "[button]\nbutton = B1.1\n").unwrap();
        std::fs::write(&b_path, "[button]\nbutton = B1.1\n").unwrap();
        let patch_a = Patch::from_ini_str("[button]\nbutton = B1.1\n", "a".to_string()).unwrap();
        let patch_b = Patch::from_ini_str("[button]\nbutton = B1.1\n", "b".to_string()).unwrap();

        let mut app_a = App::new();
        app_a.label_store = LabelStore::default();
        app_a.load_patch_at(&a_path, patch_a);
        app_a.editing = Some(EditState::new_hw(
            "B1.1".to_string(),
            1,
            "A-label".to_string(),
        ));
        app_a.commit_edit_to_dir(dir.path()).unwrap();

        // Reload store for second patch.
        let mut app_b = App::new();
        app_b.label_store = LabelStore::load_from(&dir.path().join("labels.toml"));
        app_b.load_patch_at(&b_path, patch_b);
        // B untouched.
        assert_eq!(app_b.label_store.hw_label(&b_path, "B1.1", 1), None);
        assert_eq!(
            app_b.label_store.hw_label(&a_path, "B1.1", 1),
            Some("A-label".to_string())
        );
        // Editing B does not affect A.
        app_b.editing = Some(EditState::new_hw(
            "B1.1".to_string(),
            1,
            "B-label".to_string(),
        ));
        app_b.commit_edit_to_dir(dir.path()).unwrap();
        let reloaded = LabelStore::load_from(&dir.path().join("labels.toml"));
        assert_eq!(
            reloaded.hw_label(&a_path, "B1.1", 1),
            Some("A-label".to_string())
        );
        assert_eq!(
            reloaded.hw_label(&b_path, "B1.1", 1),
            Some("B-label".to_string())
        );
        // Verify via Patch::display_label that the isolation is respected.
        let empty_patch =
            Patch::from_ini_str("[button]\nbutton = B1.1\n", "t".to_string()).unwrap();
        let hw_a = reloaded
            .patch_labels(&a_path)
            .map_or_else(Default::default, |b| b.hw.clone());
        let hw_b = reloaded
            .patch_labels(&b_path)
            .map_or_else(Default::default, |b| b.hw.clone());
        assert_eq!(
            empty_patch.display_label("B1.1", 1, true, 4, &hw_a),
            "A-label"
        );
        assert_eq!(
            empty_patch.display_label("B1.1", 1, true, 4, &hw_b),
            "B-label"
        );
    }

    #[test]
    fn label_store_circuit_override_drives_display_via_app() {
        let dir = tempfile::TempDir::new().unwrap();
        let patch_path = dir.path().join("patch.ini");
        std::fs::write(&patch_path, "[motorfader]\nled = L1.1\n").unwrap();
        let patch = Patch::from_ini_str("[motorfader]\nled = L1.1\n", "patch".to_string()).unwrap();
        let node: NodeId = NodeId::circuit("motorfader", 0);
        let mut app = App::new();
        app.label_store = LabelStore::default();
        app.load_patch_at(&patch_path, patch.clone());

        // No circuit label yet -> display falls back to circuit name.
        let empty = app.current_circuit_store();
        assert_eq!(patch.circuit_display_label(&node, &empty), "motorfader");

        app.editing = Some(EditState::new_circuit(node.clone(), "T1 Accu".to_string()));
        app.commit_edit_to_dir(dir.path()).unwrap();
        let store = app.current_circuit_store();
        assert_eq!(patch.circuit_display_label(&node, &store), "T1 Accu");
        assert_eq!(
            patch.circuit_label(&node, &store),
            Some("T1 Accu".to_string())
        );

        // Source/header and graph node both use same store; instance matters.
        let other_node: NodeId = NodeId::circuit("motorfader", 1);
        assert_eq!(
            patch.circuit_display_label(&other_node, &store),
            "motorfader"
        );
    }

    /// label-guess-and-screen-scale 1.2: opening the graph fills the guess
    /// cache from the nearest explicit upstream label; with no graph built
    /// the cache stays empty (design decision 3: no graph, no guess).
    #[test]
    fn guessed_labels_fill_on_graph_open() {
        let dir = tempfile::TempDir::new().unwrap();
        let patch_path = dir.path().join("patch.ini");
        std::fs::write(&patch_path, "[p2b8]\n").unwrap();
        let patch = Patch::from_ini_str(
            "[p2b8]\n[pulser]\n    output = _CLK\n[envelope]\n    input = _CLK\n    button = B1.1\n",
            "patch".to_string(),
        )
        .unwrap();
        let mut app = App::new();
        app.label_store = LabelStore::default();
        app.load_patch_at(&patch_path, patch);
        // No graph built yet → no guess.
        assert!(app.guessed_labels.is_empty());
        // A stored upstream port label seeds the guess on open.
        let key = LabelStore::canonical_key(&patch_path);
        app.label_store
            .patches
            .entry(key)
            .or_default()
            .hw
            .entry("B1.1".to_string())
            .or_default()
            .insert(1, "[RATC]".to_string());
        app.open_graph();
        assert_eq!(
            app.guessed_labels
                .get(&NodeId::circuit("envelope", 0))
                .map(String::as_str),
            Some("[RATC]")
        );
    }

    /// label-guess-and-screen-scale 1.2: saving a label recomputes the cache
    /// — a new stored upstream label redirects the downstream guess, and the
    /// newly labeled circuit itself drops out of the map.
    #[test]
    fn guessed_labels_refresh_after_label_save() {
        let dir = tempfile::TempDir::new().unwrap();
        let patch_path = dir.path().join("patch.ini");
        std::fs::write(&patch_path, "[p2b8]\n").unwrap();
        let patch = Patch::from_ini_str(
            "[p2b8]\n[pulser]\n    output = _CLK\n[envelope]\n    input = _CLK\n    button = B1.1\n",
            "patch".to_string(),
        )
        .unwrap();
        let mut app = App::new();
        app.label_store = LabelStore::default();
        app.load_patch_at(&patch_path, patch);
        let key = LabelStore::canonical_key(&patch_path);
        app.label_store
            .patches
            .entry(key)
            .or_default()
            .hw
            .entry("B1.1".to_string())
            .or_default()
            .insert(1, "[RATC]".to_string());
        app.open_graph();
        assert_eq!(
            app.guessed_labels
                .get(&NodeId::circuit("envelope", 0))
                .map(String::as_str),
            Some("[RATC]")
        );
        // Label the mid-chain circuit: the downstream guess follows it.
        let pulser = NodeId::circuit("pulser", 0);
        app.editing = Some(EditState::new_circuit(pulser.clone(), "Mid".to_string()));
        app.commit_edit_to_dir(dir.path()).unwrap();
        assert_eq!(
            app.guessed_labels
                .get(&NodeId::circuit("envelope", 0))
                .map(String::as_str),
            Some("Mid")
        );
        assert!(!app.guessed_labels.contains_key(&pulser));
    }

    #[test]
    fn label_store_malformed_toml_falls_back_empty_warn_once() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("labels.toml");
        std::fs::write(&path, "not valid toml = [").unwrap();
        let loaded = LabelStore::load_from(&path);
        assert!(loaded.patches.is_empty());
        // Missing file also yields empty.
        let missing = dir.path().join("nope.toml");
        assert!(LabelStore::load_from(&missing).patches.is_empty());
    }

    #[test]
    fn label_store_current_stores_empty_without_patch_path() {
        let mut app = App::new();
        app.label_store = LabelStore::default();
        // No load_patch_at path set -> empty stores.
        assert!(app.current_hw_store().is_empty());
        assert!(app.current_circuit_store().is_empty());
        // Load patch without path also empty.
        let patch = Patch::from_ini_str("[button]\nbutton = B1.1\n", "t".to_string()).unwrap();
        app.load_patch(patch);
        assert!(app.current_hw_store().is_empty());
    }

    #[test]
    fn label_store_hw_and_circuit_helpers_trim_whitespace() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("p.ini");
        std::fs::write(&path, "[button]\nbutton = B1.1\n").unwrap();
        let mut store = LabelStore::default();
        store.patches.insert(
            LabelStore::canonical_key(&path),
            PatchLabels {
                hw: {
                    let mut m = HashMap::new();
                    let mut inner = std::collections::BTreeMap::new();
                    inner.insert(1, "   ".to_string());
                    inner.insert(2, "  kept  ".to_string());
                    m.insert("B1.1".to_string(), inner);
                    m
                },
                circuits: {
                    let mut m = HashMap::new();
                    m.insert(
                        LabelStore::encode_node_id("motorfader", 0),
                        "   ".to_string(),
                    );
                    m.insert(
                        LabelStore::encode_node_id("motorfader", 1),
                        "  T1  ".to_string(),
                    );
                    m
                },
            },
        );
        assert_eq!(store.hw_label(&path, "B1.1", 1), None);
        assert_eq!(store.hw_label(&path, "B1.1", 2), Some("kept".to_string()));
        assert_eq!(
            store.circuit_label(&path, &NodeId::circuit("motorfader", 0)),
            None
        );
        assert_eq!(
            store.circuit_label(&path, &NodeId::circuit("motorfader", 1)),
            Some("T1".to_string())
        );
    }

    #[test]
    fn effective_edit_layer_and_status_respect_clamp_and_disabled() {
        let mut app = App::new();
        app.label_store = LabelStore::default();
        // No editing -> None.
        assert_eq!(app.effective_edit_layer(true, 4), None);
        assert_eq!(app.editing_status_line(true, 4), None);
        assert_eq!(app.editing_hue_token(), None);

        // HW edit layer 6 with max 4 -> effective 4 when enabled, 1 when disabled.
        app.editing = Some(EditState::new_hw("B3.17".to_string(), 6, "x".to_string()));
        assert_eq!(app.effective_edit_layer(true, 4), Some(4));
        assert_eq!(app.effective_edit_layer(false, 4), Some(1));
        assert_eq!(app.effective_edit_layer(true, 20), Some(6)); // 20 clamped to 8, 6 within
        assert_eq!(app.effective_edit_layer(true, 0), Some(1)); // max 0 clamped to 1
                                                                // Circuit edit -> None.
        app.editing = Some(EditState::new_circuit(
            NodeId::circuit("motorfader", 12),
            "T1".to_string(),
        ));
        assert_eq!(app.effective_edit_layer(true, 4), None);
        assert_eq!(app.editing_hue_token(), Some("motorfader".to_string()));
        // HW hue token.
        app.editing = Some(EditState::new_hw("B3.17".to_string(), 2, "x".to_string()));
        assert_eq!(app.editing_hue_token(), Some("B3.17".to_string()));
        // Status line mentions Group with clamped value.
        let line = app.editing_status_line(true, 4).unwrap();
        assert!(line.contains("B3.17 / Group2"), "line: {line}");
        let clamped = {
            app.editing = Some(EditState::new_hw("B3.17".to_string(), 8, "x".to_string()));
            app.editing_status_line(true, 4).unwrap()
        };
        assert!(clamped.contains("Group4"), "clamped to max 4: {clamped}");
        let disabled = {
            app.editing = Some(EditState::new_hw("B3.17".to_string(), 3, "x".to_string()));
            app.editing_status_line(false, 4).unwrap()
        };
        assert!(disabled.contains("Group1"), "disabled forces 1: {disabled}");
    }

    #[test]
    fn refresh_picker_entries_labels_parent_and_sorts_dirs_first() {
        let mut app = App::new();
        app.favorites = crate::favorites::FavoritesStore::default();
        app.picker_dir = PathBuf::from("fixtures/picker_test");
        app.refresh_picker_entries();
        // Parent sentinel is the first entry, rendered as "..".
        assert!(is_picker_parent_entry(&app.picker_entries[0]));
        assert_eq!(app.picker_entries[0], PathBuf::from(".."));
        // Entries sort directories first, then .ini files, then other files.
        // Compare components through `Path`, not rendered strings, so the
        // assertion holds with native separators on every target.
        assert_eq!(
            app.picker_entries,
            vec![
                PathBuf::from(".."),
                PathBuf::from("fixtures/picker_test/subdir"),
                PathBuf::from("fixtures/picker_test/patch_a.ini"),
                PathBuf::from("fixtures/picker_test/readme.txt"),
            ]
        );
    }

    #[test]
    fn picker_entries_with_favourites_pins_dirs_and_inis_sorted() {
        use tempfile::TempDir;
        let tmp = TempDir::new().unwrap();
        let subdir = tmp.path().join("adir");
        std::fs::create_dir(&subdir).unwrap();
        let ini = tmp.path().join("z.ini");
        std::fs::write(&ini, "[p2b8]\n").unwrap();
        let txt = tmp.path().join("m.txt");
        std::fs::write(&txt, "x").unwrap();

        let mut app = App::new();
        app.favorites = crate::favorites::FavoritesStore::default();
        app.favorites.toggle(&subdir);
        app.favorites.toggle(&ini);
        app.favorites.toggle(&txt);

        // The .txt favourite stays excluded; dir and .ini are pinned, sorted.
        let favs = app.picker_entries_with_favourites();
        assert_eq!(favs.len(), 2);
        assert!(favs[0].ends_with("adir"));
        assert!(favs[1].ends_with("z.ini"));
    }

    #[test]
    fn picker_entry_label_prefixes_favourited_dir_with_slash() {
        use tempfile::TempDir;
        let tmp = TempDir::new().unwrap();
        let subdir = tmp.path().join("dirname");
        std::fs::create_dir(&subdir).unwrap();
        let ini = tmp.path().join("name.ini");
        std::fs::write(&ini, "[p2b8]\n").unwrap();

        let mut app = App::new();
        app.favorites = crate::favorites::FavoritesStore::default();
        app.favorites.toggle(&subdir);
        app.favorites.toggle(&ini);

        assert_eq!(app.picker_entry_label(&subdir), "★ dirname/");
        assert_eq!(app.picker_entry_label(&ini), "★ name.ini");
        // Parent sentinel is never favourited and keeps its plain label.
        assert_eq!(app.picker_entry_label(Path::new("..")), "..");
    }

    #[test]
    fn refresh_picker_entries_has_no_parent_entry_at_filesystem_root() {
        let mut app = App::new();
        app.picker_dir = filesystem_root();
        app.refresh_picker_entries();
        assert!(
            app.picker_entries
                .iter()
                .all(|p| !is_picker_parent_entry(p)),
            "no '..' entry at the filesystem root"
        );
    }

    #[test]
    fn picker_listing_offers_drive_roots_only_at_a_filesystem_root() {
        let drives = vec![PathBuf::from(r"D:\"), PathBuf::from(r"E:\")];
        let mut app = App::new();
        app.favorites = crate::favorites::FavoritesStore::default();

        // At a root the drive rows follow the (absent) `..` slot and precede
        // the read_dir listing.
        app.picker_dir = filesystem_root();
        app.refresh_picker_entries_with_drives(&drives);
        assert_eq!(&app.picker_entries[..drives.len()], &drives[..]);
        assert!(
            app.picker_entries
                .iter()
                .all(|p| !is_picker_parent_entry(p)),
            "no '..' at the filesystem root"
        );

        // The latching filter narrows only the read_dir listing, so the drive
        // rows stay visible while it is on.
        app.picker_filter_active = true;
        app.picker_filter = "qzxwv-no-such-name-9843".to_string();
        app.refresh_picker_entries_with_drives(&drives);
        assert_eq!(app.picker_entries, drives);
        app.reset_picker_filter();

        // A directory with a parent keeps the `..` row and no drive rows.
        app.picker_dir = PathBuf::from("fixtures/picker_test/subdir");
        app.refresh_picker_entries_with_drives(&drives);
        assert!(
            app.picker_entries.iter().all(|p| !drives.contains(p)),
            "drive rows only belong to a root: {:?}",
            app.picker_entries
        );
        assert!(app.picker_entries.iter().any(|p| is_picker_parent_entry(p)));
    }

    #[test]
    #[cfg(windows)]
    fn windows_drive_root_entries_are_labelled_and_selectable() {
        let drive = PathBuf::from(r"C:\");
        assert_eq!(picker_entry_display_name(&drive), r"C:\");
        assert!(is_entry_selectable(&drive));
    }

    #[test]
    fn is_entry_selectable_treats_parent_sentinel_dirs_and_inis_as_selectable() {
        assert!(is_entry_selectable(Path::new("..")));
        assert!(is_entry_selectable(Path::new(
            "fixtures/picker_test/subdir"
        )));
        assert!(is_entry_selectable(Path::new(
            "fixtures/picker_test/patch_a.ini"
        )));
        assert!(!is_entry_selectable(Path::new(
            "fixtures/picker_test/readme.txt"
        )));
    }

    #[test]
    fn load_patch_never_blocked_by_render_outlier() {
        // A patch whose render is degraded at every common terminal width
        // (own_buttons wants 228 cols) must still load: the render-outlier hint
        // is an advisory status-channel span, never a gating error.
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        assert!(
            app.load_patch(patch),
            "degraded render must not block load_patch"
        );
        assert!(app.patch.is_some());
    }

    #[test]
    fn open_view_routes_by_window_class() {
        let mut app = App::new();
        // Startup: module UI in the left big pane, source viewer in a small
        // pane (spec "Startup pane configuration").
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        assert_eq!(app.layout.small_top.view, Some(ViewType::SourceViewer));
        // Big-class view: replaces the module UI in the left big pane.
        app.open_view(ViewType::Graph);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Graph));
        assert_eq!(app.layout.focus, PaneId::BigLeft);
        assert!(app.pane_holding(ViewType::Graph).is_some());
        // Another big-class view replaces the graph in the same big pane.
        app.open_view(ViewType::Physical);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        assert!(app.pane_holding(ViewType::Graph).is_none());
        // The source viewer stays in its small pane, with focus still on the
        // module UI in the left big pane.
        assert_eq!(app.layout.small_top.view, Some(ViewType::SourceViewer));
        assert_eq!(app.layout.focus, PaneId::BigLeft);
    }

    #[test]
    fn open_view_reopen_focuses_without_duplicating() {
        let mut app = App::new();
        app.open_view(ViewType::Graph);
        app.open_view(ViewType::SourceViewer);
        app.open_view(ViewType::Graph);
        // Each view keeps its pane: one graph (big), one viewer (small).
        assert_eq!(app.layout.big_left.view, Some(ViewType::Graph));
        assert_eq!(app.layout.small_top.view, Some(ViewType::SourceViewer));
        assert_eq!(app.layout.focus, PaneId::BigLeft);
    }

    #[test]
    fn open_view_occupies_class_pane_replacing_its_view() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        assert!(app.load_patch(patch));
        app.open_view(ViewType::Graph);
        // Small view: the source viewer already fills SmallTop, so the
        // optimizer takes the second small pane.
        app.open_view(ViewType::Optimizer);
        assert_eq!(app.layout.small_bottom.view, Some(ViewType::Optimizer));
        assert!(app.pane_holding(ViewType::Optimizer).is_some());
        // Opening physical replaces the graph in the big pane (class routing,
        // no fourth-slot eviction).
        app.open_view(ViewType::Physical);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        assert!(app.pane_holding(ViewType::Graph).is_none());
        // Physical is the module UI, so the small panes keep their views.
        assert_eq!(app.layout.small_top.view, Some(ViewType::SourceViewer));
        assert_eq!(app.layout.small_bottom.view, Some(ViewType::Optimizer));
    }

    // Physical IS the module UI now - no separate Panels view

    #[test]
    fn close_focused_view_removes_the_view_from_its_pane() {
        let mut app = App::new();
        app.open_view(ViewType::Graph);
        app.open_view(ViewType::SourceViewer);
        app.close_focused_view();
        assert_eq!(app.layout.small_top.view, None);
        assert!(app.pane_holding(ViewType::SourceViewer).is_none());
        assert!(app.pane_holding(ViewType::Graph).is_some());
        assert_eq!(app.layout.focus, PaneId::SmallTop);
    }

    #[test]
    fn close_focused_view_on_module_ui_leaves_big_pane_empty() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        assert!(app.load_patch(patch));
        app.select_component(String::from("B1.1"));
        assert!(app.selected_component.is_some());
        // Startup focus is the left big pane (module UI); Esc closes it.
        assert_eq!(app.layout.focus, PaneId::BigLeft);
        app.close_focused_view();
        assert!(
            app.layout.big_left.view.is_none(),
            "Esc closes the module UI, leaving the pane empty"
        );
        assert_eq!(app.layout.small_top.view, Some(ViewType::SourceViewer));
        assert_eq!(app.layout.focus, PaneId::BigLeft);
    }

    #[test]
    fn cycle_focus_tabs_across_panes_and_back() {
        let mut app = App::new();
        // Graph opens in BigLeft and takes focus.
        app.open_view(ViewType::Graph);
        // Tree order: BigLeft (graph), SmallTop (viewer); SmallBottom is empty
        // and skipped. Focus cycles BigLeft <-> SmallTop.
        app.cycle_focus(true);
        assert_eq!(app.layout.focus, PaneId::SmallTop);
        app.cycle_focus(true);
        assert_eq!(app.layout.focus, PaneId::BigLeft);
        app.cycle_focus(false);
        assert_eq!(app.layout.focus, PaneId::SmallTop);
    }

    #[test]
    fn cycle_focus_with_a_single_filled_pane_stays_put() {
        let mut app = App::new();
        app.cycle_focus(true);
        app.cycle_focus(false);
        assert_eq!(app.layout.focus, PaneId::BigLeft);
    }

    #[test]
    fn cycle_focus_skips_empty_panes() {
        let mut app = App::new();
        app.open_view(ViewType::Graph); // BigLeft
        app.cycle_focus(true); // -> SmallTop (the startup viewer)
        app.close_focused_view(); // close the last small view
        assert!(
            !app.layout.has_small_view(),
            "the right half returns to a single big pane"
        );
        assert!(app.layout.big_right.view.is_none());
        // Only BigLeft (graph) is non-empty, so Tab stays put.
        app.cycle_focus(true);
        assert_eq!(app.layout.focus, PaneId::SmallTop);
        app.cycle_focus(false);
        assert_eq!(app.layout.focus, PaneId::SmallTop);
    }

    #[test]
    fn influence_subset_solved_compactly_with_internal_edges() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        assert!(app.load_patch(patch));
        app.select_component(String::from("B1.1"));
        app.open_graph();
        app.recompute_influence();
        let subset = app
            .influence_subset
            .as_ref()
            .expect("subset after graph open");
        assert!(!subset.nodes.is_empty());
        assert_eq!(subset.nodes.len(), subset.positions.len());
        assert!(
            subset
                .positions
                .iter()
                .all(|(x, y)| x.is_finite() && y.is_finite()),
            "subset solve must place every node"
        );
        let graph = app.graph.as_ref().unwrap();
        let member: HashSet<usize> = subset.nodes.iter().copied().collect();
        for &e in &subset.edges {
            let edge = &graph.edges[e];
            let s = edge.source_index(&graph.nodes).unwrap();
            let t = edge.sink_index(&graph.nodes).unwrap();
            assert!(member.contains(&s), "subset edge source outside subset");
            assert!(member.contains(&t), "subset edge sink outside subset");
        }
    }

    #[test]
    fn influence_subset_stays_none_without_graph() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        assert!(app.load_patch(patch));
        // Selection drives influence, but with no graph open the subset cannot
        // be solved (opening the graph solves it; this mirrors that gate).
        app.select_component(String::from("B1.1"));
        assert!(app.influence.is_some());
        assert!(app.influence_subset.is_none());
    }

    #[test]
    fn influence_subset_cleared_when_influence_cleared() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        assert!(app.load_patch(patch));
        app.select_component(String::from("B1.1"));
        app.open_graph();
        app.recompute_influence();
        assert!(app.influence_subset.is_some());
        app.toggle_processing_pause();
        assert!(app.influence.is_none());
        assert!(app.influence_subset.is_none());
    }

    #[test]
    fn rebuild_graph_recomputes_influence_subset() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/source_navigation.ini")).unwrap();
        assert!(app.load_patch(patch));
        app.select_component(String::from("B1.1"));
        app.open_graph();
        app.recompute_influence();
        assert!(app.influence_subset.is_some());
        app.rebuild_graph();
        let after = app
            .influence_subset
            .as_ref()
            .expect("subset survives rebuild");
        assert!(!after.nodes.is_empty());
        let graph = app.graph.as_ref().unwrap();
        assert!(
            after.nodes.iter().all(|&i| i < graph.nodes.len()),
            "subset indices must stay parallel to the fresh graph"
        );
        assert!(after.edges.iter().all(|&i| i < graph.edges.len()));
    }

    #[test]
    fn cycle_view_in_slot_rotates_the_big_carousel() {
        let mut app = App::new();
        // Graph opens in BigLeft and takes focus.
        app.open_view(ViewType::Graph);
        app.cycle_view_in_slot(true); // graph -> physical (module UI)
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        assert!(app.pane_holding(ViewType::Graph).is_none());
        app.cycle_view_in_slot(true); // physical -> graph
        assert_eq!(app.layout.big_left.view, Some(ViewType::Graph));
        assert!(app.pane_holding(ViewType::Graph).is_some());
        app.cycle_view_in_slot(false); // graph -> physical
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
    }

    #[test]
    fn cycle_view_in_slot_jumps_to_an_already_open_view() {
        let mut app = App::new();
        // Two big panes: module UI left, graph right, no small panes (the
        // startup viewer is dropped so the right half is one big pane).
        app.layout.big_right.view = Some(ViewType::Graph);
        app.layout.small_top.view = None;
        app.set_focus(PaneId::BigRight);
        assert_eq!(app.layout.focus, PaneId::BigRight);
        // Cycling the focused graph pane forward hits the module UI, which is
        // already open in BigLeft: focus jumps instead of duplicating.
        app.cycle_view_in_slot(true);
        assert_eq!(app.layout.focus, PaneId::BigLeft);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        assert_eq!(app.layout.big_right.view, Some(ViewType::Graph));
    }

    #[test]
    fn cycle_view_in_slot_is_noop_on_an_empty_pane() {
        let mut app = App::new();
        app.close_focused_view(); // close the module UI in BigLeft
        assert!(app.layout.big_left.view.is_none());
        app.cycle_view_in_slot(true);
        assert!(app.layout.big_left.view.is_none(), "empty pane stays empty");
    }

    #[test]
    fn first_small_view_open_repurposes_the_right_big_pane() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        assert!(app.load_patch(patch));
        // Two big panes: module UI left, graph right, no small panes.
        app.layout.big_right.view = Some(ViewType::Graph);
        app.layout.small_top.view = None;
        app.set_focus(PaneId::BigLeft);
        // Opening the optimizer (small class) closes the graph and splits the
        // right half (design D5).
        app.open_view(ViewType::Optimizer);
        assert!(
            app.layout.big_right.view.is_none(),
            "the big right view closes when the right half is repurposed"
        );
        assert!(app.layout.has_small_view());
        assert!(app.pane_holding(ViewType::Graph).is_none());
        let optimizer_pane = app.pane_holding(ViewType::Optimizer).unwrap();
        assert_eq!(app.layout.focus, optimizer_pane, "opened view takes focus");
    }

    #[test]
    fn closing_last_small_view_returns_right_half_to_one_big_pane() {
        let mut app = App::new();
        // Startup: the source viewer is the only small-class view.
        app.cycle_focus(true); // -> SmallTop
        app.close_focused_view();
        assert!(!app.layout.has_small_view());
        assert_eq!(app.layout.small_top.view, None);
        assert_eq!(app.layout.small_bottom.view, None);
        // The right half is now a single (empty) big pane.
        assert_eq!(app.layout.big_right.view, None);
        assert!(app.pane_holding(ViewType::SourceViewer).is_none());
    }

    #[test]
    fn pane_geometry_small_arrangement_splits_at_even_default() {
        let app = App::new(); // startup: small arrangement (viewer open)
        let band = Rect::new(0, 0, 100, 100);
        let rects = app.pane_geometry(band);
        assert_eq!(rects.len(), 3);
        assert_eq!(rects[0], (PaneId::BigLeft, Rect::new(0, 0, 50, 100)));
        assert_eq!(rects[1], (PaneId::SmallTop, Rect::new(50, 0, 50, 50)));
        assert_eq!(rects[2], (PaneId::SmallBottom, Rect::new(50, 50, 50, 50)));
    }

    #[test]
    fn pane_geometry_big_arrangement_has_two_equal_panes() {
        let mut app = App::new();
        app.layout.small_top.view = None;
        let band = Rect::new(0, 0, 100, 100);
        let rects = app.pane_geometry(band);
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0], (PaneId::BigLeft, Rect::new(0, 0, 50, 100)));
        assert_eq!(rects[1], (PaneId::BigRight, Rect::new(50, 0, 50, 100)));
    }

    #[test]
    fn pane_geometry_clamps_ratios_in_both_arrangements() {
        let mut app = App::new();
        app.layout.main_split_ratio = 0.3;
        app.layout.small_split_ratio = 0.3;
        let band = Rect::new(0, 0, 100, 100);
        let rects = app.pane_geometry(band);
        assert_eq!(rects[0], (PaneId::BigLeft, Rect::new(0, 0, 30, 100)));
        assert_eq!(rects[1], (PaneId::SmallTop, Rect::new(30, 0, 70, 30)));
        assert_eq!(rects[2], (PaneId::SmallBottom, Rect::new(30, 30, 70, 70)));
        // 0.7 boundary, big arrangement.
        app.layout.main_split_ratio = 0.7;
        app.layout.small_top.view = None;
        let rects = app.pane_geometry(band);
        assert_eq!(rects[0], (PaneId::BigLeft, Rect::new(0, 0, 70, 100)));
        assert_eq!(rects[1], (PaneId::BigRight, Rect::new(70, 0, 30, 100)));
        // Out-of-range ratios clamp to the limits.
        app.layout.main_split_ratio = 0.9;
        let rects = app.pane_geometry(band);
        assert_eq!(rects[1], (PaneId::BigRight, Rect::new(70, 0, 30, 100)));
        app.layout.main_split_ratio = 0.1;
        let rects = app.pane_geometry(band);
        assert_eq!(rects[0], (PaneId::BigLeft, Rect::new(0, 0, 30, 100)));
    }

    #[test]
    fn pane_geometry_maximize_fills_the_band() {
        let mut app = App::new();
        app.layout.maximized = Some(PaneId::SmallTop);
        let band = Rect::new(0, 0, 100, 100);
        let rects = app.pane_geometry(band);
        assert_eq!(rects, vec![(PaneId::SmallTop, band)]);
    }

    #[test]
    fn maximize_toggle_fills_and_restores() {
        let mut app = App::new();
        assert!(app.layout.maximized.is_none());
        app.maximize_toggle();
        assert_eq!(app.layout.maximized, Some(PaneId::BigLeft));
        app.maximize_toggle();
        assert!(app.layout.maximized.is_none());
    }

    #[test]
    fn maximize_clears_on_focus_change_and_esc() {
        let mut app = App::new();
        app.maximize_toggle();
        assert_eq!(app.layout.maximized, Some(PaneId::BigLeft));
        // Tab moves focus: the maximize clears (spec "Focus change restores
        // the arrangement").
        app.cycle_focus(true);
        assert!(app.layout.maximized.is_none());
        assert_eq!(app.layout.focus, PaneId::SmallTop);
        // Esc clears the maximize instead of closing the view.
        app.maximize_toggle();
        assert_eq!(app.layout.maximized, Some(PaneId::SmallTop));
        app.close_focused_view();
        assert!(app.layout.maximized.is_none());
        assert_eq!(
            app.layout.small_top.view,
            Some(ViewType::SourceViewer),
            "Esc clears the maximize first and does not close the view"
        );
    }

    #[test]
    fn swap_big_moves_views_between_big_panes() {
        let mut app = App::new();
        // Two big panes: module UI left, graph right, no small panes.
        app.layout.big_right.view = Some(ViewType::Graph);
        app.layout.small_top.view = None;
        app.set_focus(PaneId::BigLeft);
        app.swap_big();
        assert_eq!(app.layout.big_left.view, Some(ViewType::Graph));
        assert_eq!(app.layout.big_right.view, Some(ViewType::Physical));
        assert_eq!(app.layout.focus, PaneId::BigLeft, "focus preserved");
    }

    #[test]
    fn swap_big_is_noop_when_only_big_pane_focused() {
        let mut app = App::new();
        // Small arrangement: BigLeft is the only big pane and it is focused.
        assert_eq!(app.layout.focus, PaneId::BigLeft);
        let before = app.layout.clone();
        app.swap_big();
        assert_eq!(app.layout, before, "layout unchanged");
        assert!(app.status_message.contains("No swap applies"));
    }

    #[test]
    fn swap_big_promotes_a_small_view_to_the_big_pane() {
        let mut app = App::new();
        // A small pane holds the graph; the left big pane holds the module UI.
        app.layout.small_top.view = Some(ViewType::Graph);
        app.set_focus(PaneId::SmallTop);
        app.swap_big();
        assert_eq!(app.layout.big_left.view, Some(ViewType::Graph));
        assert_eq!(app.layout.small_top.view, Some(ViewType::Physical));
        assert_eq!(app.layout.focus, PaneId::SmallTop, "focus preserved");
    }

    #[test]
    fn swap_small_exchanges_the_two_small_panes() {
        let mut app = App::new();
        let patch = Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        assert!(app.load_patch(patch));
        app.open_view(ViewType::Optimizer); // -> SmallBottom, focused
        assert_eq!(app.layout.small_bottom.view, Some(ViewType::Optimizer));
        app.swap_small();
        assert_eq!(app.layout.small_top.view, Some(ViewType::Optimizer));
        assert_eq!(app.layout.small_bottom.view, Some(ViewType::SourceViewer));
        assert_eq!(
            app.layout.focus,
            PaneId::SmallBottom,
            "focus preserved on the pane the user was working in"
        );
    }

    #[test]
    fn swap_small_is_noop_without_small_panes() {
        let mut app = App::new();
        app.layout.small_top.view = None;
        app.swap_small();
        assert_eq!(app.layout.small_top.view, None);
        assert!(app.status_message.contains("No swap applies"));
    }

    #[test]
    fn swap_small_moves_a_view_into_the_empty_pane() {
        let mut app = App::new();
        // SmallBottom is empty; swapping moves the viewer across.
        assert!(app.layout.small_bottom.view.is_none());
        app.swap_small();
        assert_eq!(app.layout.small_top.view, None);
        assert_eq!(app.layout.small_bottom.view, Some(ViewType::SourceViewer));
    }

    // Physical IS the module UI - no mutual exclusion needed

    #[test]
    fn open_view_graph_applies_selection_influence() {
        let mut app = App::new();
        let patch =
            Patch::from_ini_file(Path::new("fixtures/modifier_switch_passthrough.ini")).unwrap();
        assert!(app.load_patch(patch));
        app.select_component(String::from("B1.1"));
        let influence = app.influence.clone().expect("selection derives influence");
        assert!(!influence.influenced_nodes.is_empty());
        assert!(app.graph.is_none());
        app.open_view(ViewType::Graph);
        let graph = app.graph.as_ref().unwrap();
        assert!(!graph.highlighted_nodes.is_empty());
        // Opening the graph re-derives the influence with the graph present,
        // so the element's own register entity joins the walk (droid_tui-8ia):
        // the pre-open nodes stay a subset and `_REG:B1.1` is highlighted.
        for node in &influence.influenced_nodes {
            assert!(
                graph.highlighted_nodes.contains(node),
                "influence node {node:?} survives the re-derive"
            );
        }
        assert!(graph.highlighted_edges.contains("_REG:B1.1"));
    }

    #[test]
    fn selecting_an_element_focuses_its_register_edge_and_endpoints_on_the_graph() {
        // droid_tui-8ia element focus: a module-UI element click maps to the
        // graph entity the element belongs to — its `_REG:<token>` edge plus
        // both endpoints (the controller/jack node and the circuit instance
        // reading/writing the register) — alongside the influence subtree.
        let mut app = App::new();
        let patch =
            Patch::from_ini_file(Path::new("fixtures/modifier_switch_passthrough.ini")).unwrap();
        assert!(app.load_patch(patch));
        app.open_view(ViewType::Graph);
        app.select_component(String::from("B1.1"));
        let graph = app.graph.as_ref().unwrap();
        let edge = graph
            .edges
            .iter()
            .find(|e| e.cable == "_REG:B1.1")
            .expect("the fixture wires B1.1 to a register edge");
        assert!(
            graph.highlighted_edges.contains("_REG:B1.1"),
            "the element's register edge is highlighted"
        );
        assert!(
            graph.highlighted_nodes.contains(&edge.source),
            "register edge source {:?} is highlighted",
            edge.source
        );
        assert!(
            graph.highlighted_nodes.contains(&edge.sink),
            "register edge sink {:?} is highlighted",
            edge.sink
        );
        assert!(app
            .influence
            .as_ref()
            .unwrap()
            .influenced_edges
            .contains("_REG:B1.1"));
    }

    #[test]
    fn center_graph_camera_on_nodes_pans_to_their_bounds_center() {
        // The element-focus centering helper frames the focused nodes' world
        // extents (droid_tui-8ia): pan moves so their bounds center lands on
        // the canvas center, zoom unchanged.
        let mut app = App::new();
        let patch =
            Patch::from_ini_file(Path::new("fixtures/modifier_switch_passthrough.ini")).unwrap();
        assert!(app.load_patch(patch));
        app.open_view(ViewType::Graph);
        app.graph_camera = Some(GraphCamera {
            zoom: 1.0,
            pan: (0.0, 0.0),
        });
        app.graph_canvas_px = Some((640.0, 300.0));
        let mut focus: HashSet<NodeId> = HashSet::new();
        let graph = app.graph.as_ref().unwrap();
        focus.insert(graph.nodes[0].id.clone());
        focus.insert(graph.nodes[1].id.clone());
        let sizes = crate::layout::node_world_sizes(graph);
        let (x0, y0) = app.graph_positions[0];
        let (w0, h0) = sizes[0];
        let (x1, y1) = app.graph_positions[1];
        let (w1, h1) = sizes[1];
        let cx = f32::midpoint(x0.min(x1), (x0 + w0).max(x1 + w1));
        let cy = f32::midpoint(y0.min(y1), (y0 + h0).max(y1 + h1));
        assert!(app.center_graph_camera_on_nodes(&focus));
        let cam = app.graph_camera.unwrap();
        assert!((cam.pan.0 - (cx * cam.zoom - 320.0)).abs() < 0.01);
        assert!((cam.pan.1 - (cy * cam.zoom - 150.0)).abs() < 0.01);
        // No camera/canvas -> silent no-op.
        app.graph_camera = None;
        assert!(!app.center_graph_camera_on_nodes(&focus));
    }

    // ---- change C 4.1: select-state menu state transitions ----

    /// A patch whose first `button` circuit selects on S1.1 with selectat 0,
    /// whose second selects on `_CABLE`, and whose third carries no select.
    /// Real circuits so `load_patch` validation stays clean (unknown circuits
    /// would gate the second load).
    fn select_fixture() -> Patch {
        let content = "\
[p2b8]\n\
[button]\n    select = S1.1\n    selectat = 0\n    button = B1.1\n\
[button]\n    select = _CABLE\n    button = B1.2\n\
[button]\n    button = B1.3\n";
        Patch::from_ini_str(content, String::from("select_fixture")).unwrap()
    }

    #[test]
    fn open_select_menu_populates_state_and_rebuilds() {
        let mut app = App::new();
        assert!(app.load_patch(select_fixture()));
        assert!(app.select_state.is_none());
        assert!(app.open_select_menu());
        let st = app.select_state.as_ref().expect("menu opened");
        assert_eq!(st.signals.len(), 2);
        // First candidate of each signal is assumed (0.0 for the register
        // selectat, the cable's default first candidate).
        assert_eq!(st.state.get("S1.1"), Some(&0.0));
        assert!(app.graph.is_some(), "menu open rebuilds the graph");
    }

    #[test]
    fn open_select_menu_without_patch_reports_status() {
        let mut app = App::new();
        assert!(!app.open_select_menu());
        assert!(app.select_state.is_none());
        assert!(
            app.status_message.contains("No patch"),
            "{}: status must explain the failure",
            app.status_message
        );
    }

    #[test]
    fn cycle_select_candidate_wraps_and_reclassifies() {
        let mut app = App::new();
        assert!(app.load_patch(select_fixture()));
        assert!(app.open_select_menu());
        assert_eq!(app.select_counts(), Some((4, 0, 0)));
        // Cycle S1.1 away from its selectat 0: the first button becomes
        // NotSelected.
        app.cycle_select_candidate(1);
        assert_eq!(
            app.select_state.as_ref().unwrap().state.get("S1.1"),
            Some(&1.0)
        );
        assert_eq!(app.select_counts(), Some((3, 1, 0)));
        // Cycle back wraps to 0.
        app.cycle_select_candidate(-1);
        assert_eq!(
            app.select_state.as_ref().unwrap().state.get("S1.1"),
            Some(&0.0)
        );
        assert_eq!(app.select_counts(), Some((4, 0, 0)));
    }

    #[test]
    fn close_select_menu_clears_state_and_restores_default_graph() {
        let mut app = App::new();
        assert!(app.load_patch(select_fixture()));
        assert!(app.open_select_menu());
        assert!(app.select_state.is_some());
        app.close_select_menu();
        assert!(app.select_state.is_none());
        // Default build (no assumed state) classifies nothing NotSelected.
        let graph = app.graph.as_ref().expect("graph rebuilt on close");
        assert!(graph.not_selected.is_empty());
    }

    #[test]
    fn load_patch_resets_select_state() {
        let mut app = App::new();
        assert!(app.load_patch(select_fixture()));
        assert!(app.open_select_menu());
        assert!(app.select_state.is_some());
        assert!(app.load_patch(select_fixture()));
        assert!(app.select_state.is_none(), "select state reset on load");
    }

    /// A patch whose only findings are Warning/Hint: `copy` is a real circuit
    /// and `bogus` is an unknown param (`Warning`), so the load is not gated
    /// yet still carries findings.
    fn warnings_only_fixture() -> Patch {
        let content = "[p2b8]\n[copy]\n    input = 0\n    bogus = 0\n";
        Patch::from_ini_str(content, String::from("warn_only")).unwrap()
    }

    /// A patch with zero findings: `copy` is real, both params are known, the
    /// essential `output` is present, and it writes a real output jack (no
    /// cable to leave unused).
    fn clean_fixture() -> Patch {
        let content = "[p2b8]\n[copy]\n    input = 0\n    output = O1\n";
        Patch::from_ini_str(content, String::from("clean_patch")).unwrap()
    }

    #[test]
    fn load_patch_warnings_only_reports_hint_and_keeps_modal_closed() {
        let mut app = App::new();
        assert!(app.load_patch(warnings_only_fixture()));
        assert!(app.patch.is_some(), "warnings do not gate the load");
        assert!(
            !app.validation_issues.is_empty(),
            "findings are stored for on-demand viewing"
        );
        assert!(
            !app.showing_validation,
            "the modal stays closed for Warning/Hint-only loads"
        );
        let count = app.validation_issues.len();
        assert_eq!(
            app.status_message,
            format!(
                "Loaded warn_only \u{2014} MASTER (default) \u{2014} {count} warnings/hints \u{2014} press 'e' to view"
            )
        );
    }

    #[test]
    fn load_patch_at_warnings_only_reports_hint_and_keeps_modal_closed() {
        use tempfile::TempDir;
        let dir = TempDir::new().unwrap();
        let patch_path = dir.path().join("warn_only.ini");
        std::fs::write(
            &patch_path,
            "[p2b8]\n[copy]\n    input = 0\n    bogus = 0\n",
        )
        .unwrap();
        let mut app = App::new();
        assert!(app.load_patch_at(&patch_path, warnings_only_fixture()));
        assert!(app.patch.is_some(), "warnings do not gate the load");
        assert!(
            !app.validation_issues.is_empty(),
            "findings are stored for on-demand viewing"
        );
        assert!(
            !app.showing_validation,
            "the modal stays closed for Warning/Hint-only loads"
        );
        let count = app.validation_issues.len();
        assert_eq!(
            app.status_message,
            format!(
                "Loaded warn_only \u{2014} MASTER (default) \u{2014} {count} warnings/hints \u{2014} press 'e' to view"
            )
        );
    }

    #[test]
    fn load_patch_clean_load_keeps_plain_status() {
        let mut app = App::new();
        assert!(app.load_patch(clean_fixture()));
        assert!(
            app.validation_issues.is_empty(),
            "the clean fixture has no findings: {:?}",
            app.validation_issues
        );
        assert!(!app.showing_validation);
        assert_eq!(
            app.status_message,
            "Loaded clean_patch \u{2014} MASTER (default)"
        );
    }

    /// Stage `content` as a temp `.ini`, parse it, and load it through
    /// `App::load_patch` — the same path a patch opened from disk takes (see
    /// `load_patch_draws_the_resolved_master_model`). The file name fixes the
    /// patch name the status quotes.
    fn load_status_app(content: &str, file_stem: &str) -> App {
        use tempfile::TempDir;
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(format!("{file_stem}.ini"));
        std::fs::write(&path, content).expect("stage the temp patch");
        let patch = Patch::from_ini_file(&path).expect("parse the temp patch");
        let mut app = App::new();
        assert!(app.load_patch(patch), "the fixture loads");
        app
    }

    #[test]
    fn load_status_names_declared_master18() {
        // A declared MASTER18 that reads `I1` as CV is the spec's warning-only
        // case: the model is declared, and the conflict does not gate the load.
        let app = load_status_app(
            "# LABELS: master=18\n[copy]\n    input = I1\n    output = O1\n",
            "declared18",
        );
        let plan = app.master_plan.as_ref().expect("a load stores the plan");
        assert_eq!(plan.source, crate::rack::MasterSource::Declared);
        let count = app.validation_issues.len();
        assert!(count > 0, "I1 as CV on a declared MASTER18 is reported");
        assert_eq!(
            app.status_message,
            format!(
                "Loaded declared18 \u{2014} MASTER18 (declared) \u{2014} {count} warnings/hints \u{2014} press 'e' to view"
            )
        );
    }

    #[test]
    fn load_status_names_inferred_master18() {
        // No declaration; `vcotuner` exists only on MASTER18, so exactly one
        // model hosts the patch and the status has to say it was inferred.
        let app = load_status_app("[p2b8]\n[vcotuner]\n", "inferred18");
        let plan = app.master_plan.as_ref().expect("a load stores the plan");
        assert_eq!(plan.source, crate::rack::MasterSource::Inferred);
        assert_eq!(plan.model, crate::patch::MasterModel::Master18);
        assert_eq!(
            app.status_message,
            "Loaded inferred18 \u{2014} MASTER18 (inferred)"
        );
    }

    #[test]
    fn load_status_names_default_master() {
        // No declaration and nothing to infer from: MASTER, the named default.
        let app = load_status_app(
            "[p2b8]\n[copy]\n    input = 0\n    output = O1\n",
            "defaultmaster",
        );
        let plan = app.master_plan.as_ref().expect("a load stores the plan");
        assert_eq!(plan.source, crate::rack::MasterSource::Default);
        assert_eq!(plan.model, crate::patch::MasterModel::Master);
        assert_eq!(
            app.status_message,
            "Loaded defaultmaster \u{2014} MASTER (default)"
        );
    }

    #[test]
    fn load_status_names_master_on_a_clean_declared_load() {
        // A clean load (no findings) carries the same segment in the same
        // position: `I1` as CV on a declared MASTER is no conflict at all.
        let app = load_status_app(
            "# LABELS: master=16\n[copy]\n    input = I1\n    output = O1\n",
            "declaredclean",
        );
        assert!(
            app.validation_issues.is_empty(),
            "the fixture has no findings: {:?}",
            app.validation_issues
        );
        assert_eq!(
            app.status_message,
            "Loaded declaredclean \u{2014} MASTER (declared)"
        );
    }

    #[test]
    fn select_status_text_reports_counts() {
        let mut app = App::new();
        assert!(app.load_patch(select_fixture()));
        assert!(app.open_select_menu());
        let text = app.select_status_text().unwrap();
        assert_eq!(text, "Select state: 4 selected / 0 unselected / 0 unknown");
        app.cycle_select_candidate(1);
        let text = app.select_status_text().unwrap();
        assert_eq!(text, "Select state: 3 selected / 1 unselected / 0 unknown");
    }

    // ── MIDI upload (change `midi-upload`, task 1.2) ──────────────────────

    fn upload_test_patch() -> Patch {
        Patch::from_ini_str("[button]\nbutton = B1.1\n", "upload".to_string()).unwrap()
    }

    fn upload_test_transport() -> UploadTransport {
        UploadTransport {
            amidi: true,
            sendmidi: true,
            droid_port: Some("X7 MIDI 1".to_string()),
            other_ports: Vec::new(),
        }
    }

    fn upload_amidi_only_transport() -> UploadTransport {
        UploadTransport {
            amidi: true,
            sendmidi: false,
            droid_port: Some("hw:2,0,0".to_string()),
            other_ports: Vec::new(),
        }
    }

    fn upload_blocked_transport() -> UploadTransport {
        UploadTransport {
            amidi: false,
            sendmidi: false,
            droid_port: None,
            other_ports: Vec::new(),
        }
    }

    #[test]
    fn parse_amidi_list_finds_droid_and_din_ports() {
        let out = "Dir Device    Name\nhw:2,0,0  X7 MIDI 1\nhw:3,0,0  USB Audio MIDI 1\n";
        let (droid, others) = super::parse_amidi_list(out);
        assert_eq!(droid.as_deref(), Some("hw:2,0,0"));
        assert_eq!(others, vec!["hw:3,0,0".to_string()]);
    }

    #[test]
    fn parse_amidi_list_matches_droid_case_insensitively() {
        let (droid, others) = super::parse_amidi_list("hw:1,0,0  Droid MIDI\n");
        assert_eq!(droid.as_deref(), Some("hw:1,0,0"));
        assert!(others.is_empty());
    }

    #[test]
    fn parse_amidi_list_empty_yields_no_ports() {
        let (droid, others) = super::parse_amidi_list("");
        assert_eq!(droid, None);
        assert!(others.is_empty());
    }

    #[test]
    fn probe_transport_gate_needs_tool_and_port() {
        assert!(upload_test_transport().can_send());
        // Tool but no ports listed: nothing to address.
        let no_port = super::probe_upload_transport(Some(""), None, true, false);
        assert!(!no_port.can_send());
        // Ports but no tool: nothing to send with.
        let no_tool =
            super::probe_upload_transport(Some("hw:2,0,0  X7 MIDI 1\n"), None, false, false);
        assert!(!no_tool.can_send());
        // sendmidi + a listed device is a path.
        let sendmidi = super::probe_upload_transport(None, Some("X7 MIDI 1\n"), false, true);
        assert!(sendmidi.can_send());
    }

    #[test]
    fn parse_sendmidi_list_finds_device_lines_blanks_and_duplicates() {
        let out = "  IAC Driver Bus 1  \n\nX7 MIDI 1\nX7 MIDI 1\n\nUSB Audio MIDI 1\n";
        let (droid, others) = super::parse_sendmidi_list(out);
        assert_eq!(droid.as_deref(), Some("X7 MIDI 1"));
        assert_eq!(
            others,
            vec![
                "IAC Driver Bus 1".to_string(),
                "USB Audio MIDI 1".to_string()
            ]
        );
    }

    #[test]
    fn parse_sendmidi_list_matches_droid_case_insensitively_and_first_wins() {
        let (droid, others) =
            super::parse_sendmidi_list("IAC Driver Bus 1\nDROID MIDI\nDroid MIDI 2\n");
        assert_eq!(droid.as_deref(), Some("DROID MIDI"));
        assert_eq!(
            others,
            vec!["IAC Driver Bus 1".to_string(), "Droid MIDI 2".to_string()]
        );
    }

    #[test]
    fn parse_sendmidi_list_without_droid_match_keeps_all_devices() {
        let (droid, others) = super::parse_sendmidi_list("IAC Driver Bus 1\nUSB Audio MIDI 1\n");
        assert_eq!(droid, None);
        assert_eq!(
            others,
            vec![
                "IAC Driver Bus 1".to_string(),
                "USB Audio MIDI 1".to_string()
            ]
        );
    }

    #[test]
    fn parse_sendmidi_list_empty_yields_no_devices() {
        let (droid, others) = super::parse_sendmidi_list("\n  \n");
        assert_eq!(droid, None);
        assert!(others.is_empty());
    }

    #[test]
    fn probe_transport_prefers_sendmidi_list_when_both_tools_exist() {
        let transport = super::probe_upload_transport(
            Some("hw:2,0,0  X7 MIDI 1\n"),
            Some("X7 MIDI 1\n"),
            true,
            true,
        );
        assert_eq!(transport.droid_port.as_deref(), Some("X7 MIDI 1"));
        assert!(transport.other_ports.is_empty());
        assert_eq!(
            transport.transport_line(),
            "DROID MIDI device X7 MIDI 1 via sendmidi"
        );
        let (program, args) = transport.send_command("X7 MIDI 1");
        assert_eq!(program, "sendmidi");
        assert_eq!(args, vec!["dev", "X7 MIDI 1", "syf"]);
    }

    #[test]
    fn probe_transport_falls_back_to_amidi_list_for_amidi_only_machine() {
        let transport =
            super::probe_upload_transport(Some("hw:2,0,0  X7 MIDI 1\n"), None, true, false);
        assert_eq!(transport.droid_port.as_deref(), Some("hw:2,0,0"));
        assert!(transport.other_ports.is_empty());
        assert!(transport.can_send());
        assert_eq!(transport.transport_line(), "USB-MIDI hw:2,0,0 via amidi");
        let (program, args) = transport.send_command("hw:2,0,0");
        assert_eq!(program, "amidi");
        assert_eq!(args, vec!["-p", "hw:2,0,0", "-s"]);
    }

    #[test]
    fn probe_transport_uses_sendmidi_list_without_amidi() {
        let transport =
            super::probe_upload_transport(None, Some("IAC Driver Bus 1\nX7 MIDI 1\n"), false, true);
        assert_eq!(transport.droid_port.as_deref(), Some("X7 MIDI 1"));
        assert_eq!(transport.other_ports, vec!["IAC Driver Bus 1".to_string()]);
        assert!(transport.can_send());
        assert_eq!(
            transport.transport_line(),
            "DROID MIDI device X7 MIDI 1 via sendmidi"
        );
    }

    #[test]
    fn send_command_follows_the_tool_that_listed_the_ports() {
        // Both tools installed, sendmidi listed the device: `sendmidi dev
        // <name> syf` wins over the amidi fallback.
        let both = super::probe_upload_transport(None, Some("X7 MIDI 1\n"), true, true);
        let (program, args) = both.send_command("X7 MIDI 1");
        assert_eq!(program, "sendmidi");
        assert_eq!(args, vec!["dev", "X7 MIDI 1", "syf"]);

        // amidi-only: the ALSA token goes to `amidi -p <port> -s`.
        let amidi_only =
            super::probe_upload_transport(Some("hw:3,0,0  USB Audio MIDI 1\n"), None, true, false);
        let (program, args) = amidi_only.send_command("hw:3,0,0");
        assert_eq!(program, "amidi");
        assert_eq!(args, vec!["-p", "hw:3,0,0", "-s"]);

        // sendmidi-only: a device name in `dev <name> syf` form.
        let device = super::probe_upload_transport(None, Some("X7 MIDI 1\n"), false, true);
        let (program, args) = device.send_command("X7 MIDI 1");
        assert_eq!(program, "sendmidi");
        assert_eq!(args, vec!["dev", "X7 MIDI 1", "syf"]);
    }

    #[test]
    fn a_favourited_drive_is_not_listed_twice() {
        let drives = vec![PathBuf::from(r"D:\"), PathBuf::from(r"E:\")];
        let favourited = PathBuf::from(r"D:\");
        let fav_keys: HashSet<String> =
            [crate::favorites::FavoritesStore::canonical_key(&favourited)]
                .into_iter()
                .collect();
        let kept = super::unpinned_drives(&drives, &fav_keys, &HashSet::new());
        assert_eq!(kept, vec![PathBuf::from(r"E:\")]);
    }

    #[test]
    fn probe_transport_without_tools_yields_nothing() {
        let transport = super::probe_upload_transport(None, None, false, false);
        assert_eq!(transport.droid_port, None);
        assert!(transport.other_ports.is_empty());
        assert!(!transport.can_send());
        let reasons = transport.missing_reasons();
        assert_eq!(reasons.len(), 2);
        assert!(reasons[0].contains("need `amidi` or `sendmidi`"));
        assert!(
            reasons[1].contains("no MIDI tool to list ports"),
            "a machine with no tool must not be told an amidi list is empty: {reasons:?}"
        );
    }

    #[test]
    fn probe_transport_sendmidi_only_missing_reason_names_sendmidi_list() {
        let transport = super::probe_upload_transport(None, Some(""), false, true);
        let reasons = transport.missing_reasons();
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("`sendmidi list`"));
    }

    #[test]
    fn probe_transport_both_tools_missing_reason_names_sendmidi_list() {
        let transport = super::probe_upload_transport(None, Some(""), true, true);
        let reasons = transport.missing_reasons();
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("`sendmidi list`"));
    }

    #[test]
    fn probe_transport_amidi_only_missing_reason_names_amidi_list() {
        let transport = super::probe_upload_transport(Some(""), None, true, false);
        let reasons = transport.missing_reasons();
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("`amidi -l`"));
    }

    #[cfg(windows)]
    #[test]
    fn command_present_resolves_windows_executable_extensions() {
        use std::path::PathBuf;

        let dir = tempfile::TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("sendmidi.exe"), b"").expect("fixture exe");

        let old_path = std::env::var_os("PATH");
        let mut paths = vec![PathBuf::from(dir.path())];
        if let Some(old) = old_path.as_ref() {
            paths.extend(std::env::split_paths(old));
        }
        let joined = std::env::join_paths(paths).expect("join PATH");
        std::env::set_var("PATH", joined);

        let found = super::command_present("sendmidi");
        let missing = super::command_present("droid-tui-absent-tool");

        match old_path {
            Some(old) => std::env::set_var("PATH", old),
            None => std::env::remove_var("PATH"),
        }
        assert!(found, "sendmidi.exe on PATH must count as present");
        assert!(!missing);
    }

    #[test]
    fn probe_transport_missing_reasons_name_what_is_absent() {
        let reasons = upload_blocked_transport().missing_reasons();
        assert_eq!(reasons.len(), 2);
        assert!(reasons[0].contains("amidi"));
        assert!(reasons[1].contains("no MIDI tool to list ports"));
        assert!(upload_test_transport().missing_reasons().is_empty());
    }

    #[test]
    fn probe_transport_line_describes_usb_and_din() {
        assert_eq!(
            upload_test_transport().transport_line(),
            "DROID MIDI device X7 MIDI 1 via sendmidi"
        );
        assert_eq!(
            upload_amidi_only_transport().transport_line(),
            "USB-MIDI hw:2,0,0 via amidi"
        );
        let din =
            super::probe_upload_transport(Some("hw:3,0,0  USB Audio MIDI 1\n"), None, true, false);
        assert_eq!(din.transport_line(), "DIN MIDI hw:3,0,0 via amidi");
        let sendmidi_din =
            super::probe_upload_transport(None, Some("USB Audio MIDI 1\n"), false, true);
        assert_eq!(
            sendmidi_din.transport_line(),
            "MIDI device USB Audio MIDI 1 via sendmidi"
        );
        assert_eq!(
            upload_blocked_transport().transport_line(),
            "no transport detected"
        );
    }

    #[test]
    fn spinner_char_cycles_four_frames() {
        use std::time::Duration;
        assert_eq!(super::spinner_char(Duration::from_millis(0)), '|');
        assert_eq!(super::spinner_char(Duration::from_millis(199)), '|');
        assert_eq!(super::spinner_char(Duration::from_millis(200)), '/');
        assert_eq!(super::spinner_char(Duration::from_millis(400)), '-');
        assert_eq!(super::spinner_char(Duration::from_millis(600)), '\\');
        assert_eq!(super::spinner_char(Duration::from_millis(800)), '|');
    }

    #[test]
    fn upload_payload_frames_the_in_memory_patch() {
        let mut app = App::new();
        assert_eq!(app.upload_payload(), None);
        app.patch = Some(upload_test_patch());
        let payload = app.upload_payload().expect("patch renders");
        assert_eq!(&payload[..5], &crate::sysex::SYSEX_HEADER);
        assert_eq!(payload[payload.len() - 1], crate::sysex::SYSEX_FOOTER);
        let body = &payload[5..payload.len() - 1];
        assert!(crate::sysex::is_seven_bit_clean(body));
    }

    #[test]
    fn open_upload_modal_with_blocked_transport_keeps_modal_but_no_path() {
        let mut app = App::new();
        app.patch = Some(upload_test_patch());
        assert!(app.open_upload_modal_with(128, upload_blocked_transport()));
        let confirm = app.upload_modal.as_ref().expect("modal opens");
        assert_eq!(confirm.byte_count, 128);
        assert!(!confirm.transport.can_send());
        assert!(app.status_message.contains("Upload blocked"));
    }

    #[test]
    fn open_upload_modal_with_good_transport_reports_bytes_and_route() {
        let mut app = App::new();
        app.patch = Some(upload_test_patch());
        assert!(app.open_upload_modal_with(128, upload_test_transport()));
        assert!(app.status_message.contains("128 bytes"));
        assert!(app.status_message.contains("X7 MIDI 1"));
        assert!(app.status_message.contains("via sendmidi"));
    }

    #[test]
    fn open_upload_modal_with_amidi_only_transport_reports_route() {
        let mut app = App::new();
        app.patch = Some(upload_test_patch());
        assert!(app.open_upload_modal_with(128, upload_amidi_only_transport()));
        assert!(app.status_message.contains("128 bytes"));
        assert!(app.status_message.contains("hw:2,0,0"));
        assert!(app.status_message.contains("via amidi"));
    }

    #[test]
    fn start_upload_send_blocked_leaves_modal_open() {
        let mut app = App::new();
        app.patch = Some(upload_test_patch());
        assert!(app.open_upload_modal_with(128, upload_blocked_transport()));
        let err = app.start_upload_send().expect_err("no path");
        assert!(err.contains("amidi"));
        assert!(app.upload_modal.is_some());
        assert!(app.upload_send.is_none());
    }

    #[test]
    fn spawn_and_poll_round_trip_verdict() {
        let mut app = App::new();
        app.patch = Some(upload_test_patch());
        let payload = app.upload_payload().unwrap();
        let n = payload.len();
        app.spawn_upload("true", &[], &payload, "hw:2,0,0")
            .expect("spawn true");
        assert!(app.upload_modal.is_none());
        assert!(app.status_message.contains("Uploading"));
        // `true` exits immediately; poll until the verdict lands.
        let mut landed = false;
        for _ in 0..1000 {
            if app.poll_upload() {
                landed = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(landed, "verdict must land");
        assert!(app.upload_send.is_none());
        assert_eq!(
            app.status_message,
            format!("Sent in-memory patch, {n} bytes via hw:2,0,0 (true)")
        );
        // Polling again is a silent no-op.
        assert!(!app.poll_upload());
    }

    #[test]
    fn spawn_failure_reports_and_stages_nothing() {
        let mut app = App::new();
        app.patch = Some(upload_test_patch());
        let payload = app.upload_payload().unwrap();
        let err = app
            .spawn_upload("droid-tui-no-such-tool", &[], &payload, "hw:2,0,0")
            .expect_err("missing tool");
        assert!(err.contains("droid-tui-no-such-tool"));
        assert!(app.upload_send.is_none());
    }

    #[test]
    fn failing_child_lands_failure_verdict() {
        let mut app = App::new();
        app.patch = Some(upload_test_patch());
        let payload = app.upload_payload().unwrap();
        app.spawn_upload("false", &[], &payload, "hw:2,0,0")
            .expect("spawn false");
        let mut landed = false;
        for _ in 0..1000 {
            if app.poll_upload() {
                landed = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(landed, "verdict must land");
        assert!(app.status_message.contains("Upload failed"));
        assert!(app.status_message.contains("false"));
    }

    #[test]
    fn abort_upload_send_kills_and_clears() {
        let mut app = App::new();
        app.patch = Some(upload_test_patch());
        let payload = app.upload_payload().unwrap();
        app.spawn_upload("sleep", &["30".to_string()], &payload, "hw:2,0,0")
            .expect("spawn sleep");
        assert!(app.upload_send.is_some());
        app.abort_upload_send();
        assert!(app.upload_send.is_none());
        assert_eq!(app.status_message, "Upload aborted");
        assert!(!app.poll_upload());
        // Aborting when idle is a silent no-op.
        app.abort_upload_send();
        assert_eq!(app.status_message, "Upload aborted");
    }

    #[test]
    fn picker_filter_matches_case_rules() {
        use super::picker_filter_matches;
        // Lowercase filter characters match both cases.
        assert!(picker_filter_matches("abba", "ABBA.ini"));
        assert!(picker_filter_matches("abba", "abba.ini"));
        // Uppercase filter characters match only their uppercase version.
        assert!(picker_filter_matches("ABBA", "ABBA.ini"));
        assert!(!picker_filter_matches("ABBA", "abba.ini"));
        // Mixed case matches the exact mixed-case sequence only.
        assert!(picker_filter_matches("aB", "aB_c.ini"));
        assert!(!picker_filter_matches("aB", "ab_c.ini"));
        assert!(!picker_filter_matches("aB", "Ab_c.ini"));
        // Substring semantics over the leaf name.
        assert!(picker_filter_matches("bb", "ABBA.ini"));
        assert!(!picker_filter_matches("xyz", "patch_a.ini"));
        // Non-letter characters match themselves; empty filter matches all.
        assert!(picker_filter_matches("-a_", "sub-a_.ini"));
        assert!(picker_filter_matches("", "anything.ini"));
    }

    // ---- module-ui-labels 1.1 (red): fit computation and live overflow ----

    #[test]
    fn module_ui_fit_zoom_matches_the_design_table() {
        // Design D3's measuring pane; the fit math is `physical::fit_zoom`.
        let (w, h) = (640.0_f32, 520.0_f32);
        // master + S10 + P10 (92.94 mm) → 107 %, height-bound.
        assert_eq!(
            (crate::physical::fit_zoom(92.94, 128.5, w, h) * 100.0).round() as u32,
            107
        );
        // A 400 mm rack → 42 %, width-bound.
        assert_eq!(
            (crate::physical::fit_zoom(400.0, 128.5, w, h) * 100.0).round() as u32,
            42
        );
        // Any 2-row 3 HE rack (257 mm tall) → 54 %, height-bound.
        assert_eq!(
            (crate::physical::fit_zoom(173.0, 257.0, w, h) * 100.0).round() as u32,
            54
        );
    }

    #[test]
    fn physical_overflow_judges_the_live_rack_at_the_current_zoom() {
        let mut app = App::new();
        // master + S10 + P10: the default single-row case, 3 HE tall.
        app.patch = Some(Patch::from_ini_str("[s10]\n[p10]\n", String::from("fit-rack")).unwrap());
        let pane = Rect::new(0, 0, 640, 520);
        // The rack's true extent (~365 × ~486 pt) fits the pane at 100 %.
        app.physical_zoom = 1.0;
        assert_eq!(
            app.physical_overflow(pane),
            (false, false),
            "a rack that fits reports no overflow"
        );
        // The same rack at the 4x ceiling is ~1460 × ~1943 pt: both axes overflow.
        app.physical_zoom = 4.0;
        assert_eq!(
            app.physical_overflow(pane),
            (true, true),
            "the rack extent at the current zoom must drive overflow"
        );
    }

    #[test]
    fn seed_physical_view_ignores_a_legacy_zoom_once() {
        // D13: a marker-less (old-baseline) zoom must not seed the app; the
        // view opens fitted. A marked value is honoured.
        let mut app = App::new();
        let legacy = crate::config::Physical {
            zoom: 2.0,
            zoom_baseline: None,
            show_skeleton: true,
            offset_x: 3.0,
            offset_y: -4.0,
            ..crate::config::Physical::default()
        };
        app.seed_physical_view(&legacy);
        assert_eq!(app.physical_zoom, 1.0, "legacy zoom is ignored once");
        assert_eq!(app.scale_factor, 1.0);
        assert!(app.physical_show_skeleton);
        assert_eq!(app.physical_offset, (3.0, -4.0));

        let current = crate::config::Physical {
            zoom: 2.0,
            zoom_baseline: Some(crate::config::PHYSICAL_ZOOM_BASELINE),
            ..crate::config::Physical::default()
        };
        app.seed_physical_view(&current);
        assert_eq!(app.physical_zoom, 2.0, "a current baseline is honoured");
        assert_eq!(app.scale_factor, 2.0);
    }

    #[test]
    fn physical_fit_runs_on_the_pane_and_reports_the_fit_segment() {
        let mut app = App::new();
        app.patch = Some(Patch::from_ini_str("[s10]\n[p10]\n", String::from("fit-rack")).unwrap());
        app.note_physical_pane_rect(Rect::new(0, 0, 640, 520));
        app.apply_physical_fit_triggers();
        let fitted = app.physical_zoom;
        assert!(
            (fitted - crate::physical::fit_zoom(92.94, 128.5, 640.0, 520.0) as f32).abs() < 1e-2,
            "the fit uses the rack's real extent: {fitted}"
        );
        assert_eq!(app.physical_fit_zoom, Some(fitted));
        let hint = app.physical_status_hint().expect("patch loaded");
        assert!(
            hint.contains(" fit(labels)"),
            "fitting-zoom segment: {hint}"
        );

        // A resize refits while no manual navigation has latched the view.
        app.note_physical_pane_rect(Rect::new(0, 0, 320, 260));
        app.apply_physical_fit_triggers();
        assert!(app.physical_zoom < fitted, "a smaller pane fits smaller");
    }

    #[test]
    fn physical_fit_latch_suppresses_the_resize_trigger() {
        let mut app = App::new();
        app.patch = Some(Patch::from_ini_str("[s10]\n[p10]\n", String::from("fit-rack")).unwrap());
        app.note_physical_pane_rect(Rect::new(0, 0, 640, 520));
        app.apply_physical_fit_triggers();
        assert!(app.physical_fit_zoom.is_some(), "a fit ran");

        // A manual zoom latches the view and drops the fit segment.
        app.note_physical_navigation();
        app.physical_zoom = 2.0;
        assert!(!app.physical_status_hint().expect("patch").contains(" fit("));

        // A pane resize must leave the user's zoom alone.
        app.note_physical_pane_rect(Rect::new(0, 0, 500, 400));
        app.apply_physical_fit_triggers();
        assert_eq!(app.physical_zoom, 2.0, "resize discarded the manual zoom");
        assert!(app.physical_nav_latched);

        // The fit action clears the latch and returns to a fitted view.
        assert!(app.fit_physical_view(500.0, 400.0));
        assert!(!app.physical_nav_latched);
        assert_eq!(app.physical_fit_zoom, Some(app.physical_zoom));
    }

    // ---- module-ui-navigation 1.2: centring the view on a place ----

    /// The centre offset must be the mirror of the painter's mapping:
    /// `screen = world - offset`, so centring a rect puts its centre on the
    /// pane's centre and nothing else about the view moves.
    #[test]
    fn physical_center_on_rect_puts_the_rect_centre_on_the_pane_centre() {
        let mut app = App::new();
        app.note_physical_pane_rect(Rect::new(0, 0, 640, 520));
        let rect = crate::physical::RectPt::new(120.0, 80.0, 40.0, 24.0);
        for zoom in [0.5_f32, 1.0, 2.0] {
            app.physical_zoom = zoom;
            app.physical_fit_zoom = Some(zoom);
            app.physical_fit_mode = Some(FitMode::Labels);
            app.physical_nav_latched = false;
            app.physical_fit_pending = true;

            assert!(
                app.physical_center_on_rect(rect),
                "a published pane centres"
            );

            let screen_cx = rect.x + rect.w / 2.0 - app.physical_offset.0;
            let screen_cy = rect.y + rect.h / 2.0 - app.physical_offset.1;
            assert!(
                (screen_cx - 320.0).abs() < 1e-3 && (screen_cy - 260.0).abs() < 1e-3,
                "the rect centre lands on the pane centre at zoom {zoom}: ({screen_cx}, {screen_cy})"
            );
            assert_eq!(app.physical_zoom, zoom, "centring never rescales the view");
            assert!(
                app.physical_nav_latched,
                "a jump latches the view exactly as a pan does"
            );
            assert_eq!(
                app.physical_fit_zoom, None,
                "the status stops claiming a fit the user left"
            );
            assert_eq!(app.physical_fit_mode, None);
            assert!(
                app.physical_fit_pending,
                "a centre arms no fit and consumes none"
            );
        }
    }

    #[test]
    fn physical_center_on_component_centres_the_element_cell() {
        // A written label makes `B1.1` a label-fit request too, so the cell the
        // jump resolves is cross-checked against the size the fit measures for
        // the same token (a different code path over the same mm cell).
        let mut app = label_fit_app(&[("B1.1", "Trigger input")]);
        app.note_physical_pane_rect(Rect::new(0, 0, 260, 200));
        let (chain, _) = app
            .physical_chain_and_rack()
            .expect("the fixture has a rack");
        let request = app
            .physical_label_fit_requests(&chain)
            .into_iter()
            .find(|request| request.label == "Trigger input")
            .expect("the written label is a fit request");

        for zoom in [0.5_f32, 1.0, 2.0] {
            app.physical_zoom = zoom;
            app.physical_nav_latched = false;
            let rect = app
                .physical_element_rect("B1.1")
                .expect("B1.1 is a drawn P4B2 cell");
            assert!(
                (rect.w - request.w * zoom).abs() < 1e-3
                    && (rect.h - request.h * zoom).abs() < 1e-3,
                "the jump resolves the cell the label fit sizes at zoom {zoom}: {:?} vs {}x{}",
                rect,
                request.w,
                request.h
            );

            assert!(
                app.physical_center_on_component("B1.1"),
                "a focused token centres"
            );
            let screen_cx = rect.x + rect.w / 2.0 - app.physical_offset.0;
            let screen_cy = rect.y + rect.h / 2.0 - app.physical_offset.1;
            assert!(
                (screen_cx - 130.0).abs() < 1e-2 && (screen_cy - 100.0).abs() < 1e-2,
                "the element centre lands on the pane centre at zoom {zoom}: ({screen_cx}, {screen_cy})"
            );
            assert_eq!(app.physical_zoom, zoom, "centring never rescales the view");
            assert!(app.physical_nav_latched);
        }
    }

    #[test]
    fn physical_center_on_rack_centres_the_extent() {
        let mut app = label_fit_app(&[]);
        app.note_physical_pane_rect(Rect::new(0, 0, 260, 200));
        let (rack_w, rack_h) = rack_extent_mm(&app);
        for zoom in [0.5_f32, 1.0, 2.0] {
            app.physical_zoom = zoom;
            app.physical_nav_latched = false;
            assert!(app.physical_center_on_rack(), "the fixture has a rack");

            // Centring the whole extent at the *current* zoom is the fit's own
            // centring (`fit_offset`) at that zoom, reached from the other side.
            let (fit_x, fit_y) =
                crate::physical::fit_offset(rack_w, rack_h, 260.0, 200.0, f64::from(zoom));
            assert!(
                (app.physical_offset.0 - fit_x).abs() < 1e-3
                    && (app.physical_offset.1 - fit_y).abs() < 1e-3,
                "the rack centre is the fit offset at the current zoom {zoom}: {:?} vs ({fit_x}, {fit_y})",
                app.physical_offset
            );
            assert_eq!(app.physical_zoom, zoom, "centring never rescales the view");
            assert!(app.physical_nav_latched);
        }
    }

    #[test]
    fn physical_centre_is_a_silent_no_op_without_a_pane_or_a_cell() {
        let mut app = label_fit_app(&[]);
        // No published pane (a headless test that never rendered): nothing to
        // centre in, and no latch either.
        app.physical_offset = (5.0, 6.0);
        app.physical_nav_latched = false;
        assert!(!app.physical_center_on_component("B1.1"));
        assert!(!app.physical_center_on_rack());
        assert_eq!(app.physical_offset, (5.0, 6.0));
        assert!(!app.physical_nav_latched, "a no-op must not latch the view");

        app.note_physical_pane_rect(Rect::new(0, 0, 260, 200));
        // A token on no faceplate, and a string that is not a token at all.
        assert!(!app.physical_center_on_component("B9.9"));
        assert!(!app.physical_center_on_component("nonsense"));
        assert_eq!(app.physical_offset, (5.0, 6.0));
        assert!(!app.physical_nav_latched);

        // Neither a patch nor an inventory: no rack to centre.
        let mut empty = App::new();
        empty.note_physical_pane_rect(Rect::new(0, 0, 260, 200));
        assert!(!empty.physical_center_on_rack());
    }

    // ---- module-ui-navigation 3.1: the region fit, the published map and the
    // re-arm -------------------------------------------------------------

    /// The 17-faceplate multirow fixture (457.2 × 128.5 mm: sixteen 5 HP P2B8
    /// fronts plus the 8 HP CV master), loaded through the production path so
    /// the rack these tests measure is the rack the pane paints.
    fn multirow_app() -> App {
        let patch = Patch::from_ini_file(Path::new("fixtures/physical_multirow_rack.ini"))
            .expect("the multirow fixture parses");
        let mut app = App::new();
        assert!(app.load_patch(patch), "the multirow fixture loads clean");
        app
    }

    /// Paint one real band frame through the production dispatch
    /// (`gui::paint_band`) over a headless egui context: the path that
    /// publishes `physical_minimap` (module-ui-navigation D2/D3).
    fn paint_one_band_frame(app: &mut App) {
        let ctx = egui::Context::default();
        let win = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let raw = egui::RawInput {
            screen_rect: Some(win),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            crate::gui::paint_band(app, ui, None, &[]);
        });
        // epaint panics when a `FullOutput` with unapplied deltas drops, which
        // would turn one failed assertion below into a process abort.
        out.textures_delta.clear();
    }

    /// The module-UI pane the last painted frame published, in egui points.
    fn painted_physical_pane(app: &App) -> egui::Rect {
        let (_, cells) = app
            .pane_hit_rects
            .iter()
            .find(|(id, _)| *id == PaneId::BigLeft)
            .expect("the module UI pane is published");
        egui::Rect::from_min_size(
            egui::pos2(f32::from(cells.x), f32::from(cells.y)),
            egui::vec2(f32::from(cells.width), f32::from(cells.height)),
        )
    }

    /// module-ui-navigation D5: framing a region is the point-space form of
    /// `physical::fit_zoom` — the current zoom scaled by the pane/region ratio
    /// on the tighter axis — and the region's centre lands on the pane's
    /// centre. A region zoom is manual navigation, so it latches the view and
    /// drops the fit marker, exactly as a pan does.
    #[test]
    fn physical_fit_region_frames_the_region_on_the_tighter_axis() {
        let mut app = App::new();
        app.note_physical_pane_rect(Rect::new(0, 0, 640, 520));
        app.physical_zoom = 1.0;
        app.physical_offset = (0.0, 0.0);
        app.physical_fit_zoom = Some(1.0);
        app.physical_fit_mode = Some(FitMode::Labels);
        app.physical_nav_latched = false;
        app.physical_fit_pending = true;

        // A 200 × 100 pt region: 640/200 = 3.2 binds over 520/100 = 5.2, so the
        // zoom is 3.2 and the centre (200, 100) × 3.2 − pane centre (320, 260)
        // leaves the offset (320, 60).
        assert!(app.physical_fit_region(100.0, 50.0, 300.0, 150.0));
        assert!(
            (app.physical_zoom - 3.2).abs() < 1e-4,
            "the tighter axis sets the zoom: {}",
            app.physical_zoom
        );
        assert_eq!(
            app.scale_factor, app.physical_zoom,
            "the painter's scale factor follows the region zoom"
        );
        assert!(
            (app.physical_offset.0 - 320.0).abs() < 1e-3
                && (app.physical_offset.1 - 60.0).abs() < 1e-3,
            "the region centre lands on the pane centre: {:?}",
            app.physical_offset
        );
        // The same assertion from the painter's side: `screen = world − offset`
        // puts the region's centre exactly on the pane's centre.
        let ratio = app.physical_zoom / 1.0;
        assert!(
            (200.0 * ratio - app.physical_offset.0 - 320.0).abs() < 1e-3
                && (100.0 * ratio - app.physical_offset.1 - 260.0).abs() < 1e-3,
            "the framed region reads centred on the pane"
        );
        assert!(app.physical_nav_latched, "a region zoom latches the view");
        assert_eq!(
            app.physical_fit_zoom, None,
            "the status stops claiming a fit the user left"
        );
        assert_eq!(app.physical_fit_mode, None);
        assert!(
            app.physical_fit_pending,
            "a region zoom arms no fit and consumes none"
        );

        // A region taller than wide binds the height axis instead: 520/400 =
        // 1.3. The region is smaller than the pane there, so the offset turns
        // negative — the same sign `fit_offset` gives a rack that fits.
        app.physical_zoom = 1.0;
        assert!(app.physical_fit_region(100.0, 0.0, 300.0, 400.0));
        assert!(
            (app.physical_zoom - 1.3).abs() < 1e-4,
            "the height axis binds: {}",
            app.physical_zoom
        );
        assert!(
            (app.physical_offset.0 + 60.0).abs() < 1e-3 && app.physical_offset.1.abs() < 1e-3,
            "a region smaller than the pane centres with a negative offset: {:?}",
            app.physical_offset
        );
    }

    /// module-ui-navigation D5: a tiny marquee cannot leave the supported zoom
    /// range, and the *effective* ratio (after the clamp) still centres the
    /// region — the fit never drifts off the zoom it stored.
    #[test]
    fn physical_fit_region_clamps_the_zoom_and_still_centres() {
        let mut app = App::new();
        app.note_physical_pane_rect(Rect::new(0, 0, 640, 520));
        app.physical_nav_latched = false;

        // A 10 × 10 pt marquee would need 64×: the ceiling binds at 4.0, and
        // the centre (105, 105) × 4 lands on (100, 160).
        app.physical_zoom = 1.0;
        assert!(app.physical_fit_region(100.0, 100.0, 110.0, 110.0));
        assert_eq!(
            app.physical_zoom,
            crate::physical::ZOOM_MAX as f32,
            "a tiny region clamps to the ceiling"
        );
        assert!(
            (app.physical_offset.0 - 100.0).abs() < 1e-3
                && (app.physical_offset.1 - 160.0).abs() < 1e-3,
            "the clamped zoom still centres the region: {:?}",
            app.physical_offset
        );

        // A 4000 × 4000 pt region would need 0.16×: the floor binds at 0.25,
        // and the centre (2000, 2000) × 0.25 lands on (180, 240).
        app.physical_zoom = 1.0;
        assert!(app.physical_fit_region(0.0, 0.0, 4000.0, 4000.0));
        assert_eq!(
            app.physical_zoom,
            crate::physical::ZOOM_MIN as f32,
            "a huge region clamps to the floor"
        );
        assert!(
            (app.physical_offset.0 - 180.0).abs() < 1e-3
                && (app.physical_offset.1 - 240.0).abs() < 1e-3,
            "the floor-clamped zoom still centres the region: {:?}",
            app.physical_offset
        );
    }

    /// module-ui-navigation D5: a degenerate region or pane is a silent no-op —
    /// no zoom, no offset, no latch — so a marquee that collapses cannot move
    /// the view or steal the automatic fits.
    #[test]
    fn physical_fit_region_refuses_a_degenerate_region_or_pane() {
        let mut app = App::new();
        app.physical_zoom = 1.0;
        app.physical_offset = (5.0, 6.0);
        app.physical_nav_latched = false;
        // No published pane (a headless test that never rendered): no window to
        // frame a region in.
        assert!(!app.physical_fit_region(0.0, 0.0, 100.0, 50.0));
        assert_eq!((app.physical_zoom, app.physical_offset), (1.0, (5.0, 6.0)));
        assert!(!app.physical_nav_latched, "a no-op must not latch the view");

        app.note_physical_pane_rect(Rect::new(0, 0, 640, 520));
        for (min_x, min_y, max_x, max_y) in [
            (100.0, 100.0, 100.0, 200.0), // zero width
            (100.0, 100.0, 200.0, 100.0), // zero height
            (200.0, 100.0, 100.0, 200.0), // inverted on both axes
        ] {
            assert!(
                !app.physical_fit_region(min_x, min_y, max_x, max_y),
                "degenerate region {min_x},{min_y}..{max_x},{max_y} must be refused"
            );
            assert_eq!((app.physical_zoom, app.physical_offset), (1.0, (5.0, 6.0)));
            assert!(!app.physical_nav_latched);
        }

        // A zero zoom has no ratio to scale.
        app.physical_zoom = 0.0;
        assert!(!app.physical_fit_region(0.0, 0.0, 100.0, 50.0));
        app.physical_zoom = 1.0;

        // A degenerate pane is refused by the fit itself, not only by the
        // publisher (`note_physical_pane_rect` drops a zero-size rect before it
        // can land, so this guard is only reachable by a direct write).
        app.physical_pane_rect = Some(Rect::new(0, 0, 0, 520));
        assert!(!app.physical_fit_region(0.0, 0.0, 100.0, 50.0));
        assert_eq!((app.physical_zoom, app.physical_offset), (1.0, (5.0, 6.0)));
        assert!(!app.physical_nav_latched);
    }

    /// module-ui-navigation D2/D3: `physical_minimap` is per-frame geometry —
    /// `Some` after a painted frame that drew a rack, and it holds *that*
    /// frame's map, so the pointer path can never invert a stale one.
    #[test]
    fn physical_minimap_publishes_the_map_the_pane_drew() {
        let mut app = multirow_app();
        paint_one_band_frame(&mut app);

        let map = app
            .physical_minimap
            .as_ref()
            .expect("a racked frame publishes a map");
        let pane = painted_physical_pane(&app);
        let panel = egui::Rect::from_min_size(
            egui::pos2(map.panel.x, map.panel.y),
            egui::vec2(map.panel.w, map.panel.h),
        );
        assert!(
            panel.min.x >= pane.min.x
                && panel.min.y >= pane.min.y
                && panel.max.x <= pane.max.x + 0.5
                && panel.max.y <= pane.max.y + 0.5,
            "the panel {panel:?} must sit inside the painted pane {pane:?}"
        );

        // One rect per placed module: the fixture's seventeen faceplates.
        let (_, rack) = app
            .physical_chain_and_rack()
            .expect("the fixture has a rack");
        let modules: usize = rack.rows.iter().map(|row| row.modules.len()).sum();
        assert_eq!(
            modules, 17,
            "the multirow fixture is the seventeen-faceplate rack"
        );
        assert_eq!(
            map.modules.len(),
            modules,
            "the published map carries one rect per placed module"
        );

        // The map's world bounds are the rack extent at the zoom this frame
        // drew: the published map tracks the app, not a fixed scale.
        let (extent_w, extent_h) =
            crate::physical::rack_extent_points(&rack, f64::from(app.physical_zoom));
        let (_, _, bw, bh, _, _, sx, sy) = map.transform;
        assert!(
            (bw - extent_w).abs() < 1.0 && (bh - extent_h).abs() < 1.0,
            "world bounds {bw} × {bh} must be the rack extent {extent_w} × {extent_h}"
        );
        assert!(
            sx > 0.0 && sy > 0.0,
            "the published transform is invertible: {sx} × {sy}"
        );
    }

    /// module-ui-navigation D2: the performance view presents the whole rack
    /// itself, so it draws no map — and the frame that draws none must clear
    /// the previous frame's publication rather than leave it claimable.
    #[test]
    fn physical_minimap_is_none_on_a_performance_view_frame() {
        let mut app = multirow_app();
        paint_one_band_frame(&mut app);
        assert!(
            app.physical_minimap.is_some(),
            "the normal frame publishes a map to clear"
        );

        app.showing_performance = true;
        paint_one_band_frame(&mut app);
        assert!(
            app.physical_minimap.is_none(),
            "the performance view draws no map, so none is published"
        );
    }

    /// module-ui-navigation D2: with no rack to map (`physical_spec` refuses a
    /// patchless, inventory-less pane) nothing is published, and a frame that
    /// draws no rack drops the map an earlier frame published.
    #[test]
    fn physical_minimap_is_none_on_a_rackless_frame() {
        let mut app = multirow_app();
        paint_one_band_frame(&mut app);
        assert!(app.physical_minimap.is_some(), "a racked frame publishes");

        app.patch = None;
        app.physical_rack_spec = crate::physical::RackSpec::default();
        paint_one_band_frame(&mut app);
        assert!(
            app.physical_minimap.is_none(),
            "a rackless frame must not keep the previous map alive"
        );
    }

    /// module-ui-navigation D2: the field is what the last painted frame drew,
    /// so it is `None` before any frame — including after a patch load, which
    /// publishes nothing on its own.
    #[test]
    fn physical_minimap_is_none_before_the_first_frame() {
        let app = App::new();
        assert!(
            app.physical_minimap.is_none(),
            "a fresh app has painted nothing"
        );

        let mut loaded = multirow_app();
        assert!(
            loaded.physical_minimap.is_none(),
            "loading a patch publishes no map before a frame draws it"
        );
        paint_one_band_frame(&mut loaded);
        assert!(
            loaded.physical_minimap.is_some(),
            "the first racked frame is what publishes it"
        );
    }

    /// module-ui-navigation D4: `Shift+C` runs the labels fit, whose
    /// `physical_nav_latched = false` is the re-arm — the automatic triggers fit
    /// again after a manual pan without another keypress.
    #[test]
    fn shift_c_refit_rearms_the_automatic_triggers_after_a_pan() {
        let mut app = multirow_app();
        app.note_physical_pane_rect(Rect::new(0, 0, 640, 520));
        app.apply_physical_fit_triggers();
        let fitted = app.physical_zoom;
        assert!(!app.physical_nav_latched);

        // A pan latches the view: the resize trigger no longer refits.
        app.physical_pan_by(30.0, 20.0);
        assert!(app.physical_nav_latched);
        assert_eq!(app.physical_fit_zoom, None, "a pan drops the fit marker");
        app.note_physical_pane_rect(Rect::new(0, 0, 500, 400));
        app.apply_physical_fit_triggers();
        assert_eq!(
            app.physical_zoom, fitted,
            "the latch must suppress the resize trigger"
        );

        // `Shift+C`: the labels fit over the published pane, which clears the
        // latch and the fit marker as a side effect of fitting.
        let (w, h) = app.physical_pane_size().expect("the pane is published");
        assert!(app.fit_physical_view(w, h));
        assert!(
            !app.physical_nav_latched,
            "the refit re-arms the automatic triggers"
        );
        let refit = app.physical_zoom;
        assert_eq!(app.physical_fit_zoom, Some(refit));
        assert_eq!(app.physical_fit_mode, Some(FitMode::Labels));

        // Re-armed: the next automatic trigger fits with no keypress.
        app.note_physical_pane_rect(Rect::new(0, 0, 700, 560));
        app.apply_physical_fit_triggers();
        assert!(
            app.physical_zoom > refit,
            "a wider pane must refit after the re-arm: {} vs {refit}",
            app.physical_zoom
        );
    }

    /// module-ui-navigation D4: `f` and `Shift+F` keep the effects they had —
    /// both run over a latched view and clear the latch, `f` landing on the
    /// labels fit and `Shift+F` on the plain rack fit.
    #[test]
    fn f_and_shift_f_keep_their_fits_after_a_pan() {
        let mut app = label_fit_app(&[("B1.1", "Trigger input")]);
        app.note_physical_pane_rect(LABEL_FIT_PANE);
        app.physical_zoom = 1.0;
        app.physical_pan_by(12.0, -8.0);
        assert!(app.physical_nav_latched);

        let (w, h) = pane_points(LABEL_FIT_PANE);
        assert!(app.fit_physical_view(w, h));
        let labels = app.physical_zoom;
        let rack = whole_rack_fit(&app, LABEL_FIT_PANE);
        assert!(
            f64::from(labels) > rack + FIT_EPS,
            "f is the labels fit: {labels} vs rack {rack}"
        );
        assert_eq!(app.physical_fit_mode, Some(FitMode::Labels));
        assert!(!app.physical_nav_latched, "f clears the latch");

        app.physical_pan_by(5.0, 5.0);
        assert!(app.physical_nav_latched);
        assert!(app.fit_physical_view_rack(w, h));
        assert!(
            (f64::from(app.physical_zoom) - rack).abs() < FIT_EPS,
            "Shift+F is the plain rack fit: {} vs {rack}",
            app.physical_zoom
        );
        assert_eq!(app.physical_fit_mode, Some(FitMode::Rack));
        assert!(!app.physical_nav_latched, "Shift+F clears the latch");
    }

    // ---- module-ui-label-fit 2.1 (red): the labels-first fit clamp ----

    /// The fit pane these tests measure in: small enough that the fixture
    /// rack's whole-rack fit lands near the supported floor (0.41), well below
    /// what a written two-word label needs on the 9 mm P4B2 button cell (0.88 —
    /// the composed band beneath the folded `Round` face, `h − 0.5 w` rather
    /// than the whole cell).
    const LABEL_FIT_PANE: Rect = Rect::new(0, 0, 260, 200);

    /// The clamp fixture: the always-present 8 HP master plus one P4B2
    /// faceplate declared with its own entries (P4B2 is not bare-synthesized),
    /// so the rack carries 9 mm button cells (`B1.1`/`B1.2`, glyph path) and
    /// standalone 3 mm LED cells (`L1.1`/`L1.2`, not folded on this
    /// controller) in one small rack. `labels` become `# TOKEN: label`
    /// preamble lines — the only *written* label source these tests use; every
    /// other token keeps its derived name.
    fn label_fit_app(labels: &[(&str, &str)]) -> App {
        use std::fmt::Write as _;

        let mut ini = String::new();
        for (token, label) in labels {
            writeln!(ini, "# {token}: {label}").expect("write to a String");
        }
        ini.push_str(
            "\n[p4b2]\n    pot1 = P1.1\n    pot2 = P1.2\n    pot3 = P1.3\n    pot4 = P1.4\n    \
             button1 = B1.1\n    led1 = L1.1\n    button2 = B1.2\n    led2 = L1.2\n",
        );
        let patch = Patch::from_ini_str(&ini, String::from("label-fit"))
            .expect("the label-fit fixture parses");
        let mut app = App::new();
        assert!(app.load_patch(patch), "the label-fit fixture loads clean");
        app
    }

    /// The live rack's extent in millimetres.
    fn rack_extent_mm(app: &App) -> (f64, f64) {
        let rack = app.physical_rack_for_fit().expect("patch loaded");
        (rack.total_width_mm, rack.total_height_mm)
    }

    /// The whole-rack fit of `app`'s live rack in `pane` — the baseline the
    /// labels-first clamp is measured against (`physical::fit_zoom`, i.e. the
    /// `Shift+F` fit). Computed from the live rack, never from a literal.
    fn whole_rack_fit(app: &App, pane: Rect) -> f64 {
        let (rack_w, rack_h) = rack_extent_mm(app);
        crate::physical::fit_zoom(
            rack_w,
            rack_h,
            f32::from(pane.width),
            f32::from(pane.height),
        )
    }

    /// The pane in points, the shape `fit_physical_view` takes.
    fn pane_points(pane: Rect) -> (f32, f32) {
        (f32::from(pane.width), f32::from(pane.height))
    }

    /// Slack for comparing a fitted zoom against the f64 rack fit: the fit is
    /// stored as f32, so a bare `as f64` comparison sits ~1e-8 above the same
    /// value and would report an unlifted fit as lifted.
    const FIT_EPS: f64 = 1e-3;

    /// module-ui-label-fit 2.1 (a) / D7: a written label on a small cell lifts
    /// the fitted zoom above the whole-rack fit, so the default view is the
    /// readable one and the rack overflows the pane instead of shrinking the
    /// text away.
    #[test]
    fn a_written_label_on_a_9mm_button_lifts_the_fit_above_the_rack_fit() {
        let mut app = label_fit_app(&[("B1.1", "Trigger input")]);
        let rack_fit = whole_rack_fit(&app, LABEL_FIT_PANE);
        let (w, h) = pane_points(LABEL_FIT_PANE);
        assert!(app.fit_physical_view(w, h), "the fixture has a rack to fit");

        let lifted = f64::from(app.physical_zoom);
        assert!(
            lifted > rack_fit + FIT_EPS,
            "a written label the rack fit cannot show must lift the fitted zoom \
             ({lifted} vs rack {rack_fit})"
        );
        assert!(
            lifted >= rack_fit * 1.25,
            "the lift is a legibility step, not rounding noise ({lifted} vs rack {rack_fit})"
        );
        // faceplate-pot-jack-symbols 1.5: `B1.1` sits on the P4B2, whose LED folds
        // into a `Round` face, so the fit measures the composed band beneath that
        // face instead of the whole 9 mm cell. Against the compact box the same
        // label needed 0.66; the narrower band needs 0.88 — pinned here so a fold
        // rule one side of the pair forgets is a failure, not a quiet relock.
        let (chain, _) = app
            .physical_chain_and_rack()
            .expect("the fixture has a rack");
        let button_request = app
            .physical_label_fit_requests(&chain)
            .into_iter()
            .find(|request| request.label == "Trigger input")
            .expect("the written label on B1.1 is a fit request");
        assert_eq!(
            button_request.path,
            crate::physical::CellTextPath::Composed,
            "a P4B2 button folds its LED into a face, so the fit sizes the composed band"
        );
        assert_eq!(
            app.physical_zoom, 0.88,
            "the composed band needs 0.88 for this label (0.66 was the compact cell)"
        );
        assert!(
            lifted <= crate::physical::ZOOM_MAX,
            "the lift stays inside the supported range ({lifted})"
        );
        assert_eq!(
            app.scale_factor, app.physical_zoom,
            "the painter's scale follows the lifted fit"
        );
        assert_eq!(app.physical_fit_zoom, Some(app.physical_zoom));
        let (rack_w, rack_h) = rack_extent_mm(&app);
        assert_eq!(
            app.physical_offset,
            crate::physical::fit_offset(rack_w, rack_h, w, h, lifted),
            "the lifted fit centres the lifted rack, not the unlifted one"
        );
        assert!(
            app.physical_overflow(LABEL_FIT_PANE).1,
            "at the label fit the rack overflows the pane and pans"
        );
    }

    /// module-ui-label-fit 2.1 (b) / D7: only *written* labels participate. A
    /// patch whose labels are all derived token names fits exactly the
    /// whole-rack fit; the same cell with a written label does lift.
    #[test]
    fn derived_only_labels_never_lift_the_fit() {
        let mut derived = label_fit_app(&[]);
        let rack_fit = whole_rack_fit(&derived, LABEL_FIT_PANE);
        let (w, h) = pane_points(LABEL_FIT_PANE);
        assert!(derived.fit_physical_view(w, h));
        assert!(
            (f64::from(derived.physical_zoom) - rack_fit).abs() < 1e-4,
            "derived names (B1.1, L1.1, ...) must not inflate the fit ({} vs rack {rack_fit})",
            derived.physical_zoom
        );

        let mut written = label_fit_app(&[("B1.1", "Trigger input")]);
        assert!(written.fit_physical_view(w, h));
        assert!(
            written.physical_zoom > derived.physical_zoom + 0.05,
            "the same cell with a written label does lift ({} vs {})",
            written.physical_zoom,
            derived.physical_zoom
        );
    }

    /// module-ui-label-fit 2.1 (c) / D7 (corrected): the clamp ignores exactly
    /// the labels no supported zoom can draw whole — of any family. A 3 mm LED
    /// cell scales with the zoom, so a short LED label *does* lift the fit; only
    /// a label too long to be drawn whole at `ZOOM_MAX` is ignored and stays an
    /// annotation candidate. Controls: a short label on the same LED cell does
    /// lift, and a label on a 9 mm button lifts — the ignore rule follows the
    /// label, not the cell family.
    #[test]
    fn an_unservable_label_never_lifts_the_fit() {
        let (w, h) = pane_points(LABEL_FIT_PANE);
        let rack_fit = whole_rack_fit(&label_fit_app(&[]), LABEL_FIT_PANE);

        // ~220 characters on a 3 mm cell: even at the 4.0 ceiling (45 pt square,
        // ~12 characters per 6 pt line, ~6 lines) no step draws it whole, so the
        // request is ignored.
        let unservable = "unservable ".repeat(20);
        let mut led = label_fit_app(&[("L1.1", unservable.as_str())]);
        assert!(led.fit_physical_view(w, h));
        assert!(
            (f64::from(led.physical_zoom) - rack_fit).abs() <= FIT_EPS,
            "a label no zoom can draw whole must not lift the fit ({} vs rack {rack_fit})",
            led.physical_zoom
        );

        // The same LED cell with a short label does lift: the ignore set is not
        // the LED family (a 3 mm cell draws "Ring light" whole near 2.0x).
        let mut short_led = label_fit_app(&[("L1.1", "Ring light")]);
        assert!(short_led.fit_physical_view(w, h));
        assert!(
            f64::from(short_led.physical_zoom) > rack_fit + 0.05,
            "a short label on the same 3 mm cell does lift the fit ({} vs rack {rack_fit})",
            short_led.physical_zoom
        );

        // A label a 9 mm button can hold lifts too: the rule follows the label.
        let mut button = label_fit_app(&[("B1.1", "Trigger input")]);
        assert!(button.fit_physical_view(w, h));
        assert!(
            button.physical_zoom > rack_fit as f32 + 0.05,
            "a label a 9 mm button can hold lifts the fit ({} vs rack {rack_fit})",
            button.physical_zoom
        );
    }

    /// module-ui-label-fit 2.1 (d) / D7: the lift is the smallest zoom that
    /// serves every written label and it stops at `ZOOM_MAX`. A label beyond
    /// the cap contributes nothing — it is annotated instead — so it can never
    /// push the fit past the ceiling or drag it above a label that does fit.
    #[test]
    fn the_lift_stops_at_zoom_max_and_an_unfittable_label_is_ignored() {
        let (w, h) = pane_points(LABEL_FIT_PANE);
        let mut moderate = label_fit_app(&[("B1.1", "Trigger input")]);
        let rack_fit = whole_rack_fit(&moderate, LABEL_FIT_PANE);
        assert!(moderate.fit_physical_view(w, h));
        let lifted = moderate.physical_zoom;
        assert!(
            f64::from(lifted) > rack_fit + FIT_EPS,
            "the baseline label lifts the fit ({lifted} vs rack {rack_fit})"
        );
        assert!(
            f64::from(lifted) <= crate::physical::ZOOM_MAX,
            "a fitted zoom is never above the ceiling ({lifted})"
        );

        // ~1000 characters on a 9 mm button: no ladder step holds it even at
        // the 4.0 ceiling (136 pt square), so it is a no-layout cell.
        let impossible = "wide ".repeat(200);
        let mut over = label_fit_app(&[("B1.1", "Trigger input"), ("B1.2", impossible.as_str())]);
        assert!(over.fit_physical_view(w, h));
        assert!(
            f64::from(over.physical_zoom) <= crate::physical::ZOOM_MAX,
            "the lift stops at ZOOM_MAX ({} vs {})",
            over.physical_zoom,
            crate::physical::ZOOM_MAX
        );
        assert!(
            (over.physical_zoom - lifted).abs() < 1e-6,
            "a label no zoom can hold is ignored, not clamped into the fit ({} vs {lifted})",
            over.physical_zoom
        );
    }

    /// module-ui-label-fit 2.1 (e) / D8: the status hint names the fit that
    /// applied. The default/labels fit reports `fit(labels)` whether it had to
    /// lift or not (the rack-fits-pane case is *reported as the label fit*),
    /// and a manual zoom drops the marker as today. The `fit(rack)` wording
    /// and the pane-title segment need the rack-mode entry point and the pane
    /// title; both are asserted in task 2.3.
    #[test]
    fn physical_status_hint_names_the_fit_that_applied() {
        let (w, h) = pane_points(LABEL_FIT_PANE);
        let mut lifted = label_fit_app(&[("B1.1", "Trigger input")]);
        assert!(lifted.fit_physical_view(w, h));
        let hint = lifted.physical_status_hint().expect("patch loaded");
        assert!(
            hint.contains("fit(labels)"),
            "a lifted fit names the labels fit: {hint}"
        );
        assert!(
            !hint.contains("fit(rack)"),
            "a labels fit never claims the rack fit: {hint}"
        );

        // Every written label fits at the rack fit: still the labels fit,
        // because that is the fit the view performed.
        let mut plain = label_fit_app(&[]);
        assert!(plain.fit_physical_view(w, h));
        let hint = plain.physical_status_hint().expect("patch loaded");
        assert!(
            hint.contains("fit(labels)"),
            "an unlifted fit still names the fit it performed: {hint}"
        );
        assert!(!hint.contains("fit(rack)"), "{hint}");

        // A manual zoom drops the fit marker exactly as today.
        lifted.physical_zoom_about(1.5, (0.0, 0.0));
        let hint = lifted.physical_status_hint().expect("patch loaded");
        assert!(
            !hint.contains("fit("),
            "a manual zoom drops the fit marker: {hint}"
        );
    }

    /// module-ui-label-fit 2.3 / D8: `Shift+F`'s entry point is the whole-rack
    /// fit and nothing else — the same zoom `physical::fit_zoom` answers, the
    /// rack centred on it, and no label lift even where the labels fit would
    /// lift. The status names it `fit(rack)`, and the recorded mode says which
    /// fit produced the fitted zoom.
    #[test]
    fn the_rack_fit_is_the_plain_rack_fit_and_names_itself() {
        let (w, h) = pane_points(LABEL_FIT_PANE);
        let mut app = label_fit_app(&[("B1.1", "Trigger input")]);

        // The labels fit lifts above the rack fit on this pane…
        assert!(app.fit_physical_view(w, h));
        let labels_fit = app.physical_zoom;
        assert_eq!(app.physical_fit_mode, Some(FitMode::Labels));

        // …and the rack fit returns to the plain fit_zoom, unclamped by labels.
        assert!(app.fit_physical_view_rack(w, h));
        let rack_fit =
            crate::physical::fit_zoom(rack_extent_mm(&app).0, rack_extent_mm(&app).1, w, h) as f32;
        assert_eq!(app.physical_zoom, rack_fit, "Shift+F is the rack fit alone");
        assert_eq!(app.scale_factor, rack_fit);
        assert_eq!(app.physical_fit_zoom, Some(rack_fit));
        assert_eq!(app.physical_fit_mode, Some(FitMode::Rack));
        assert!(labels_fit > rack_fit, "the labels fit is the greater one");
        let (rack_w, rack_h) = rack_extent_mm(&app);
        assert_eq!(
            app.physical_offset,
            crate::physical::fit_offset(rack_w, rack_h, w, h, f64::from(rack_fit)),
            "the rack fit centres the whole rack"
        );
        let hint = app.physical_status_hint().expect("patch loaded");
        assert!(hint.contains("fit(rack)"), "the status names it: {hint}");
        assert!(!hint.contains("fit(labels)"), "{hint}");
    }

    /// module-ui-label-fit 2.3 / D8: the fit marker is a claim about the
    /// *current* view, so a manual zoom or pan drops it in either mode — the
    /// recorded mode goes with it instead of outliving the zoom it described.
    #[test]
    fn a_manual_navigation_drops_the_fit_marker_and_its_mode() {
        let (w, h) = pane_points(LABEL_FIT_PANE);

        // Rack mode: a wheel zoom drops marker and mode.
        let mut rack = label_fit_app(&[]);
        assert!(rack.fit_physical_view_rack(w, h));
        assert_eq!(rack.physical_fit_mode, Some(FitMode::Rack));
        rack.physical_zoom_about(1.5, (0.0, 0.0));
        assert_eq!(rack.physical_fit_zoom, None);
        assert_eq!(rack.physical_fit_mode, None);
        assert!(
            !rack
                .physical_status_hint()
                .expect("patch loaded")
                .contains("fit("),
            "a manual zoom drops the marker"
        );

        // Labels mode: a pan is navigation too.
        let mut labels = label_fit_app(&[("B1.1", "Trigger input")]);
        assert!(labels.fit_physical_view(w, h));
        assert_eq!(labels.physical_fit_mode, Some(FitMode::Labels));
        labels.physical_pan_by(16.0, 0.0);
        assert_eq!(labels.physical_fit_zoom, None);
        assert_eq!(labels.physical_fit_mode, None);
        assert!(
            !labels
                .physical_status_hint()
                .expect("patch loaded")
                .contains("fit("),
            "a manual pan drops the marker"
        );
    }

    // ---- module-ui-rack-inventory 2.3: an inventory with no patch ----

    #[test]
    fn an_inventory_without_a_patch_builds_the_whole_rack_without_components() {
        let mut app = App::new();
        app.physical_rack_spec = rack_inventory(&["CV I/O", "P4B2 1", "S10 1"]);
        assert!(app.patch.is_none(), "the state under test");

        let (chain, rack) = app
            .physical_chain_and_rack()
            .expect("an inventory alone is drawable");
        let keys: Vec<String> = chain
            .modules
            .iter()
            .map(crate::physical::PhysicalModule::key)
            .collect();
        assert_eq!(
            keys,
            ["CV I/O", "P4B2 1", "S10 1"],
            "the inventory is the chain order"
        );
        assert!(chain.inventory_driven);
        assert!(
            chain.modules.iter().all(|m| m.components.is_empty()),
            "no patch means no component is bound to any faceplate"
        );
        assert_eq!(rack.rows.len(), 1);
        assert_eq!(rack.rows[0].modules.len(), 3, "every module is mounted");
        assert!(rack.total_width_mm > 0.0 && rack.total_height_mm > 0.0);

        // An inventory that omits the master still draws one at the head.
        app.physical_rack_spec = rack_inventory(&["P4B2 1"]);
        let (head, _) = app.physical_chain_and_rack().expect("inventory rack");
        let keys: Vec<String> = head
            .modules
            .iter()
            .map(crate::physical::PhysicalModule::key)
            .collect();
        assert_eq!(keys, ["CV I/O", "P4B2 1"]);
    }

    #[test]
    fn the_labels_fit_equals_the_rack_fit_without_a_patch() {
        let mut app = App::new();
        app.physical_rack_spec = rack_inventory(&["CV I/O", "P4B2 1", "S10 1"]);
        let (chain, _) = app.physical_chain_and_rack().expect("inventory rack");
        assert!(
            app.physical_label_fit_requests(&chain).is_empty(),
            "no patch, no written label to lift the fit"
        );

        let (w, h) = pane_points(LABEL_FIT_PANE);
        let rack_fit = whole_rack_fit(&app, LABEL_FIT_PANE);
        assert!(
            app.fit_physical_view(w, h),
            "the inventory rack is fittable"
        );
        assert!(
            (f64::from(app.physical_zoom) - rack_fit).abs() <= FIT_EPS,
            "the labels fit falls back to the rack fit ({} vs {rack_fit})",
            app.physical_zoom
        );
        assert_eq!(
            app.physical_fit_mode,
            Some(FitMode::Labels),
            "the mode still names the fit that ran"
        );
        assert_eq!(app.scale_factor, app.physical_zoom);
        let (rack_w, rack_h) = rack_extent_mm(&app);
        assert_eq!(
            app.physical_offset,
            crate::physical::fit_offset(rack_w, rack_h, w, h, f64::from(app.physical_zoom)),
            "the fit centres the rack it measured"
        );

        // Nothing stands in for patch data the app does not have.
        assert!(app.selected_component.is_none(), "no selected element");
        assert!(app.hovered_component.is_none(), "no hovered element");
        assert!(app.latched_component.is_none(), "no modifier wash");
        assert!(app.modifier_influence.is_none());

        // `Shift+F` answers the same zoom here: there is nothing to lift.
        assert!(app.fit_physical_view_rack(w, h));
        assert_eq!(app.physical_zoom, rack_fit as f32);
        assert_eq!(app.physical_fit_zoom, Some(rack_fit as f32));
        assert_eq!(app.physical_fit_mode, Some(FitMode::Rack));
    }

    #[test]
    fn both_fits_clear_the_navigation_latch_without_a_patch() {
        let mut app = App::new();
        app.physical_rack_spec = rack_inventory(&["S10 1"]);
        let (w, h) = pane_points(LABEL_FIT_PANE);

        app.note_physical_navigation();
        assert!(app.physical_nav_latched);
        assert!(app.fit_physical_view(w, h));
        assert!(!app.physical_nav_latched, "the labels fit clears the latch");
        assert!(!app.physical_fit_pending, "the fit consumes the request");
        assert_eq!(app.physical_fit_mode, Some(FitMode::Labels));

        app.note_physical_navigation();
        app.physical_fit_pending = true;
        assert!(app.physical_nav_latched);
        assert!(app.fit_physical_view_rack(w, h));
        assert!(!app.physical_nav_latched, "the rack fit clears the latch");
        assert!(!app.physical_fit_pending, "the fit consumes the request");
        assert_eq!(app.physical_fit_mode, Some(FitMode::Rack));
    }

    #[test]
    fn a_patch_loaded_inventory_keeps_todays_fits() {
        // Loading a patch must not turn the inventory path into a second fit
        // implementation: the same inventoried rack answers the same fits, and
        // its derived (unwritten) label adds no lift.
        let mut app = App::new();
        app.physical_rack_spec = rack_inventory(&["CV I/O", "P4B2 1"]);
        let (w, h) = pane_points(LABEL_FIT_PANE);
        let rack_fit = whole_rack_fit(&app, LABEL_FIT_PANE);
        assert!(app.fit_physical_view(w, h));
        let inventory_only = app.physical_zoom;

        app.patch = Some(
            Patch::from_ini_str("[p4b2]\n    button1 = B1.1\n", String::from("inventory"))
                .expect("the fixture parses"),
        );
        assert_eq!(
            whole_rack_fit(&app, LABEL_FIT_PANE),
            rack_fit,
            "binding components does not move the rack"
        );
        assert!(app.fit_physical_view(w, h));
        assert_eq!(
            app.physical_zoom, inventory_only,
            "the labels fit is unchanged by the patch"
        );
        assert_eq!(app.physical_fit_mode, Some(FitMode::Labels));
        assert!(app.fit_physical_view_rack(w, h));
        assert_eq!(
            app.physical_zoom, rack_fit as f32,
            "the rack fit is unchanged by the patch"
        );
    }

    #[test]
    fn label_fit_path_agrees_with_the_painters_label_box_per_kind() {
        // faceplate-pot-jack-symbols 1.4/1.5: the labels fit has to measure the
        // text box the painter labels, so `App::label_fit_path` must answer what
        // `gui::physical::cell_label_box` answers for the *same* cell. One token
        // per kind: a pot outside the fader family, a fader, a button on each of
        // the two fold-rule sizes (P2B8 and P4B2 both fold to a `Round` face), a
        // CV in, a CV out and a plain switch.
        //
        // `cell_label_box` is private to the `gui::physical` module, so the
        // painter's side is read off the spec's own `CellSpec` here — the same
        // three facts it decides on (`is_fader`, `shape`, and, for the band, the
        // rect) — and named against the function it mirrors rather than replaced.
        use crate::gui::CellShape;
        use crate::physical::CellTextPath;

        let mut app = App::new();
        let patch = Patch::from_ini_str(
            // One faceplate per kind, and the instance numbers keep the token
            // sets apart: bare `[p8s8]` declares its front first (faders `P1.x`
            // and switches `S1.x`), then the P10 pot (`P2.1`), the P2B8's
            // buttons (`B3.x`) and the P4B2's front (`P4.x`, `B4.x`, `L4.x` —
            // P4B2 is not bare-synthesized).
            "[p8s8]\n\
             [p10]\n    pot = P2.1\n\
             [p2b8]\n\
             [p4b2]\n    pot1 = P4.1\n    pot2 = P4.2\n    pot3 = P4.3\n    pot4 = P4.4\n    \
             button1 = B4.1\n    led1 = L4.1\n    button2 = B4.2\n    led2 = L4.2\n\
             [copy]\n    input = I1\n    output = O1\n",
            String::from("fit-path-agreement"),
        )
        .expect("the agreement fixture parses");
        assert!(app.load_patch(patch), "the agreement fixture loads clean");

        let (chain, _) = app
            .physical_chain_and_rack()
            .expect("the fixture has a rack");
        let spec =
            crate::gui::physical_spec(&app, egui::Rect::ZERO).expect("the pane draws a spec");
        let patch = app.patch.as_ref().expect("patch loaded");

        // The faceplate cell the *fit* sizes for `token`: the chain resolves it
        // exactly as the painter's chain does, so both sides measure one cell.
        let element_cell = |token: &str| {
            chain
                .modules
                .iter()
                .enumerate()
                .find_map(|(module_index, module)| {
                    module
                        .components
                        .iter()
                        .any(|c| c.id == token)
                        .then(|| chain.cell_for(module_index, token))
                        .flatten()
                })
                .unwrap_or_else(|| panic!("{token} sits on a faceplate"))
        };

        for (token, expected, what) in [
            ("P2.1", CellTextPath::Face, "a pot outside the fader family"),
            ("P1.1", CellTextPath::Fader, "a fader"),
            (
                "B3.1",
                CellTextPath::Composed,
                "a button on a P2B8 faceplate",
            ),
            (
                "B4.1",
                CellTextPath::Composed,
                "a button on a P4B2 faceplate",
            ),
            ("I1", CellTextPath::Face, "a CV in"),
            ("O1", CellTextPath::Face, "a CV out"),
            ("S1.1", CellTextPath::Compact, "a plain switch"),
        ] {
            let index = patch
                .hw_components
                .iter()
                .position(|c| c.id == token)
                .unwrap_or_else(|| panic!("{token} is a patch component"));
            let comp = &patch.hw_components[index];
            let element = element_cell(token);
            let cell = spec
                .cells
                .iter()
                .find(|cell| cell.component_index == Some(index))
                .unwrap_or_else(|| panic!("{what} ({token}) paints a cell"));

            // The `gui::physical::cell_label_box` rule: the fader flag wins, then
            // the shape — `Pot | Encoder | Jack` take the `h − 0.66 w` band, a
            // composed button face its own band, no shape the compact box.
            let painted = match (cell.is_fader, cell.shape) {
                (true, _) => CellTextPath::Fader,
                (false, None) => CellTextPath::Compact,
                (false, Some(CellShape::Round | CellShape::Rect)) => CellTextPath::Composed,
                (false, Some(CellShape::Pot | CellShape::Encoder | CellShape::Jack)) => {
                    CellTextPath::Face
                }
            };

            assert_eq!(
                painted, expected,
                "{what} ({token}): the painter must draw the face this pin expects"
            );
            assert_eq!(
                label_fit_path(comp, element),
                painted,
                "{what} ({token}): the fit must measure the box the painter labels"
            );
            // Both sides really are the same cell, so the agreement is not
            // between a faceplate cell and some other one.
            let scale = crate::physical::PHYSICAL_POINTS_PER_MM * f64::from(app.physical_zoom);
            assert!(
                (f64::from(cell.rect.width()) - element.rect_mm.w_mm * scale).abs() < 0.1,
                "{what} ({token}): the fit sizes the cell the spec draws"
            );
        }
    }

    #[test]
    fn neither_a_patch_nor_an_inventory_still_draws_nothing() {
        let mut app = App::new();
        assert!(app.patch.is_none());
        assert!(app.physical_rack_spec.rows.is_empty());

        assert!(app.physical_chain_and_rack().is_none());
        assert!(app.physical_rack_for_fit().is_none());
        assert_eq!(
            app.physical_overflow(Rect::new(0, 0, 640, 520)),
            (false, false)
        );

        let (w, h) = pane_points(LABEL_FIT_PANE);
        assert!(!app.fit_physical_view(w, h), "nothing to fit");
        assert!(!app.fit_physical_view_rack(w, h), "nothing to fit");
        assert_eq!(app.physical_zoom, 1.0, "the view state is untouched");
        assert_eq!(app.physical_fit_zoom, None);
        assert_eq!(app.physical_fit_mode, None);
        assert_eq!(app.physical_status_hint(), None);
    }
}
