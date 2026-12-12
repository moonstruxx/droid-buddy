//! GPU-accelerated graph window (egui + wgpu), compiled unconditionally.
//!
//! The window surface and the egui/wgpu canvas live in thread-locals so the
//! panic hook in `main.rs` can tear them down while the stack unwinds;
//! [`GraphWindow`] is the façade around both. The multiplexed winit loop that
//! drives the surface lives in `main.rs`; the egui painter backend attaches
//! here and interaction mapping is task 3.x. Nothing here is ever constructed
//! under `cargo test`: the window is created only by explicit lifecycle calls.
//!
//! Surface dispatch: `EguiSurface::paint` is the one-frame entry point that
//! delegates to the per-surface draw routines; the graph canvas lives in
//! `graph`. Later surface ports (physical, viewer, picker, overlays,
//! tasks 2.1-2.5) add their own draw routines alongside `graph::paint_scene`
//! without touching this shell.

mod graph;

// `write!` into the pane title avoids a per-segment `format!` allocation.
use std::fmt::Write as _;

pub use graph::{build_scene_spec, graph_pane_rect};

// The headless end-to-end smoke test (`droid_tui --self-test`): it drives the
// real paint dispatch below, so it lives in this module rather than in a
// separate crate that would need the private `paint_panes`.
pub mod self_test;

// Surface ports (physical, viewer, picker, overlays — tasks 2.1-2.5)
// are runtime surfaces: the shell dispatches to them in `EguiSurface::paint`
// and headless egui shape/label tests exercise the same draw routines.
#[allow(dead_code, unused_imports)]
mod overlays;
#[allow(dead_code, unused_imports)]
mod physical;
#[allow(dead_code, unused_imports)]
mod picker;
#[allow(dead_code, unused_imports)]
mod viewer;

// The camera helpers stay crate API (`crate::gui::camera_pan`, used by
// `handler.rs` inside the lib), while `graph_window_fit_camera` is also
// consumed by the windowed loop in the `droid_tui` bin (a separate crate), so
// it re-exports at full visibility. `graph` stays a private canvas module.
pub use graph::graph_window_fit_camera;
#[cfg(test)]
pub(crate) use graph::paint_scene;
pub(crate) use graph::MAX_ZOOM_STEP;
pub(crate) use graph::{camera_pan, camera_zoom_about, drawn_world_sizes};
// The minimap mapping the window pointer path shares with the painter: one home
// for the inverse of `minimap_layout`'s map, so the click pan and the
// region-zoom fit cannot drift apart.
pub(crate) use graph::{minimap_world_bounds, minimap_world_point, MINIMAP_INSET};
// Headless cross-layer regression (`src/regression.rs`, same precedent as
// `paint_scene`): the viewer spec and the physical-module-UI spec + painter.
#[allow(unused_imports)]
pub(crate) use physical::PhysicalFrame;
#[cfg(test)]
pub(crate) use physical::{paint_physical, physical_spec, CellShape};
#[allow(unused_imports)]
pub(crate) use picker::PickerFrame;
#[cfg(test)]
pub(crate) use viewer::viewer_spec;
#[allow(unused_imports)]
pub(crate) use viewer::ViewerFrame;

/// [`build_scene_spec`] with the grouping answer supplied by the caller instead
/// of recomputed inside the build.
///
/// A caller that owns `&mut App` pre-warms [`App::grouped_view`] — the cache a
/// running settle drops every frame — and passes the borrowed answer here, so
/// the quadratic grouping pass runs once per invalidation rather than once per
/// frame (design D1). `None` draws the ungrouped view, exactly as
/// [`build_scene_spec`] does with grouping off or no graph loaded.
///
/// A forwarder rather than a re-export for one reason: `graph`'s seam is
/// `pub(crate)` (this file does not own that module's visibility) and a
/// `pub(crate)` item cannot be re-exported at full visibility, while the
/// windowed loop lives in the `droid_tui` bin — a separate crate root that only
/// sees `droid_tui::gui`.
pub fn build_scene_spec_with_view(
    app: &App,
    theme: &crate::theme::Theme,
    pane: egui::Rect,
    groups: Option<&crate::graph_group::GroupedView>,
) -> Option<SceneSpec> {
    graph::build_scene_spec_with_view(app, theme, pane, groups)
}

use std::cell::RefCell;
use std::fmt;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context as TaskContext, Poll};

use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, OwnedDisplayHandle};
use winit::window::{Window, WindowAttributes, WindowId};

use crate::app::App;
use crate::graph_render::SceneSpec;

/// Lifecycle state of the graph window.
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub enum WindowState {
    /// No window surface exists.
    #[default]
    Closed,
    /// A window surface exists and is being driven.
    Open,
}

/// Graph-window keys mapped onto existing `App` mutations (task 3.1): the
/// windowed loop applies them to the hovered node, mirroring the terminal
/// graph surface's `x`/`p`/`e`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowGraphKey {
    /// `x`: toggle per-circuit processing for the hovered node.
    ToggleProcessing,
    /// `p`: toggle the pin anchor of the hovered node.
    TogglePin,
    /// `e`: begin the circuit label edit overlay for the hovered node.
    BeginEdit,
    /// `c`: center the drawn graph in the pane (design D3, mirror of the
    /// terminal graph surface's bare `c`). Acts on the pane, not a node.
    CenterGraph,
    /// `Shift+c`: refit the camera against the pane size (design D3/D4,
    /// mirror of the terminal graph surface's `Shift+c`).
    FitGraph,
}

/// Raw window-frame input the loop turns into `App` mutations (task 3.1).
/// Pointer positions are egui points, which the painter maps 1:1 to spec
/// pixels (one spec pixel = one egui point, see `EguiSurface::paint`);
/// `None` means the pointer is not over the window. `keys` holds the
/// [`WindowGraphKey`]s pressed during the frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WindowFrame {
    pub pointer: Option<(f32, f32)>,
    pub primary_pressed: bool,
    pub primary_down: bool,
    pub primary_released: bool,
    pub keys: Vec<WindowGraphKey>,
    /// Middle-button drag pan (spec pixels) to apply to the shared camera.
    pub pan_delta: (f32, f32),
    /// Wheel zoom: scale factor plus the pixel anchor the cursor stays on.
    pub zoom: Option<(f32, (f32, f32))>,
    /// Active marquee selection over nodes (empty-background left drag).
    pub marquee: Option<MarqueeSelection>,
    /// The committed node selection after this frame, as `SceneSpec::nodes`
    /// indices (graph-view-aspect-and-zoom 2.0). `marquee` only exists on the
    /// drag frame; this is the set the window retains between frames
    /// (`graph::next_selection`), so the handler can resolve it to model ids on
    /// every frame. Empty when nothing is selected.
    pub selection: Vec<usize>,
}

/// A marquee (rubber-band) selection over the canvas: the pixel-space drag
/// rect plus the node indices whose frames intersect it (task 3.3). The rect
/// is normalized so the drag direction does not matter.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MarqueeSelection {
    /// Pixel rect `(x, y, w, h)` of the drag, in egui points / spec pixels.
    pub rect: (f32, f32, f32, f32),
    /// Indices into `SceneSpec::nodes` selected by the marquee.
    pub nodes: Vec<usize>,
}

/// Why a window could not be opened.
#[derive(Debug)]
pub struct WindowError {
    message: String,
}

impl WindowError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for WindowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for WindowError {}

// The single graph window surface and its egui/wgpu canvas. Parked in
// thread-locals so the panic hook can drop them even while the app stack is
// unwinding; the main thread is the only thread that ever touches them.
//
// Drop order matters: the wgpu surface is created from the window's raw
// handle (unsafe), so the canvas must die before the window. `close()` and
// `destroy_window_for_panic` both clear EGUI first, then WINDOW.
thread_local! {
    static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
    static EGUI: RefCell<Option<EguiSurface>> = const { RefCell::new(None) };
    static DISPLAY: RefCell<Option<OwnedDisplayHandle>> = const { RefCell::new(None) };
}

/// One-shot guard for [`destroy_window_for_panic`]: once a teardown has run,
/// a second call (a nested panic, or thread-exit running the hook again) must
/// not touch thread-locals that may already be destroyed. Reset by
/// [`GraphWindow::open`], because the guard belongs to one window's lifetime.
static TEARDOWN_DONE: AtomicBool = AtomicBool::new(false);

/// The wgpu swapchain: surface, device, and the egui renderer bound to it.
struct WgpuCanvas {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: egui_wgpu::Renderer,
}

/// The egui stack attached to the window surface (task 2.2).
struct EguiSurface {
    context: egui::Context,
    winit_state: egui_winit::State,
    canvas: WgpuCanvas,
    /// Physical pixel size of the surface, for detecting resizes (main.rs
    /// forwards no window events yet; task 3.1 wires them).
    size_px: (u32, u32),
}

/// A GPU graph window bound to the same `App` state as the terminal tile.
///
/// winit permits only one `EventLoop` per process, so the loop is created
/// once in `main.rs`; [`GraphWindow::open`] creates the window surface on
/// that loop and returns, leaving the caller to keep driving the multiplexed
/// loop. The egui canvas attaches lazily on the first painted frame (task
/// 2.2); task 3.x maps window interactions onto existing `App` mutations.
#[derive(Debug, Default)]
pub struct GraphWindow {
    state: WindowState,
    /// The scene spec the window draws; `None` paints an empty canvas.
    scene: Option<SceneSpec>,
    /// Window-local marquee selection (task 3.2): indices into the current
    /// scene's nodes picked by an empty-canvas drag. Task 3.3 hooks this into
    /// the shared `App` selection; here it only drives the canvas highlight.
    /// Cleared when a new scene replaces the current one (stale indices must
    /// not survive a graph rebuild).
    selected_nodes: Vec<usize>,
    /// The last frame's pointer modifiers and secondary-button edges, mirrored
    /// from the paint path so the selection commit below can tell a Ctrl+primary
    /// pan from a plain canvas press (`graph::next_selection`).
    pointer_mods: crate::app::PointerMods,
}

/// Reports a failed GPU init once; the window stays open but unpainted and
/// the terminal surfaces keep working (headless/software fallback, D2).
static WGPU_INIT_WARNED: std::sync::Once = std::sync::Once::new();

impl GraphWindow {
    /// A closed window handle. Does not touch the display.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the window.
    ///
    /// Creates the window on the given event loop and returns immediately;
    /// the caller's multiplexed loop keeps driving both surfaces. Rejects a
    /// window that is already open, and fails cleanly when no display is
    /// available (headless or SSH), leaving the terminal surfaces usable.
    pub fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<(), WindowError> {
        if self.is_open() {
            return Err(WindowError::new("graph window is already open"));
        }
        let window = event_loop
            .create_window(
                WindowAttributes::default()
                    .with_title("droid_tui - signal-flow graph")
                    .with_inner_size(LogicalSize::new(1280.0, 800.0)),
            )
            .map_err(|err| WindowError::new(format!("could not create window: {err}")))?;
        // Request keyboard focus/activation immediately: on Wayland a freshly
        // created window maps unfocused unless it asks for it, which left the
        // DROID keybindings dead at startup until the user clicked the window
        // (bead droid_tui-5u9).
        window.focus_window();
        // A fresh window may be torn down again: the one-shot panic guard is
        // scoped to one window's lifetime (open/close/reopen is legitimate).
        TEARDOWN_DONE.store(false, Ordering::SeqCst);
        // A stale surface must not survive a reopen; the display handle is
        // injected into the wgpu instance so Wayland-GLES can create surfaces.
        EGUI.with(|slot| *slot.borrow_mut() = None);
        DISPLAY.with(|slot| *slot.borrow_mut() = Some(event_loop.owned_display_handle()));
        WINDOW.with(|slot| *slot.borrow_mut() = Some(window));
        self.state = WindowState::Open;
        // Pull the first frame out of winit so the surface is live.
        self.request_redraw();
        Ok(())
    }

    /// Tears down the surface and returns to [`WindowState::Closed`].
    ///
    /// The wgpu surface must die before its window (it was created from the
    /// window's raw handle), so the canvas is dropped first.
    pub fn close(&mut self) {
        EGUI.with(|slot| *slot.borrow_mut() = None);
        DISPLAY.with(|slot| *slot.borrow_mut() = None);
        WINDOW.with(|slot| *slot.borrow_mut() = None);
        self.state = WindowState::Closed;
    }

    /// Whether a window surface currently exists.
    pub fn is_open(&self) -> bool {
        self.state == WindowState::Open
    }

    /// Id of the live surface, for routing winit events to it.
    pub fn window_id(&self) -> Option<WindowId> {
        WINDOW.with(|slot| slot.borrow().as_ref().map(Window::id))
    }

    /// Feeds one winit window event into the egui input pipeline (task 3.1).
    /// The painter consumes the accumulated input via
    /// [`egui_winit::State::take_egui_input`]; forwarding here is the matching
    /// `on_window_event` path, so pointer and keyboard input reaches egui.
    /// No-op while the egui surface is not attached (window closed or not yet
    /// painted).
    pub fn window_event(&self, event: &WindowEvent) {
        WINDOW.with(|slot| {
            let window = slot.borrow();
            let Some(window) = window.as_ref() else {
                return;
            };
            let repaint = EGUI.with(|slot| {
                slot.borrow_mut().as_mut().is_some_and(|surface| {
                    surface.winit_state.on_window_event(window, event).repaint
                })
            });
            // egui asks for an immediate redraw (animation, focus change, ...).
            if repaint {
                window.request_redraw();
            }
        });
    }

    /// Borrows the live window for a short-lived operation.
    ///
    /// Returns `None` while the window is closed. The painter reads the
    /// window's size and scale factor and builds its surface here.
    pub fn with_window<R>(&self, f: impl FnOnce(&Window) -> R) -> Option<R> {
        WINDOW.with(|slot| slot.borrow().as_ref().map(f))
    }

    /// Asks winit to schedule the next frame.
    pub fn request_redraw(&self) {
        self.with_window(winit::window::Window::request_redraw);
    }

    /// Sets the scene spec the window draws on its next frame; `None` clears
    /// the canvas. Task 3.1 calls this from `App` with the shared camera and
    /// theme each frame, so both surfaces show the same graph. A scene with a
    /// different node count replaces the previous one (graph rebuilt), so the
    /// window-local marquee selection is dropped rather than left stale.
    /// Identical re-pushes (same frame, no state change) are no-ops: they
    /// neither re-clone the spec nor re-arm the redraw loop.
    pub fn set_scene(&mut self, scene: Option<&SceneSpec>) {
        let unchanged = match (&self.scene, scene) {
            (Some(prev), Some(next)) => prev == next,
            (None, None) => true,
            _ => false,
        };
        if unchanged {
            return;
        }
        let replaced = match (&self.scene, scene) {
            (Some(prev), Some(next)) => prev.nodes.len() != next.nodes.len(),
            _ => true,
        };
        if replaced {
            self.selected_nodes.clear();
        }
        self.scene = scene.cloned();
        self.request_redraw();
    }

    /// Paints one frame into the window (task 2.2: the egui painter backend)
    /// and reports the frame's input state for the loop to map onto `App`
    /// mutations (task 3.1).
    ///
    /// The egui/wgpu stack attaches lazily on the first frame: wgpu init is
    /// async and can fail on headless or software setups, and in that case
    /// the window simply stays unpainted while the terminal loop continues
    /// (no panic, matching the existing [`WindowError`] fallback).
    pub fn fill_placeholder(&mut self, app: &mut App) -> Option<WindowFrame> {
        self.with_window(|window| {
            if EGUI.with(|slot| slot.borrow().is_none()) {
                if let Err(err) = init_surface(window) {
                    WGPU_INIT_WARNED.call_once(|| {
                        eprintln!(
                            "[warn] graph window GPU init failed ({err}); keeping terminal surfaces"
                        );
                    });
                }
            }
            let scene = self.scene.as_ref();
            let selected = &self.selected_nodes;
            EGUI.with(|slot| {
                slot.borrow_mut()
                    .as_mut()
                    .map(|surface| surface.paint(window, app, scene, selected))
            })
        })
        .flatten()
        // Commit the frame's marquee state into the window-local selection so
        // the highlight survives the drag (task 3.2), and publish the retained
        // set so the handler can resolve it to model nodes
        // (graph-view-aspect-and-zoom 2.0): `marquee` names the drag frame only,
        // `selection` the set after every frame.
        .map(|mut frame| {
            // The paint pass wrote this frame's modifiers onto `App`; mirror them
            // here so the selection commit can tell a Ctrl+primary pan from a
            // plain canvas press.
            self.pointer_mods = app.pointer_mods;
            self.selected_nodes =
                graph::next_selection(&frame, &self.selected_nodes, self.pointer_mods.ctrl);
            frame.selection.clone_from(&self.selected_nodes);
            frame
        })
    }
}

/// One-shot async runner for the wgpu init calls (the crate is no-async by
/// design, D1). The waker never wakes: each `poll` makes progress inside the
/// same thread, so we simply re-poll until the future completes.
fn block_on<F: Future>(future: F) -> F::Output {
    let waker = std::task::Waker::noop();
    let mut cx = TaskContext::from_waker(waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// Create the egui stack and wgpu swapchain for the live window (lazy, first
/// frame). Errors degrade to the terminal loop; they are logged once in
/// [`GraphWindow::fill_placeholder`].
fn init_surface(window: &Window) -> Result<(), String> {
    let size = window.inner_size();
    let width = size.width.max(1);
    let height = size.height.max(1);
    let scale = window.scale_factor() as f32;
    let display = DISPLAY
        .with(|slot| slot.borrow().clone())
        .ok_or_else(|| "graph window has no owned display handle".to_string())?;

    let canvas = block_on(async {
        let setup = egui_wgpu::WgpuSetup::from_display_handle(display);
        let instance = setup.new_instance().await;

        // SAFETY: the window lives in the WINDOW thread-local and is dropped
        // only after this surface (close() and destroy_window_for_panic both
        // clear the EGUI slot before WINDOW).
        #[allow(unsafe_code)] // the crate's only unsafe site; see SAFETY above
        let surface = unsafe {
            instance
                .create_surface_unsafe(
                    wgpu::SurfaceTargetUnsafe::from_window(window)
                        .map_err(|err| format!("window handle: {err}"))?,
                )
                .map_err(|err| format!("surface: {err}"))?
        };

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: Some(&surface),
                apply_limit_buckets: false,
            })
            .await
            .map_err(|err| format!("adapter: {err}"))?;

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("droid_tui graph window"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                memory_hints: wgpu::MemoryHints::default(),
                trace: wgpu::Trace::Off,
            })
            .await
            .map_err(|err| format!("device: {err}"))?;

        let config = surface
            .get_default_config(&adapter, width, height)
            .ok_or_else(|| "adapter cannot present to this surface".to_string())?;
        surface.configure(&device, &config);

        let renderer = egui_wgpu::Renderer::new(
            &device,
            config.format,
            egui_wgpu::RendererOptions::default(),
        );

        Ok::<_, String>(WgpuCanvas {
            surface,
            config,
            device,
            queue,
            renderer,
        })
    })?;

    let context = egui::Context::default();
    context.set_visuals(themed_visuals());
    let winit_state = egui_winit::State::new(
        context.clone(),
        egui::ViewportId::ROOT,
        window,
        Some(scale),
        None,
        None,
    );
    EGUI.with(|slot| {
        *slot.borrow_mut() = Some(EguiSurface {
            context,
            winit_state,
            canvas,
            size_px: (width, height),
        });
    });
    Ok(())
}

/// The egui chrome palette, derived from the active semantic theme
/// (gpu-graph-window design D7): panel/window fills come from the graph canvas
/// background token, text from the text token, and selection/muted surfaces
/// from the accent/muted tokens. Every color flows through [`Theme::egui_color`]
/// (itself [`Theme::rgb`]) — no egui default or hardcoded RGB survives here, so
/// switching the theme in `config.toml` re-themes the window and the terminal
/// together. The scene painters ignore these and use the spec RGB directly;
/// this only styles egui's own chrome (window fill, default text, selection).
fn themed_visuals() -> egui::Visuals {
    let theme = crate::theme::active();
    let bg = theme.egui_color(theme.graph_canvas_bg);
    let text = theme.egui_color(theme.text);
    let accent = theme.egui_color(theme.accent);
    let muted = theme.egui_color(theme.muted);
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = bg;
    visuals.window_fill = bg;
    visuals.extreme_bg_color = bg;
    visuals.faint_bg_color = muted.gamma_multiply(0.15);
    visuals.override_text_color = Some(text);
    visuals.selection.bg_fill = accent.gamma_multiply(0.4);
    visuals.selection.stroke.color = accent;
    visuals
}

/// The wgpu clear color for an empty canvas (design D7): the active theme's
/// graph-canvas background token, so letterboxing and the no-scene state show
/// the palette background, never a hardcoded black.
fn theme_clear_color() -> wgpu::Color {
    let theme = crate::theme::active();
    let (r, g, b) = theme.rgb(theme.graph_canvas_bg);
    wgpu::Color {
        r: f64::from(r) / 255.0,
        g: f64::from(g) / 255.0,
        b: f64::from(b) / 255.0,
        a: 1.0,
    }
}

/// Round an egui-point rect into the app's cell-grid `Rect` domain (the
/// renderer→handler geometry handoff). The paint derives the arrangement
/// band here before `App::pane_geometry` partitions it.
fn to_cell_rect(r: egui::Rect) -> crate::app::Rect {
    crate::app::Rect::new(
        r.min.x.round().max(0.0) as u16,
        r.min.y.round().max(0.0) as u16,
        r.width().round().max(0.0) as u16,
        r.height().round().max(0.0) as u16,
    )
}

/// Pane frame (tiled-window-manager D6): the border stroke carries the focus
/// token when the pane is focused and the unfocused token otherwise, plus the
/// pane title in the same color. Viewer and graph tiles draw their
/// pane chrome through this one source.
pub(crate) fn draw_pane_frame(
    painter: &egui::Painter,
    rect: egui::Rect,
    focused: bool,
    title: &str,
    t: &crate::theme::Theme,
) {
    let border = t.egui_color(if focused {
        t.pane_focus_border
    } else {
        t.pane_unfocused_border
    });
    painter.rect(
        rect,
        0.0,
        egui::Color32::TRANSPARENT,
        egui::Stroke::new(if focused { 2.0 } else { 1.0 }, border),
        egui::StrokeKind::Inside,
    );
    if !title.is_empty() {
        painter.text(
            rect.min + egui::vec2(6.0, 3.0),
            egui::Align2::LEFT_TOP,
            title,
            egui::FontId::proportional(12.0),
            border,
        );
    }
}

/// The module-UI pane title (module-ui-labels D12): the view state rides the
/// existing pane chrome instead of a new painted strip —
/// `Module UI · 98% fit(labels) · labels auto · skeleton off · MASTER`. The
/// `fit(labels)` / `fit(rack)` segment appears only while the live zoom is still
/// the last fitted value and names the fit that applied (module-ui-label-fit
/// D8), `Pan x/y` only after a pan, and `labels` only when the presentation is
/// not `off`. The resolved master's `label()` names the model the faceplate
/// draws (master-module-resolution spec "Master faceplate"): of the two masters
/// only one is drawn, and the face itself does not say which. Ellipsized to the
/// pane width so the title never paints past its own frame.
fn module_ui_pane_title(app: &App, rect: egui::Rect) -> String {
    let mut title = format!(" Module UI \u{B7} {}%", (app.physical_zoom * 100.0) as u32);
    if app
        .physical_fit_zoom
        .is_some_and(|zoom| (zoom - app.physical_zoom).abs() < 1e-4)
    {
        if let Some(mode) = app.physical_fit_mode {
            let _ = write!(title, " {}", mode.as_str());
        }
    }
    if app.physical_offset != (0.0, 0.0) {
        let _ = write!(
            title,
            " \u{B7} Pan {:.0}/{:.0}",
            app.physical_offset.0, app.physical_offset.1
        );
    }
    if app.label_presentation != crate::config::LabelPresentation::Off {
        let _ = write!(title, " \u{B7} labels {}", app.label_presentation.as_str());
    }
    title.push_str(if app.physical_show_skeleton {
        " \u{B7} skeleton on"
    } else {
        " \u{B7} skeleton off"
    });
    // master-module-resolution D1: the resolved model rides the title through the
    // same accessor the pane's chain is built from, so the drawn faceplate and
    // the name it is read under can never disagree.
    let _ = write!(title, " \u{B7} {}", app.master_model().label());
    // D11: the element under the pointer (falling back to the selection) is the
    // title's last segment, so its full label and state stay readable even when
    // the cell could only ellipsize them.
    if let Some(subject) = module_ui_status_subject(app) {
        let _ = write!(title, " \u{B7} {subject}");
    }
    ellipsize_pane_title(&title, rect.width())
}

/// The element named by the module-UI title's status suffix (D11): the hovered
/// element, falling back to the selected one. `None` when neither is set, so the
/// title keeps the plain view state.
fn module_ui_status_subject(app: &App) -> Option<String> {
    let patch = app.patch.as_ref()?;
    let comp = match app.hovered_component {
        Some(index) => patch.hw_components.get(index),
        None => patch
            .hw_components
            .iter()
            .find(|comp| app.selected_component.as_deref() == Some(comp.id.as_str())),
    }?;
    let (_, state_text, _) = physical::cell_visuals(comp, false, false, None);
    let shift = app.active_shift.map_or(1, |group| group as u8);
    let store = app.current_hw_store();
    let label = patch.display_label(
        &comp.id,
        shift,
        app.labels.layers_enabled,
        app.labels.max_shift_layer,
        &store,
    );
    Some(if state_text.is_empty() {
        label
    } else {
        format!("{label}: {state_text}")
    })
}

/// Ellipsize a pane title to the 12 pt chrome font's advance (~0.5 em) minus the
/// left/right inset `draw_pane_frame` paints it with.
fn ellipsize_pane_title(title: &str, pane_width: f32) -> String {
    const TITLE_FONT_SIZE: f32 = 12.0;
    const TITLE_INSET: f32 = 12.0;
    let per_char = TITLE_FONT_SIZE * 0.5;
    let max_chars = (((pane_width - TITLE_INSET) / per_char).floor()).max(1.0) as usize;
    if title.chars().count() <= max_chars {
        return title.to_string();
    }
    let mut out: String = title.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('\u{2026}');
    out
}

/// Whether the band has anything to paint: a maximized pane, or at least one
/// pane holding a view. The module UI counts here — it is a view in the
/// class layout (design D2), not a permanent left pane, so a band showing only
/// the module UI still paints through `paint_panes` instead of falling back to
/// the empty-band graph canvas.
fn band_has_views(app: &App, band: crate::app::Rect) -> bool {
    app.layout.maximized.is_some()
        || app
            .pane_geometry(band)
            .iter()
            .any(|(id, _)| app.layout.pane(*id).view.is_some())
}

/// Paint the main band: every pane of the arrangement when any pane holds a
/// view (or a pane is maximized), otherwise the bare graph canvas filling the
/// window. One entry point so the two handoffs cannot drift, and because the
/// empty branch is what keeps hit geometry honest: it clears the lists the
/// pane branch would have republished, so a click in an empty band never
/// resolves against the previous frame's panes or cells (bead `droid_tui-vvt`).
pub(crate) fn paint_band(
    app: &mut App,
    ui: &mut egui::Ui,
    scene: Option<&SceneSpec>,
    selected: &[usize],
) {
    // module-ui-navigation D2: the map is per-frame geometry like the hit rects
    // below, so it is cleared here and republished only by a pane that actually
    // draws one. A stale map could otherwise claim a press over a surface that is
    // no longer on screen.
    app.physical_minimap = None;
    let band = to_cell_rect(ui.max_rect());
    if band_has_views(app, band) {
        paint_panes(app, ui, scene, selected);
    } else {
        app.component_rects.clear();
        app.pane_hit_rects.clear();
        graph::paint_scene(ui, ui.max_rect().size(), scene, selected);
    }
}

/// Paint the class-based main band (`pane-class-layout`, design D1): every
/// pane of the current arrangement (`App::pane_geometry` — the left big pane
/// plus either a second big pane or two small panes, and the maximize override
/// that collapses the band to the focused pane) paints its view into its cell.
/// Each pane's border carries the `pane_focus_border` token when it holds
/// `App.layout.focus` and `pane_unfocused_border` otherwise; the viewer
/// surface draws its own frame, the graph, physical, and optimizer
/// panes get one here. An empty pane stays a bare background. Publishes
/// `pane_hit_rects` (the drawn geometry, ADR 35) via
/// `App::refresh_hit_geometry`.
fn paint_panes(app: &mut App, ui: &mut egui::Ui, scene: Option<&SceneSpec>, selected: &[usize]) {
    let t = crate::theme::active();
    let bg = t.egui_color(t.graph_canvas_bg);
    // Per-frame hit geometry: republished from the physical pane below when one
    // is open, otherwise cleared so a stale rect can never hit-test.
    app.component_rects.clear();
    // ADR 35: the panes painted here are the hit geometry, so both handoffs
    // derive from the one `pane_geometry` source.
    app.refresh_hit_geometry(to_cell_rect(ui.max_rect()));
    let panes = app.pane_hit_rects.clone();

    for (id, cell) in panes {
        let rect = egui::Rect::from_min_size(
            egui::pos2(f32::from(cell.x), f32::from(cell.y)),
            egui::vec2(f32::from(cell.width), f32::from(cell.height)),
        );
        let focused = app.layout.focus == id;
        // Every pane owns its background so an empty pane reads as a
        // deliberate region of the arrangement rather than showing the
        // previous frame through.
        ui.painter().with_clip_rect(rect).rect_filled(rect, 0.0, bg);
        match app.layout.pane(id).view {
            Some(crate::app::ViewType::Physical) => {
                // Module UI: real hw components grouped by controller. The
                // physical surface paints the rack, not its own pane chrome, so
                // this pane draws the shared focus frame like the graph and
                // optimizer panes (spec pane-class-layout: every pane border
                // carries the focus/unfocused token).
                // The spec is anchored at this pane's origin so the drawn rack
                // and the published hit geometry follow the pane wherever the
                // module UI is placed (not just BigLeft at 0,0).
                // module-ui-labels D4/D8: publish the live pane rect and apply
                // any pending fit before the spec is built, so the painted
                // frame is already the fitted one and the overflow/pan judge
                // sees the pane actually on screen.
                app.note_physical_pane_rect(to_cell_rect(rect));
                app.apply_physical_fit_triggers();
                let mut spec = physical::physical_spec(app, rect);
                let frame = physical::paint_physical(ui, rect, spec.as_ref());
                // module-ui-labels D8: apply the pane's own input report —
                // middle-drag pan, cursor-anchored wheel zoom, and the D7
                // wheel split (the frame carries the hit-cell decision). The
                // picker overlay owns the wheel while it is open, mirroring the
                // graph frame path.
                // The frame's `skeleton_toggle` is masked: the window key
                // pipeline (`handler::handle_window_key_event`) already applies
                // the `s` key, so consuming it here as well would toggle the
                // presentation straight back off.
                if !app.showing_picker {
                    crate::handler::handle_physical_frame(
                        &PhysicalFrame {
                            skeleton_toggle: false,
                            ..frame
                        },
                        app,
                    );
                }
                // Publish the drawn element cells as the app-level hit geometry
                // (`component_rects`): only real components (Some index) are
                // hit-testable; unused geometry cells are never published.
                if let Some(spec) = spec.as_ref() {
                    app.component_rects = spec
                        .cells
                        .iter()
                        .filter_map(|c| c.component_index.map(|i| (i, to_cell_rect(c.rect))))
                        .collect();
                }
                // module-ui-navigation D2/D3: publish the map the pane just drew —
                // panel, modules, viewport and transform — which the pointer path
                // reads to claim the panel and to invert the click and the
                // marquee. One published answer, so the pointer cannot derive a
                // different scale from the painter. `None` whenever this frame
                // drew no map (performance view, no rack, a degenerate one), so
                // the pointer path can never claim a map that is not painted.
                // The map is the last thing this frame reads out of the spec, so
                // it is handed over rather than copied.
                app.physical_minimap = spec.as_mut().and_then(|spec| spec.minimap.take());
                let painter = ui.painter().with_clip_rect(rect);
                let title = module_ui_pane_title(app, rect);
                draw_pane_frame(&painter, rect, focused, &title, t);
            }
            Some(crate::app::ViewType::Graph) => {
                // The pane is the visible graph canvas: publish its size and
                // seed the camera on the first frame (design D1/D2).
                app.graph_canvas_px = Some((rect.width(), rect.height()));
                if app.graph_camera.is_none() {
                    app.fit_graph_camera((rect.width(), rect.height()));
                }
                // `app` rides along for the hovered group's content peek: the
                // painter cannot resolve the members' labels from the scene alone
                // (graph-same-type-grouping task 5.2).
                graph::paint_scene_in(ui, rect, scene, selected, Some(&*app));
                // sections-black-hole-solver 4.1/4.3: the sections sliders
                // panel paints over the scene and owns the pointer inside its
                // rect (see `graph::paint_sliders_panel`).
                graph::paint_sliders_panel(ui, app, rect);
                // Publish graph minimap rect and transform for click-to-navigate hit testing.
                if let Some(spec) = scene {
                    if let Some(minimap) = graph::minimap_layout(spec, rect) {
                        let panel_egui = egui::Rect::from_min_size(
                            egui::pos2(minimap.panel.0, minimap.panel.1),
                            egui::vec2(minimap.panel.2, minimap.panel.3),
                        );
                        app.graph_minimap_rect = Some(to_cell_rect(panel_egui));
                        app.graph_minimap_panel_egui = Some(panel_egui);
                        app.graph_minimap_transform = Some(minimap.transform);
                    } else {
                        app.graph_minimap_rect = None;
                        app.graph_minimap_panel_egui = None;
                        app.graph_minimap_transform = None;
                    }
                } else {
                    app.graph_minimap_rect = None;
                    app.graph_minimap_panel_egui = None;
                    app.graph_minimap_transform = None;
                }
                // The graph scene paints no pane chrome of its own, so the
                // pane frame marks it like the physical and viewer panes.
                let painter = ui.painter().with_clip_rect(rect);
                draw_pane_frame(&painter, rect, focused, "", t);
            }
            Some(crate::app::ViewType::SourceViewer) => {
                let painter = ui.painter().with_clip_rect(rect);
                let spec = viewer::viewer_spec(app);
                // The viewer reports the wheel delta it saw over its content
                // column instead of mutating `source_scroll` itself (the painter
                // only borrows `&App`), so the pane dispatch is the one place
                // that applies it — dropping the report silently made the wheel
                // dead over the source pane (same class as the physical frame
                // fix, ADR 50).
                let frame = viewer::paint_viewer(&painter, rect, ui.ctx(), Some(&spec));
                crate::handler::handle_viewer_frame(&frame, app);
            }
            Some(crate::app::ViewType::Optimizer) => {
                // The optimizer lives in its own small pane (spec "Optimizer
                // as side pane"): fill the pane with its candidate list and
                // frame it, never as a card over another pane.
                let painter = ui.painter().with_clip_rect(rect);
                let spec = overlays::optimizer_spec(app);
                overlays::paint_optimizer(&painter, rect, spec.as_ref());
                let painter = ui.painter().with_clip_rect(rect);
                draw_pane_frame(&painter, rect, focused, "", t);
            }
            // An empty pane stays bare.
            None => {}
        }
    }
}

/// Dispatch the overlays over the base surface, bottom of the z-order first:
/// diff, validation, select, picker, label edit, help. Called after the base
/// paint. The optimizer is NOT here — it lives in its own small pane
/// (`paint_panes`).
fn paint_overlays(app: &mut App, ui: &mut egui::Ui) {
    let painter = ui.painter();
    // Center overlays on the window, not on `ui.max_rect()`: the base paint
    // allocates graph-node rects in scene coordinates, and `allocate_rect`
    // expands the Ui's max_rect to include them, which would drag a centered
    // modal off to the side. `viewport_rect()` is the canvas `paint` published
    // and is unaffected by that expansion.
    let canvas = ui.ctx().viewport_rect().size();
    let ctx = ui.ctx();
    if let Some(spec) = overlays::diff_spec_for(app) {
        overlays::paint_diff_surface(painter, canvas, ctx, Some(&spec));
    }
    if let Some(spec) = overlays::validation_spec_for(app) {
        let _ = overlays::paint_validation_modal(painter, canvas, ctx, Some(&spec));
    }
    if let Some(spec) = overlays::upload_confirm_spec(app) {
        let _ = overlays::paint_upload_confirm(painter, canvas, ctx, Some(&spec));
    }
    if let Some(spec) = overlays::upload_progress_spec(app) {
        let _ = overlays::paint_upload_progress(painter, canvas, ctx, Some(&spec));
    }
    if let Some(spec) = overlays::select_menu_spec(app) {
        overlays::paint_select_menu(painter, canvas, ctx, Some(&spec));
    }
    if app.showing_picker {
        let spec = picker::picker_spec(app);
        // The picker owns window input while it is open: its own frame report
        // (wheel/hover/click) is applied here, and `handle_graph_window_frame`
        // early-returns so the graph beneath never drags/selects/zooms.
        let frame = picker::paint_picker(painter, canvas, ctx, Some(&spec));
        crate::handler::handle_picker_frame(&frame, app);
    }
    if let Some(spec) = overlays::label_edit_spec(app) {
        overlays::paint_label_editor(painter, canvas, ctx, Some(&spec));
    }
    if app.showing_help {
        overlays::paint_help(painter, canvas, crate::help::active_view(app));
    }
}

/// Publish the window canvas size in points and seed the first-frame camera
/// fit when none exists (design D1/D2). The window paint path runs without
/// the loop's `RedrawRequested` seed, so it re-seeds the same
/// dependency-filter aware fit; every frame it also refreshes
/// `graph_canvas_px` for zoom anchoring and arrow-pan gating. Mirrors the
/// window-size fallback in main.rs.
fn publish_window_canvas(app: &mut App, canvas_px: (f32, f32)) {
    // A pane-local graph publishes and seeds its own pane size from the paint
    // path. Writing the full-window canvas here would clobber it every frame before c / Shift+c, wheel
    // zoom, and arrow-pan gating read the one source of truth, so the window
    // canvas is published and the fit seeded only when the scene fills the
    // whole window.
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(canvas_px.0, canvas_px.1));
    if graph::graph_pane_rect(app, window).is_some() {
        return;
    }
    app.graph_canvas_px = Some(canvas_px);
    if app.graph_camera.is_none() {
        let fit: Vec<(f32, f32)> = if app.dependency_nodes.is_empty() {
            app.graph_positions.clone()
        } else {
            app.dependency_nodes
                .iter()
                .map(|&i| app.graph_positions[i])
                .collect()
        };
        app.graph_camera = Some(graph_window_fit_camera(
            &fit,
            app.graph_fit_node_world(),
            canvas_px,
        ));
    }
}

/// The graph gestures this frame's keyboard events map to. Read before
/// `run_ui` consumes the input: keyboard events are one-shot in egui, so the
/// raw events must be translated first.
fn window_graph_keys(events: &[egui::Event]) -> Vec<WindowGraphKey> {
    events.iter().filter_map(window_graph_key).collect()
}

/// The gesture one raw input event maps to, if any.
fn window_graph_key(event: &egui::Event) -> Option<WindowGraphKey> {
    match event {
        egui::Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => window_graph_key_for(*key, *modifiers),
        _ => None,
    }
}

/// Modifier-aware gesture mapping. `x`/`p`/`e`/`c` require no modifier held at
/// all; `c` additionally accepts Shift, which refits. Ctrl+C quits in the DROID
/// key dispatch before egui sees the event, and this guard still excludes
/// ctrl/alt/command so the mapping never shadows the quit.
fn window_graph_key_for(key: egui::Key, modifiers: egui::Modifiers) -> Option<WindowGraphKey> {
    if no_modifiers(modifiers) {
        return plain_window_graph_key(key);
    }
    // Design D3: `c` centers the pane camera, Shift+c refits against the pane
    // size — mirror of the terminal graph keys.
    if key == egui::Key::C && !modifiers.ctrl && !modifiers.alt && !modifiers.command {
        return Some(WindowGraphKey::FitGraph);
    }
    None
}

/// Whether the event carries no modifier at all.
fn no_modifiers(modifiers: egui::Modifiers) -> bool {
    !(modifiers.shift || modifiers.ctrl || modifiers.alt || modifiers.command)
}

/// The unmodified gestures of the graph pane.
fn plain_window_graph_key(key: egui::Key) -> Option<WindowGraphKey> {
    match key {
        egui::Key::X => Some(WindowGraphKey::ToggleProcessing),
        egui::Key::P => Some(WindowGraphKey::TogglePin),
        egui::Key::E => Some(WindowGraphKey::BeginEdit),
        egui::Key::C => Some(WindowGraphKey::CenterGraph),
        _ => None,
    }
}

/// Snapshot the frame's pointer, wheel and key report for the loop (task 3.1).
/// `sliders_panel` owns the pointer inside its rect, exactly like the canvas hit
/// paths' early claim, and while `picker_open` the graph camera must not pan or
/// zoom behind the modal that owns the wheel and the drag.
fn window_frame_from_input(
    i: &egui::InputState,
    sliders_panel: Option<egui::Rect>,
    picker_open: bool,
    keys: Vec<WindowGraphKey>,
    scene: Option<&SceneSpec>,
) -> (WindowFrame, crate::app::PointerMods) {
    let pointer = i
        .pointer
        .latest_pos()
        .map(|p| (p.x, p.y))
        .filter(|&(px, py)| !sliders_panel.is_some_and(|rect| rect.contains(egui::pos2(px, py))));
    // egui reports Command on macOS for Control; the handler treats the pair as
    // one modifier (`winit_modifiers`), so the pointer gesture does too.
    let ctrl = i.modifiers.ctrl || i.modifiers.command;
    // Task 3.2/3.3 + graph-rect-zoom: middle-drag pans, and so does Ctrl+primary
    // (the requested mouse-only pan: the left button alone stays the marquee and
    // node drag, the right button zooms to a rectangle). `smooth_scroll_delta.y`
    // is positive when scrolling down (zoom out), so the negation makes
    // wheel-up zoom in.
    let pan_delta =
        if !picker_open && (i.pointer.middle_down() || (ctrl && i.pointer.primary_down())) {
            let d = i.pointer.delta();
            (d.x, d.y)
        } else {
            (0.0, 0.0)
        };
    let zoom = if !picker_open && i.smooth_scroll_delta.y.abs() > f32::EPSILON {
        let factor = ((-i.smooth_scroll_delta.y) * graph::ZOOM_SENSITIVITY).exp();
        let factor = factor.clamp(1.0 / graph::MAX_ZOOM_STEP, graph::MAX_ZOOM_STEP);
        pointer.map(|p| (factor, p))
    } else {
        None
    };
    let mods = crate::app::PointerMods {
        ctrl,
        secondary_pressed: i.pointer.secondary_pressed(),
        secondary_down: i.pointer.secondary_down(),
        secondary_released: i.pointer.secondary_released(),
    };
    (
        WindowFrame {
            pointer,
            primary_pressed: i.pointer.primary_pressed(),
            primary_down: i.pointer.primary_down(),
            primary_released: i.pointer.primary_released(),
            keys,
            pan_delta,
            zoom,
            marquee: graph::frame_marquee(scene, i, sliders_panel),
            selection: Vec::new(),
        },
        mods,
    )
}

impl EguiSurface {
    /// Resize the wgpu surface config to `w`×`h` and reconfigure the surface.
    fn configure_canvas(&mut self, w: u32, h: u32) {
        self.canvas.config.width = w;
        self.canvas.config.height = h;
        self.canvas
            .surface
            .configure(&self.canvas.device, &self.canvas.config);
    }

    /// Mirror a window resize into the wgpu surface. main.rs forwards no window
    /// events yet (task 3.1 wires them), so resizes are detected here.
    fn sync_surface_size(&mut self, w: u32, h: u32) {
        if (w, h) == self.size_px {
            return;
        }
        self.size_px = (w, h);
        self.configure_canvas(w, h);
    }

    /// This frame's egui input, with the window forced in as the single source
    /// of truth for size and scale until real winit events flow.
    fn take_raw_input(
        &mut self,
        window: &Window,
        canvas: (f32, f32),
        scale: f32,
    ) -> egui::RawInput {
        let mut raw_input = self.winit_state.take_egui_input(window);
        raw_input.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(canvas.0, canvas.1),
        ));
        raw_input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(scale);
        raw_input
    }

    /// Acquire this frame's surface texture, reconfiguring a surface that
    /// reports itself suboptimal (no longer matching its config) so the next
    /// frame presents correctly. `None` on a lost/outdated/occluded surface.
    fn acquire_surface_frame(&mut self, w: u32, h: u32) -> Option<wgpu::SurfaceTexture> {
        match self.canvas.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => Some(frame),
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                self.configure_canvas(w, h);
                Some(frame)
            }
            other => {
                eprintln!("[warn] graph window frame acquire failed: {other:?}");
                None
            }
        }
    }

    /// Paint one egui frame into the window and present it, reporting the
    /// frame's input state (task 3.1) for the loop to map onto `App`
    /// mutations. Pointer positions are egui points; the scene is painted 1:1
    /// (one spec pixel = one egui point), so they double as spec-pixel coords.
    /// `selected` is the window-local marquee selection driving the highlight.
    /// `app` flows through so the base paint builds real per-pane specs and
    /// publishes `pane_hit_rects` (renderer-owns-geometry contract).
    ///
    /// Surface dispatch: every pane of the layout arrangement paints its view
    /// (module UI, source viewer, physical, graph, optimizer); with no view open
    /// in any pane the whole window is the bare graph canvas via
    /// [`graph::paint_scene`].
    fn paint(
        &mut self,
        window: &Window,
        app: &mut App,
        scene: Option<&SceneSpec>,
        selected: &[usize],
    ) -> WindowFrame {
        let size = window.inner_size();
        let (w, h) = (size.width.max(1), size.height.max(1));
        let scale = window.scale_factor() as f32;
        let canvas = (w as f32 / scale, h as f32 / scale);

        // The canvas is the visible graph pane: publish its size in points
        // every frame and seed the first-frame fit (design D1/D2).
        publish_window_canvas(app, canvas);
        self.sync_surface_size(w, h);

        let raw_input = self.take_raw_input(window, canvas, scale);
        // Extract keyboard events from raw_input BEFORE run_ui consumes them:
        // they are one-shot in egui, while pointer state (position, button
        // state) is accumulated and can be read after.
        let window_keys = window_graph_keys(&raw_input.events);

        let mut full_output = self.context.run_ui(raw_input, |ui| {
            // ADR 35: the arrangement decides the paint. With nothing open
            // (no view in any pane and no maximize) the whole window is the
            // bare graph canvas; otherwise every pane of the arrangement
            // paints. The module UI is a view, so it counts like any other (D2).
            paint_band(app, ui, scene, selected);
            paint_overlays(app, ui);
        });

        let window_rect =
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(canvas.0, canvas.1));
        // Overlay pointer priority (sections-black-hole-solver 4.3): the
        // sections sliders panel rect, resolved through the same window → cell
        // → pane chain `paint_panes` paints from. The canvas paths below
        // consume it before their own hit-testing — the same early return the
        // minimap click applies — so a press on the panel never starts a node
        // drag, a node select, or a marquee. The panel's own egui widgets read
        // egui's pointer state directly, so they keep working.
        let sliders_panel = graph::sliders_panel_window_rect(app, window_rect);
        // While the picker overlay is open it owns the wheel and the pointer
        // drag (its own frame report above), so the graph camera must not also
        // pan or zoom behind the modal.
        let picker_open = app.showing_picker;
        // Task 3.1: snapshot the processed input so the loop can drive `App`
        // mutations (hit-testing happens in handler.rs against the shared
        // camera).
        // Task 3.1: snapshot the processed input so the loop can drive `App`
        // mutations (hit-testing happens in handler.rs against the shared
        // camera). The pointer modifiers and secondary-button edges ride a
        // second value onto `App`, where the handler reads them; the frame struct
        // stays a pure input snapshot for the graph surface.
        let (window_frame, pointer_mods) = self
            .context
            .input(|i| window_frame_from_input(i, sliders_panel, picker_open, window_keys, scene));
        app.pointer_mods = pointer_mods;
        self.winit_state
            .handle_platform_output(window, full_output.platform_output);

        let pixels_per_point = full_output.pixels_per_point;
        let clipped = self
            .context
            .tessellate(full_output.shapes, pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [w, h],
            pixels_per_point,
        };
        // Canvas clear color (design D7): with a scene it is the scene's
        // already-themed background; without one (empty canvas / letterboxed
        // resize) it falls back to the active theme's graph-canvas token so no
        // egui/wgpu default or hardcoded RGB ever shows through.
        let clear = scene.map_or(theme_clear_color(), |spec| wgpu::Color {
            r: f64::from(spec.background.0) / 255.0,
            g: f64::from(spec.background.1) / 255.0,
            b: f64::from(spec.background.2) / 255.0,
            a: 1.0,
        });

        let mut encoder = self
            .canvas
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let user_cmd_bufs = self.canvas.renderer.update_buffers(
            &self.canvas.device,
            &self.canvas.queue,
            &mut encoder,
            &clipped,
            &screen,
        );
        for (id, deltas) in &full_output.textures_delta.set {
            for delta in deltas {
                self.canvas.renderer.update_texture(
                    &self.canvas.device,
                    &self.canvas.queue,
                    *id,
                    delta,
                );
            }
        }

        let Some(frame) = self.acquire_surface_frame(w, h) else {
            // Lost/outdated/occluded: skip this frame; the next redraw (or
            // resize reconfiguration) retries. Input is still valid.
            return window_frame;
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        {
            let render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("egui graph canvas"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.canvas
                .renderer
                .render(&mut render_pass.forget_lifetime(), &clipped, &screen);
        }
        self.canvas
            .queue
            .submit(user_cmd_bufs.into_iter().chain([encoder.finish()]));
        self.canvas.queue.present(frame);
        // Textures marked for destruction are only freed once the frame that
        // might still reference them has been submitted.
        for id in &full_output.textures_delta.free {
            self.canvas.renderer.free_texture(id);
        }
        // update_texture/free_texture take references and never consume the
        // delta entries, so full_output.textures_delta stays populated after
        // this point. TexturesDelta's Drop asserts it is empty (debug builds
        // only), so clear it explicitly once both deltas are applied.
        full_output.textures_delta.clear();

        // Keep the multiplexed loop hot for egui animations/repaint requests.
        if self.context.has_requested_repaint() {
            window.request_redraw();
        }
        window_frame
    }
}

/// Runs one teardown step, swallowing any panic it raises.
///
/// The panic hook runs while the process is already unwinding, so a panic
/// here — `LocalKey::with` on a destroyed thread-local, or a wgpu object
/// panicking while it drops — would abort the process through a second panic.
/// Containing each step lets the remaining steps still run. A swallowed panic
/// is reported on stderr so it stays diagnosable rather than silent.
pub(crate) fn teardown_step<F: FnOnce()>(label: &str, f: F) {
    if std::panic::catch_unwind(AssertUnwindSafe(f)).is_err() {
        // The error is ignored: the notice must never panic while unwinding,
        // since a second panic would abort the process this helper protects.
        use std::io::Write as _;
        let _ = writeln!(
            std::io::stderr().lock(),
            "[panic] window teardown step contained: {label}"
        );
    }
}

/// Resets the one-shot panic-teardown guard; tests only, so the guard tests
/// are independent of each other and of test order.
#[cfg(test)]
pub(crate) fn reset_teardown_guard() {
    TEARDOWN_DONE.store(false, Ordering::SeqCst);
}

/// Destroys the graph window surface and its canvas; called by the panic hook
/// in `main.rs` so a panic cannot leave an orphaned window on the desktop.
///
/// One-shot: after the first call the window is gone, and a repeated call
/// returns without touching thread-locals that may already be destroyed.
///
/// Each slot clear is a contained `teardown_step`, so a source of panic the
/// `try_borrow_mut` check cannot cover (destroyed TLS, or a wgpu drop during
/// unwinding) does not skip the remaining steps. `try_borrow_mut` is kept so a
/// borrowed slot still cannot recurse; unwinding drops the surface anyway.
/// Order is load-bearing: the wgpu canvas dies before the window, matching the
/// surface's raw-handle safety contract.
pub fn destroy_window_for_panic() {
    // Claim the one-shot before any step so a nested teardown (a panic raised
    // by a drop re-entering this hook) is already a no-op.
    if TEARDOWN_DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    teardown_step("clear EGUI (egui/wgpu canvas)", || {
        EGUI.with(|slot| {
            if let Ok(mut handle) = slot.try_borrow_mut() {
                *handle = None;
            }
        });
    });
    teardown_step("clear DISPLAY (owned display handle)", || {
        DISPLAY.with(|slot| {
            if let Ok(mut handle) = slot.try_borrow_mut() {
                *handle = None;
            }
        });
    });
    teardown_step("clear WINDOW", || {
        WINDOW.with(|slot| {
            if let Ok(mut handle) = slot.try_borrow_mut() {
                *handle = None;
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn clean_window_frame_defaults_to_no_gesture() {
        // A fresh frame carries no pointer, no pan/zoom, and no marquee: the
        // loop must not act on state a clean frame does not provide.
        let frame = WindowFrame::default();
        assert_eq!(frame.pointer, None);
        assert!(!frame.primary_pressed);
        assert!(!frame.primary_down);
        assert!(!frame.primary_released);
        assert!(frame.keys.is_empty());
        assert_eq!(frame.pan_delta, (0.0, 0.0));
        assert_eq!(frame.zoom, None);
        assert_eq!(frame.marquee, None);
    }

    #[test]
    fn ctrl_primary_drag_reports_a_pan_and_suppresses_the_marquee() {
        // graph-rect-zoom-and-ctrl-pan: the input snapshot turns Ctrl+primary
        // into the pan channel and stops the marquee from also claiming the
        // same drag, so panning never selects what the rectangle covers.
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
        let scene = SceneSpec {
            background: (0, 0, 0),
            nodes: vec![],
            edges: vec![],
            clusters: vec![],
        };
        let captured = std::cell::RefCell::new(None);
        let step = |events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                let value = ui
                    .ctx()
                    .input(|i| window_frame_from_input(i, None, false, Vec::new(), Some(&scene)));
                *captured.borrow_mut() = Some(value);
            });
            // The harness owns no renderer: drop the delta explicitly rather
            // than tripping epaint's debug drop assertion.
            out.textures_delta.clear();
            captured.borrow_mut().take().expect("one frame captured")
        };
        let press = |mods: egui::Modifiers| {
            vec![egui::Event::PointerButton {
                pos: egui::pos2(100.0, 100.0),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: mods,
            }]
        };
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        let plain = egui::Modifiers::default();

        // Plain left drag: no pan, and the empty-canvas rectangle is a marquee.
        let mut events = vec![egui::Event::ModifiersChanged(plain)];
        events.extend(press(plain));
        let _ = step(events);
        let (frame, mods) = step(vec![
            egui::Event::ModifiersChanged(plain),
            egui::Event::PointerMoved(egui::pos2(200.0, 170.0)),
        ]);
        assert_eq!(frame.pan_delta, (0.0, 0.0), "left drag does not pan");
        assert!(
            frame.marquee.is_some(),
            "an empty-canvas left drag is still the marquee"
        );
        assert!(!mods.ctrl, "no ctrl in a plain frame");

        // Ctrl+left drag: the same gesture is the pan and nothing else. The
        // modifier arrives as the event winit forwards (`ModifiersChanged`),
        // exactly as `egui-winit` delivers it in the running app.
        let mut events = vec![egui::Event::ModifiersChanged(ctrl)];
        events.extend(press(ctrl));
        let _ = step(events);
        let (frame, mods) = step(vec![
            egui::Event::ModifiersChanged(ctrl),
            egui::Event::PointerMoved(egui::pos2(240.0, 200.0)),
        ]);
        assert!(mods.ctrl, "ctrl is carried to the handler");
        assert!(
            frame.pan_delta != (0.0, 0.0),
            "ctrl+left drag reports a pan delta: {frame:?}"
        );
        assert!(
            frame.marquee.is_none(),
            "ctrl+left drag must not also marquee-select"
        );
    }

    #[test]
    fn graph_window_new_stays_closed_without_an_event_loop() {
        // `GraphWindow::new()` must not touch the display or build an event
        // loop (winit permits one loop per process), so under `cargo test` a
        // fresh handle stays closed and windowless.
        let window = GraphWindow::new();
        assert!(!window.is_open());
        assert_eq!(window.window_id(), None);
        assert!(window.with_window(|_| true).is_none());
    }

    #[test]
    fn overlays_center_on_the_viewport_after_graph_nodes_expand_the_ui() {
        // Regression: the base paint allocates graph-node rects in scene
        // coordinates, and egui's `allocate_rect` expands `ui.max_rect()` to
        // include them. The overlay canvas must come from the viewport, or a
        // centered modal is dragged off to the side of the window.
        crate::theme::set_test_theme(Some(crate::theme::Theme::classic()));
        let mut app = crate::app::App::new();
        app.showing_help = true;
        let ctx = egui::Context::default();
        let canvas = egui::vec2(1280.0, 800.0);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, canvas)),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            let _ = ui.allocate_rect(
                egui::Rect::from_min_size(egui::pos2(3000.0, 20.0), egui::vec2(60.0, 40.0)),
                egui::Sense::hover(),
            );
            assert!(
                ui.max_rect().width() > canvas.x,
                "base paint expanded max_rect: {:?}",
                ui.max_rect()
            );
            paint_overlays(&mut app, ui);
        });
        let t = crate::theme::active();
        let border = t.egui_color(t.validation_modal_border);
        let fill = t.egui_color(t.muted);
        let mut border_rect = None;
        let mut fill_alpha = None;
        for cs in &out.shapes {
            if let egui::epaint::Shape::Rect(r) = &cs.shape {
                if r.stroke.color == border && border_rect.is_none() {
                    border_rect = Some(r.rect);
                }
                if r.fill == fill && r.rect.width() > 400.0 {
                    fill_alpha = Some(r.fill.a());
                }
            }
        }
        let rect = border_rect.expect("help modal border drawn");
        assert!(
            (rect.center().x - canvas.x / 2.0).abs() < 0.5,
            "modal centered on the viewport: {rect:?}"
        );
        assert!(
            (rect.center().y - canvas.y / 2.0).abs() < 0.5,
            "modal centered on the viewport: {rect:?}"
        );
        assert_eq!(fill_alpha, Some(255), "modal fill is opaque");
        out.textures_delta.clear();
        crate::theme::set_test_theme(None);
    }

    /// Build the full graph scene for a paint test (the scene rect only frames
    /// the graph content; each pane publishes its own canvas during paint).
    fn scene_for(app: &App, win: egui::Rect) -> Option<SceneSpec> {
        crate::gui::graph::build_scene_spec(
            app,
            crate::theme::active(),
            crate::gui::graph::graph_pane_rect(app, win).unwrap_or(win),
        )
    }

    /// Run `paint_panes` once inside a headless egui context over an 800x600
    /// band and return the frame output for shape/label assertions.
    fn run_paint_panes(app: &mut App) -> egui::FullOutput {
        run_paint_panes_in(app, egui::vec2(800.0, 600.0))
    }

    /// The same headless pass over a caller-chosen band, for assertions on a
    /// title segment that the default band's ellipsis would cut off.
    fn run_paint_panes_in(app: &mut App, size: egui::Vec2) -> egui::FullOutput {
        let ctx = egui::Context::default();
        let win = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let raw = egui::RawInput {
            screen_rect: Some(win),
            ..Default::default()
        };
        let scene = scene_for(app, win);
        let mut out = ctx.run_ui(raw, |ui| {
            paint_panes(app, ui, scene.as_ref(), &[]);
        });
        // Drop the delta here, not at the end of each test: epaint panics when
        // a FullOutput with unapplied deltas drops, which turns one failed
        // assertion below into a process abort that hides every other result.
        out.textures_delta.clear();
        out
    }

    /// Run `paint_panes` once with the pointer parked at `pos` and one wheel
    /// event of `delta` lines, so a pane's per-frame input report runs for real.
    fn run_paint_panes_with_wheel(app: &mut App, pos: egui::Pos2, delta: f32) -> egui::FullOutput {
        let ctx = egui::Context::default();
        let win = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let raw = egui::RawInput {
            screen_rect: Some(win),
            events: vec![
                egui::Event::PointerMoved(pos),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, delta),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::default(),
                },
            ],
            ..Default::default()
        };
        let scene = scene_for(app, win);
        let mut out = ctx.run_ui(raw, |ui| {
            paint_panes(app, ui, scene.as_ref(), &[]);
        });
        out.textures_delta.clear();
        out
    }

    #[test]
    fn paint_panes_applies_the_viewer_wheel_report() {
        // cxj: `paint_viewer` reports the wheel delta it saw over its content
        // column and the pane dispatch applies it; the report used to be dropped,
        // which left the wheel dead over the source pane.
        let mut app = App::new();
        let patch = crate::patch::Patch::from_ini_file(Path::new("fixtures/source_navigation.ini"))
            .unwrap();
        assert!(app.load_patch(patch));
        assert!(
            app.pane_holding(crate::app::ViewType::SourceViewer)
                .is_some(),
            "the source viewer is open in a pane"
        );
        app.source_scroll = 4;
        // The source viewer sits in the small top pane: 400..800 × 0..300.
        let out = run_paint_panes_with_wheel(&mut app, egui::pos2(600.0, 140.0), -3.0);
        assert_ne!(
            app.source_scroll, 4,
            "the wheel over the source pane must move the scroll"
        );
        drop(out);
    }

    /// Run the band dispatch once over a plain `egui::Context` (no GPU), so the
    /// empty-band and pane branches are both reachable from tests.
    fn run_paint_band(app: &mut App) {
        let ctx = egui::Context::default();
        let win = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let raw = egui::RawInput {
            screen_rect: Some(win),
            ..Default::default()
        };
        let scene = scene_for(app, win);
        let mut out = ctx.run_ui(raw, |ui| {
            paint_band(app, ui, scene.as_ref(), &[]);
        });
        out.textures_delta.clear();
    }

    #[test]
    fn empty_band_publishes_no_hit_geometry() {
        // droid_tui-vvt: the empty-band branch used to leave the previous
        // frame's pane geometry in place, so a click could resolve against panes
        // that are no longer drawn. Both lists must be empty.
        let mut app = App::new();
        app.layout.big_left.view = None;
        app.layout.big_right.view = None;
        app.layout.small_top.view = None;
        app.layout.small_bottom.view = None;
        app.layout.maximized = None;
        // Geometry a previous frame would have published.
        app.pane_hit_rects = vec![(
            crate::panes::PaneId::BigLeft,
            crate::app::Rect::new(0, 0, 10, 10),
        )];
        app.component_rects = vec![(0, crate::app::Rect::new(0, 0, 2, 2))];
        run_paint_band(&mut app);
        assert!(
            app.pane_hit_rects.is_empty(),
            "an empty band publishes no pane hit geometry: {:?}",
            app.pane_hit_rects
        );
        assert!(app.component_rects.is_empty(), "and no component cells");
    }

    fn text_labels(out: &egui::FullOutput) -> Vec<String> {
        out.shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::epaint::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn paint_panes_renders_small_arrangement_headless() {
        // Startup arrangement (spec "Startup pane configuration"): the module
        // UI in the left big pane, the source viewer in the first small pane,
        // and the second small pane empty.
        let mut app = App::new();
        let patch = crate::patch::Patch::from_ini_file(Path::new("fixtures/source_navigation.ini"))
            .unwrap();
        assert!(app.load_patch(patch));
        assert!(
            app.layout.has_small_view(),
            "startup is the small arrangement"
        );

        let mut out = run_paint_panes(&mut app);
        let labels = text_labels(&out);
        assert!(
            labels.iter().any(|l| l.contains("Module UI")),
            "module UI title missing: {labels:?}"
        );
        assert!(
            labels.iter().any(|l| l.contains("Source")),
            "viewer title missing: {labels:?}"
        );
        assert_eq!(
            app.pane_hit_rects.len(),
            3,
            "three panes in the small arrangement"
        );
        let hit_views = app
            .pane_hit_rects
            .iter()
            .filter(|(id, _)| app.layout.pane(*id).view.is_some())
            .count();
        assert_eq!(hit_views, 2, "module UI + source viewer are hit-testable");
        // Geometry: left big pane 0..400, the right half split into two
        // quarter small panes top and bottom (main and small ratios at 0.5).
        let band = to_cell_rect(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        ));
        let geom = app.pane_geometry(band);
        assert_eq!(
            geom[0],
            (
                crate::panes::PaneId::BigLeft,
                crate::app::Rect::new(0, 0, 400, 600)
            )
        );
        assert_eq!(
            geom[1],
            (
                crate::panes::PaneId::SmallTop,
                crate::app::Rect::new(400, 0, 400, 300)
            )
        );
        assert_eq!(
            geom[2],
            (
                crate::panes::PaneId::SmallBottom,
                crate::app::Rect::new(400, 300, 400, 300)
            )
        );
        out.textures_delta.clear();
    }

    #[test]
    fn paint_panes_renders_big_arrangement_headless() {
        // No small-class view open: the right half is one big pane, so the band
        // is two equal big panes side by side (design D1).
        let mut app = App::new();
        let patch = crate::patch::Patch::from_ini_file(Path::new("fixtures/source_navigation.ini"))
            .unwrap();
        assert!(app.load_patch(patch));
        app.open_graph(); // graph lands in the left big pane
        app.layout.small_top.view = None;
        app.layout.small_bottom.view = None;
        app.layout.big_right.view = Some(crate::app::ViewType::Physical);
        app.layout.focus = crate::panes::PaneId::BigRight;
        assert!(!app.layout.has_small_view(), "big arrangement");

        let mut out = run_paint_panes(&mut app);
        assert!(
            !out.shapes.is_empty(),
            "big arrangement must paint both panes"
        );
        assert_eq!(app.pane_hit_rects.len(), 2, "two big panes");
        assert!(app
            .pane_hit_rects
            .iter()
            .any(|(id, _)| *id == crate::panes::PaneId::BigLeft));
        let (_, right) = app
            .pane_hit_rects
            .iter()
            .find(|(id, _)| *id == crate::panes::PaneId::BigRight)
            .expect("right big pane published");
        assert_eq!(*right, crate::app::Rect::new(400, 0, 400, 600));
        out.textures_delta.clear();
    }

    #[test]
    fn paint_panes_maximize_override_fills_the_band() {
        // `z` maximizes the focused pane to the full band (non-latching display
        // state): the arrangement collapses to that one pane.
        let mut app = App::new();
        let patch = crate::patch::Patch::from_ini_file(Path::new("fixtures/source_navigation.ini"))
            .unwrap();
        assert!(app.load_patch(patch));
        app.open_graph(); // graph lands in the left big pane, focused
        app.layout.maximized = Some(crate::panes::PaneId::BigLeft);

        let mut out = run_paint_panes(&mut app);
        assert_eq!(
            app.pane_hit_rects.len(),
            1,
            "maximize collapses to one pane"
        );
        assert_eq!(
            app.pane_hit_rects[0],
            (
                crate::panes::PaneId::BigLeft,
                crate::app::Rect::new(0, 0, 800, 600)
            ),
            "maximized pane fills the whole band"
        );
        // The graph publishes the full band as its canvas.
        assert_eq!(app.graph_canvas_px, Some((800.0, 600.0)));
        // The hidden source viewer must not paint while the graph is maximized.
        let labels = text_labels(&out);
        assert!(
            !labels.iter().any(|l| l.contains("Source")),
            "hidden panes do not paint: {labels:?}"
        );
        out.textures_delta.clear();
    }

    #[test]
    fn paint_panes_focus_border_tokens_headless() {
        // The focused pane's frame uses `pane_focus_border` (2px); every other
        // pane uses `pane_unfocused_border` (1px) (spec "Focus border marks the
        // active pane"). Assert by pane identity, not just color presence.
        let t = crate::theme::active();
        let focus = t.egui_color(t.pane_focus_border);
        let unfocused = t.egui_color(t.pane_unfocused_border);

        // The two big-pane rects in an 800x600 band with the boundary at 0.5.
        let left = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 600.0));
        let right = egui::Rect::from_min_size(egui::pos2(400.0, 0.0), egui::vec2(400.0, 600.0));
        let strokes_at = |out: &egui::FullOutput, target: egui::Rect| -> Vec<egui::Stroke> {
            out.shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    egui::epaint::Shape::Rect(r)
                        if r.stroke.width > 0.0
                            && (r.rect.min - target.min).length() < 1.0
                            && (r.rect.max - target.max).length() < 1.0 =>
                    {
                        Some(r.stroke)
                    }
                    _ => None,
                })
                .collect()
        };

        // Big arrangement: graph left, physical right (both panes frame through
        // `draw_pane_frame`), focus the graph.
        let mut app = App::new();
        let patch = crate::patch::Patch::from_ini_file(Path::new("fixtures/source_navigation.ini"))
            .unwrap();
        assert!(app.load_patch(patch));
        app.open_graph();
        app.layout.small_top.view = None;
        app.layout.small_bottom.view = None;
        app.layout.big_right.view = Some(crate::app::ViewType::Physical);
        app.layout.focus = crate::panes::PaneId::BigLeft;

        let mut out = run_paint_panes(&mut app);
        let left_strokes = strokes_at(&out, left);
        let right_strokes = strokes_at(&out, right);
        assert!(
            left_strokes
                .iter()
                .any(|s| s.color == focus && s.width == 2.0),
            "focused graph pane frame uses the focus token at 2px: {left_strokes:?}"
        );
        assert!(
            right_strokes
                .iter()
                .any(|s| s.color == unfocused && s.width == 1.0),
            "unfocused physical pane frame uses the unfocused token at 1px: {right_strokes:?}"
        );

        // Move focus to the right pane: the tokens swap by pane identity.
        app.layout.focus = crate::panes::PaneId::BigRight;
        let mut out2 = run_paint_panes(&mut app);
        assert!(
            strokes_at(&out2, right).iter().any(|s| s.color == focus),
            "now-focused physical pane uses the focus token"
        );
        assert!(
            strokes_at(&out2, left).iter().any(|s| s.color == unfocused),
            "now-unfocused graph pane uses the unfocused token"
        );
        out.textures_delta.clear();
        out2.textures_delta.clear();
    }

    #[test]
    fn module_ui_hit_geometry_follows_its_pane_through_the_real_paint_path() {
        // Regression (droid_tui-c4x follow-up): the module UI must publish hit
        // geometry in the same space the pointer arrives in. Chaining the real
        // `paint_panes` publication with the real window-frame handler (instead
        // of feeding the handler synthetic rects) is what catches the module UI
        // drawing/hit-testing in rack-local coordinates: with the module UI in
        // a non-origin pane, the center of a published rect must still hover
        // and select its component.
        use crate::gui::WindowFrame;
        use crate::handler::handle_graph_window_frame;
        let mut app = App::new();
        let patch = crate::patch::Patch::from_ini_file(Path::new("fixtures/multi_module_p2b8.ini"))
            .unwrap();
        assert!(app.load_patch(patch));
        // Reachable arrangement (Tab + Alt+b): the module UI in the small top
        // pane, whose origin is not the window origin.
        app.layout.big_left.view = Some(crate::app::ViewType::SourceViewer);
        app.layout.small_top.view = Some(crate::app::ViewType::Physical);
        app.layout.focus = crate::panes::PaneId::SmallTop;

        let mut out = run_paint_panes(&mut app);
        let (_, pane) = app
            .pane_hit_rects
            .iter()
            .find(|(id, _)| *id == crate::panes::PaneId::SmallTop)
            .expect("module UI pane published");
        assert!(pane.x > 0, "the pane must be away from the window origin");
        let (idx, rect) = app.component_rects[0];
        assert!(
            rect.x >= pane.x,
            "published cell rect is anchored in the pane: {rect:?} vs {pane:?}"
        );
        let cx = f32::from(rect.x) + f32::from(rect.width) / 2.0;
        let cy = f32::from(rect.y) + f32::from(rect.height) / 2.0;

        // Hover: the published center must resolve to the drawn component.
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((cx, cy)),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.hovered_component, Some(idx));

        // Click: the same point focuses the component (select, no toggle —
        // droid_tui-8ia click semantics) and reports it.
        let token = app.patch.as_ref().unwrap().hw_components[idx].id.clone();
        let before = app.patch.as_ref().unwrap().hw_components[idx].state.clone();
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((cx, cy)),
                primary_pressed: true,
                primary_down: true,
                ..Default::default()
            },
            &mut app,
        );
        let after = app.patch.as_ref().unwrap().hw_components[idx].state.clone();
        assert_eq!(
            before, after,
            "the published center must not toggle the component"
        );
        assert_eq!(app.selected_component.as_deref(), Some(token.as_str()));
        assert_eq!(
            app.status_message,
            format!("Focused: {token}"),
            "status reports the element focus"
        );
        assert_eq!(app.layout.focus, crate::panes::PaneId::SmallTop);
        out.textures_delta.clear();
    }

    #[test]
    fn module_ui_hit_geometry_follows_its_pane_at_the_default_arrangement() {
        // The startup arrangement (module UI in BigLeft at the window origin)
        // must keep working: a published cell center still hovers its component
        // when the pane origin is zero.
        use crate::gui::WindowFrame;
        use crate::handler::handle_graph_window_frame;
        let mut app = App::new();
        let patch = crate::patch::Patch::from_ini_file(Path::new("fixtures/multi_module_p2b8.ini"))
            .unwrap();
        assert!(app.load_patch(patch));
        let mut out = run_paint_panes(&mut app);
        let (idx, rect) = app.component_rects[0];
        let cx = f32::from(rect.x) + f32::from(rect.width) / 2.0;
        let cy = f32::from(rect.y) + f32::from(rect.height) / 2.0;
        handle_graph_window_frame(
            &WindowFrame {
                pointer: Some((cx, cy)),
                ..Default::default()
            },
            &mut app,
        );
        assert_eq!(app.hovered_component, Some(idx));
        out.textures_delta.clear();
    }

    /// The module-UI pane title as the app composes it, unellipsized: the
    /// painted title is cut to the pane width, so segment assertions read the
    /// full text through a wide rect while the caller's `text_labels` lookup
    /// keeps covering that the title is actually painted.
    fn full_module_ui_title(app: &App) -> String {
        let wide = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(4000.0, 24.0));
        module_ui_pane_title(app, wide)
    }

    #[test]
    fn module_ui_pane_title_carries_the_presentation_and_skeleton_state() {
        // module-ui-labels D12: the view state rides the existing pane title (no
        // new painted strip). `off` drops the labels segment; the skeleton flag
        // names the presentation.
        let mut app = App::new();
        let patch = crate::patch::Patch::from_ini_file(Path::new("fixtures/source_navigation.ini"))
            .unwrap();
        assert!(app.load_patch(patch));
        app.label_presentation = crate::config::LabelPresentation::Auto;
        app.physical_show_skeleton = false;
        let mut out = run_paint_panes(&mut app);
        let labels = text_labels(&out);
        let painted = labels
            .iter()
            .find(|label| label.contains("Module UI"))
            .unwrap_or_else(|| panic!("module UI title missing: {labels:?}"))
            .clone();
        assert!(
            painted.starts_with(" Module UI"),
            "the pane chrome paints the title: {painted}"
        );
        let title = full_module_ui_title(&app);
        assert!(title.contains("labels auto"), "title: {title}");
        assert!(title.contains("skeleton off"), "title: {title}");
        out.textures_delta.clear();

        app.label_presentation = crate::config::LabelPresentation::Off;
        app.physical_show_skeleton = true;
        let mut out = run_paint_panes(&mut app);
        let labels = text_labels(&out);
        assert!(
            labels.iter().any(|label| label.contains("Module UI")),
            "module UI title missing: {labels:?}"
        );
        let title = full_module_ui_title(&app);
        assert!(
            !title.contains("\u{B7} labels"),
            "off hides the labels presentation segment: {title}"
        );
        assert!(title.contains("skeleton on"), "title: {title}");
        out.textures_delta.clear();
    }

    /// module-ui-label-fit 2.3 / D8: the pane title carries the fit that applied
    /// in the same wording as the status hint, and drops it after a manual zoom.
    #[test]
    fn module_ui_pane_title_names_the_fit_that_applied() {
        let mut app = App::new();
        let patch = crate::patch::Patch::from_ini_file(Path::new("fixtures/source_navigation.ini"))
            .unwrap();
        assert!(app.load_patch(patch));

        assert!(app.fit_physical_view(640.0, 520.0));
        let title = full_module_ui_title(&app);
        assert!(
            title.contains("fit(labels)"),
            "the default fit names itself: {title}"
        );

        assert!(app.fit_physical_view_rack(640.0, 520.0));
        let title = full_module_ui_title(&app);
        assert!(title.contains("fit(rack)"), "Shift+F names itself: {title}");
        assert!(!title.contains("fit(labels)"), "{title}");

        // The `f` route returns to the labels fit and the title follows.
        assert!(app.fit_physical_view(640.0, 520.0));
        let title = full_module_ui_title(&app);
        assert!(title.contains("fit(labels)"), "{title}");

        // A manual zoom drops the segment: the title never claims a stale fit.
        app.physical_zoom_about(1.5, (0.0, 0.0));
        let title = full_module_ui_title(&app);
        assert!(
            !title.contains("fit("),
            "a manual zoom drops the fit segment: {title}"
        );
    }

    /// Stage a patch in the temp dir under a test-unique name, so the surface
    /// test can load a declared variant without adding a fixture.
    fn temp_patch(name: &str, contents: &str) -> std::path::PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!("droid-tui-{name}-{}.ini", std::process::id()));
        std::fs::write(&path, contents).expect("stage the temp patch");
        path
    }

    /// The module-UI pane title as the frame painter emitted it (a single galley
    /// per `draw_pane_frame` call).
    fn painted_module_ui_title(out: &egui::FullOutput) -> String {
        let labels = text_labels(out);
        labels
            .iter()
            .find(|label| label.contains("Module UI"))
            .unwrap_or_else(|| panic!("module UI title missing: {labels:?}"))
            .clone()
    }

    /// master-module-resolution 3.1 / spec "Master faceplate": the pane title
    /// names the resolved model, because the faceplate itself cannot say which of
    /// the two masters it is. Asserted on the painted `Shape::Text`, over a band
    /// wide enough that the last segment is never ellipsized away.
    #[test]
    fn module_ui_pane_title_names_the_resolved_master() {
        let declaring = temp_patch(
            "master18-title",
            "# LABELS: master=18\n[copy]\n    input = I1\n    output = O1\n",
        );
        let patch = crate::patch::Patch::from_ini_file(&declaring).expect("parse declaring patch");
        let mut app = App::new();
        assert!(app.load_patch(patch));
        assert_eq!(app.master_model().label(), "MASTER18", "plan resolved");
        let mut out = run_paint_panes_in(&mut app, egui::vec2(1600.0, 600.0));
        let painted = painted_module_ui_title(&out);
        assert!(
            painted.contains("MASTER18"),
            "a declaring patch names MASTER18: {painted}"
        );
        out.textures_delta.clear();
        let _ = std::fs::remove_file(&declaring);

        // A silent patch resolves to MASTER, and the title must not claim 18.
        let silent = temp_patch("master-title", "[copy]\n    input = I1\n    output = O1\n");
        let patch = crate::patch::Patch::from_ini_file(&silent).expect("parse silent patch");
        let mut app = App::new();
        assert!(app.load_patch(patch));
        assert_eq!(app.master_model().label(), "MASTER", "plan resolved");
        let mut out = run_paint_panes_in(&mut app, egui::vec2(1600.0, 600.0));
        let painted = painted_module_ui_title(&out);
        assert!(
            painted.contains("MASTER") && !painted.contains("MASTER18"),
            "a silent patch names MASTER only: {painted}"
        );
        out.textures_delta.clear();
        let _ = std::fs::remove_file(&silent);
    }

    #[test]
    fn paint_panes_publishes_physical_component_rects() {
        // Regression (droid_tui-c4x): the module UI pane must publish its drawn
        // element cells as `component_rects` so the window can hit-test them.
        let mut app = App::new();
        let patch = crate::patch::Patch::from_ini_file(Path::new("fixtures/multi_module_p2b8.ini"))
            .unwrap();
        assert!(app.load_patch(patch));
        assert_eq!(
            app.layout.pane(crate::panes::PaneId::BigLeft).view,
            Some(crate::app::ViewType::Physical),
            "the default arrangement puts the module UI in the left big pane"
        );

        let mut out = run_paint_panes(&mut app);
        // Every published rect lies inside the left big pane, and equals the
        // pane-anchored spec's cells.
        let (_, left) = app
            .pane_hit_rects
            .iter()
            .find(|(id, _)| *id == crate::panes::PaneId::BigLeft)
            .expect("left big pane published");
        let pane = egui::Rect::from_min_size(
            egui::pos2(f32::from(left.x), f32::from(left.y)),
            egui::vec2(f32::from(left.width), f32::from(left.height)),
        );
        let spec = physical::physical_spec(&app, pane).expect("module UI spec");
        let expected: Vec<_> = spec
            .cells
            .iter()
            .filter_map(|c| c.component_index.map(|i| (i, to_cell_rect(c.rect))))
            .collect();
        assert!(!expected.is_empty(), "the module UI draws cells");
        assert_eq!(app.component_rects, expected);
        for (_, rect) in &app.component_rects {
            assert!(
                rect.x >= left.x && rect.y >= left.y,
                "inside pane: {rect:?}"
            );
        }
        out.textures_delta.clear();
    }

    #[test]
    fn paint_panes_clears_stale_component_rects_without_a_physical_pane() {
        // The module UI is the only publisher of `component_rects`; a band with
        // no Physical pane must clear any stale rects so they can never
        // hit-test against the wrong surface.
        let mut app = App::new();
        let patch = crate::patch::Patch::from_ini_file(Path::new("fixtures/source_navigation.ini"))
            .unwrap();
        assert!(app.load_patch(patch));
        app.layout.big_left.view = Some(crate::app::ViewType::Graph);
        app.layout.small_top.view = None;
        app.layout.small_bottom.view = None;
        app.component_rects = vec![(0, crate::app::Rect::new(0, 0, 16, 2))];

        let mut out = run_paint_panes(&mut app);
        assert!(
            app.component_rects.is_empty(),
            "no physical pane publishes nothing"
        );
        out.textures_delta.clear();
    }

    #[test]
    fn paint_panes_graph_publishes_canvas_and_seeds_camera() {
        // The graph pane publishes its own rect as the visible canvas and the
        // first frame seeds the camera from its size, so fit/center/zoom
        // anchoring and arrow-pan gating see the real pane.
        let mut app = App::new();
        let patch = crate::patch::Patch::from_ini_file(Path::new("fixtures/source_navigation.ini"))
            .unwrap();
        assert!(app.load_patch(patch));
        app.open_graph();
        assert!(
            app.graph_camera.is_none(),
            "open_graph leaves the camera unseeded"
        );

        let mut out = run_paint_panes(&mut app);
        // The graph opens in the left big pane: 0.5 of 800 wide, full height.
        let (cw, ch) = app
            .graph_canvas_px
            .expect("canvas published by the pane paint");
        assert!((cw - 400.0).abs() < 0.01, "pane width on canvas: {cw}");
        assert!((ch - 600.0).abs() < 0.01, "pane height on canvas: {ch}");
        assert!(
            app.graph_camera.is_some(),
            "camera seeded from the pane size on the first frame"
        );
        out.textures_delta.clear();
    }

    #[test]
    fn graph_pane_rect_uses_the_class_layout_pane_geometry() {
        // Bug droid_tui-up5: `graph_pane_rect` derived the drawn graph pane from
        // a legacy slot mirror (left_x = width * main_split_ratio, equal-height
        // slots) instead of the class layout's `pane_geometry`, so the scene
        // origin, the first-frame fit, and the mouse origin disagreed with the
        // pane `paint_panes` actually draws the graph in. Here the startup
        // arrangement (module UI big-left + SourceViewer small-top) gets the
        // Graph view opened into the left big pane (0,0,400,600); the retired
        // mirror formula would instead return the top-right small pane
        // (400,0,400,300).
        let mut app = App::new();
        let patch = crate::patch::Patch::from_ini_file(Path::new("fixtures/source_navigation.ini"))
            .unwrap();
        assert!(app.load_patch(patch));
        app.open_graph(); // Graph is Big-class -> replaces the module UI in BigLeft.

        let win = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        // The real pane from the one geometry source the paint path uses.
        let real = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 600.0));
        let pane_from_geometry = app
            .pane_geometry(to_cell_rect(win))
            .into_iter()
            .find_map(|(id, cell)| {
                (app.layout.pane(id).view == Some(crate::app::ViewType::Graph)).then(|| {
                    egui::Rect::from_min_size(
                        egui::pos2(f32::from(cell.x), f32::from(cell.y)),
                        egui::vec2(f32::from(cell.width), f32::from(cell.height)),
                    )
                })
            })
            .expect("the graph is in a pane of the arrangement");
        assert_eq!(pane_from_geometry, real);

        assert_eq!(
            graph_pane_rect(&app, win),
            Some(real),
            "the scene pane must be the class-layout graph pane"
        );
        // Bug droid_tui-up5 guard: the retired mirror formula returned the
        // top-right small pane, so that geometry must never come back.
        let legacy = egui::Rect::from_min_size(egui::pos2(400.0, 0.0), egui::vec2(400.0, 300.0));
        assert_ne!(
            graph_pane_rect(&app, win),
            Some(legacy),
            "must not return the retired mirror geometry"
        );
    }

    #[test]
    fn center_graph_camera_centers_nodes_in_the_real_pane() {
        // Bug droid_tui-up5: `c` (`center_graph_camera`) computed a pane-local
        // pan against the real pane size, but `build_scene_spec` then added the
        // legacy mirror pane's origin, so the bounds center landed off by the
        // origin delta ("nodes move but are not centered"). In the two-pane
        // arrangement the y origin was wrong by half the band height.
        //
        // graph-zoom-node-scaling task 1.3: `c` centers the drawn CONTENT
        // center — the position-bounds center plus half the node world extent,
        // since node positions are top-left corners — so the drawn node BOXES,
        // not just their top-left corners, sit on the pane center.
        //
        // Pins the UNGROUPED renderer: the expectation is the model graph's own
        // position bounds and node extent, which grouping (on by default) would
        // replace with the drawn group nodes.
        let mut app = App::new();
        app.graph_grouping.group_enabled = false;
        let patch = crate::patch::Patch::from_ini_file(Path::new("fixtures/source_navigation.ini"))
            .unwrap();
        assert!(app.load_patch(patch));
        app.open_graph();

        let win = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let real = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 600.0));
        // Realistic flow: the paint publishes the real pane size, then `c`.
        app.graph_camera = None;
        app.fit_graph_camera((real.width(), real.height()));
        let zoom_before = app.graph_camera.unwrap().zoom;
        assert!(
            app.center_graph_camera(),
            "center succeeds with a camera + canvas"
        );
        assert_eq!(
            app.graph_camera.unwrap().zoom,
            zoom_before,
            "centering must not change zoom"
        );

        let pane = graph_pane_rect(&app, win).expect("graph pane open");
        assert_eq!(pane, real);

        // Expectation derived from the app's own positions and extent: the
        // content center is `(min + max + extent) / 2` per axis. No dependency
        // filter is active here, so the drawn positions are `graph_positions`.
        let positions = app.graph_positions.clone();
        let bounds = crate::graph_render::WorldBounds::from_positions(&positions);
        let (nw, nh) = app.graph_fit_node_world();
        assert!(nw > 0.0 && nh > 0.0, "fixture graph has node extents");
        let (ccx, ccy) = (
            (bounds.min_x + bounds.max_x + nw) / 2.0,
            (bounds.min_y + bounds.max_y + nh) / 2.0,
        );
        // `build_scene_spec` re-bases the camera pan by the pane origin, so the
        // scene-space pixel is `world_to_pixel + pane.min`.
        let cam = app.graph_camera.unwrap();
        let (ccx_px, ccy_px) = cam.world_to_pixel(ccx, ccy);
        let (ccx_px, ccy_px) = (ccx_px + pane.min.x, ccy_px + pane.min.y);
        assert!(
            (ccx_px - real.center().x).abs() < 1e-2 && (ccy_px - real.center().y).abs() < 1e-2,
            "content center must map to the pane center: ({ccx_px},{ccy_px}) vs {:?}",
            real.center()
        );

        let scene = build_scene_spec(&app, crate::theme::active(), pane).expect("scene built");
        assert!(!scene.nodes.is_empty(), "fixture graph has nodes");
        // The scene-observable form of the same contract: the CONTENT center —
        // the bounding box of the drawn node top-lefts (spec x/y) plus half the
        // per-axis node extent at this zoom — must sit on the pane center.
        let (mut smin_x, mut smin_y) = (f32::INFINITY, f32::INFINITY);
        let (mut smax_x, mut smax_y) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        let (mut box_w, mut box_h) = (0.0_f32, 0.0_f32);
        for n in &scene.nodes {
            smin_x = smin_x.min(n.x);
            smax_x = smax_x.max(n.x);
            smin_y = smin_y.min(n.y);
            smax_y = smax_y.max(n.y);
            box_w = box_w.max(n.w);
            box_h = box_h.max(n.h);
        }
        let (scx, scy) = (
            (smin_x + smax_x + box_w) / 2.0,
            (smin_y + smax_y + box_h) / 2.0,
        );
        assert!(
            (scx - real.center().x).abs() < 1e-2 && (scy - real.center().y).abs() < 1e-2,
            "content center must map to the pane center: ({scx},{scy}) vs {:?}",
            real.center()
        );
        // Centering must not push any node frame outside the pane.
        for n in &scene.nodes {
            assert!(
                n.x >= real.min.x - 1e-2
                    && n.y >= real.min.y - 1e-2
                    && n.x + n.w <= real.max.x + 1e-2
                    && n.y + n.h <= real.max.y + 1e-2,
                "node frame off-pane: ({},{})-({},{})",
                n.x,
                n.y,
                n.x + n.w,
                n.y + n.h
            );
        }
    }

    /// Run the full base + overlay paint (`paint_panes` then `paint_overlays`)
    /// in one headless frame over an 800x600 band.
    fn run_band(app: &mut App) -> egui::FullOutput {
        let ctx = egui::Context::default();
        let win = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let raw = egui::RawInput {
            screen_rect: Some(win),
            ..Default::default()
        };
        let scene = scene_for(app, win);
        let mut out = ctx.run_ui(raw, |ui| {
            paint_panes(app, ui, scene.as_ref(), &[]);
            paint_overlays(app, ui);
        });
        // See `run_paint_panes`: release the delta before any assertion can run.
        out.textures_delta.clear();
        out
    }

    #[test]
    fn physical_paint_as_a_pane_view_headless() {
        // 2.3: the module UI is a view, not a permanent left pane. A band
        // showing only the module UI still has something to paint and must not
        // fall through to the empty-band graph canvas.
        let band = to_cell_rect(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        ));
        let mut app = App::new();
        let patch =
            crate::patch::Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        assert!(app.load_patch(patch));
        // Close the startup source viewer and clear the second small pane so
        // the module UI is the only view open.
        app.layout.small_top.view = None;
        app.layout.small_bottom.view = None;
        assert!(!app.layout.has_small_view());
        assert!(
            band_has_views(&app, band),
            "the module UI counts as an open view"
        );

        let mut out = run_paint_panes(&mut app);
        let labels = text_labels(&out);
        assert!(
            labels.iter().any(|l| l.contains("Module UI")),
            "module UI pane title missing: {labels:?}"
        );
        assert!(
            labels
                .iter()
                .any(|l| l.contains("P2B8") || l.contains("CV I/O")),
            "module UI faceplates rendered: {labels:?}"
        );
        let hit_views = app
            .pane_hit_rects
            .iter()
            .filter(|(id, _)| app.layout.pane(*id).view.is_some())
            .count();
        assert_eq!(hit_views, 1, "only the module UI pane is hit-testable");
        assert!(app
            .pane_hit_rects
            .iter()
            .any(|(id, _)| *id == crate::panes::PaneId::BigLeft));

        // A band with nothing open has nothing to paint.
        let mut empty = App::new();
        empty.layout.big_left.view = None;
        empty.layout.big_right.view = None;
        empty.layout.small_top.view = None;
        empty.layout.small_bottom.view = None;
        assert!(!band_has_views(&empty, band), "no view open -> empty band");
        out.textures_delta.clear();
    }

    #[test]
    fn optimizer_paints_inside_its_pane_without_overlay_card() {
        // 2.2: the optimizer occupies its own small pane (spec "No overlay
        // card"); running the full base + overlay paint must fill that pane and
        // never emit the legacy overlay card over the band.
        let mut app = App::new();
        let patch =
            crate::patch::Patch::from_ini_file(Path::new("fixtures/own_buttons.ini")).unwrap();
        assert!(app.load_patch(patch));
        app.open_view(crate::app::ViewType::Optimizer);
        assert_eq!(
            app.layout.small_bottom.view,
            Some(crate::app::ViewType::Optimizer),
            "optimizer opens in the free small pane"
        );

        let mut out = run_band(&mut app);
        let t = crate::theme::active();
        let muted = t.egui_color(t.muted);
        // The optimizer fills its own pane: an opaque muted rect at the
        // SmallBottom pane origin (400, 300).
        let fills_pane = out.shapes.iter().any(|cs| match &cs.shape {
            egui::epaint::Shape::Rect(r) => {
                r.fill == muted
                    && r.fill.a() == 255
                    && (r.rect.min.x - 400.0).abs() < 1.0
                    && (r.rect.min.y - 300.0).abs() < 1.0
            }
            _ => false,
        });
        assert!(fills_pane, "optimizer fills its small pane");
        // No card border over the band (the legacy optimizer overlay stroke).
        let border = t.egui_color(t.validation_modal_border);
        assert!(
            !out.shapes.iter().any(|cs| matches!(
                &cs.shape,
                egui::epaint::Shape::Rect(r)
                    if r.stroke.width > 0.0 && r.stroke.color == border
            )),
            "no optimizer overlay card border over the band"
        );
        let labels = text_labels(&out);
        assert!(labels.iter().any(|l| l.contains("Optimizer")), "{labels:?}");
        out.textures_delta.clear();
    }

    #[test]
    fn paint_dispatches_overlays_over_base() {
        // The overlay dispatch sits after the base paint and runs in both
        // branches; with the flags set every overlay's title lands as a text
        // shape in the same frame (mouse routing is out of scope).
        let mut app = App::new();
        app.showing_picker = true;
        app.showing_help = true;
        app.diff_showing = true;
        app.showing_validation = true;
        app.validation_issues = vec![crate::validation::ValidationIssue {
            span: crate::patch::Span {
                line: 0,
                col_start: 0,
                col_end: 4,
            },
            severity: crate::validation::Severity::Warning,
            code: "unknown_circuit".into(),
            message: "unknown circuit foo".into(),
        }];

        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        let mut full_output = ctx.run_ui(raw, |ui| {
            paint_overlays(&mut app, ui);
        });
        let labels: Vec<String> = full_output
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::epaint::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect();
        assert!(
            labels.iter().any(|l| l.contains("File Picker")),
            "picker title missing: {labels:?}"
        );
        // Help paints the active view's bare title; the picker's carries
        // padding, so this exact match only the help paint can satisfy.
        assert!(
            labels
                .iter()
                .any(|l| l.as_str() == crate::help::active_view(&app).title()),
            "help title missing: {labels:?}"
        );
        assert!(
            labels.iter().any(|l| l.contains("Diff")),
            "diff title missing: {labels:?}"
        );
        assert!(
            labels.iter().any(|l| l.contains("Validation")),
            "validation title missing: {labels:?}"
        );
        full_output.textures_delta.clear();
    }

    #[test]
    fn panic_teardown_is_one_shot_and_safe_to_repeat() {
        // Spec "Teardown runs twice": the panic hook may fire again after the
        // first teardown (or while TLS is being destroyed), so a repeated call
        // must be a no-op instead of touching slots that are already gone.
        reset_teardown_guard();
        let first = std::panic::catch_unwind(destroy_window_for_panic);
        assert!(first.is_ok(), "the first panic teardown must not panic");
        let second = std::panic::catch_unwind(destroy_window_for_panic);
        assert!(
            second.is_ok(),
            "a repeated panic teardown must be a no-op, not a panic"
        );
    }

    #[test]
    fn teardown_step_swallows_a_panic_and_keeps_going() {
        // Spec "A failing teardown step is swallowed": a poisoned thread-local
        // access (or a wgpu drop) must not skip the remaining teardown steps,
        // and must not escape the helper to abort an already-unwinding process.
        let ran = std::cell::Cell::new(0);
        teardown_step("deliberately failing test step", || {
            panic!("simulated destroyed-TLS panic")
        });
        teardown_step("following test step", || ran.set(ran.get() + 1));
        assert_eq!(
            ran.get(),
            1,
            "the step after a panicking teardown step must still run"
        );
    }
}
