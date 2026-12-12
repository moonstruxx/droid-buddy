//! Persistent user preferences (`theme`, `[labels]`, `[latency]`, `[physical]`
//! and `[physical.rack]`, `[plugins]`, `[layout]`, `[graph]`) stored in
//! `config.toml` under the platform data directory (`platform::config_dir`).
//! Loaded once at startup, before the terminal UI initializes (design decision 5).
//!
//! This module stays decoupled from the theme catalog: canonical name
//! resolution is injected as a function reference, so name-catalog
//! validation can be wired to `theme.rs` at the call site.

use std::collections::HashMap;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[cfg(test)]
use crate::platform::APP_DIR_NAME;

pub const DEFAULT_THEME: &str = "classic";
pub const DEFAULT_LAYERS_ENABLED: bool = true;
pub const DEFAULT_MAX_SHIFT_LAYER: u8 = 4;
pub const MIN_SHIFT_LAYER: u8 = 1;
pub const MAX_SHIFT_LAYER: u8 = 8;

/// Performance-view callout scale under `[labels]` (view-maximize-and-
/// performance-labels D6): a multiplier on the 14 pt reference, where 1.0 at
/// 100 % zoom is today's picture. Clamped to `MIN_PERFORMANCE_SCALE..=`
/// `MAX_PERFORMANCE_SCALE` on load and save; absent means 1.0.
pub const DEFAULT_PERFORMANCE_SCALE: f64 = 1.0;
pub const MIN_PERFORMANCE_SCALE: f64 = 0.5;
pub const MAX_PERFORMANCE_SCALE: f64 = 4.0;

/// Physical-view defaults, matching the `App::new` initial state so an
/// absent `[physical]` section keeps the out-of-box presentation.
pub const DEFAULT_PHYSICAL_SHOW_SKELETON: bool = false;
pub const DEFAULT_PHYSICAL_ZOOM: f64 = 1.0;
/// Pan-origin default (`physical_offset: (0.0, 0.0)` in `App`).
pub const DEFAULT_PHYSICAL_OFFSET: f64 = 0.0;
/// Zoom floor/ceiling — the supported range of the true-1:1 baseline
/// (module-ui-labels D5): `[physical] zoom` sanitisation and the runtime clamp
/// share `physical::ZOOM_MIN`/`ZOOM_MAX` so the two can never disagree.
pub const MIN_PHYSICAL_ZOOM: f64 = crate::physical::ZOOM_MIN;
pub const MAX_PHYSICAL_ZOOM: f64 = crate::physical::ZOOM_MAX;

/// Marker naming the scale baseline a stored `[physical] zoom` was expressed
/// against (module-ui-labels D13). Configs written before true 1:1 lack it, so
/// their zoom is ignored once (the view opens fitted); `save_to_dir` writes the
/// marker, after which a stored zoom is honoured. The field is additive: an old
/// config stays valid and a hand-written one without the marker simply gets one
/// fit.
pub const PHYSICAL_ZOOM_BASELINE: u32 = 2;

/// Plugin-loading default under `[plugins]`: enabled by default, no directory
/// override (the standard XDG plugins dir applies).
pub const DEFAULT_PLUGINS_ENABLED: bool = true;

/// Graph-arrangement defaults under `[layout]` (graph-column-layout D5): the
/// sections arrangement (the aspect-aware wrapped-lane solver) is the
/// out-of-box default; `column` and `force` stay reachable via the toggle.
/// Sections is the default because it is the only arrangement that consumes
/// the live graph-pane aspect (`graph-view-aspect-and-zoom` 1.7) — the column
/// path stacks one depth per column and produced a ~0.01-aspect ribbon on the
/// default view.
pub const DEFAULT_LAYOUT_MODE: LayoutMode = LayoutMode::Sections;
/// Within-column ordering default: strict slot order (nthelper style); the
/// barycenter crossing-minimization sweeps are opt-in.
pub const DEFAULT_LAYOUT_ORDERING: LayoutOrdering = LayoutOrdering::Strict;
/// Default slice spring stiffness for sections mode: the layout solver's own
/// tuned default (`layout::DEFAULT_SLICE_K`) is the single source of truth.
pub const DEFAULT_SLICE_FORCE: f32 = crate::layout::DEFAULT_SLICE_K;
/// Default section-hole spring stiffness for sections mode: the layout solver's
/// own tuned default (`layout::DEFAULT_SECTION_HOLE_K`) is the single source of
/// truth, so the app's sections solve matches the solver's tuned strength.
pub const DEFAULT_SECTION_FORCE: f32 = crate::layout::DEFAULT_SECTION_HOLE_K;

/// Same-type node grouping defaults under `[graph]` (graph-same-type-grouping):
/// nodes whose circuit type occurs at least `min_group_size` times collapse into
/// one type group out of the box; an absent table keeps that behaviour.
pub const DEFAULT_GRAPH_GROUP_ENABLED: bool = true;
/// Instance count at which one circuit type groups by default.
pub const DEFAULT_MIN_GROUP_SIZE: usize = 5;
/// Smallest accepted `min_group_size`: a group of one is just the node itself.
pub const MIN_GROUP_SIZE: usize = 2;
/// Largest accepted `min_group_size`, so a stray digit cannot group everything.
pub const MAX_GROUP_SIZE: usize = 64;
/// Grouping policy default under `[graph]`: every circuit of a type is one group
/// (graph-same-type-grouping D2).
pub const DEFAULT_GROUP_BY: GroupBy = GroupBy::Type;

const CONFIG_FILE_NAME: &str = "config.toml";

fn default_theme() -> String {
    DEFAULT_THEME.to_string()
}

fn default_layers_enabled() -> bool {
    DEFAULT_LAYERS_ENABLED
}

fn default_max_shift_layer() -> u8 {
    DEFAULT_MAX_SHIFT_LAYER
}

fn default_performance_scale() -> f64 {
    DEFAULT_PERFORMANCE_SCALE
}

fn default_show_skeleton() -> bool {
    DEFAULT_PHYSICAL_SHOW_SKELETON
}

fn default_physical_zoom() -> f64 {
    DEFAULT_PHYSICAL_ZOOM
}

fn default_physical_offset() -> f64 {
    DEFAULT_PHYSICAL_OFFSET
}

fn default_plugins_enabled() -> bool {
    DEFAULT_PLUGINS_ENABLED
}

fn default_layout_mode() -> LayoutMode {
    DEFAULT_LAYOUT_MODE
}

fn default_layout_ordering() -> LayoutOrdering {
    DEFAULT_LAYOUT_ORDERING
}

fn default_slice_force() -> f32 {
    DEFAULT_SLICE_FORCE
}

fn default_section_force() -> f32 {
    DEFAULT_SECTION_FORCE
}

fn default_graph_enabled() -> bool {
    DEFAULT_GRAPH_GROUP_ENABLED
}

fn default_min_group_size() -> usize {
    DEFAULT_MIN_GROUP_SIZE
}

fn default_group_by() -> GroupBy {
    DEFAULT_GROUP_BY
}

/// Per-label configuration under `[labels]`.
///
/// `performance_scale` is a float, so `Eq` is intentionally not derived; its
/// consumers compare with `PartialEq` only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Labels {
    #[serde(default = "default_layers_enabled")]
    pub layers_enabled: bool,
    #[serde(default = "default_max_shift_layer")]
    pub max_shift_layer: u8,
    /// Base size multiplier for the performance view's callouts: the
    /// `Shift`+`+`/`-` knob, read by `gui::physical::performance_overlay` to
    /// scale the 14 pt reference. Clamped to 0.5..=4.0 on load and save; absent
    /// means 1.0, so 100 % zoom with 100 % scale is the compact presentation.
    #[serde(default = "default_performance_scale")]
    pub performance_scale: f64,
}

impl Default for Labels {
    fn default() -> Self {
        Self {
            layers_enabled: default_layers_enabled(),
            max_shift_layer: default_max_shift_layer(),
            performance_scale: default_performance_scale(),
        }
    }
}

/// Clamp a stored scale into the supported range. A non-finite value (`toml`
/// accepts `nan`/`inf`) is not a scale at all and resets to 1.0 rather than
/// poisoning every label size downstream.
fn clamp_performance_scale(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(MIN_PERFORMANCE_SCALE, MAX_PERFORMANCE_SCALE)
    } else {
        DEFAULT_PERFORMANCE_SCALE
    }
}

/// Label presentation for the module UI (module-ui-labels D10/D12): `off` draws
/// in-cell labels only, `auto` annotates exactly the elements whose in-cell label
/// is clipped, and `on` annotates every addressed element that carries a label.
/// Default `auto`; unknown values in the file warn once on stderr and fall back
/// to `auto`, mirroring [`LayoutMode`]'s handling.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LabelPresentation {
    Off,
    #[default]
    Auto,
    On,
}

impl LabelPresentation {
    /// The persisted and displayed name (`off` / `auto` / `on`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Auto => "auto",
            Self::On => "on",
        }
    }

    /// The next presentation in `off` → `auto` → `on` → `off` (D6's `a` key).
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Auto,
            Self::Auto => Self::On,
            Self::On => Self::Off,
        }
    }
}

impl<'de> Deserialize<'de> for LabelPresentation {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Ok(match raw.as_str() {
            "off" => Self::Off,
            "auto" => Self::Auto,
            "on" => Self::On,
            other => {
                eprintln!(
                    "warning: unknown label presentation \"{other}\"; valid choices: off, auto, on"
                );
                Self::Auto
            }
        })
    }
}

/// Per-circuit latency overrides under `[latency]`.
///
/// Keys are DROID circuit names; values override the ramsize-proportional
/// per-circuit `AVG` in `latency::CostModel`. Empty or absent means the
/// heuristic default applies.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Latency {
    #[serde(default)]
    pub per_circuit: HashMap<String, f32>,
}

/// View defaults under `[physical]` plus the rack/case definition under
/// `[physical.rack]` (design D12). Field defaults mirror the physical-view
/// state `App::new` starts with (skeleton off, zoom 1.0, pan origin); an
/// absent table leaves the out-of-box view untouched. The rack reuses
/// `physical::RackSpec` directly (one source of truth for the schema); empty
/// `rack.rows` means "no rack configured" and packs the default single-row
/// case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Physical {
    #[serde(default = "default_show_skeleton")]
    pub show_skeleton: bool,
    /// Label presentation (D10): `off` / `auto` / `on`; absent means `auto`.
    #[serde(default)]
    pub labels: LabelPresentation,
    #[serde(default = "default_physical_zoom")]
    pub zoom: f64,
    /// Scale baseline the stored `zoom` is relative to (D13). Absent on configs
    /// written before the true-1:1 rebaseline; `save_to_dir` stamps the current
    /// value so the reset happens exactly once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom_baseline: Option<u32>,
    /// Pan offset in points; negative values reveal content above/left.
    #[serde(default = "default_physical_offset")]
    pub offset_x: f64,
    #[serde(default = "default_physical_offset")]
    pub offset_y: f64,
    #[serde(default)]
    pub rack: crate::physical::RackSpec,
}

impl Default for Physical {
    fn default() -> Self {
        Self {
            show_skeleton: default_show_skeleton(),
            labels: LabelPresentation::default(),
            zoom: default_physical_zoom(),
            zoom_baseline: None,
            offset_x: default_physical_offset(),
            offset_y: default_physical_offset(),
            rack: crate::physical::RackSpec::default(),
        }
    }
}

impl Physical {
    /// True when the stored zoom was written against the current true-1:1
    /// baseline (module-ui-labels D13). Only then may the app seed it; a legacy
    /// value is ignored once and the view opens fitted.
    pub fn zoom_baseline_is_current(&self) -> bool {
        self.zoom_baseline == Some(PHYSICAL_ZOOM_BASELINE)
    }
}

/// Plugin-loading configuration under `[plugins]`.
///
/// `dir` overrides the plugin directory; `None` selects the standard plugin
/// dir resolved by `plugin::discover_plugins` (`plugins/` under
/// `platform::config_dir`). `enabled = false` disables plugin loading
/// entirely.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plugins {
    /// Directory override, kept as written. Read via [`Plugins::plugins_dir`],
    /// which applies the data-directory rule (non-absolute values treated as
    /// unset).
    #[serde(default)]
    pub dir: Option<PathBuf>,
    #[serde(default = "default_plugins_enabled")]
    pub enabled: bool,
}

impl Default for Plugins {
    fn default() -> Self {
        Self {
            dir: None,
            enabled: default_plugins_enabled(),
        }
    }
}

impl Plugins {
    /// Resolved directory override: the configured absolute `dir`, or `None`
    /// when absent (caller falls back to the platform plugins dir). A
    /// non-absolute configured value is treated as unset, mirroring the
    /// data-directory rule in `platform::config_dir_from` (silent, no
    /// warning).
    pub fn plugins_dir(&self) -> Option<&Path> {
        self.dir.as_deref().filter(|path| path.is_absolute())
    }
}

/// Graph-arrangement mode under `[layout]` (graph-column-layout D5): the
/// deterministic column arrangement, the force-directed solver, or the
/// sections solver (joint black-hole solve). Unknown values in the file warn
/// once on stderr and fall back to [`DEFAULT_LAYOUT_MODE`]; the manual
/// `Deserialize` keeps the rest of the file loadable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LayoutMode {
    Column,
    Force,
    Sections,
}

impl<'de> Deserialize<'de> for LayoutMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Ok(match raw.as_str() {
            "column" => Self::Column,
            "force" => Self::Force,
            "sections" => Self::Sections,
            other => {
                eprintln!("warning: unknown layout mode \"{other}\"; valid choices: column, force, sections");
                DEFAULT_LAYOUT_MODE
            }
        })
    }
}

/// Within-column ordering under `[layout]` (graph-column-layout D5): strict
/// slot order, barycenter crossing-minimization sweeps, or patch order (keeps
/// banner-group members vertically contiguous). Unknown values in the file
/// warn once on stderr and fall back to [`LayoutOrdering::Strict`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LayoutOrdering {
    Strict,
    Barycenter,
    PatchOrder,
}

impl<'de> Deserialize<'de> for LayoutOrdering {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Ok(match raw.as_str() {
            "strict" => Self::Strict,
            "barycenter" => Self::Barycenter,
            "patch" => Self::PatchOrder,
            other => {
                eprintln!(
                    "warning: unknown layout ordering \"{other}\"; valid choices: strict, barycenter, patch"
                );
                Self::Strict
            }
        })
    }
}

/// Graph-arrangement preferences under `[layout]` (graph-column-layout D5).
///
/// `mode` picks the default arrangement (the deterministic column layout, the
/// force solver, or the sections solver); `ordering` picks the within-column
/// order on the column path (strict slot order, barycenter sweeps, or patch
/// order). `slice_force` and `section_force` control the slice-spring and
/// section-hole-spring stiffness in sections mode. Unknown values warn once on
/// stderr and fall back to the defaults; the enum types make invalid values
/// unrepresentable, so no clamp-on-save is needed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default = "default_layout_mode")]
    pub mode: LayoutMode,
    #[serde(default = "default_layout_ordering")]
    pub ordering: LayoutOrdering,
    #[serde(default = "default_slice_force")]
    pub slice_force: f32,
    #[serde(default = "default_section_force")]
    pub section_force: f32,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            mode: default_layout_mode(),
            ordering: default_layout_ordering(),
            slice_force: default_slice_force(),
            section_force: default_section_force(),
        }
    }
}

/// Grouping policy under `[graph]` (graph-same-type-grouping D2): `type` collapses
/// every circuit of a kind into one group wherever it is drawn, `run` groups only
/// same-type circuits drawn next to each other or a couple of cables apart, so a
/// group keeps a positional meaning. Unknown values in the file warn once on
/// stderr and fall back to [`GroupBy::Type`]; the manual `Deserialize` keeps the
/// rest of the file loadable.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupBy {
    #[default]
    Type,
    Run,
}

impl<'de> Deserialize<'de> for GroupBy {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Ok(match raw.as_str() {
            "type" => Self::Type,
            "run" => Self::Run,
            other => {
                eprintln!("warning: unknown grouping policy \"{other}\"; valid choices: type, run");
                Self::Type
            }
        })
    }
}

/// Same-type node grouping preferences under `[graph]`
/// (graph-same-type-grouping).
///
/// `group_enabled` turns grouping on or off as a whole; `min_group_size` is the
/// instance count at which one circuit type collapses into a single group node;
/// `group_by` picks whether a group means a kind ([`GroupBy::Type`], the default)
/// or a place ([`GroupBy::Run`]). The range is enforced by clamp on load and on
/// save, so an out-of-range value in the file becomes the nearest bound and a save
/// writes the clamped value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Graph {
    #[serde(default = "default_graph_enabled")]
    pub group_enabled: bool,
    #[serde(default = "default_min_group_size")]
    pub min_group_size: usize,
    #[serde(default = "default_group_by")]
    pub group_by: GroupBy,
}

impl Default for Graph {
    fn default() -> Self {
        Self {
            group_enabled: default_graph_enabled(),
            min_group_size: default_min_group_size(),
            group_by: default_group_by(),
        }
    }
}

/// v1 settings schema. Unknown keys in the file are ignored by serde
/// (forward-compatible with future versions). `Eq` is intentionally not
/// derived: `[latency] per_circuit` holds `f32`, which is not `Eq`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default)]
    pub labels: Labels,
    #[serde(default)]
    pub latency: Latency,
    #[serde(default)]
    pub physical: Physical,
    #[serde(default)]
    pub plugins: Plugins,
    #[serde(default)]
    pub layout: Layout,
    #[serde(default)]
    pub graph: Graph,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            labels: Labels::default(),
            latency: Latency::default(),
            physical: Physical::default(),
            plugins: Plugins::default(),
            layout: Layout::default(),
            graph: Graph::default(),
        }
    }
}

/// Catalog hook injected by the caller: maps a raw theme string to its
/// canonical name, or `None` when the value is unknown.
pub type ThemeCanonicalizer<'a> = &'a dyn Fn(&str) -> Option<&'static str>;

/// Resolve the config directory from explicit environment values so tests
/// never touch process env. A thin delegation to
/// [`crate::platform::config_dir_from`], which owns the platform rule.
pub fn config_dir(
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
    appdata: Option<&OsStr>,
) -> Option<PathBuf> {
    crate::platform::config_dir_from(xdg_config_home, home, appdata)
}

/// Full path of the user's config file, or `None` when no home directory
/// can be determined.
fn config_file_path() -> Option<PathBuf> {
    let dir = config_dir(
        env::var_os("XDG_CONFIG_HOME").as_deref(),
        env::var_os("HOME").as_deref(),
        env::var_os("APPDATA").as_deref(),
    )?;
    Some(dir.join(CONFIG_FILE_NAME))
}

/// Load settings from the discovered user config path. Missing file or
/// directory silently yields defaults; malformed TOML and unknown theme
/// names warn once on stderr and yield defaults.
pub fn load(canonicalize: ThemeCanonicalizer<'_>, catalog: &[&str]) -> Settings {
    match config_file_path() {
        Some(path) => load_from(&path, canonicalize, catalog),
        None => Settings::default(),
    }
}

/// Load settings from an explicit file path (injection point for tests).
///
/// Warn-once contract: each call warns at most once per issue (malformed
/// TOML, unknown theme, unknown layout value) — the loader runs exactly once
/// per process at startup.
pub fn load_from(path: &Path, canonicalize: ThemeCanonicalizer<'_>, catalog: &[&str]) -> Settings {
    // Any read error (missing file/dir being the normal fresh-machine
    // case) falls back to defaults without ceremony.
    let Ok(raw) = fs::read_to_string(path) else {
        return Settings::default();
    };
    let mut settings: Settings = match toml::from_str(&raw) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!(
                "warning: ignoring malformed config file {}: {err}",
                path.display()
            );
            return Settings::default();
        }
    };
    if let Some(canonical) = canonicalize(&settings.theme) {
        settings.theme = canonical.to_string();
    } else {
        eprintln!(
            "warning: unknown theme \"{}\" in {}; valid choices: {}",
            settings.theme,
            path.display(),
            catalog.join(", ")
        );
        settings.theme = DEFAULT_THEME.to_string();
    }
    settings.labels.max_shift_layer = settings
        .labels
        .max_shift_layer
        .clamp(MIN_SHIFT_LAYER, MAX_SHIFT_LAYER);
    settings.labels.performance_scale = clamp_performance_scale(settings.labels.performance_scale);
    settings.graph.min_group_size = settings
        .graph
        .min_group_size
        .clamp(MIN_GROUP_SIZE, MAX_GROUP_SIZE);
    sanitize_physical(&mut settings.physical);
    settings
}

/// Clamp view/rack values to the model's valid domain on the way in: zoom to
/// the preset ladder, mount widths to non-negative, row dimensions off their
/// degenerate floors (`RackSpec::default_case` also floors `he` at 1), and each
/// row inventory into canonical keys. Row overrides are validated at pack time,
/// so `assign` is left untouched.
fn sanitize_physical(physical: &mut Physical) {
    physical.zoom = physical.zoom.clamp(MIN_PHYSICAL_ZOOM, MAX_PHYSICAL_ZOOM);
    physical.rack.top_mount_te = physical.rack.top_mount_te.max(0.0);
    physical.rack.side_mount_te = physical.rack.side_mount_te.max(0.0);
    for row in &mut physical.rack.rows {
        row.he = row.he.max(1);
        row.hp = row.hp.max(1.0);
        sanitize_row_modules(row);
    }
}

/// Rewrite one row's inventory into the single spelling the rack understands:
/// keep every entry `ModuleKey::parse` accepts, re-emitted from the parsed key,
/// and drop the rest.
///
/// Re-emitting rather than merely trimming the raw text is what makes
/// load -> save -> load a fixed point: the stored form is already canonical, so
/// re-reading a saved file cannot drift, and an alias such as "CV I/O" is
/// written back as `master 1`. Entries the parser rejects are dropped instead
/// of failing the load — a bad entry costs one module, not the whole config.
fn sanitize_row_modules(row: &mut crate::physical::RackRow) {
    row.modules = row
        .modules
        .iter()
        .filter_map(|entry| crate::physical::ModuleKey::parse(entry))
        .map(|key| format!("{} {}", key.controller, key.instance))
        .collect();
}

/// Save settings to the discovered user config path.
pub fn save(settings: &Settings) -> io::Result<()> {
    let dir = config_dir(
        env::var_os("XDG_CONFIG_HOME").as_deref(),
        env::var_os("HOME").as_deref(),
        env::var_os("APPDATA").as_deref(),
    )
    .ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "cannot determine the platform data directory (XDG_CONFIG_HOME, HOME or APPDATA)",
        )
    })?;
    save_to_dir(&dir, settings)
}

/// Atomically write `settings` as `config.toml` inside `dir`, creating the
/// directory tree on demand: serialize into a sibling temp file, then
/// rename over the target (atomic on POSIX, design Decision 6).
pub fn save_to_dir(dir: &Path, settings: &Settings) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut normalized = settings.clone();
    normalized.labels.max_shift_layer = normalized
        .labels
        .max_shift_layer
        .clamp(MIN_SHIFT_LAYER, MAX_SHIFT_LAYER);
    normalized.labels.performance_scale =
        clamp_performance_scale(normalized.labels.performance_scale);
    normalized.graph.min_group_size = normalized
        .graph
        .min_group_size
        .clamp(MIN_GROUP_SIZE, MAX_GROUP_SIZE);
    sanitize_physical(&mut normalized.physical);
    // D13: stamp the baseline on every save, so a legacy config is migrated
    // exactly once and later runs honour the stored zoom.
    normalized.physical.zoom_baseline = Some(PHYSICAL_ZOOM_BASELINE);
    let body = toml::to_string(&normalized)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))?;
    let target = dir.join(CONFIG_FILE_NAME);
    let tmp = dir.join(format!("{CONFIG_FILE_NAME}.tmp"));
    fs::write(&tmp, body)?;
    if let Err(err) = fs::rename(&tmp, &target) {
        // Best-effort cleanup so a failed write leaves no stray temp file.
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    const TEST_CATALOG: [&str; 3] = ["classic", "terminal", "mono"];

    /// Stand-in for `theme.rs`'s canonical lookup: case-insensitive with
    /// `-`/`_`/space treated as equivalent separators.
    fn test_canonical(name: &str) -> Option<&'static str> {
        let normalized = name.to_lowercase().replace(['-', '_', ' '], "");
        TEST_CATALOG.iter().copied().find(|c| *c == normalized)
    }

    fn load_at(dir: &TempDir) -> Settings {
        load_from(
            &dir.path().join(APP_DIR_NAME).join(CONFIG_FILE_NAME),
            &test_canonical,
            &TEST_CATALOG,
        )
    }

    #[test]
    fn missing_file_returns_defaults_silently() {
        let dir = TempDir::new().unwrap();
        assert_eq!(load_at(&dir), Settings::default());
    }

    #[test]
    fn missing_directory_returns_defaults_silently() {
        let dir = TempDir::new().unwrap();
        let deep_missing = dir.path().join("no").join("such").join("dir");
        assert_eq!(
            load_from(
                &deep_missing.join(CONFIG_FILE_NAME),
                &test_canonical,
                &TEST_CATALOG,
            ),
            Settings::default()
        );
    }

    #[test]
    #[cfg(not(windows))]
    fn xdg_config_home_override_honored() {
        let result = config_dir(
            Some(OsStr::new("/custom/xdg")),
            Some(OsStr::new("/user-home")),
            None,
        );
        assert_eq!(result, Some(PathBuf::from("/custom/xdg/droid-tui")));
    }

    #[test]
    #[cfg(windows)]
    fn appdata_override_honored_over_xdg_and_home() {
        let result = config_dir(
            Some(OsStr::new(r"C:\custom\xdg")),
            Some(OsStr::new(r"C:\Users\user")),
            Some(OsStr::new(r"C:\Users\user\AppData\Roaming")),
        );
        assert_eq!(
            result,
            Some(PathBuf::from(r"C:\Users\user\AppData\Roaming").join("droid-tui"))
        );
    }

    #[test]
    #[cfg(not(windows))]
    fn xdg_unset_falls_back_to_home_dot_config() {
        let result = config_dir(None, Some(OsStr::new("/user-home")), None);
        assert_eq!(result, Some(PathBuf::from("/user-home/.config/droid-tui")));
    }

    #[test]
    #[cfg(windows)]
    fn appdata_unset_falls_back_to_home_dot_config() {
        let result = config_dir(None, Some(OsStr::new(r"C:\Users\user")), None);
        assert_eq!(
            result,
            Some(
                PathBuf::from(r"C:\Users\user")
                    .join(".config")
                    .join("droid-tui")
            )
        );
    }

    #[test]
    #[cfg(not(windows))]
    fn relative_xdg_value_treated_as_unset() {
        let result = config_dir(
            Some(OsStr::new("rel/path")),
            Some(OsStr::new("/user-home")),
            None,
        );
        assert_eq!(result, Some(PathBuf::from("/user-home/.config/droid-tui")));
    }

    #[test]
    #[cfg(windows)]
    fn xdg_is_ignored_on_windows_even_when_absolute() {
        // Windows resolves `%APPDATA%` then `$HOME`; an XDG value, absolute or
        // not, never selects the directory.
        let result = config_dir(
            Some(OsStr::new(r"C:\custom\xdg")),
            Some(OsStr::new(r"C:\Users\user")),
            None,
        );
        assert_eq!(
            result,
            Some(
                PathBuf::from(r"C:\Users\user")
                    .join(".config")
                    .join("droid-tui")
            )
        );
    }

    #[test]
    fn no_home_means_no_config_path() {
        assert_eq!(config_dir(None, None, None), None);
        assert_eq!(config_dir(Some(OsStr::new("")), None, None), None);
    }

    #[test]
    fn all_user_stores_resolve_under_one_application_directory() {
        let xdg = Some(OsStr::new("/custom/xdg"));
        let home = Some(OsStr::new("/user-home"));
        let appdata = Some(OsStr::new(r"C:\Users\user\AppData\Roaming"));
        let dir = crate::platform::config_dir_from(xdg, home, appdata)
            .expect("injected environment resolves");
        assert_eq!(
            dir.file_name(),
            Some(OsStr::new(crate::platform::APP_DIR_NAME))
        );

        assert_eq!(config_dir(xdg, home, appdata), Some(dir.clone()));
        assert_eq!(
            crate::app::labels_file_path_from(xdg, home, appdata),
            Some(dir.join("labels.toml"))
        );
        assert_eq!(
            crate::favorites::favourites_file_path_from(xdg, home, appdata),
            Some(dir.join("favourites.toml"))
        );
        assert_eq!(
            crate::plugin::plugin_dir_from(xdg, home, appdata),
            Some(dir.join("plugins"))
        );
    }

    #[test]
    fn no_environment_means_no_store_paths() {
        assert_eq!(config_dir(None, None, None), None);
        assert_eq!(crate::app::labels_file_path_from(None, None, None), None);
        assert_eq!(
            crate::favorites::favourites_file_path_from(None, None, None),
            None
        );
        assert_eq!(crate::plugin::plugin_dir_from(None, None, None), None);
    }

    #[test]
    fn broken_toml_falls_back_to_defaults() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join(CONFIG_FILE_NAME), "theme = [not valid").unwrap();
        assert_eq!(load_at(&dir), Settings::default());
    }

    #[test]
    fn unknown_theme_name_falls_back_to_default() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join(CONFIG_FILE_NAME), "theme = \"bogus\"").unwrap();
        assert_eq!(load_at(&dir), Settings::default());
    }

    #[test]
    fn empty_theme_name_falls_back_to_default() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join(CONFIG_FILE_NAME), "theme = \"\"").unwrap();
        assert_eq!(load_at(&dir), Settings::default());
    }

    #[test]
    fn known_theme_canonicalized_case_insensitively() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join(CONFIG_FILE_NAME), "theme = \"TERMINAL\"").unwrap();
        assert_eq!(load_at(&dir).theme, "terminal");
    }

    #[test]
    fn unknown_keys_ignored_and_known_keys_still_apply() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "# future setting\nfuture_key = 42\ntheme = \"mono\"\n",
        )
        .unwrap();
        assert_eq!(load_at(&dir).theme, "mono");
    }

    #[test]
    fn missing_theme_key_defaults_without_warning_path() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join(CONFIG_FILE_NAME), "[other]\nkey = 1\n").unwrap();
        assert_eq!(load_at(&dir), Settings::default());
    }

    #[test]
    fn save_round_trips_through_load() {
        let dir = TempDir::new().unwrap();
        save_to_dir(
            dir.path(),
            &Settings {
                theme: "mono".to_string(),
                labels: Labels::default(),
                latency: Latency::default(),
                physical: Physical::default(),
                plugins: Plugins::default(),
                layout: Layout::default(),
                graph: Graph::default(),
            },
        )
        .unwrap();
        let loaded = load_from(
            &dir.path().join(CONFIG_FILE_NAME),
            &test_canonical,
            &TEST_CATALOG,
        );
        assert_eq!(loaded.theme, "mono");
    }

    #[test]
    fn save_creates_missing_directory_tree() {
        let dir = TempDir::new().unwrap();
        let nested = dir.path().join("a").join("b");
        save_to_dir(&nested, &Settings::default()).unwrap();
        assert!(nested.join(CONFIG_FILE_NAME).is_file());
    }

    #[test]
    fn save_replaces_existing_file_and_leaves_no_temp_file() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join(CONFIG_FILE_NAME);
        std::fs::write(&target, "theme = \"classic\"\nstale = true\n").unwrap();
        save_to_dir(
            dir.path(),
            &Settings {
                theme: "terminal".to_string(),
                labels: Labels::default(),
                latency: Latency::default(),
                physical: Physical::default(),
                plugins: Plugins::default(),
                layout: Layout::default(),
                graph: Graph::default(),
            },
        )
        .unwrap();
        let loaded = load_from(&target, &test_canonical, &TEST_CATALOG);
        assert_eq!(loaded.theme, "terminal");
        assert!(!dir.path().join(format!("{CONFIG_FILE_NAME}.tmp")).exists());
    }

    #[test]
    fn saved_output_is_valid_toml_containing_theme() {
        let dir = TempDir::new().unwrap();
        save_to_dir(dir.path(), &Settings::default()).unwrap();
        let body = std::fs::read_to_string(dir.path().join(CONFIG_FILE_NAME)).unwrap();
        assert!(body.contains("theme = \"classic\""));
    }

    // ── label-management 5.1: [labels] clamp / disabled / round-trip ──

    #[test]
    fn labels_defaults_when_table_missing() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join(CONFIG_FILE_NAME), "theme = \"mono\"\n").unwrap();
        let loaded = load_at(&dir);
        assert!(loaded.labels.layers_enabled);
        assert_eq!(loaded.labels.max_shift_layer, 4);
        assert_eq!(loaded.theme, "mono");
    }

    #[test]
    fn labels_defaults_when_file_empty() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join(CONFIG_FILE_NAME), "").unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.labels, Labels::default());
    }

    #[test]
    fn max_shift_layer_clamped_on_load() {
        for (raw, expected) in [(0, 1), (1, 1), (4, 4), (8, 8), (20, 8), (255, 8)] {
            let dir = TempDir::new().unwrap();
            let cfg_dir = dir.path().join(APP_DIR_NAME);
            std::fs::create_dir_all(&cfg_dir).unwrap();
            std::fs::write(
                cfg_dir.join(CONFIG_FILE_NAME),
                format!("theme = \"classic\"\n[labels]\nmax_shift_layer = {raw}\n"),
            )
            .unwrap();
            let loaded = load_at(&dir);
            assert_eq!(
                loaded.labels.max_shift_layer, expected,
                "raw {raw} should clamp to {expected}"
            );
        }
    }

    #[test]
    fn layers_enabled_round_trips_and_preserves_clamp() {
        let dir = TempDir::new().unwrap();
        save_to_dir(
            dir.path(),
            &Settings {
                theme: "classic".to_string(),
                labels: Labels {
                    layers_enabled: false,
                    max_shift_layer: 20,
                    ..Labels::default()
                },
                latency: Latency::default(),
                physical: Physical::default(),
                plugins: Plugins::default(),
                layout: Layout::default(),
                graph: Graph::default(),
            },
        )
        .unwrap();
        let loaded = load_from(
            &dir.path().join(CONFIG_FILE_NAME),
            &test_canonical,
            &TEST_CATALOG,
        );
        assert!(!loaded.labels.layers_enabled);
        assert_eq!(loaded.labels.max_shift_layer, 8);
    }

    #[test]
    fn save_clamps_max_shift_layer_zero_and_large() {
        for (raw, expected) in [(0, 1), (255, 8)] {
            let dir = TempDir::new().unwrap();
            save_to_dir(
                dir.path(),
                &Settings {
                    theme: "classic".to_string(),
                    labels: Labels {
                        layers_enabled: true,
                        max_shift_layer: raw,
                        ..Labels::default()
                    },
                    latency: Latency::default(),
                    physical: Physical::default(),
                    plugins: Plugins::default(),
                    layout: Layout::default(),
                    graph: Graph::default(),
                },
            )
            .unwrap();
            let loaded = load_from(
                &dir.path().join(CONFIG_FILE_NAME),
                &test_canonical,
                &TEST_CATALOG,
            );
            assert_eq!(loaded.labels.max_shift_layer, expected);
        }
    }

    #[test]
    fn labels_save_contains_table_and_round_trips() {
        let dir = TempDir::new().unwrap();
        let settings = Settings {
            theme: "terminal".to_string(),
            labels: Labels {
                layers_enabled: false,
                max_shift_layer: 6,
                ..Labels::default()
            },
            latency: Latency {
                per_circuit: HashMap::from([("clocktool".to_string(), 2.0)]),
            },
            physical: Physical::default(),
            plugins: Plugins::default(),
            layout: Layout::default(),
            graph: Graph::default(),
        };
        save_to_dir(dir.path(), &settings).unwrap();
        let body = std::fs::read_to_string(dir.path().join(CONFIG_FILE_NAME)).unwrap();
        assert!(body.contains("[labels]"), "body: {body}");
        assert!(body.contains("layers_enabled = false"));
        assert!(body.contains("max_shift_layer = 6"));
        let loaded = load_from(
            &dir.path().join(CONFIG_FILE_NAME),
            &test_canonical,
            &TEST_CATALOG,
        );
        assert!(!loaded.labels.layers_enabled);
        assert_eq!(loaded.labels.max_shift_layer, 6);
        assert_eq!(loaded.theme, "terminal");
    }

    #[test]
    fn unknown_labels_keys_ignored() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[labels]\nmax_shift_layer = 4\nfuture = 123\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.labels.max_shift_layer, 4);
    }

    // ── view-maximize-and-performance-labels 2.1: [labels] performance_scale ──

    #[test]
    fn performance_scale_absent_means_one() {
        // An absent key inside a present table, and an absent table, must both
        // land on the 1.0 reference (D6: the table's "absent means default" rule).
        assert_eq!(DEFAULT_PERFORMANCE_SCALE, 1.0);
        assert_eq!(Labels::default().performance_scale, 1.0);

        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[labels]\nmax_shift_layer = 6\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.labels.performance_scale, 1.0);
        assert_eq!(loaded.labels.max_shift_layer, 6, "the rest still applies");
    }

    #[test]
    fn performance_scale_clamped_on_load() {
        for (raw, expected) in [
            (0.1, 0.5),
            (0.5, 0.5),
            (1.15, 1.15),
            (4.0, 4.0),
            (12.0, 4.0),
        ] {
            let dir = TempDir::new().unwrap();
            let cfg_dir = dir.path().join(APP_DIR_NAME);
            std::fs::create_dir_all(&cfg_dir).unwrap();
            std::fs::write(
                cfg_dir.join(CONFIG_FILE_NAME),
                format!("theme = \"classic\"\n[labels]\nperformance_scale = {raw}\n"),
            )
            .unwrap();
            let loaded = load_at(&dir);
            assert_eq!(
                loaded.labels.performance_scale, expected,
                "raw {raw} should clamp to {expected}"
            );
        }
    }

    #[test]
    fn malformed_performance_scale_warns_once_and_yields_one() {
        // A wrong-type value fails the file like every other numeric setting
        // (`malformed_min_group_size_falls_back_to_default`): the loader emits
        // one "ignoring malformed config file" warning and returns defaults,
        // whose scale is 1.0. This module captures no stderr, so only the
        // fallback is asserted, as in the sibling malformed-value tests.
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[labels]\nperformance_scale = \"big\"\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded, Settings::default());
        assert_eq!(loaded.labels.performance_scale, 1.0);
    }

    #[test]
    fn performance_scale_round_trips_through_save() {
        let dir = TempDir::new().unwrap();
        let settings = Settings {
            labels: Labels {
                performance_scale: 1.15,
                ..Labels::default()
            },
            ..Settings::default()
        };
        save_to_dir(dir.path(), &settings).unwrap();
        let body = std::fs::read_to_string(dir.path().join(CONFIG_FILE_NAME)).unwrap();
        assert!(body.contains("[labels]"), "body: {body}");
        assert!(body.contains("performance_scale"), "body: {body}");
        let loaded = load_from(
            &dir.path().join(CONFIG_FILE_NAME),
            &test_canonical,
            &TEST_CATALOG,
        );
        assert_eq!(loaded.labels.performance_scale, 1.15);
    }

    #[test]
    fn save_clamps_performance_scale() {
        // The save path clamps like the load path (the `max_shift_layer` rule):
        // an out-of-range in-memory value is written as the nearest bound.
        for raw in [0.1_f64, 12.0] {
            let dir = TempDir::new().unwrap();
            save_to_dir(
                dir.path(),
                &Settings {
                    labels: Labels {
                        performance_scale: raw,
                        ..Labels::default()
                    },
                    ..Settings::default()
                },
            )
            .unwrap();
            let loaded = load_from(
                &dir.path().join(CONFIG_FILE_NAME),
                &test_canonical,
                &TEST_CATALOG,
            );
            let expected = raw.clamp(MIN_PERFORMANCE_SCALE, MAX_PERFORMANCE_SCALE);
            let body = std::fs::read_to_string(dir.path().join(CONFIG_FILE_NAME)).unwrap();
            assert!(
                body.contains(&format!("performance_scale = {expected}")),
                "raw {raw} should be written as {expected}: {body}"
            );
            assert_eq!(loaded.labels.performance_scale, expected);
        }
    }

    // ── latency-cost-model 1.1: [latency] per_circuit ──

    #[test]
    fn latency_per_circuit_parses_from_config() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[latency]\nper_circuit = { \"clocktool\" = 12.0, \"copy\" = 3.5 }\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.latency.per_circuit.get("clocktool"), Some(&12.0));
        assert_eq!(loaded.latency.per_circuit.get("copy"), Some(&3.5));
    }

    #[test]
    fn latency_absent_defaults_to_empty() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join(CONFIG_FILE_NAME), "theme = \"mono\"\n").unwrap();
        let loaded = load_at(&dir);
        assert!(loaded.latency.per_circuit.is_empty());
    }

    #[test]
    fn latency_save_round_trips_through_load() {
        let dir = TempDir::new().unwrap();
        save_to_dir(
            dir.path(),
            &Settings {
                theme: "classic".to_string(),
                labels: Labels::default(),
                latency: Latency {
                    per_circuit: HashMap::from([("clocktool".to_string(), 2.5)]),
                },
                physical: Physical::default(),
                plugins: Plugins::default(),
                layout: Layout::default(),
                graph: Graph::default(),
            },
        )
        .unwrap();
        let body = std::fs::read_to_string(dir.path().join(CONFIG_FILE_NAME)).unwrap();
        assert!(body.contains("[latency.per_circuit]"), "body: {body}");
        let loaded = load_from(
            &dir.path().join(CONFIG_FILE_NAME),
            &test_canonical,
            &TEST_CATALOG,
        );
        assert_eq!(loaded.latency.per_circuit.get("clocktool"), Some(&2.5));
    }

    // ── physical-scale-model 4.4: [physical] + [physical.rack] ──

    #[test]
    fn physical_defaults_when_tables_missing() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join(CONFIG_FILE_NAME), "theme = \"mono\"\n").unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.physical, Physical::default());
        assert!(!loaded.physical.show_skeleton);
        assert_eq!(loaded.physical.zoom, 1.0);
        assert_eq!(loaded.physical.offset_x, 0.0);
        assert_eq!(loaded.physical.offset_y, 0.0);
        assert!(loaded.physical.rack.rows.is_empty());
        assert_eq!(loaded.physical.rack.top_mount_te, 0.0);
        assert_eq!(loaded.theme, "mono");
    }

    #[test]
    fn physical_table_parses() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[physical]\nshow_skeleton = true\nzoom = 1.5\noffset_x = 2.0\noffset_y = -8.0\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert!(loaded.physical.show_skeleton);
        assert_eq!(loaded.physical.zoom, 1.5);
        assert_eq!(loaded.physical.offset_x, 2.0);
        assert_eq!(loaded.physical.offset_y, -8.0);
    }

    #[test]
    fn physical_rack_table_parses() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[physical.rack]\ntop_mount_te = 4.0\nside_mount_te = 2.0\n\
             [[physical.rack.rows]]\nhe = 3\nhp = 84.0\nlabel = \"Main\"\n\
             [[physical.rack.rows]]\nhe = 1\nhp = 24.0\n\
             [physical.rack.assign]\n\"P2B8 1\" = 0\n\"CV I/O\" = 1\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        let rack = &loaded.physical.rack;
        assert_eq!(rack.rows.len(), 2);
        assert_eq!(rack.rows[0].he, 3);
        assert_eq!(rack.rows[0].hp, 84.0);
        assert_eq!(rack.rows[0].label.as_deref(), Some("Main"));
        assert_eq!(rack.rows[1].he, 1);
        assert_eq!(rack.rows[1].hp, 24.0);
        assert_eq!(rack.rows[1].label, None);
        assert_eq!(rack.top_mount_te, 4.0);
        assert_eq!(rack.side_mount_te, 2.0);
        assert_eq!(rack.assign.get("P2B8 1"), Some(&0));
        assert_eq!(rack.assign.get("CV I/O"), Some(&1));
    }

    #[test]
    fn physical_zoom_clamped_on_load() {
        for (raw, expected) in [
            (0.1, 0.25),
            (0.25, 0.25),
            (1.5, 1.5),
            (2.0, 2.0),
            (4.0, 4.0),
            (5.0, 4.0),
        ] {
            let dir = TempDir::new().unwrap();
            let cfg_dir = dir.path().join(APP_DIR_NAME);
            std::fs::create_dir_all(&cfg_dir).unwrap();
            std::fs::write(
                cfg_dir.join(CONFIG_FILE_NAME),
                format!("theme = \"classic\"\n[physical]\nzoom = {raw}\n"),
            )
            .unwrap();
            let loaded = load_at(&dir);
            assert_eq!(
                loaded.physical.zoom, expected,
                "raw {raw} should clamp to {expected}"
            );
        }
    }

    #[test]
    fn physical_rack_sanitized_on_load() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[physical.rack]\ntop_mount_te = -4.0\nside_mount_te = -1.0\n\
             [[physical.rack.rows]]\nhe = 0\nhp = -5.0\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.physical.rack.top_mount_te, 0.0);
        assert_eq!(loaded.physical.rack.side_mount_te, 0.0);
        assert_eq!(loaded.physical.rack.rows[0].he, 1);
        assert_eq!(loaded.physical.rack.rows[0].hp, 1.0);
    }

    #[test]
    fn physical_rack_modules_sanitized_on_load() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[physical.rack]\n[[physical.rack.rows]]\nhe = 3\nhp = 84.0\n\
             modules = [\" P2B8 2 \", \"\", \"master\", \"b32 0\", \"B32 x\"]\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        // Trimmed, empty and syntactically invalid entries dropped, controller
        // lowercased, instance kept, and the alias resolved to its canonical key.
        assert_eq!(
            loaded.physical.rack.rows[0].modules,
            vec!["p2b8 2".to_string(), "master 1".to_string()]
        );
    }

    #[test]
    fn physical_rack_modules_round_trip_through_save_is_identical() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(CONFIG_FILE_NAME);
        std::fs::write(
            &path,
            "theme = \"classic\"\n[physical.rack]\n[[physical.rack.rows]]\nhe = 3\nhp = 84.0\n\
             modules = [\" P2B8 2 \", \"CV I/O\", \"b32 0\"]\n\
             [[physical.rack.rows]]\nhe = 1\nhp = 24.0\n\
             modules = [\"p8s8\"]\n",
        )
        .unwrap();
        let first = load_from(&path, &test_canonical, &TEST_CATALOG);
        save_to_dir(dir.path(), &first).unwrap();
        let second = load_from(&path, &test_canonical, &TEST_CATALOG);
        assert_eq!(second.physical.rack, first.physical.rack);
        assert_eq!(
            second.physical.rack.rows[0].modules,
            vec!["p2b8 2".to_string(), "master 1".to_string()]
        );
        assert_eq!(
            second.physical.rack.rows[1].modules,
            vec!["p8s8 1".to_string()]
        );
    }

    #[test]
    fn physical_rack_without_modules_gains_no_key_and_round_trips_byte_stable() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(CONFIG_FILE_NAME);
        std::fs::write(
            &path,
            "theme = \"classic\"\n[physical.rack]\n[[physical.rack.rows]]\nhe = 3\nhp = 84.0\n",
        )
        .unwrap();
        let first = load_from(&path, &test_canonical, &TEST_CATALOG);
        save_to_dir(dir.path(), &first).unwrap();
        let body_once = std::fs::read_to_string(&path).unwrap();
        assert!(
            !body_once.contains("modules"),
            "an inventory-free row must not gain the key: {body_once}"
        );
        let second = load_from(&path, &test_canonical, &TEST_CATALOG);
        save_to_dir(dir.path(), &second).unwrap();
        let body_twice = std::fs::read_to_string(&path).unwrap();
        assert_eq!(body_once, body_twice);
        assert_eq!(second.physical.rack, first.physical.rack);
        assert!(second.physical.rack.rows[0].modules.is_empty());
    }

    #[test]
    fn malformed_physical_rack_falls_back_to_defaults() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[physical.rack]\ntop_mount_te = \"wide\"\n",
        )
        .unwrap();
        assert_eq!(load_at(&dir), Settings::default());
    }

    #[test]
    fn existing_config_without_physical_section_loads_unchanged() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"terminal\"\n[labels]\nlayers_enabled = false\nmax_shift_layer = 6\n[latency]\nper_circuit = { \"clocktool\" = 2.5 }\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.theme, "terminal");
        assert!(!loaded.labels.layers_enabled);
        assert_eq!(loaded.labels.max_shift_layer, 6);
        assert_eq!(loaded.latency.per_circuit.get("clocktool"), Some(&2.5));
        assert_eq!(loaded.physical, Physical::default());
    }

    #[test]
    fn physical_save_round_trips_through_load() {
        let dir = TempDir::new().unwrap();
        let settings = Settings {
            theme: "classic".to_string(),
            labels: Labels::default(),
            latency: Latency::default(),
            physical: Physical {
                show_skeleton: true,
                labels: LabelPresentation::default(),
                zoom: 1.5,
                zoom_baseline: None,
                offset_x: 2.0,
                offset_y: -8.0,
                rack: crate::physical::RackSpec {
                    rows: vec![crate::physical::RackRow {
                        he: 3,
                        hp: 84.0,
                        label: Some("Main".to_string()),
                        modules: Vec::new(),
                    }],
                    top_mount_te: 4.0,
                    side_mount_te: 2.0,
                    assign: HashMap::from([("P2B8 1".to_string(), 0)]),
                },
            },
            plugins: Plugins::default(),
            layout: Layout::default(),
            graph: Graph::default(),
        };
        save_to_dir(dir.path(), &settings).unwrap();
        let body = std::fs::read_to_string(dir.path().join(CONFIG_FILE_NAME)).unwrap();
        assert!(body.contains("[physical]"), "body: {body}");
        assert!(body.contains("[physical.rack]"), "body: {body}");
        let loaded = load_from(
            &dir.path().join(CONFIG_FILE_NAME),
            &test_canonical,
            &TEST_CATALOG,
        );
        assert_eq!(loaded.physical.zoom, settings.physical.zoom);
        assert!(loaded.physical.zoom_baseline_is_current());
    }

    #[test]
    fn save_sanitizes_physical_zoom_and_rack() {
        let dir = TempDir::new().unwrap();
        save_to_dir(
            dir.path(),
            &Settings {
                theme: "classic".to_string(),
                labels: Labels::default(),
                latency: Latency::default(),
                physical: Physical {
                    show_skeleton: false,
                    labels: LabelPresentation::default(),
                    zoom: 5.0,
                    zoom_baseline: None,
                    offset_x: 0.0,
                    offset_y: 0.0,
                    rack: crate::physical::RackSpec {
                        rows: vec![crate::physical::RackRow {
                            he: 0,
                            hp: -3.0,
                            label: None,
                            modules: Vec::new(),
                        }],
                        top_mount_te: -1.0,
                        side_mount_te: 0.0,
                        assign: HashMap::new(),
                    },
                },
                plugins: Plugins::default(),
                layout: Layout::default(),
                graph: Graph::default(),
            },
        )
        .unwrap();
        let loaded = load_from(
            &dir.path().join(CONFIG_FILE_NAME),
            &test_canonical,
            &TEST_CATALOG,
        );
        assert_eq!(loaded.physical.zoom, 4.0);
        assert_eq!(loaded.physical.rack.top_mount_te, 0.0);
        assert_eq!(loaded.physical.rack.rows[0].he, 1);
        assert_eq!(loaded.physical.rack.rows[0].hp, 1.0);
    }

    // ── circuit-plugin-system 4.2: [plugins] dir / enabled ──

    #[test]
    fn plugins_defaults_when_table_missing() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join(CONFIG_FILE_NAME), "theme = \"mono\"\n").unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.plugins, Plugins::default());
        assert!(loaded.plugins.enabled);
        assert_eq!(loaded.plugins.plugins_dir(), None);
        assert_eq!(loaded.theme, "mono");
    }

    #[test]
    fn plugins_defaults_when_file_empty() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join(CONFIG_FILE_NAME), "").unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.plugins, Plugins::default());
    }

    #[test]
    fn plugins_enabled_false_parses() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[plugins]\nenabled = false\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert!(!loaded.plugins.enabled);
        assert_eq!(loaded.plugins.plugins_dir(), None);
    }

    #[test]
    fn plugins_dir_override_parses() {
        // The override rule (`is_absolute`) is platform-dependent, so inject an
        // absolute path for the target instead of a Unix-only spelling.
        let absolute = if cfg!(windows) {
            r"C:\plugins"
        } else {
            "/some/dir"
        };
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            format!("theme = \"classic\"\n[plugins]\ndir = {absolute:?}\n"),
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.plugins.plugins_dir(), Some(Path::new(absolute)));
        assert!(loaded.plugins.enabled);
    }

    #[test]
    fn plugins_relative_dir_treated_as_unset() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[plugins]\ndir = \"rel/path\"\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        // The raw value is preserved on the field; the getter applies the XDG
        // rule (non-absolute treated as unset, silently, like `config_dir`).
        assert_eq!(loaded.plugins.dir, Some(PathBuf::from("rel/path")));
        assert_eq!(loaded.plugins.plugins_dir(), None);
        assert!(loaded.plugins.enabled);
    }

    #[test]
    fn plugins_malformed_enabled_falls_back_to_defaults() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[plugins]\nenabled = \"yes\"\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded, Settings::default());
        assert_eq!(loaded.plugins, Plugins::default());
    }

    #[test]
    fn plugins_save_round_trips_through_load() {
        let dir = TempDir::new().unwrap();
        let settings = Settings {
            theme: "classic".to_string(),
            labels: Labels::default(),
            latency: Latency::default(),
            physical: Physical::default(),
            plugins: Plugins {
                dir: Some(PathBuf::from("/custom/plugins")),
                enabled: false,
            },
            layout: Layout::default(),
            graph: Graph::default(),
        };
        save_to_dir(dir.path(), &settings).unwrap();
        let body = std::fs::read_to_string(dir.path().join(CONFIG_FILE_NAME)).unwrap();
        assert!(body.contains("[plugins]"), "body: {body}");
        let loaded = load_from(
            &dir.path().join(CONFIG_FILE_NAME),
            &test_canonical,
            &TEST_CATALOG,
        );
        assert_eq!(loaded.plugins, settings.plugins);
    }

    // ── removed `[gui] graph_window`: unknown keys stay tolerated ──

    #[test]
    fn unknown_gui_table_is_ignored() {
        // The `[gui] graph_window` toggle was removed. A user config that still
        // carries it must load without error: serde ignores unknown fields.
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[gui]\ngraph_window = true\n",
        )
        .unwrap();
        assert_eq!(load_at(&dir), Settings::default());
    }

    // ── graph-column-layout 2.1: [layout] mode / ordering ──

    #[test]
    fn layout_defaults_when_table_missing() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join(CONFIG_FILE_NAME), "theme = \"mono\"\n").unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.layout, Layout::default());
        assert_eq!(loaded.layout.mode, LayoutMode::Sections);
        assert_eq!(loaded.layout.ordering, LayoutOrdering::Strict);
        assert_eq!(loaded.theme, "mono");
    }

    #[test]
    fn layout_defaults_when_file_empty() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join(CONFIG_FILE_NAME), "").unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.layout, Layout::default());
    }

    #[test]
    fn layout_mode_force_parses() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[layout]\nmode = \"force\"\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.layout.mode, LayoutMode::Force);
        assert_eq!(loaded.layout.ordering, LayoutOrdering::Strict);
    }

    #[test]
    fn layout_ordering_barycenter_parses() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[layout]\nordering = \"barycenter\"\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.layout.ordering, LayoutOrdering::Barycenter);
        assert_eq!(loaded.layout.mode, LayoutMode::Sections);
    }

    #[test]
    fn unknown_layout_mode_falls_back_to_default() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"mono\"\n[layout]\nmode = \"sideways\"\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        // Only the bad value falls back; the rest of the file still loads.
        assert_eq!(loaded.layout.mode, LayoutMode::Sections);
        assert_eq!(loaded.theme, "mono");
    }

    #[test]
    fn unknown_layout_ordering_falls_back_to_default() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[layout]\nordering = \"bogus\"\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.layout.ordering, LayoutOrdering::Strict);
        assert_eq!(loaded.layout.mode, LayoutMode::Sections);
    }

    #[test]
    fn malformed_layout_value_type_falls_back_to_defaults() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[layout]\nmode = 42\n",
        )
        .unwrap();
        // A wrong-type value fails the whole file, mirroring the `[gui]`/
        // `[physical.rack]` malformed-value precedent.
        assert_eq!(load_at(&dir), Settings::default());
    }

    #[test]
    fn layout_save_round_trips_through_load() {
        let dir = TempDir::new().unwrap();
        let settings = Settings {
            theme: "classic".to_string(),
            labels: Labels::default(),
            latency: Latency::default(),
            physical: Physical::default(),
            plugins: Plugins::default(),
            layout: Layout {
                mode: LayoutMode::Force,
                ordering: LayoutOrdering::Barycenter,
                slice_force: DEFAULT_SLICE_FORCE,
                section_force: DEFAULT_SECTION_FORCE,
            },
            graph: Graph::default(),
        };
        save_to_dir(dir.path(), &settings).unwrap();
        let body = std::fs::read_to_string(dir.path().join(CONFIG_FILE_NAME)).unwrap();
        assert!(body.contains("[layout]"), "body: {body}");
        assert!(body.contains("mode = \"force\""), "body: {body}");
        assert!(body.contains("ordering = \"barycenter\""), "body: {body}");
        let loaded = load_from(
            &dir.path().join(CONFIG_FILE_NAME),
            &test_canonical,
            &TEST_CATALOG,
        );
        assert_eq!(loaded.layout, settings.layout);
    }

    // ---- module-ui-labels 1.1 (red): widened [physical] zoom range ----

    #[test]
    fn physical_zoom_bounds_match_the_physical_module() {
        // One source of truth for the range (design D5).
        assert_eq!(MIN_PHYSICAL_ZOOM, crate::physical::ZOOM_MIN);
        assert_eq!(MAX_PHYSICAL_ZOOM, crate::physical::ZOOM_MAX);
        assert_eq!(MIN_PHYSICAL_ZOOM, 0.25);
        assert_eq!(MAX_PHYSICAL_ZOOM, 4.0);
    }

    #[test]
    fn physical_zoom_sanitisation_accepts_the_widened_range() {
        // `sanitize_physical` runs on both load and save; load exercises it.
        for (raw, expected) in [
            (0.2, 0.25),
            (0.25, 0.25),
            (1.0, 1.0),
            (4.0, 4.0),
            (5.0, 4.0),
        ] {
            let dir = TempDir::new().unwrap();
            let cfg_dir = dir.path().join(APP_DIR_NAME);
            std::fs::create_dir_all(&cfg_dir).unwrap();
            std::fs::write(
                cfg_dir.join(CONFIG_FILE_NAME),
                format!("theme = \"classic\"\n[physical]\nzoom = {raw}\n"),
            )
            .unwrap();
            let loaded = load_at(&dir);
            assert_eq!(
                loaded.physical.zoom, expected,
                "raw {raw} should sanitise to {expected}"
            );
        }
    }

    #[test]
    fn physical_zoom_baseline_resets_a_legacy_zoom_once() {
        // D13: a config written against the old baseline has no marker, so its
        // stored zoom must not be interpreted against the new one. The load
        // keeps the (sanitised) value for inspection; the app ignores it and
        // opens fitted. A save stamps the marker, after which the value is
        // honoured.
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[physical]\nzoom = 2.0\n",
        )
        .unwrap();
        let legacy = load_at(&dir);
        assert!(
            !legacy.physical.zoom_baseline_is_current(),
            "a marker-less config is a legacy baseline"
        );
        assert_eq!(legacy.physical.zoom, 2.0, "still in the supported range");

        // The next save writes the additive marker (and a re-save honours it).
        save_to_dir(&cfg_dir, &legacy).unwrap();
        let body = std::fs::read_to_string(cfg_dir.join(CONFIG_FILE_NAME)).unwrap();
        assert!(body.contains("zoom_baseline"), "marker written: {body}");
        let reloaded = load_at(&dir);
        assert!(reloaded.physical.zoom_baseline_is_current());
        assert_eq!(reloaded.physical.zoom, 2.0, "now honoured as-is");
    }

    #[test]
    fn physical_zoom_baseline_absent_serialises_cleanly() {
        // Additive marker: an unchanged default never gains a stray key until
        // something actually saves.
        assert_eq!(Physical::default().zoom_baseline, None);
        let body = toml::to_string(&Physical::default()).unwrap();
        assert!(!body.contains("zoom_baseline"), "body: {body}");
    }

    // ---- module-ui-labels 2.1 (red): [physical] label presentation ----

    #[test]
    fn label_presentation_defaults_to_auto() {
        // D10: an absent setting, the struct default, and the enum default all
        // agree on `auto`.
        assert_eq!(LabelPresentation::default(), LabelPresentation::Auto);
        assert_eq!(Physical::default().labels, LabelPresentation::Auto);
    }

    #[test]
    fn physical_labels_key_absent_defaults_to_auto() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[physical]\nzoom = 1.5\nshow_skeleton = true\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.physical.labels, LabelPresentation::Auto);
        // The rest of the table still applies.
        assert_eq!(loaded.physical.zoom, 1.5);
        assert!(loaded.physical.show_skeleton);
    }

    #[test]
    fn physical_labels_parses_the_three_modes() {
        for (raw, expected) in [
            ("off", LabelPresentation::Off),
            ("auto", LabelPresentation::Auto),
            ("on", LabelPresentation::On),
        ] {
            let dir = TempDir::new().unwrap();
            let cfg_dir = dir.path().join(APP_DIR_NAME);
            std::fs::create_dir_all(&cfg_dir).unwrap();
            std::fs::write(
                cfg_dir.join(CONFIG_FILE_NAME),
                format!("theme = \"classic\"\n[physical]\nlabels = \"{raw}\"\n"),
            )
            .unwrap();
            let loaded = load_at(&dir);
            assert_eq!(
                loaded.physical.labels, expected,
                "labels = \"{raw}\" should parse to {expected:?}"
            );
        }
    }

    #[test]
    fn physical_labels_invalid_value_falls_back_to_auto() {
        // The file's convention: an unknown enum value warns on stderr and
        // falls back to the default (`auto`), keeping the rest of the file
        // loadable.
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[physical]\nlabels = \"sometimes\"\nzoom = 1.5\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.physical.labels, LabelPresentation::Auto);
        assert_eq!(
            loaded.physical.zoom, 1.5,
            "the rest of the table still loads"
        );
    }

    #[test]
    fn physical_labels_round_trip_through_save() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        let settings = Settings {
            theme: "classic".to_string(),
            labels: Labels::default(),
            latency: Latency::default(),
            physical: Physical {
                labels: LabelPresentation::On,
                ..Physical::default()
            },
            plugins: Plugins::default(),
            layout: Layout::default(),
            graph: Graph::default(),
        };
        save_to_dir(&cfg_dir, &settings).unwrap();
        let body = std::fs::read_to_string(cfg_dir.join(CONFIG_FILE_NAME)).unwrap();
        assert!(body.contains("labels = \"on\""), "body: {body}");
        assert_eq!(load_at(&dir).physical.labels, LabelPresentation::On);
    }

    // ── graph-same-type-grouping 2.2: [graph] defaults / clamp / warn ──

    #[test]
    fn graph_defaults_when_table_missing() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join(CONFIG_FILE_NAME), "theme = \"mono\"\n").unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.graph, Graph::default());
        assert!(loaded.graph.group_enabled);
        assert_eq!(loaded.graph.min_group_size, 5);
        assert_eq!(loaded.theme, "mono");
    }

    #[test]
    fn min_group_size_clamped_on_load() {
        for (raw, expected) in [(0, 2), (1, 2), (2, 2), (5, 5), (64, 64), (200, 64)] {
            let dir = TempDir::new().unwrap();
            let cfg_dir = dir.path().join(APP_DIR_NAME);
            std::fs::create_dir_all(&cfg_dir).unwrap();
            std::fs::write(
                cfg_dir.join(CONFIG_FILE_NAME),
                format!("theme = \"classic\"\n[graph]\nmin_group_size = {raw}\n"),
            )
            .unwrap();
            let loaded = load_at(&dir);
            assert_eq!(
                loaded.graph.min_group_size, expected,
                "raw {raw} should clamp to {expected}"
            );
        }
    }

    #[test]
    fn graph_group_enabled_false_disables_grouping() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[graph]\ngroup_enabled = false\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert!(!loaded.graph.group_enabled);
        assert_eq!(
            loaded.graph.min_group_size, 5,
            "the other key keeps its default"
        );
    }

    #[test]
    fn malformed_min_group_size_falls_back_to_default() {
        // A wrong-type value fails the whole file (the `[layout] mode` and
        // `[physical.rack]` malformed-value precedent): the loader warns once
        // on stderr and returns `Settings::default()`, whose `[graph]` size is
        // the default 5. This module captures no stderr, so only the fallback
        // is asserted, as in the sibling malformed-value tests.
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[graph]\nmin_group_size = \"five\"\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded, Settings::default());
        assert_eq!(loaded.graph.min_group_size, 5);
    }

    #[test]
    fn graph_save_round_trips_clamped_value() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[graph]\ngroup_enabled = false\nmin_group_size = 200\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.graph.min_group_size, 64);
        save_to_dir(&cfg_dir, &loaded).unwrap();
        let body = std::fs::read_to_string(cfg_dir.join(CONFIG_FILE_NAME)).unwrap();
        assert!(body.contains("[graph]"), "body: {body}");
        assert!(body.contains("group_enabled = false"), "body: {body}");
        assert!(body.contains("min_group_size = 64"), "body: {body}");
        assert_eq!(load_at(&dir).graph, loaded.graph);

        // The save path clamps too: an in-memory value below the floor is
        // written as the floor rather than as given.
        save_to_dir(
            &cfg_dir,
            &Settings {
                theme: "classic".to_string(),
                labels: Labels::default(),
                latency: Latency::default(),
                physical: Physical::default(),
                plugins: Plugins::default(),
                layout: Layout::default(),
                graph: Graph {
                    group_enabled: true,
                    min_group_size: 1,
                    group_by: GroupBy::Type,
                },
            },
        )
        .unwrap();
        let body = std::fs::read_to_string(cfg_dir.join(CONFIG_FILE_NAME)).unwrap();
        assert!(body.contains("min_group_size = 2"), "body: {body}");
        assert_eq!(load_at(&dir).graph.min_group_size, 2);
    }

    // ── graph-same-type-grouping 2.2: [graph] group_by ──

    #[test]
    fn graph_group_by_parses_both_policies() {
        for (raw, expected) in [("run", GroupBy::Run), ("type", GroupBy::Type)] {
            let dir = TempDir::new().unwrap();
            let cfg_dir = dir.path().join(APP_DIR_NAME);
            std::fs::create_dir_all(&cfg_dir).unwrap();
            std::fs::write(
                cfg_dir.join(CONFIG_FILE_NAME),
                format!("theme = \"classic\"\n[graph]\ngroup_by = \"{raw}\"\n"),
            )
            .unwrap();
            let loaded = load_at(&dir);
            assert_eq!(loaded.graph.group_by, expected, "group_by = \"{raw}\"");
        }
    }

    #[test]
    fn graph_group_by_absent_key_is_type() {
        // The absent-key default must hold even when the table itself is present:
        // a `[graph]` table carrying only another key leaves the policy at `Type`.
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[graph]\nmin_group_size = 7\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.graph.group_by, GroupBy::Type);
        assert_eq!(
            loaded.graph.min_group_size, 7,
            "the present key still applies"
        );
    }

    #[test]
    fn graph_group_by_unknown_value_falls_back_to_type() {
        // An unknown policy string is a warn-once value error, not a parse error:
        // the manual `Deserialize` keeps the rest of the table and file loadable,
        // unlike the wrong-type `min_group_size = "many"` case.
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join(CONFIG_FILE_NAME),
            "theme = \"classic\"\n[graph]\ngroup_by = \"cluster\"\ngroup_enabled = false\n",
        )
        .unwrap();
        let loaded = load_at(&dir);
        assert_eq!(loaded.graph.group_by, GroupBy::Type);
        assert_eq!(loaded.graph.min_group_size, 5);
        assert!(
            !loaded.graph.group_enabled,
            "the rest of the table still loads"
        );
        assert_eq!(loaded.theme, "classic", "the rest of the file still loads");
    }

    #[test]
    fn graph_group_by_round_trips_through_save() {
        let dir = TempDir::new().unwrap();
        let cfg_dir = dir.path().join(APP_DIR_NAME);
        std::fs::create_dir_all(&cfg_dir).unwrap();
        let settings = Settings {
            graph: Graph {
                group_by: GroupBy::Run,
                ..Graph::default()
            },
            ..Settings::default()
        };
        save_to_dir(&cfg_dir, &settings).unwrap();
        let body = std::fs::read_to_string(cfg_dir.join(CONFIG_FILE_NAME)).unwrap();
        assert!(body.contains("[graph]"), "body: {body}");
        assert!(body.contains("group_by = \"run\""), "body: {body}");
        assert_eq!(load_at(&dir).graph, settings.graph);

        // The default policy writes its own spelling rather than omitting the key,
        // so a saved file reads back as the policy that produced it.
        let typed_dir = TempDir::new().unwrap();
        let typed_cfg = typed_dir.path().join(APP_DIR_NAME);
        save_to_dir(&typed_cfg, &Settings::default()).unwrap();
        let body = std::fs::read_to_string(typed_cfg.join(CONFIG_FILE_NAME)).unwrap();
        assert!(body.contains("group_by = \"type\""), "body: {body}");
        assert_eq!(load_at(&typed_dir).graph.group_by, GroupBy::Type);
    }
}
