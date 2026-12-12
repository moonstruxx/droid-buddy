#![deny(unsafe_code)]
use color_eyre::Result;

use droid_tui::app::{App, GraphWindowRequest};
use droid_tui::latency::CostModel;
use droid_tui::{cli, config, layout, schema, theme};

fn main() -> Result<()> {
    color_eyre::install()?;
    // The process argv snapshot, taken once: the subcommand dispatch,
    // `--self-test` and the window path all read it.
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // Config load runs before the window opens so stderr warnings are visible.
    let settings = config::load(&theme::canonical_theme_name, theme::THEMES);
    theme::init(*theme::resolve(&settings.theme));
    // The platform config roots, resolved once and handed to whichever schema
    // install this process performs.
    let xdg = std::env::var_os("XDG_CONFIG_HOME");
    let home = std::env::var_os("HOME");
    let appdata = std::env::var_os("APPDATA");

    // A first argument that exactly names a subcommand is the headless CLI
    // (design D1). It runs before the panic hook and the window machinery so an
    // analysis can never open a window by accident, and it installs its own
    // schema because the executors read the installed one. `--help` needs no
    // special case: `cli::run` prints the usage and exits `cli::EXIT_OK`.
    if argv.first().is_some_and(|arg| cli::is_subcommand(arg)) {
        let command = match cli::parse(&argv) {
            Ok(command) => command,
            Err(error) => {
                eprintln!("{error}");
                eprintln!("{}", cli::usage());
                std::process::exit(cli::EXIT_USAGE);
            }
        };
        // `--no-plugins` installs an embedded-only schema; every other run gets
        // the same merged schema the window uses, so a report never disagrees
        // with the GUI.
        let installed = if cli::no_plugins(&command) {
            let mut embedded_only = settings.clone();
            embedded_only.plugins.enabled = false;
            embedded_only
        } else {
            settings.clone()
        };
        schema::init(
            &installed,
            xdg.as_deref(),
            home.as_deref(),
            appdata.as_deref(),
        );
        // A subcommand is a one-shot command: its exit code is the process exit
        // code, so there is no state left to unwind to after it returns.
        std::process::exit(cli::run(&command, &settings));
    }

    // Install the merged schema (embedded + plugin overlay) before the window
    // opens so plugin shadow/skip warnings print on a clean stderr (ADR 14).
    schema::init(
        &settings,
        xdg.as_deref(),
        home.as_deref(),
        appdata.as_deref(),
    );
    // Destroy the graph window on panic so a panic leaves no orphaned desktop
    // window, then chain the default hook.
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        droid_tui::gui::destroy_window_for_panic();
        previous_hook(info);
    }));

    // `--self-test [patch.ini]` runs the headless smoke test before any window
    // exists: CI has no display, and the point is to prove the paint dispatch
    // works without one. It is the only flag the binary parses; the argv the
    // subcommand dispatch above consumes is everything else.
    let mut args = argv.into_iter();
    let first = args.next();
    if first.as_deref() == Some("--self-test") {
        let patch = args.next().map(std::path::PathBuf::from);
        let report = droid_tui::gui::self_test::run(patch.as_deref());
        for line in report.lines() {
            println!("{line}");
        }
        if !report.passed() {
            color_eyre::eyre::bail!("self-test failed: {}", report.failures().join("; "));
        }
        return Ok(());
    }

    // The optional `argv[1]` path is the patch the window opens with; without
    // one the bundled sample loads. A patch is always installed so the graph
    // can be built and the window paints content instead of its clear color.
    let initial_patch = first.map(std::path::PathBuf::from);

    windowed::run(&settings, initial_patch.as_deref())
}

/// App state seeded from `settings`, shared by the windowed event loop.
fn seed_app(app: &mut App, settings: &config::Settings) {
    // The shared per-circuit cost provider (design D2): config `[latency]`
    // overrides layered over the ramsize heuristic, consumed by every graph
    // build so latency coloring and the optimizer stay coherent.
    app.cost_model = CostModel::from_config(settings);

    // [physical] view defaults (design D12/D13): offset seeds the pan origin,
    // show_skeleton seeds the presentation mode, and rack seeds the case the
    // physical view packs into. Absent `[physical]` defaults mirror App::new,
    // so out-of-box behavior is unchanged. The zoom seeds only when the stored
    // value was written against the current true-1:1 baseline (D13): a legacy
    // value is ignored once and the view opens fitted.
    app.seed_physical_view(&settings.physical);

    // [layout] mode/ordering: seed the graph-arrangement preference
    // (graph-column-layout D5); matching App::new's defaults.
    app.layout_mode = settings.layout.mode;
    app.layout_ordering = settings.layout.ordering;
    app.layout_slice_force = settings.layout.slice_force;
    app.layout_section_force = settings.layout.section_force;
    // The force-mode repulsion gain and cohesion are session-only (no `[layout]`
    // key carries them, mirroring the sections sliders' runtime semantics), so
    // they are seeded from the solver's own knob tuple — the single source of
    // truth for the tuned defaults — rather than from `settings`.
    let force_knobs = layout::SolveKnobs::default();
    app.layout_repulsion_force = force_knobs.repulsion;
    app.layout_cohesion_force = force_knobs.cohesion;

    // [labels]: seed the label-resolution section on App once at startup so
    // painters and the label overlay read it from state (ADR 13) instead of
    // re-reading the config file per frame/event.
    app.labels = settings.labels.clone();

    // [labels] performance_scale: the performance view's base callout size
    // (`Shift`+`+`/`-`), seeded once so the view opens at the persisted scale
    // (100 % is the 14 pt reference).
    app.performance_label_scale = settings.labels.performance_scale as f32;

    // [graph]: the same-type grouping preference (graph-same-type-grouping D6).
    // An absent table seeds App::new's defaults, so out-of-box behavior is
    // unchanged.
    app.seed_graph_grouping(&settings.graph);
}

/// Bundled demo patch shown when no `argv[1]` path is given — the same fixture
/// `--self-test` drives, defined once in the library so the binary and the smoke
/// test cannot drift apart.
const DEMO_PATCH: &str = droid_tui::patch::DEMO_INI;

/// Load the patch the window opens with: the `argv[1]` path when one is given,
/// else the bundled demo. A real patch is always installed so `open_graph` can
/// build a non-empty graph and the window paints content on its first frame
/// instead of its clear color.
fn load_initial_patch(app: &mut App, path: Option<&std::path::Path>) {
    if let Some(path) = path.filter(|p| !p.as_os_str().is_empty()) {
        if try_load_file(app, path) {
            return;
        }
    }
    match droid_tui::patch::Patch::from_ini_str(DEMO_PATCH, String::from("demo")) {
        Ok(patch) => {
            app.load_patch(patch);
        }
        Err(err) => eprintln!("[warn] could not parse the bundled demo patch: {err}"),
    }
}

fn try_load_file(app: &mut App, path: &std::path::Path) -> bool {
    match droid_tui::patch::Patch::from_ini_file(path) {
        Ok(patch) => {
            app.load_patch_at(path, patch);
            true
        }
        Err(err) => {
            eprintln!("[warn] could not load {}: {err}", path.display());
            false
        }
    }
}

/// Startup open (bead droid_tui-59t): the window is the whole app, and
/// `about_to_wait` creates it only from a pending request (opening inside
/// `resumed` crashed on Wayland after a close, commit 136c54c), so `run`
/// queues the initial `Open` — without it the loop idles with no window.
fn queue_startup_window_open(app: &mut App) {
    app.request_graph_window(GraphWindowRequest::Open);
}

/// True when a window event should end the event loop.
///
/// This is the exit decision that regressed twice: droid_tui-7y5, where a
/// close request shut the window but never exited the loop, and
/// droid_tui-5u9, where the keyboard quit flag was ignored. It maps the two
/// quit signals to a bool rather than a winit event, so a `#[cfg(test)]`
/// case can assert it without building an `ActiveEventLoop` or `KeyEvent`.
fn should_exit(close_requested: bool, quit_requested: bool) -> bool {
    close_requested || quit_requested
}

/// The startup window-open outcome as the run's verdict (design D1/D4).
///
/// The window is the application (native-rendering), so a failed startup open
/// has nothing left to run for: `open_window` records the cause here and ends
/// the event loop, and `run` turns this verdict into its `Result` instead of
/// letting the process exit successfully with only a warning on stderr.
fn startup_open_verdict(open_error: Option<String>) -> Result<(), String> {
    match open_error {
        None => Ok(()),
        Some(cause) => Err(format!("failed to open the graph window: {cause}")),
    }
}

/// The post-loop verdict (design D2/D4): a run that never opened a window is
/// not a success.
///
/// This is belt and braces for [`startup_open_verdict`]: even if a future path
/// swallows an open failure again, the process cannot silently report exit 0
/// without a window — the exact regression droid_tui-533 describes. A recorded
/// cause is kept in the message, never replaced by the generic advisory.
fn completion_verdict(window_opened: bool, open_error: Option<&str>) -> Result<(), String> {
    if window_opened {
        return Ok(());
    }
    Err(match open_error {
        Some(cause) => format!("the graph window never opened: {cause}"),
        None => {
            "the graph window never opened; the event loop ended without creating it".to_string()
        }
    })
}

mod windowed {
    use color_eyre::Result;
    use winit::application::ApplicationHandler;
    use winit::event::WindowEvent;
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::window::WindowId;

    use droid_tui::app::{App, GraphWindowRequest};
    use droid_tui::gui::{self, GraphWindow};
    use droid_tui::{config, handler, theme};
    use winit::keyboard::ModifiersState;

    use super::{
        completion_verdict, load_initial_patch, queue_startup_window_open, seed_app, should_exit,
        startup_open_verdict,
    };

    /// The native application: owns the single `App` and the graph window,
    /// driven by winit's event loop (gpu-graph-window design D1).
    struct AppHandler {
        app: App,
        window: GraphWindow,
        error: Option<color_eyre::Report>,
        /// Whether the window was opened at any point in this run. A loop that
        /// ends without it is an error (design D2), never a silent success.
        window_opened: bool,
        /// Current keyboard modifier state, updated on every
        /// `ModifiersChanged` event so that `handle_window_event`
        /// receives accurate Ctrl/Shift/Alt info.
        modifiers: ModifiersState,
    }

    impl AppHandler {
        /// Consume the handler's pending native-window request: the handler
        /// cannot reach `GraphWindow` (owned by this loop), so it queues `Open`
        /// on `App` and the loop opens the window on its next frame. This is the
        /// only window-open path (ADR 36), at startup, so a failure here is
        /// fatal: there is no windowless mode to keep running for.
        fn act_on_window_request(&mut self, event_loop: &ActiveEventLoop) {
            match self.app.take_graph_window_request() {
                GraphWindowRequest::None => {}
                GraphWindowRequest::Open => {
                    if !self.window.is_open() {
                        self.open_window(event_loop);
                    }
                }
            }
        }

        fn open_window(&mut self, event_loop: &ActiveEventLoop) {
            match self.window.open(event_loop) {
                Ok(()) => self.window_opened = true,
                Err(err) => {
                    eprintln!("[warn] graph window open failed ({err})");
                    // D1: the failure becomes the run's error, and the window
                    // being the whole application means the loop ends with it
                    // rather than idling windowless until something else quits.
                    if let Err(message) = startup_open_verdict(Some(err.to_string())) {
                        self.error = Some(color_eyre::Report::msg(message));
                    }
                    event_loop.exit();
                }
            }
        }
    }

    impl ApplicationHandler for AppHandler {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            event_loop.set_control_flow(ControlFlow::Poll);
            // The window opens lazily from `about_to_wait` (which calls
            // `act_on_window_request`) so close/open races are impossible.
        }

        fn window_event(
            &mut self,
            event_loop: &ActiveEventLoop,
            window_id: WindowId,
            event: WindowEvent,
        ) {
            // The app has a single window; ignore events for any other id.
            if self.window.window_id() != Some(window_id) {
                return;
            }
            match event {
                WindowEvent::ModifiersChanged(mods) => {
                    self.modifiers = mods.state();
                }
                WindowEvent::CloseRequested => {
                    self.window.close();
                    if should_exit(true, false) {
                        event_loop.exit();
                    }
                }
                WindowEvent::RedrawRequested => {
                    // Rebuild the scene from App state and push it before
                    // painting so the window shows the current graph (the
                    // loop owns both; `set_scene` no-ops on an unchanged
                    // scene, so an idle loop never re-arms the redraw).
                    // The window's logical rect in points, for the pane
                    // rect and the first-frame fit.
                    let (w, h) = self
                        .window
                        .with_window(|window| {
                            let size = window.inner_size();
                            (size.width.max(1), size.height.max(1))
                        })
                        .unwrap_or((1280, 800));
                    let scale = self
                        .window
                        .with_window(|window| window.scale_factor() as f32)
                        .unwrap_or(1.0);
                    let win = egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(w as f32 / scale, h as f32 / scale),
                    );
                    // A fresh graph open queues a settle animation; start it
                    // before the scene build so this frame draws the seed. The
                    // camera fit below still uses the solved `graph_positions`
                    // (the final layout), so it does not chase the animation.
                    // The first solve after a patch load ran before any pane rect
                    // existed; adopt the live pane aspect once, then start the
                    // settle it re-arms (graph-view-aspect-and-zoom 1.7).
                    self.app.adopt_pending_seed_aspect();
                    self.app.begin_graph_settle();
                    // The rect the graph scene will be painted into this frame:
                    // the class-layout pane holding the graph when one is open,
                    // else the whole window — the same source the render
                    // dispatch uses. The scene builder shifts the camera by
                    // its origin, so fit/center/zoom anchor to this same rect.
                    let pane = gui::graph_pane_rect(&self.app, win).unwrap_or(win);
                    if self.app.graph_camera.is_none() {
                        // First-frame camera fit (bug: the window opened
                        // black, painting the layered seed plane through the
                        // identity camera): seed `App.graph_camera` when
                        // unset, dependency-filter aware, and reuse it after
                        // so pan/zoom survive. The fit anchors to the exact
                        // pane size the scene is painted into (the graph pane,
                        // not the whole window) so c / Shift+c and arrow-pan
                        // gating see the real pane.
                        let fit: Vec<(f32, f32)> = if self.app.dependency_nodes.is_empty() {
                            self.app.graph_positions.clone()
                        } else {
                            self.app
                                .dependency_nodes
                                .iter()
                                .map(|&i| self.app.graph_positions[i])
                                .collect()
                        };
                        self.app.graph_camera = Some(gui::graph_window_fit_camera(
                            &fit,
                            self.app.graph_fit_node_world(),
                            (pane.width(), pane.height()),
                        ));
                    }
                    // Pre-warm the grouping answer before the build: the pass is
                    // quadratic over same-type candidates and the scene build,
                    // holding `&App`, would recompute it on every frame. The
                    // answer is owned here because the `&mut App` borrow that
                    // refreshes it cannot be handed to the build as the `&App` it
                    // takes; cloning the view is one pass over its vectors, not
                    // the grouping pass itself. No graph loaded answers `None`,
                    // which draws exactly what the recompute path draws.
                    let groups = self.app.grouped_view().cloned();
                    let scene = gui::build_scene_spec_with_view(
                        &self.app,
                        theme::active(),
                        pane,
                        groups.as_ref(),
                    );
                    self.window.set_scene(scene.as_ref());
                    // The frame reports the window's input state; the loop
                    // owns `app`, so it maps the interactions here (D6: the
                    // loop acts on what it owns). `app` flows into the paint
                    // so the pane dispatch builds real per-pane specs and
                    // publishes `pane_hit_rects`.
                    if let Some(frame) = self.window.fill_placeholder(&mut self.app) {
                        handler::handle_graph_window_frame(&frame, &mut self.app);
                    }
                    // Keep painting while the settle runs: each frame schedules
                    // the next until it finishes. The loop already polls, so
                    // this is the only redraw driver the animation needs.
                    if self.app.graph_settle_active() {
                        self.window.request_redraw();
                    }
                }
                // Every other event feeds the egui input pipeline so pointer
                // and keyboard input reach the painter's WinitState.
                // Keyboard events also go through the DROID TUI handler so
                // application keybindings (q, l, g v, g g, 1-4, etc.) work.
                other @ WindowEvent::KeyboardInput { .. } => {
                    let quit = handler::handle_window_event(&other, self.modifiers, &mut self.app);
                    if should_exit(false, quit) {
                        event_loop.exit();
                        return;
                    }
                    self.window.window_event(&other);
                    // Force a redraw so DROID handler mutations (picker open,
                    // shift toggle, graph open, etc.) are reflected even when
                    // egui does not think the event needs repainting.
                    self.window.request_redraw();
                }
                other => self.window.window_event(&other),
            }
        }

        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            self.act_on_window_request(event_loop);
        }
    }

    /// The native main loop (design D1): winit's event loop owns the thread
    /// and drives the graph window.
    pub(super) fn run(
        settings: &config::Settings,
        initial_patch: Option<&std::path::Path>,
    ) -> Result<()> {
        // winit allows exactly one EventLoop per process, so it is created
        // here once; GraphWindow::open later creates windows on it.
        let event_loop = EventLoop::new().map_err(|err| {
            color_eyre::Report::msg(format!("failed to create winit event loop: {err}"))
        })?;
        let mut app = App::new();
        seed_app(&mut app, settings);
        load_initial_patch(&mut app, initial_patch);
        // The band opens on the module UI plus the source viewer (spec
        // "Startup pane configuration"); the graph is built only when the
        // user opens it with `g g`, so no graph view is opened here.
        let mut handler = AppHandler {
            app,
            window: GraphWindow::new(),
            error: None,
            window_opened: false,
            modifiers: ModifiersState::empty(),
        };
        queue_startup_window_open(&mut handler.app);
        event_loop
            .run_app(&mut handler)
            .map_err(|err| color_eyre::Report::msg(format!("winit event loop failed: {err}")))?;
        // A recorded startup failure is the run's error (D1); keep the report
        // itself so its message stays the process diagnostic.
        if let Some(error) = handler.error {
            return Err(error);
        }
        // D2: no window ever opened is never a success, even with no cause.
        completion_verdict(handler.window_opened, None).map_err(color_eyre::Report::msg)
    }
}

/// `seed_app` wires the `[physical]`, `[layout]`, `[labels]` and `[graph]`
/// sections into `App` (design D6).
#[cfg(test)]
mod tests {
    use super::*;
    use droid_tui::app::ViewType;

    #[test]
    fn seed_app_seeds_layout_mode_and_ordering_from_settings() {
        let mut settings = config::Settings::default();
        settings.layout.mode = config::LayoutMode::Force;
        settings.layout.ordering = config::LayoutOrdering::Barycenter;
        let mut app = App::new();
        seed_app(&mut app, &settings);
        assert_eq!(app.layout_mode, config::LayoutMode::Force);
        assert_eq!(app.layout_ordering, config::LayoutOrdering::Barycenter);
    }

    #[test]
    fn seed_app_keeps_column_layout_by_default() {
        let settings = config::Settings::default();
        let mut app = App::new();
        seed_app(&mut app, &settings);
        // graph-view-aspect-and-zoom 1.7: the aspect-consuming sections
        // arrangement is the out-of-box default.
        assert_eq!(app.layout_mode, config::LayoutMode::Sections);
        assert_eq!(app.layout_ordering, config::LayoutOrdering::Strict);
    }

    #[test]
    fn load_initial_patch_without_path_loads_demo() {
        let mut app = App::new();
        load_initial_patch(&mut app, None);
        assert!(app.patch.is_some());
        assert_eq!(app.patch.as_ref().map(|p| p.name.as_str()), Some("demo"));
    }

    #[test]
    fn load_initial_patch_with_missing_path_loads_demo() {
        let mut app = App::new();
        load_initial_patch(
            &mut app,
            Some(std::path::Path::new("/nonexistent/nope.ini")),
        );
        assert!(app.patch.is_some());
        assert_eq!(app.patch.as_ref().map(|p| p.name.as_str()), Some("demo"));
    }

    #[test]
    fn load_initial_patch_with_fixture_loads_it() {
        let mut app = App::new();
        load_initial_patch(
            &mut app,
            Some(std::path::Path::new("fixtures/own_buttons.ini")),
        );
        assert!(app.patch.is_some());
        assert_eq!(
            app.patch.as_ref().map(|p| p.name.as_str()),
            Some("own_buttons")
        );
    }

    #[test]
    fn startup_builds_graph_from_loaded_patch() {
        // Regression droid_tui-59t: the window opens at startup and paints
        // the graph on its first frame, so the graph data must be built
        // before the event loop starts.
        let mut app = App::new();
        load_initial_patch(&mut app, None);
        app.open_graph();
        let scene = droid_tui::gui::build_scene_spec(
            &app,
            theme::active(),
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0)),
        );
        let spec = scene.expect("startup must produce a scene to paint");
        assert!(!spec.nodes.is_empty(), "startup must paint nodes");
    }

    #[test]
    fn startup_opens_with_the_module_ui_and_source_viewer() {
        // Spec "Startup pane configuration": the band starts with the module
        // UI in the left big pane and the source viewer in a small pane, and
        // no graph view is opened until the user presses `g g`.
        let mut app = App::new();
        load_initial_patch(&mut app, None);
        assert_eq!(app.layout.big_left.view, Some(ViewType::Physical));
        assert_eq!(app.layout.small_top.view, Some(ViewType::SourceViewer));
        assert_eq!(app.layout.focus, droid_tui::panes::PaneId::BigLeft);
        assert!(app.graph.is_none());
    }

    #[test]
    fn startup_queues_the_window_open_request() {
        // Regression droid_tui-59t: window creation is deferred to
        // `about_to_wait` (136c54c), so startup must leave a pending Open
        // request or the app runs an event loop with no window at all.
        let mut app = App::new();
        assert_eq!(app.take_graph_window_request(), GraphWindowRequest::None);
        queue_startup_window_open(&mut app);
        assert_eq!(app.take_graph_window_request(), GraphWindowRequest::Open);
    }

    #[test]
    fn should_exit_on_close_request() {
        // Regression droid_tui-7y5: a close request shut the window but never
        // exited the event loop.
        assert!(should_exit(true, false));
    }

    #[test]
    fn should_exit_on_quit_request() {
        // Regression droid_tui-5u9: the keyboard quit flag was ignored, so
        // `q` never quit.
        assert!(should_exit(false, true));
    }

    #[test]
    fn should_exit_keeps_running_without_signal() {
        assert!(!should_exit(false, false));
    }

    #[test]
    fn should_exit_on_both_signals() {
        assert!(should_exit(true, true));
    }

    #[test]
    fn startup_open_verdict_is_ok_without_an_open_error() {
        // Spec "Launch opens a window": no recorded failure means the startup
        // open succeeded and the event loop owns a window from here.
        assert_eq!(startup_open_verdict(None), Ok(()));
    }

    #[test]
    fn startup_open_verdict_carries_the_open_failure() {
        // Spec "An unopenable window fails loudly": the recorded cause must be
        // the run's error verbatim, so the process can report it after exit.
        let message = "no display available (X :0)".to_string();
        let err = startup_open_verdict(Some(message.clone()))
            .expect_err("a recorded open failure must not be a success");
        assert!(err.contains(&message), "verdict lost the cause: {err}");
    }

    #[test]
    fn completion_verdict_accepts_a_run_that_opened_a_window() {
        // Spec "The native window is the application": opening the window is
        // the only success, and a stale recorded error must not fail a run
        // that did open one.
        assert_eq!(completion_verdict(true, None), Ok(()));
        assert_eq!(completion_verdict(true, Some("superseded")), Ok(()));
    }

    #[test]
    fn completion_verdict_rejects_a_run_that_never_opened_a_window() {
        // Spec "No window is never a success": exit 0 with no window was the
        // reported symptom, so a loop that ended windowless is an error even
        // when nothing recorded a cause.
        let err =
            completion_verdict(false, None).expect_err("a windowless run must not report success");
        let lower = err.to_lowercase();
        assert!(
            lower.contains("window") && lower.contains("never opened"),
            "verdict must name the missing window: {err}"
        );
    }

    #[test]
    fn completion_verdict_carries_the_open_error_for_a_windowless_run() {
        // When an open failure was recorded, the post-loop verdict must keep
        // its cause rather than replace it with a generic advisory.
        let err = completion_verdict(false, Some("surface creation failed"))
            .expect_err("a windowless run must not report success");
        assert!(
            err.contains("surface creation failed"),
            "verdict lost the recorded cause: {err}"
        );
    }
}
