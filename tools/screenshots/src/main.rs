//! Deterministic README screenshot harness (change `readme-docs`, task 1.1).
//!
//! Renders `docs/assets/*.png` through the app's real egui paint path — the
//! same `paint_panes` / `paint_overlays` dispatch the window loop runs —
//! inside a headless wgpu renderer (`egui_kittest`, `PREDICTABLE` options).
//! Every shot renders twice from fresh state; the harness fails when the two
//! runs differ (nondeterminism) or when a PNG on disk no longer matches a
//! fresh render (stale screenshot). `--bless` rewrites the PNGs.
//!
//! Tools-only crate by task contract: it must not modify `src/`, yet it must
//! paint through `pub(crate)` draw routines. It does both by compiling the
//! app sources in place — each module is shadowed with `#[path]`, and `gui`
//! is textually included so the shot driver lives inside the paint module and
//! sees its private dispatch. No source is copied, so renders always track the
//! current paint path. `CARGO_MANIFEST_DIR`-relative data (`rack_geometry.json`,
//! `controller_geometry.json`) resolves via symlinks next to this manifest.
//!
//! Determinism notes:
//! - Fixed viewport (1280x800, 1.0 px/pt), classic theme, isolated empty XDG
//!   config dir (no user labels/plugins leak in), three warmup frames so the
//!   graph camera seeds from published pane geometry before the capture.
//! - The graph settle animation is time-based, so it is cancelled after setup:
//!   captures show solved positions, never a mid-flight interpolation.
//! - kittest disables cursor blink and scroll animation; font rasterization is
//!   CPU-side and the wgpu renderer runs with predictable options.

// Module shadows: same set and order as `src/lib.rs` (minus `regression`,
// which is `cfg(test)`-only). `crate::X` paths inside the sources resolve to
// these shadows, so the harness compiles the current app code unmodified.
#[path = "../../../src/app.rs"]
pub mod app;
#[path = "../../../src/config.rs"]
pub mod config;
#[path = "../../../src/diff.rs"]
pub mod diff;
#[path = "../../../src/events.rs"]
pub mod events;
#[path = "../../../src/expression.rs"]
pub mod expression;
#[path = "../../../src/favorites.rs"]
pub mod favorites;
#[path = "../../../src/geometry.rs"]
pub mod geometry;
#[path = "../../../src/graph.rs"]
pub mod graph;
#[path = "../../../src/graph_anim.rs"]
pub mod graph_anim;
// Same-type node grouping: `app.rs`, `handler.rs` and the gui read
// `crate::graph_group`, so the shadow has to exist for the staged sources.
#[path = "../../../src/graph_group.rs"]
pub mod graph_group;
#[path = "../../../src/graph_render.rs"]
pub mod graph_render;
#[path = "../../../src/handler.rs"]
pub mod handler;
#[path = "../../../src/help.rs"]
pub mod help;
#[path = "../../../src/latency.rs"]
pub mod latency;
#[path = "../../../src/layout.rs"]
pub mod layout;
#[path = "../../../src/optimize.rs"]
pub mod optimize;
#[path = "../../../src/panes.rs"]
pub mod panes;
#[path = "../../../src/patch.rs"]
pub mod patch;
#[path = "../../../src/performance.rs"]
pub mod performance;
#[path = "../../../src/physical.rs"]
pub mod physical;
#[path = "../../../src/platform.rs"]
pub mod platform;
#[path = "../../../src/plugin.rs"]
pub mod plugin;
// The pure master-module resolver: `app.rs` and `validation.rs` both call
// `crate::rack`, so the harness needs the shadow or the staged sources stop
// resolving it.
#[path = "../../../src/rack.rs"]
pub mod rack;
#[path = "../../../src/schema.rs"]
pub mod schema;
// The shared on-disk store rules (`labels.toml` / `favourites.toml`): `app.rs`
// and `favorites.rs` both call into it, so the harness needs the shadow too
// or the staged sources stop resolving `crate::store`.
#[path = "../../../src/store.rs"]
pub mod store;
#[path = "../../../src/sysex.rs"]
pub mod sysex;
#[path = "../../../src/theme.rs"]
pub mod theme;
#[path = "../../../src/validation.rs"]
pub mod validation;

/// The paint module, textually included: `mod graph;` et al. inside resolve to
/// `src/gui/*.rs` (relative to the included file), and the shot driver below
/// shares the module so it can call the private `paint_panes` dispatch.
pub mod gui {
    include!(concat!(env!("OUT_DIR"), "/gui_mod.rs"));

    /// Paint one full-window frame, mirroring the window loop's
    /// draw→read→dispatch body: arrangement panes (or the bare graph canvas
    /// with nothing open) plus overlays. No selection, no hover, no input.
    pub fn paint_frame(app: &mut App, ui: &mut egui::Ui) {
        let window_rect = ui.max_rect();
        let band = to_cell_rect(window_rect);
        // Mirrors the `scene_for` headless helper: the scene is framed by the
        // graph pane when one is open, else by the whole window.
        let scene = app.graph.as_ref().and_then(|_| {
            build_scene_spec(
                app,
                crate::theme::active(),
                graph_pane_rect(app, window_rect).unwrap_or(window_rect),
            )
        });
        if band_has_views(app, band) {
            paint_panes(app, ui, scene.as_ref(), &[]);
        } else {
            app.component_rects.clear();
            graph::paint_scene(ui, window_rect.size(), scene.as_ref(), &[]);
        }
        paint_overlays(app, ui);
    }
}

use std::io::Cursor;
use std::path::{Path, PathBuf};

use app::{App, ViewType};
use panes::PaneId;

const VIEWPORT: (f32, f32) = (1280.0, 800.0);
const WARMUP_FRAMES: u64 = 3;

/// One render: fixture + arrangement setup. `save` shots land in `docs/assets`
/// (the `docs/assets/README.md` contract); the large-patch renders only prove
/// scale stability and are hash-compared, never saved.
struct Shot {
    /// Output file name under the out dir (empty = stability-only, not saved).
    file: &'static str,
    fixture: &'static str,
    setup: fn(&mut App),
}

fn setup_startup(_app: &mut App) {}

/// The rack-fit overview (change `module-ui-label-fit`, task 3.4): the module
/// UI's `Shift+F` state — the whole rack fitted to the pane and centred, with no
/// label lift — beside `module-ui-labels.png`'s labels fit.
///
/// `fixtures/physical_multirow_rack.ini` packs seventeen faceplates into one
/// ~457 mm row, so the rack fit lands at 37 % and the cells are far too small for
/// most labels: only the 12 mm pot cells still hold a two-line floor-step label,
/// and every 9 mm button, 3 mm LED and switch cell renders without text. That is
/// the trade the overview makes, and the pane title says `fit(rack)` so the state
/// reads as requested rather than as a regression.
///
/// The startup pane is published through the same `refresh_hit_geometry` call
/// the first painted frame makes, so the fit measures the pane actually drawn.
/// The manual-navigation latch then keeps the first frame's labels fit from
/// overwriting the rack fit this shot is about. Field writes before paint only —
/// deterministic, no input.
fn setup_rack_fit(app: &mut App) {
    setup_startup(app);
    app.refresh_hit_geometry(app::Rect::new(0, 0, VIEWPORT.0 as u16, VIEWPORT.1 as u16));
    let Some((_, pane)) = app
        .pane_hit_rects
        .iter()
        .find(|(id, _)| *id == PaneId::BigLeft)
    else {
        return;
    };
    let (pane_w, pane_h) = (pane.width as f32, pane.height as f32);
    app.fit_physical_view_rack(pane_w, pane_h);
    app.physical_fit_pending = false;
    app.physical_nav_latched = true;
}

/// The startup arrangement, zoomed so the module UI's rack fills its pane.
/// The six-controller faceplate fixture draws a ~207 mm rack — wider than any
/// other shot's — so at the default 1:1 zoom its faceplates are only ~38 px
/// wide and the element stacks are hard to judge. The 2x seed below predates
/// the true-1:1 rebaseline (then 207 mm at 2x spanned 620 x 766 px); since
/// `module-ui-labels` the pane fits itself on its first frame, so the fit
/// supersedes this seed and the shot opens at the pane's fit zoom instead.
fn setup_faceplate_stack(app: &mut App) {
    setup_startup(app);
    app.physical_zoom = 2.0;
}

/// The shift-tint arrangement (change `shift-colour-module-ui`, task 3.2):
/// the 2x faceplate-stack zoom plus an active Group2, so member faces tint
/// in the group token. A plain field write before paint — deterministic, no
/// input — and the double-render check enforces it.
fn setup_shift_colour(app: &mut App) {
    setup_faceplate_stack(app);
    app.active_shift = Some(patch::ShiftGroup::Group2);
}

/// The zoom-to-rectangle shot (change `graph-pointer-gestures`): the graph
/// pane with a rectangle in flight, the state the right-button drag paints.
/// Field write before paint only — deterministic, no input.
fn setup_zoom_rect(app: &mut App) {
    setup_graph(app);
    // Corners inside the right big pane (window-space, 1280 x 800 viewport).
    app.graph_zoom_rect = Some((760.0, 90.0, 1150.0, 620.0));
}

fn setup_graph(app: &mut App) {
    // Two-big-pane arrangement (module UI left, graph right): close the
    // startup source viewer first — while a small-class view is open the
    // right half splits and a big-right graph would stay invisible. Focus
    // moves through the public carousel so the legacy focus mirror stays in
    // sync (a direct `layout.focus` write would be clobbered by the next
    // reconcile).
    app.cycle_focus(true);
    app.close_focused_view();
    app.layout.focus = PaneId::BigRight;
    app.open_view(ViewType::Graph);
    app.cancel_graph_settle();
}

/// The sections-mode arrangement (change `sections-black-hole-solver`,
/// task 7.1): the same two-big-pane graph layout as [`setup_graph`], but with
/// the third arrangement mode selected *before* the graph is placed, so the
/// first solve runs through `layout::solve_sections` (patch-order lanes,
/// width-aware, wrapped into rows) rather than column or force mode. A plain
/// field write before paint — no input, deterministic — and the harness's
/// double-render check enforces it. The camera is left unset so the paint
/// path's first-frame fit frames the whole solved layout.
fn setup_sections(app: &mut App) {
    app.layout_mode = config::LayoutMode::Sections;
    setup_graph(app);
}

/// The force-arrangement shot (change `force-arrangement-nonoverlap-and-sliders`,
/// task 4.3): the same two-big-pane graph layout as [`setup_graph`], but with
/// the force arrangement selected *before* the graph is placed, so the first
/// solve runs through `layout::solve` — size-aware repulsion plus the
/// converging separation post-condition — rather than column or sections mode.
/// The arrangement-aware `S` panel is switched on as well, because the force
/// arrangement is where it gained its own rows (Repulsion / Cohesion / Cable).
/// Both are plain field writes before paint — no input, deterministic — and the
/// harness's double-render check enforces it. The camera is left unset so the
/// paint path's first-frame fit frames the whole solved layout.
fn setup_force_sliders(app: &mut App) {
    app.layout_mode = config::LayoutMode::Force;
    setup_graph(app);
    app.showing_sliders = true;
}

fn setup_viewer(app: &mut App) {
    // Source-viewer close-up: focus its small pane through the public
    // carousel (startup focus is BigLeft, SmallTop is next in tree order),
    // then maximize it to the full band.
    app.cycle_focus(true);
    app.maximize_toggle();
}

fn setup_optimizer(app: &mut App) {
    app.open_view(ViewType::Optimizer);
}

fn shots() -> Vec<Shot> {
    vec![
        Shot {
            file: "module-ui.png",
            fixture: "fixtures/own_buttons.ini",
            setup: setup_startup,
        },
        // Fitted-label check (change `module-ui-label-fit`, task 3.4): the
        // ladder-branch fixture carries one written label per outcome the
        // per-cell ladder can reach — a 9 mm button label that wraps, a 12 mm
        // pot label at the 10 pt top step, a 7 mm jack label that steps down, a
        // P8S8 fader label stacked glyph-per-line beside the narrowed track, and
        // a 3 mm LED label no supported zoom can draw whole — so the default
        // view (the fit(labels) fit, applied by the first painted frame) shows
        // every label inside its own cell and the one impossible label annotated
        // outside the rack by the `auto` presentation. No field write: this is
        // the shipped startup state.
        Shot {
            file: "module-ui-labels.png",
            fixture: "fixtures/module_ui_label_fit.ini",
            setup: setup_startup,
        },
        // Rack-fit overview (same task): the same pane, `Shift+F` instead of the
        // default `f` — seventeen faceplates fitted whole and centred, with the
        // labels shrunk away wherever a cell can no longer hold one, and the
        // title naming `fit(rack)`. The counterpart the docs point at when they
        // explain which fit is which.
        Shot {
            file: "module-ui-fit-rack.png",
            fixture: "fixtures/physical_multirow_rack.ini",
            setup: setup_rack_fit,
        },
        Shot {
            file: "graph.png",
            fixture: "fixtures/own_buttons.ini",
            setup: setup_graph,
        },
        Shot {
            file: "source-viewer.png",
            fixture: "fixtures/source_navigation.ini",
            setup: setup_viewer,
        },
        Shot {
            file: "optimizer.png",
            fixture: "fixtures/optimizer_latency.ini",
            setup: setup_optimizer,
        },
        // Faceplate fidelity check (change `controller-geometry-fidelity`,
        // task 3.2): one patch declaring all six corrected controllers, so the
        // P2B8/P4B2/P10 pot stacks, the S10 rotary stack, the E4 encoder stack
        // with its 32-LED rings, and the DB8E encoder below its buttons all
        // render in one startup frame. The startup band's half-width left pane
        // holds the whole ~206 mm rack at the default zoom.
        Shot {
            file: "faceplate-rotary-stack.png",
            fixture: "fixtures/faceplate_rotary_stack.ini",
            setup: setup_faceplate_stack,
        },
        // Button-face + LED-fold check (change `button-led-composition`,
        // task 4.2): P2B8 + B32 round faces and the M4 touch-plate rectangle
        // with their folded LEDs, plus one LED-less pot proving the
        // shape-alone path, in one startup frame.
        Shot {
            file: "button-led-composition.png",
            fixture: "fixtures/button_led_composition.ini",
            setup: setup_faceplate_stack,
        },
        // Static LED-colour check (change `led-register-colour`, task 3.2):
        // a lit P2B8 button face and a lit M4 touch plate in their resolved
        // colours beside the dynamic-cable and sourceless white fallbacks,
        // in one startup frame. Two controllers only, so the 2x stack zoom
        // fits with margin (tighter zooms clipped the M4 plate last time).
        Shot {
            file: "led-register-colour.png",
            fixture: "fixtures/led_register_colour.ini",
            setup: setup_faceplate_stack,
        },
        // Unreferenced-elements check (change `unreferenced-elements`,
        // task 3.2): a partial B32 (5 of 32 buttons) beside a bare E4, so
        // the 27 dimmed unlabelled buttons and the 124 dimmed ring segments
        // read in one startup frame. Two controllers only, so the 2x stack
        // zoom fits with margin.
        Shot {
            file: "unreferenced-elements.png",
            fixture: "fixtures/unreferenced_elements.ini",
            setup: setup_faceplate_stack,
        },
        // Shift-tint check (change `shift-colour-module-ui`, task 3.2):
        // the composition fixture's B2.x buttons are Group2 members
        // (shift groups assign by controller number), so with Group2 active
        // their composed faces tint in the group token while Group1/Group3
        // faces and dimmed unaddressed cells render exactly as unshifted.
        Shot {
            file: "shift-colour.png",
            fixture: "fixtures/button_led_composition.ini",
            setup: setup_shift_colour,
        },
        // Switch-kind glyph check (change `s10-switch-glyphs`, task 3.2):
        // a bare S10 synthesizes the full 10-switch front whose geometry
        // annotates S1.1/S1.2 rotary and the rest toggle, so both glyph arms
        // read on one faceplate. Single controller, so the 2x stack zoom
        // fits with margin.
        Shot {
            file: "s10-switch-kinds.png",
            fixture: "fixtures/s10_switch_kinds.ini",
            setup: setup_faceplate_stack,
        },
        // Sections-mode lane check (change `sections-black-hole-solver`,
        // task 7.1): the smallest fixture carrying two comment banners, each
        // owning two circuits, rendered in the graph pane under
        // `LayoutMode::Sections`. Circuits chain in patch order into one
        // width-aware lane each; the two banner groups read as two contiguous
        // density bands on the single lane row (too few lanes to reach the
        // wrap target), which is what makes this the legible subject.
        Shot {
            file: "sections-lanes.png",
            fixture: "fixtures/graph_topology_error.ini",
            setup: setup_sections,
        },
        // Sections-mode scale check (same task): the 509-section scale anchor
        // in the graph pane under `LayoutMode::Sections`, where the new
        // lane/row arrangement replaced a 40:1 ribbon with a ~1.34 aspect
        // grid. Layout shape, not label text, is the claim: the shot proves
        // the big patch no longer collapses into one flat row.
        Shot {
            file: "sections-scale.png",
            fixture: "fixtures/own_scale.ini",
            setup: setup_sections,
        },
        // Force-arrangement check (change `force-arrangement-nonoverlap-and-
        // sliders`, task 4.3): the dependency-walk fixture in the graph pane
        // under `LayoutMode::Force` with the arrangement-aware `S` panel open.
        // The fixture is the legible subject for the non-overlap claim — it was
        // the second-worst pre-fix case (33 intersecting body pairs among its
        // dozen bodies on a 511-body scale anchor's heels) and small enough
        // that its bodies and labels stay readable at the fit zoom, unlike the
        // scale anchor whose whole world is in frame. The shot carries two
        // claims: no two drawn bodies intersect (the force arrangement's
        // non-overlap post-condition at the shipped defaults), and the panel's
        // three rows name the force knobs — Repulsion, Cohesion, Cable — where
        // the loading-time gate used to lay out nothing but the sections rows.
        Shot {
            file: "force-arrangement.png",
            fixture: "fixtures/graph_dependency_walk.ini",
            setup: setup_force_sliders,
        },
        // Zoom-to-rectangle check (change `graph-pointer-gestures`): the graph
        // pane with a rectangle in flight, exactly the state the right-button
        // drag paints. The corners are window-space and land inside the
        // two-big-pane graph half, so the shot proves the rubber band is drawn
        // over the scene and clipped to the pane.
        Shot {
            file: "graph-zoom-rectangle.png",
            fixture: "fixtures/graph_dependency_walk.ini",
            setup: setup_zoom_rect,
        },
        // The scale anchor (perf-gate `SCALE_ANCHOR`, 509 sections): renders
        // must be stable here too, not just on the small specs.
        Shot {
            file: "",
            fixture: "fixtures/own_scale.ini",
            setup: setup_startup,
        },
        Shot {
            file: "",
            fixture: "fixtures/own_scale.ini",
            setup: setup_graph,
        },
    ]
}

fn load_app(root: &Path, fixture: &str, setup: fn(&mut App)) -> App {
    let mut app = App::new();
    let patch =
        patch::Patch::from_ini_file(&root.join(fixture)).expect("screenshot fixture must parse");
    assert!(app.load_patch(patch), "screenshot fixture must load");
    setup(&mut app);
    app.cancel_graph_settle();
    app
}

/// Render one shot to PNG bytes: fresh app, fixed viewport, warmup frames so
/// pane-published geometry (graph canvas, camera fit) settles, then capture.
fn render_png(root: &Path, shot: &Shot) -> Vec<u8> {
    let app = load_app(root, shot.fixture, shot.setup);
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(VIEWPORT.0, VIEWPORT.1))
        .with_pixels_per_point(1.0)
        .wgpu()
        .build_ui_state(
            |ui: &mut egui::Ui, app: &mut App| {
                // Mirror the window loop's pre-paint step (`main.rs`): the
                // load-time solve ran before any pane rect existed, so the
                // first frame adopts the live pane aspect once and refits
                // (`graph-view-aspect-and-zoom` 1.7). Without it every shot
                // renders the headless fallback wrap, which is a shape the app
                // never shows.
                app.adopt_pending_seed_aspect();
                gui::paint_frame(app, ui);
            },
            app,
        );
    for _ in 0..WARMUP_FRAMES {
        harness.step();
    }
    let image = harness.render().expect("headless wgpu render must succeed");
    assert_eq!(
        (image.width(), image.height()),
        (VIEWPORT.0 as u32, VIEWPORT.1 as u32),
        "capture must match the fixed viewport"
    );
    // Guard against blank captures: a real UI is never one flat color.
    let first = image.pixels().next().expect("capture has pixels");
    assert!(
        image.pixels().any(|p| p != first),
        "capture must not be a single flat color"
    );
    let dyn_image = image::DynamicImage::ImageRgba8(image);
    let mut png = Vec::new();
    dyn_image
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("PNG encode must succeed");
    png
}

/// Stable display hash (FNV-1a/64) for logs; byte equality is the real check.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn usage() -> ! {
    eprintln!("usage: screenshots [--root DIR] [--out DIR] [--bless] [--only a,b,c]");
    eprintln!(
        "  shots: module-ui, module-ui-labels, module-ui-fit-rack, graph, source-viewer, optimizer, faceplate-rotary-stack, button-led-composition, led-register-colour, unreferenced-elements, shift-colour, s10-switch-kinds, sections-lanes, sections-scale, force-arrangement, graph-zoom-rectangle, large-startup, large-graph"
    );
    std::process::exit(2);
}

fn main() {
    let mut root = PathBuf::from(".");
    let mut out: Option<PathBuf> = None;
    let mut bless = false;
    let mut only: Option<Vec<String>> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" => root = PathBuf::from(args.next().unwrap_or_else(|| usage())),
            "--out" => out = Some(PathBuf::from(args.next().unwrap_or_else(|| usage()))),
            "--bless" => bless = true,
            "--only" => {
                only = Some(
                    args.next()
                        .unwrap_or_else(|| usage())
                        .split(',')
                        .map(str::to_string)
                        .collect(),
                );
            }
            _ => usage(),
        }
    }
    let out = out.unwrap_or_else(|| root.join("docs/assets"));

    // Isolate user config: an empty XDG dir means default theme/labels/plugins
    // on every machine, so no local `labels.toml` or `config.toml` can shift
    // a single pixel between runs.
    let xdg = std::env::temp_dir().join(format!("droid-shots-{}.xdg", std::process::id()));
    std::fs::create_dir_all(&xdg).expect("scratch XDG dir");
    // SAFETY: single-threaded startup, before any thread reads the env.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", &xdg);
        std::env::set_var("HOME", &xdg);
    }
    theme::init(theme::Theme::classic());

    let names = [
        "module-ui",
        "module-ui-labels",
        "module-ui-fit-rack",
        "graph",
        "source-viewer",
        "optimizer",
        "faceplate-rotary-stack",
        "button-led-composition",
        "led-register-colour",
        "unreferenced-elements",
        "shift-colour",
        "s10-switch-kinds",
        "sections-lanes",
        "sections-scale",
        "force-arrangement",
        "graph-zoom-rectangle",
        "large-startup",
        "large-graph",
    ];
    let mut failures = 0;
    for (shot, name) in shots().iter().zip(names) {
        if let Some(only) = &only {
            if !only.iter().any(|o| o == name) {
                continue;
            }
        }
        let first = render_png(&root, shot);
        let second = render_png(&root, shot);
        if first != second {
            eprintln!(
                "FAIL {name}: two fresh renders differ ({} vs {} bytes) — nondeterministic paint",
                first.len(),
                second.len()
            );
            failures += 1;
            continue;
        }
        if shot.file.is_empty() {
            println!(
                "ok   {name}: stable across runs ({} bytes, fnv {:016x})",
                first.len(),
                fnv1a(&first)
            );
            continue;
        }
        let path = out.join(shot.file);
        if bless {
            std::fs::create_dir_all(&out).expect("out dir");
            std::fs::write(&path, &first).expect("write PNG");
            println!(
                "blessed {} ({} bytes, fnv {:016x})",
                path.display(),
                first.len(),
                fnv1a(&first)
            );
            continue;
        }
        match std::fs::read(&path) {
            Ok(on_disk) if on_disk == first => {
                println!(
                    "ok   {name}: {} fresh ({} bytes)",
                    path.display(),
                    first.len()
                );
            }
            Ok(_) => {
                eprintln!(
                    "FAIL {name}: {} is stale — re-run with --bless",
                    path.display()
                );
                failures += 1;
            }
            Err(_) => {
                eprintln!(
                    "FAIL {name}: {} missing — re-run with --bless",
                    path.display()
                );
                failures += 1;
            }
        }
    }
    let _ = std::fs::remove_dir_all(&xdg);
    if failures > 0 {
        eprintln!("{failures} screenshot check(s) failed");
        std::process::exit(1);
    }
    println!("all screenshot checks passed");
}
