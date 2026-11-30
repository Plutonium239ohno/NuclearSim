//! The Nuclear Game's control panel (drawn with gui.rs).

use crate::gui::{Gui, Scale, col};
use crate::{Game, Tool};
use macroquad::prelude::*;
use sim_core::game_scenes::{self as scenes, PRESETS, list_scenes, scene_dir};
use sim_core::nucdata::{self, Mode, format_time, info, nuclide_name, parse_nuclide};
use sim_core::nuclear::{EventKind, format_energy, sim_half_life, speed_for};
use sim_core::reactions;
use sim_core::reactor::{SAMPLE_DT, Sample};
use sim_core::reactor::DrainFilter;
use sim_core::render::ViewMode;
use sim_core::walls::{WallKind, WallSpec};
use sim_core::sim::{Config, Sim};

pub const PANEL_W: f32 = 420.0;

#[derive(Default)]
pub struct Actions {
    pub preset: Option<usize>,
    pub clear: bool,
    pub save: bool,
    pub load: Option<String>,
    pub delete: Option<String>,
    pub reset_physics: bool,
    pub export: Option<bool>, // Some(true) = all events, Some(false) = shown
    pub refuel_all: bool,
    /// Switch to point nuclei (true) or nucleon clusters (false).
    pub point_mode: Option<bool>,
    pub undo: bool,
    pub redo: bool,
    pub new_seed: bool,
    pub export_graphs: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Build,
    Controls,
    Reactor,
    Measure,
    Isotopes,
    View,
    Scenes,
    Physics,
    Log,
}

/// Two rows of tabs.
const TABS: [(Tab, &str); 9] = [
    (Tab::Build, "Build"),
    (Tab::Controls, "Controls"),
    (Tab::Reactor, "Reactions"),
    (Tab::Measure, "Measure"),
    (Tab::Isotopes, "Isotopes"),
    (Tab::View, "View"),
    (Tab::Scenes, "Scenes"),
    (Tab::Physics, "Physics"),
    (Tab::Log, "Log"),
];
const FIRST_ROW: usize = 5;

/// Log filters: (label, kinds shown).
const FILTERS: [(&str, &[EventKind]); 7] = [
    ("All", &[]),
    ("Fission", &[EventKind::Fission]),
    ("Fusion", &[EventKind::Fusion]),
    ("Breakup", &[EventKind::Breakup]),
    ("Capture", &[EventKind::Capture]),
    ("Decay", &[EventKind::Decay]),
    ("Other", &[EventKind::Scatter, EventKind::Annihilation, EventKind::Other]),
];

pub struct PanelState {
    pub tab: Tab,
    filter: usize,
    search: String,
    /// Global indices (dropped + position) of the events that pass the filter.
    shown: Vec<u64>,
    /// Filter the cache was built for, and how many events it has seen.
    cache_key: (usize, String),
    seen: u64,
    seed_text: String,
    /// Graph series shown (see SERIES).
    series: [bool; SERIES.len()],
    /// Collapsible sections: open or closed (by key).
    pub open: std::collections::HashMap<&'static str, bool>,
    /// Spawners whose editors are open on the Controls tab (by index).
    pub spawner_open: std::collections::HashMap<usize, bool>,
    /// What's typed in each spawner's "add a nuclide" box.
    pub add_text: std::collections::HashMap<usize, String>,
    pub rule: crate::controls::RuleBuilder,
    pub chart: crate::tabs::Chart,
    /// Build tab: the tool category shown, the tool it was chosen for, and
    /// the last tool used in each category.
    cat: usize,
    cat_tool: Option<Tool>,
    cat_last: [Option<Tool>; TOOL_GROUPS.len()],
}

impl Default for PanelState {
    fn default() -> Self {
        Self { tab: Tab::Build, filter: 0, search: String::new(), shown: Vec::new(), cache_key: (usize::MAX, String::new()), seen: 0, seed_text: String::new(), series: [true, true, true, false, false, true, false, false, true, false], open: Default::default(), spawner_open: Default::default(), add_text: Default::default(), rule: Default::default(), chart: Default::default(), cat: 0, cat_tool: None, cat_last: [None; TOOL_GROUPS.len()] }
    }
}

impl PanelState {
    /// Events currently passing the log filter, oldest first (global index).
    pub fn shown(&self) -> &[u64] {
        &self.shown
    }

    /// Bring the filtered index up to date (incrementally when only new
    /// events arrived).
    fn refresh(&mut self, sim: &Sim) -> u32 {
        let ns = &sim.nuclear;
        let total = ns.dropped + ns.history.len() as u64;
        let key = (self.filter, self.search.trim().to_lowercase());
        if key != self.cache_key || total < self.seen {
            self.shown.clear();
            self.seen = ns.dropped;
            self.cache_key = key.clone();
        }
        let kinds = FILTERS[self.filter].1;
        let before = self.shown.len();
        let start = self.seen.max(ns.dropped);
        for g in start..total {
            let ev = &ns.history[(g - ns.dropped) as usize];
            if (kinds.is_empty() || kinds.contains(&ev.kind)) && (key.1.is_empty() || ev.text.to_lowercase().contains(&key.1)) {
                self.shown.push(g);
            }
        }
        self.seen = total;
        let cut = self.shown.partition_point(|&g| g < ns.dropped);
        if cut > 0 {
            self.shown.drain(..cut);
        }
        (self.shown.len().saturating_sub(before)) as u32
    }
}

/// Human-readable facts about nuclide (z, n): used by the loader and the
/// hover tooltip.
pub fn describe(z: u32, n: u32, cfg: &Config) -> Vec<String> {
    let mut out = Vec::new();
    let a = z + n;
    if a == 0 {
        return out;
    }
    let nuc = info(z, n);
    let sym = nucdata::SYMBOLS.get(z as usize).copied().unwrap_or("?");
    out.push(format!("{}   Z={z}  N={n}  A={a}{}", nuclide_name(z, n), if z > 0 { format!("  ({sym})") } else { String::new() }));
    match nuc.half_life {
        None => out.push("stable".into()),
        Some(t) if t < 1e-12 => out.push(format!("unbound: falls apart at once ({})", format_time(t))),
        Some(t) => out.push(format!("half-life {}   (here: {})", format_time(t), format_time(sim_half_life(t, cfg)))),
    }
    if !nuc.branches.is_empty() && nuc.half_life.is_some() {
        let mut parts: Vec<String> = nuc
            .branches
            .iter()
            .map(|(m, f)| {
                if *f > 0.9999 {
                    m.name().to_string()
                } else if *f >= 0.01 {
                    format!("{} {:.1}%", m.short(), f * 100.0)
                } else {
                    format!("{} {:.1e}%", m.short(), f * 100.0)
                }
            })
            .collect();
        let d = nuc.delayed;
        if d.n > 0.0 {
            parts.push(format!("(β⁻n {:.1}%)", d.n * 100.0));
        }
        if d.p > 0.0 {
            parts.push(format!("(β⁺p {:.1}%)", d.p * 100.0));
        }
        out.push(format!("decays: {}", parts.join(", ")));
        if nuc.branches.iter().any(|b| b.0 == Mode::ElectronCapture) {
            out.push("  electron capture needs an electron at the nucleus".into());
        }
    }
    if a > 1 {
        out.push(format!(
            "binding {:.3} MeV/nucleon   mass excess {:.3} MeV{}",
            nucdata::binding(z, n) / a as f64,
            nucdata::mass_excess(z, n),
            if nuc.measured { "" } else { "  (liquid-drop estimate)" }
        ));
        let (abs, scat) = reactions::thermal_xs(z, n);
        let fis = if reactions::fissile(z, n) { "  FISSILE" } else { "" };
        out.push(format!("thermal n: absorb {}, scatter {}{fis}", barns(abs), barns(scat)));
    }
    out
}

/// Cross-section with sensible precision: "683 b", "2.68 b", "0.000519 b".
fn barns(b: f64) -> String {
    if b >= 100.0 {
        format!("{b:.0} b")
    } else if b >= 1.0 {
        format!("{b:.2} b")
    } else if b > 0.0 {
        format!("{} b", format!("{b:.3e}").parse::<f64>().map(|x| x.to_string()).unwrap_or_default())
    } else {
        "0 b".into()
    }
}

pub(crate) fn kind_color(k: EventKind) -> Color {
    match k {
        EventKind::Fission => Color::from_rgba(255, 140, 90, 255),
        EventKind::Fusion => Color::from_rgba(255, 220, 110, 255),
        EventKind::Breakup => Color::from_rgba(215, 160, 255, 255),
        EventKind::Capture => Color::from_rgba(120, 190, 255, 255),
        EventKind::Scatter => Color::from_rgba(150, 150, 170, 255),
        EventKind::Decay => Color::from_rgba(130, 225, 150, 255),
        EventKind::Annihilation => Color::from_rgba(230, 140, 255, 255),
        EventKind::Other => Color::from_rgba(170, 175, 190, 255),
    }
}

/// Is the mouse over the panel (or its collapsed button)?
pub fn area(g: &Game) -> Rect {
    if g.panel_open { Rect::new(0.0, 0.0, PANEL_W, screen_height()) } else { Rect::new(8.0, 8.0, 170.0, 30.0) }
}

pub fn draw(ui: &mut Gui, sim: &mut Sim, g: &mut Game, ps: &mut PanelState, saved: &mut Vec<String>) -> Actions {
    let mut act = Actions::default();
    // The log index is kept current even while another tab is open.
    let added = ps.refresh(sim);
    if !g.panel_open {
        let r = area(g);
        ui.layout(r.x, r.y, r.w);
        ui.scope("mini");
        if ui.button("Show controls  [Tab]") {
            g.panel_open = true;
        }
        return act;
    }
    let (w, h) = (PANEL_W, screen_height());
    draw_rectangle(0.0, 0.0, w, h, col::PANEL);
    draw_line(w, 0.0, w, h, 1.0, col::EDGE);
    let pad = 12.0;
    ui.layout(pad, 10.0, w - 2.0 * pad);
    ui.scope("header");

    // ---- Header ----
    ui.text("NUCLEAR GAME", pad, 10.0, 18.0, col::TEXT);
    let fps = format!("{} fps   physics {:.1} ms", get_fps(), g.step_ms);
    let fw = ui.text_width(&fps, 14.0);
    ui.text(&fps, w - pad - fw, 13.0, 14.0, col::DIM);
    ui.space(30.0);
    let pause = if g.paused { "▶ Resume" } else { "Pause" };
    match ui.buttons(&[pause, "Step", "Undo", "Redo", "Clear", "Hide"]) {
        Some(0) => g.paused = !g.paused,
        Some(1) => g.step_once = true,
        Some(2) => act.undo = true,
        Some(3) => act.redo = true,
        Some(4) => act.clear = true,
        Some(5) => g.panel_open = false,
        _ => {}
    }
    ui.slider("Simulation speed   [ / ]", &mut g.time_scale, 0.05, 2.0, Scale::Log, 1.0, |v| format!("×{v:.2}"));
    let nuclei = sim.nuclear.census.iter().filter(|c| c.0.0 + c.0.1 > 1).map(|c| c.1).sum::<u32>();
    let t = sim.nuclear.time;
    ui.note(&format!("{} particles   {} nuclei   t = {:.1} s{}", sim.len(), nuclei, t, if g.paused { "   PAUSED" } else { "" }));
    let mut model = sim.point_nuclei as usize;
    if ui.segmented(&["Nucleon clusters", "Point nuclei  [P]"], &mut model, 2) {
        act.point_mode = Some(model == 1);
    }
    if let Some((msg, _)) = &g.message {
        ui.label_col(msg, col::WARN);
    }
    ui.space(4.0);

    // ---- Tabs ----
    let labels: Vec<String> = TABS
        .iter()
        .map(|(t, l)| match t {
            Tab::Log => format!("Log ({})", compact(sim.nuclear.dropped + sim.nuclear.history.len() as u64)),
            _ => l.to_string(),
        })
        .collect();
    let refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
    let mut k = TABS.iter().position(|t| t.0 == ps.tab).unwrap_or(0);
    ui.scope("tabs");
    let mut a = if k < FIRST_ROW { k } else { usize::MAX };
    if ui.tabs(&refs[..FIRST_ROW], &mut a) {
        k = a;
    }
    ui.space(-4.0);
    let mut b = if k >= FIRST_ROW { k - FIRST_ROW } else { usize::MAX };
    if ui.tabs(&refs[FIRST_ROW..], &mut b) {
        k = b + FIRST_ROW;
    }
    ps.tab = TABS[k].0;
    ui.space(4.0);
    let body = Rect::new(pad, ui.y, w - pad - 4.0, h - ui.y - 6.0);
    ui.scope(TABS[k].1);
    match ps.tab {
        Tab::Log => log_tab(ui, sim, ps, body, added, &mut act),
        tab => {
            ui.scroll_begin(TABS[k].1, body);
            match tab {
                Tab::Build => build_tab(ui, sim, g, ps),
                Tab::Controls => crate::controls::controls_tab(ui, sim, ps, &mut act),
                Tab::Reactor => reactor_tab(ui, sim, ps, &mut act),
                Tab::Measure => crate::tabs::measure_tab(ui, sim, g),
                Tab::Isotopes => crate::tabs::isotopes_tab(ui, sim, g, ps),
                Tab::View => view_tab(ui, g),
                Tab::Scenes => scenes_tab(ui, g, saved, &mut act),
                Tab::Physics => {
                    repeatable_section(ui, sim, g, ps, &mut act);
                    physics_tab(ui, sim, &mut act)
                }
                Tab::Log => {}
            }
            ui.space(16.0);
            ui.scroll_end();
        }
    }
    act
}

fn format_watts(w: f64) -> String {
    if w <= 0.0 {
        return "0 W".into();
    }
    let units = [(1e-15, "fW"), (1e-12, "pW"), (1e-9, "nW"), (1e-6, "µW"), (1e-3, "mW"), (1.0, "W")];
    let (k, u) = units.iter().rev().find(|(k, _)| w >= *k).copied().unwrap_or(units[0]);
    let x = w / k;
    let digits = if x >= 100.0 { 0 } else if x >= 10.0 { 1 } else { 2 };
    format!("{x:.digits$} {u} thermal")
}

fn compact(n: u64) -> String {
    if n >= 10_000 { format!("{}k", n / 1000) } else { n.to_string() }
}

// ---------------------------------------------------------------- tabs

/// The Build tab's tool categories.
pub const TOOL_GROUPS: [(&str, &[Tool]); 4] = [
    ("Matter", &[Tool::Nucleus, Tool::Fill, Tool::Spawner, Tool::Electron, Tool::Positron, Tool::Erase]),
    ("Structure", &[Tool::Wall, Tool::EraseWall, Tool::Field, Tool::Pump, Tool::Drain, Tool::Force]),
    ("Reactor", &[Tool::Rod, Tool::FuelChannel, Tool::Source, Tool::Heater, Tool::Converter]),
    ("Edit & measure", &[Tool::Select, Tool::Parts, Tool::Inspect, Tool::Detector]),
];

fn tool_group(t: Tool) -> usize {
    TOOL_GROUPS.iter().position(|g| g.1.contains(&t)).unwrap_or(0)
}

/// The key that picks a tool, if it has one.
fn tool_key(t: Tool) -> Option<&'static str> {
    Some(match t {
        Tool::Nucleus => "1",
        Tool::Erase => "2",
        Tool::Wall => "3",
        Tool::Fill => "4",
        Tool::Rod => "5",
        Tool::FuelChannel => "6",
        Tool::Source => "7",
        Tool::Spawner => "8",
        Tool::Drain => "9",
        Tool::Field => "M",
        Tool::Force => "F",
        Tool::Heater => "H",
        Tool::Select => "S",
        Tool::Inspect => "I",
        Tool::Detector => "K",
        _ => return None,
    })
}

/// Short button label.
fn tool_label(t: Tool) -> &'static str {
    match t {
        Tool::Nucleus => "Nucleus",
        Tool::Fill => "Fill area",
        Tool::Spawner => "Spawner",
        Tool::Electron => "Electron",
        Tool::Positron => "Positron",
        Tool::Erase => "Erase",
        Tool::Wall => "Wall",
        Tool::EraseWall => "Erase wall",
        Tool::Field => "E/B field",
        Tool::Pump => "Pump",
        Tool::Drain => "Drain",
        Tool::Force => "Push / pull",
        Tool::Rod => "Control rod",
        Tool::FuelChannel => "Fuel channel",
        Tool::Source => "n source",
        Tool::Heater => "Heater",
        Tool::Converter => "Converter",
        Tool::Select => "Select",
        Tool::Parts => "Parts",
        Tool::Inspect => "Inspect",
        Tool::Detector => "Detector",
    }
}

/// What a tool does, in one line.
fn tool_summary(t: Tool) -> &'static str {
    match t {
        Tool::Nucleus => "Click to place a nucleus at rest, drag to launch it.",
        Tool::Fill => "Drag a rectangle to fill it with nuclei.",
        Tool::Spawner => "Feeds nuclei in steadily, or fires a beam.",
        Tool::Electron | Tool::Positron => "Click to place one at rest; drag to launch it (the drag sets its speed and direction).",
        Tool::Erase => "Hold to erase nuclei and parts.",
        Tool::Wall => "Draw walls: shape and material below.",
        Tool::EraseWall => "Hold to erase walls.",
        Tool::Field => "Drag a region of electric and/or magnetic field.",
        Tool::Pump => "Drag along the flow: pushes matter that way.",
        Tool::Drain => "Drag a box: removes and measures what enters.",
        Tool::Force => "Hold to pull matter to the mouse, Shift to push.",
        Tool::Rod => "Drag down to lay a control-rod channel.",
        Tool::FuelChannel => "Click: a fuel channel the fuelling machine keeps loaded.",
        Tool::Source => "Click: an Am-Be start-up neutron source.",
        Tool::Heater => "Drag a box: heats the plasma's ions.",
        Tool::Converter => "Drag a box: charged particles' energy becomes electricity.",
        Tool::Select => "Drag a box to select: move, copy, turn, mirror, save as a part.",
        Tool::Parts => "Ready-made parts and your saved blueprints: click one, then place it.",
        Tool::Inspect => "Click a nucleus to see it, or a part to change it in place.",
        Tool::Detector => "Drag a box or a line that counts what passes.",
    }
}

fn build_tab(ui: &mut Gui, sim: &mut Sim, g: &mut Game, ps: &mut PanelState) {
    // ---- Category, then its tools ----
    // The category follows the tool (keys, a paste, Inspect...).
    if ps.cat_tool != Some(g.tool) {
        ps.cat = tool_group(g.tool);
        ps.cat_tool = Some(g.tool);
    }
    ps.cat_last[tool_group(g.tool)] = Some(g.tool);
    let cats: Vec<&str> = TOOL_GROUPS.iter().map(|c| c.0).collect();
    let mut cat = ps.cat;
    if ui.tabs(&cats, &mut cat) {
        // A category opens on the tool last used in it.
        ps.cat = cat;
        g.tool = ps.cat_last[cat].unwrap_or(TOOL_GROUPS[cat].1[0]);
        ps.cat_tool = Some(g.tool);
    }
    let tools = TOOL_GROUPS[ps.cat].1;
    let labels: Vec<String> = tools.iter().map(|&t| format!("{}##tool", tool_label(t))).collect();
    let refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
    let on = tools.iter().position(|&t| t == g.tool);
    let top = ui.alloc(0.0).y;
    let x0 = ui.x();
    let bw = (ui.w - 8.0) / 3.0;
    if let Some(k) = ui.button_grid(&refs, 3, on) {
        g.tool = tools[k];
        ps.cat_tool = Some(g.tool);
    }
    for (k, &t) in tools.iter().enumerate() {
        let r = Rect::new(x0 + (k % 3) as f32 * (bw + 4.0), top + (k / 3) as f32 * 32.0, bw, 28.0);
        let head = match tool_key(t) {
            Some(key) => format!("{}   (key {key})", tool_label(t)),
            None => tool_label(t).to_string(),
        };
        ui.tip_if_hover(r, vec![head, tool_summary(t).to_string()]);
    }
    ui.space(2.0);

    // ---- The tool: what it does, then its settings ----
    let name = TOOL_NAMES.iter().find(|t| t.0 == g.tool).map_or("Tool", |t| t.1);
    match tool_key(g.tool) {
        Some(k) => ui.heading(&format!("{name}  [{k}]")),
        None => ui.heading(name),
    }
    ui.note(tool_summary(g.tool));
    // What a placing tool places comes first.
    if g.tool == Tool::Spawner {
        let mut k = g.beam as usize;
        if ui.segmented(&["Feed (drag sets speed)", "Beam (set energy)"], &mut k, 2) {
            g.beam = k == 1;
        }
    }
    if g.uses_nuclide() && g.tool != Tool::Detector {
        nuclide_picker(ui, sim, g);
        ui.space(4.0);
    }
    match g.tool {
        Tool::Erase | Tool::EraseWall => {
            ui.slider("Eraser size", &mut g.brush_radius, 5.0, 150.0, Scale::Lin, 20.0, |v| format!("{v:.0} px"));
        }
        Tool::Wall => {
            let names: Vec<&str> = crate::draw::SHAPES.iter().map(|s| s.1).collect();
            let mut k = crate::draw::SHAPES.iter().position(|s| s.0 == g.wall_shape).unwrap_or(0);
            if ui.segmented(&names, &mut k, 3) {
                g.wall_shape = crate::draw::SHAPES[k].0;
            }
            ui.note(match g.wall_shape {
                crate::draw::Shape::Freehand => "Drag to draw; Shift-drag for a straight wall.",
                crate::draw::Shape::Line => "Drag from one end to the other.",
                crate::draw::Shape::Rect => "Drag from corner to corner (Ctrl: a square).",
                crate::draw::Shape::Circle => "Drag from the centre outwards: a regular polygon with the sides below.",
                crate::draw::Shape::Polygon => "Click each corner. Click the first corner to close the shape; double-click, Enter or Esc to stop with it open.",
            });
            if g.wall_shape == crate::draw::Shape::Circle {
                ui.stepper("Sides", &mut g.circle_sides, 3, 96);
            }
            let loader_z = g.z;
            wall_options(ui, &mut g.wall, loader_z, "new");
            thickness_slider(ui, g);
            ui.note("These apply to the walls you draw next; walls already drawn keep theirs (hover one to see them).");
        }
        Tool::Spawner => crate::tabs::new_spawner_options(ui, sim, g),
        Tool::Detector => {
            let mut k = g.det_line as usize;
            if ui.segmented(&["Box", "Line"], &mut k, 2) {
                g.det_line = k == 1;
            }
            ui.segmented(&sim_core::detector::DetectFilter::NAMES, &mut g.det_filter, 4);
            ui.checkbox("Count photons and neutrinos too", &mut g.det_light);
            if g.det_filter >= 5 {
                nuclide_picker(ui, sim, g);
            }
        }
        Tool::Heater => {
            ui.slider("Heat ions to", &mut g.heater_kev, 0.5, 1000.0, Scale::Log, 15.0, |v| format!("{v:.1} keV"));
            ui.slider("How fast", &mut g.heater_rate, 0.05, 20.0, Scale::Log, 2.0, |v| format!("{v:.2} /s"));
            ui.note("Best burn temperatures: D-T ~15 keV, D-D ~50, D-He3 ~60, p-B11 ~300.");
        }
        Tool::Converter => {
            ui.slider("Efficiency", &mut g.conv_eff, 0.1, 0.95, Scale::Lin, 0.7, |v| format!("{:.0} %", v * 100.0));
            ui.checkbox("Collect what it has slowed (removes ash)", &mut g.conv_collect);
        }
        Tool::Field => {
            use sim_core::field::FieldShape;
            let names: Vec<&str> = FieldShape::ALL.iter().map(|s| s.name()).collect();
            let mut i = FieldShape::ALL.iter().position(|&s| s == g.field_shape).unwrap_or(0);
            if ui.segmented(&names, &mut i, 3) {
                g.field_shape = FieldShape::ALL[i];
            }
            if g.field_shape == FieldShape::Ring {
                ui.slider("Hole", &mut g.field_hole, 0.05, 0.95, Scale::Lin, 0.5, |v| format!("{:.0}% of the radius", v * 100.0));
            }
            ui.slider("Magnetic: proton turn rate", &mut g.field_b, -10.0, 10.0, Scale::Lin, 2.0, |v| {
                if v == 0.0 { "off".into() } else { format!("{:.2} rad/s {}", v.abs(), if v > 0.0 { "↺" } else { "↻" }) }
            });
            ui.slider("Electric: push on a proton", &mut g.field_e, 0.0, 3000.0, Scale::Lin, 0.0, |v| if v == 0.0 { "off".into() } else { format!("{v:.0} px/s²") });
            if g.field_e > 0.0 {
                let mut k = g.field_dir;
                if ui.segmented(&["→", "↓", "←", "↑"], &mut k, 4) {
                    g.field_dir = k;
                }
            }
            if g.field_b != 0.0 {
                let mut edge = 1.0 + g.field_gradient;
                let what = if g.field_shape == FieldShape::Rect { "B at the ends (mirror)" } else { "B at the rim (well)" };
                if ui.slider(what, &mut edge, 0.2, 8.0, Scale::Log, 1.0, |v| format!("×{v:.2}")) {
                    g.field_gradient = edge - 1.0;
                }
            }
            ui.slider("Electric pull to the centre", &mut g.field_radial, -3000.0, 3000.0, Scale::Lin, 0.0, |v| {
                if v == 0.0 { "off".into() } else if v > 0.0 { format!("{v:.0} px/s² in") } else { format!("{:.0} px/s² out", -v) }
            });
            ui.note("B bends charges into circles (positive: protons turn anticlockwise); E pushes positive charges along it, negative ones against it. Neutrons ignore both. A circle or ring whose B rises towards the rim is a magnetic well: charges that drift out are turned back. A pull to the centre is an electrostatic well (a fusor): ions oscillate through the middle and collide there.");
        }
        Tool::Drain => {
            let names: Vec<&str> = DrainFilter::ALL.iter().map(|f| f.name()).collect();
            let mut k = DrainFilter::ALL.iter().position(|&f| f == g.drain_filter).unwrap_or(0);
            if ui.segmented(&names, &mut k, 2) {
                g.drain_filter = DrainFilter::ALL[k];
            }
        }
        Tool::Pump => {
            ui.slider("Pump speed", &mut g.pump_speed, 5.0, 200.0, Scale::Log, 40.0, |v| format!("{v:.0} px/s"));
            ui.note("Sides (along the flow)");
            let opts = [None, Some(WallKind::Insulator), Some(WallKind::Conductor)];
            let mut k = opts.iter().position(|&o| o == g.pump_walls).unwrap_or(0);
            if ui.segmented(&["Open", "Insulator walls", "Conductor walls"], &mut k, 3) {
                g.pump_walls = opts[k];
            }
            if g.pump_walls.is_some() {
                thickness_slider(ui, g);
            }
        }
        Tool::Force => {
            ui.slider("Strength", &mut g.force_strength, 100.0, 50000.0, Scale::Log, 3000.0, |v| format!("{v:.0} px/s²"));
            ui.slider("Range", &mut g.force_radius, 10.0, 600.0, Scale::Log, 150.0, |v| format!("{v:.0} px"));
        }
        Tool::Fill => {
            ui.slider("Spacing between nuclei", &mut g.fill_gap, 0.0, 40.0, Scale::Lin, 4.0, |v| format!("{v:.0} px"));
        }
        Tool::Select => select_options(ui, sim, g),
        Tool::Parts => parts_library(ui, sim, g),
        _ => {}
    }

    if matches!(
        g.tool,
        Tool::Wall | Tool::Nucleus | Tool::Electron | Tool::Positron | Tool::Spawner | Tool::Fill | Tool::Drain | Tool::Pump | Tool::Rod | Tool::Detector | Tool::Field | Tool::Select
    ) {
        let badge = format!("{}Ctrl {:.0}°", if g.snap.grid_on { format!("grid {:.0} px   ", g.snap.grid) } else { String::new() }, g.snap.angle_step);
        let open = ps.open.entry("snapping").or_insert(false);
        if ui.section("Snapping", &badge, open) {
            ui.checkbox("Snap points to a grid  [G]", &mut g.snap.grid_on);
            if g.snap.grid_on {
                ui.slider("Grid spacing", &mut g.snap.grid, 5.0, 100.0, Scale::Lin, 20.0, |v| format!("{v:.0} px"));
            }
            ui.slider("Angle step (hold Ctrl)", &mut g.snap.angle_step, 1.0, 90.0, Scale::Lin, 15.0, |v| format!("{v:.0}°"));
            ui.note("Hold Ctrl while dragging: walls, launches, spawner aim and detector lines snap to the angle step; rectangles become squares.");
        }
    }
    let open = ps.open.entry("howto").or_insert(false);
    if ui.section("How to use", "", open) {
        for para in tool_help(g.tool).split("\n\n") {
            ui.note(para);
        }
        ui.note("Any tool: the right mouse button pulls matter to the mouse (Shift: pushes), as set under Push / pull. Z opens the zoom window. Change anything already built with Inspect (I): click it. Hover anything for details; hover a tool button for its key.");
    }
}

fn tool_help(t: Tool) -> &'static str {
    match t {
        Tool::Nucleus => "Click: place the nuclide below at rest.  Drag: launch it (energy shown).",
        Tool::Electron | Tool::Positron => "Click to place, drag to launch.",
        Tool::Erase => "Hold to erase nuclei and any reactor part (rods, channels, sources, spawners, drains, pumps, fields, detectors).",
        Tool::Wall => "Pick a shape, then a material and a thickness. Walls already drawn keep theirs: to change one, click it with Inspect (I) - \"make all connected walls like this\" redoes a whole shape.",
        Tool::EraseWall => "Hold the left button over walls to remove them; the circle is the eraser.",
        Tool::Rod => "Drag down to lay a control-rod channel. The rods move together (Controls tab).",
        Tool::FuelChannel => "Click to load the nuclide below and register a fuel channel the fuelling machine keeps loaded.",
        Tool::Source => "Click to add an Am-Be startup neutron source (as many as you like).",
        Tool::Fill => "Drag a rectangle to fill it with the nuclide below: moderator, fuel salt, propellant, a target.",
        Tool::Spawner => "Click to place, or drag to aim. Choose what it fires below; once placed, every spawner can be adjusted on the Controls tab.",
        Tool::Inspect => "Click a nucleus: its properties, the reaction or decay that made it and what it becomes (Measure tab). Click any part (spawner, field, wall, heater, drain...) to change it where it is: its settings open beside it, drag its corners to resize it, its middle to move it.",
        Tool::Heater => "Drag a rectangle: heats the ions in it towards a temperature (radio-frequency or neutral-beam heating). Its power counts against the plant: Q = fusion power ÷ heating power.",
        Tool::Converter => "Drag a rectangle: a direct energy converter. Charged particles crossing it are slowed by retarding grids and ~70 % of their energy becomes electricity; what it has slowed is collected. Put it where fusion products and spent beam leave the plasma.",
        Tool::Detector => "Drag a box (counts what enters it or is made in it) or a line (counts what crosses it). Readings and spectra on the Measure tab.",
        Tool::Field => "Drag a rectangle: a region of electric and/or magnetic field that steers charged particles (beams, plasma traps, mass separation). Adjust it later on the Controls tab.",
        Tool::Drain => "Drag a rectangle: matter entering it is removed and measured (exhaust nozzle, beam dump, drain tank, off-gas).",
        Tool::Pump => "Drag a rectangle along the flow: it pushes matter (not neutrons) that way. Loops make a molten-salt circuit.",
        Tool::Force => "Hold the left button to pull matter towards the mouse, Shift to push it away. The right button does the same with any tool.",
        Tool::Select => "Drag a box around something to select it; drag the selection to move it. Copy, cut, paste, turn and mirror with the buttons or the keys. Esc drops a paste or puts a move back; Ctrl+Z undoes any of it.\n\nAlign to grid moves the selection so its corner sits on the grid, keeping its shape; with grid snap on (G), whatever you move or paste lands aligned. Snap every point puts each wall end and box corner on the grid: tidies up freehand walls.\n\nTurns by other than 90° keep boxes (fields, drains, detector boxes, pumps) upright, and control rods always hang straight down. A mirror image of a magnetic field turns the other way, as it should. Pasted nuclei keep their velocity, turned with the rest.",
        Tool::Parts => "Click a part below, then click in the world to place it (R / Q / E turn it, H mirrors it, Shift-click stamps more, Esc drops it). To save your own, select something with Select (S) and use Save as part.",
    }
}

/// The Select tool's options and buttons.
fn select_options(ui: &mut Gui, sim: &mut Sim, g: &mut Game) {
    use crate::select::Op;
    let mouse: Vec2 = mouse_position().into();
    let run = |o: Op, sim: &mut Sim, g: &mut Game| crate::select::op(sim, g, o, mouse);
    ui.note("Takes");
    let k = &mut g.sel.kinds;
    let (mut w, mut m, mut p) = (k.walls, k.matter, k.parts);
    ui.checkbox("Walls", &mut w);
    ui.checkbox("Matter (nuclei, particles)", &mut m);
    ui.checkbox("Parts (spawners, fields, detectors, drains, pumps, rods, channels, sources)", &mut p);
    *k = sim_core::selection::Kinds { walls: w, matter: m, parts: p };
    let what = if let Some(f) = &g.sel.floating {
        format!("{}: {}", if f.origin.is_some() { "Moving" } else { "Placing" }, f.clip.summary())
    } else if let Some(s) = g.sel.summary(sim) {
        format!("Selected: {s}")
    } else {
        "Nothing selected".into()
    };
    ui.label_col(&what, col::ACCENT);
    if let Some(c) = &g.sel.clip {
        ui.note(&format!("Clipboard: {}", c.summary()));
    }
    let quarter = std::f32::consts::FRAC_PI_2;
    let step = g.snap.angle_step.max(1.0).to_radians();
    match ui.button_grid(&["Copy", "Cut", "Paste", "Duplicate", "Delete", "Select all"], 3, None) {
        Some(0) => run(Op::Copy, sim, g),
        Some(1) => run(Op::Cut, sim, g),
        Some(2) => run(Op::Paste, sim, g),
        Some(3) => run(Op::Duplicate, sim, g),
        Some(4) => run(Op::Delete, sim, g),
        Some(5) => run(Op::SelectAll, sim, g),
        _ => {}
    }
    ui.note("Keys: Ctrl+C copy, Ctrl+X cut, Ctrl+V paste, Ctrl+D duplicate, Del delete, Ctrl+A select all.");
    ui.note("Turn and mirror (the selection in place, or what you're placing)");
    let left = format!("Turn {:.0}° left  Q", g.snap.angle_step);
    let right = format!("Turn {:.0}° right  E", g.snap.angle_step);
    match ui.button_grid(&["90° left  Shift+R", "90° right  R", &left, &right, "Mirror ↔  H", "Mirror ↕  Shift+H"], 2, None) {
        Some(0) => run(Op::Rotate(quarter), sim, g),
        Some(1) => run(Op::Rotate(-quarter), sim, g),
        Some(2) => run(Op::Rotate(step), sim, g),
        Some(3) => run(Op::Rotate(-step), sim, g),
        Some(4) => run(Op::FlipX, sim, g),
        Some(5) => run(Op::FlipY, sim, g),
        _ => {}
    }
    ui.note(&format!("Grid ({:.0} px; spacing under Snapping)", g.snap.grid));
    match ui.button_grid(&["Align to grid", "Snap every point to grid"], 2, None) {
        Some(0) => run(Op::AlignGrid, sim, g),
        Some(1) => run(Op::SnapPoints, sim, g),
        _ => {}
    }
    save_part(ui, sim, g);
}

/// Ready-made parts and saved blueprints: click one to place it (like a
/// paste: turn, mirror, Shift-click to stamp more).
fn parts_library(ui: &mut Gui, sim: &mut Sim, g: &mut Game) {
    use sim_core::blueprint;
    ui.note("Ready-made (hover one to see what it is)");
    let names: Vec<String> = blueprint::STOCK.iter().map(|p| format!("{}##stock", p.0)).collect();
    let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    let mut picked = None;
    let grid_top = ui.alloc(0.0).y;
    if let Some(k) = ui.button_grid(&refs, 2, None) {
        picked = Some(k);
    }
    // Hover a stock part: what it is.
    let rows = blueprint::STOCK.len().div_ceil(2);
    let bw = (ui.w - 4.0) / 2.0;
    for (k, p) in blueprint::STOCK.iter().enumerate() {
        let r = Rect::new(ui.x() + (k % 2) as f32 * (bw + 4.0), grid_top + (k / 2) as f32 * 32.0, bw, 28.0);
        ui.tip_if_hover(r, vec![p.0.to_string(), p.1.to_string()]);
    }
    let _ = rows;
    if let Some(k) = picked {
        let clip = blueprint::stock(k);
        crate::select::place_part(sim, g, clip, blueprint::STOCK[k].0);
    }
    if g.sel.library.is_none() {
        g.sel.library = Some(blueprint::list());
    }
    let saved = g.sel.library.clone().unwrap_or_default();
    if !saved.is_empty() {
        ui.note("Yours");
        for name in &saved {
            match ui.buttons(&[&format!("{name}##bp{name}"), &format!("Delete##bpx{name}")]) {
                Some(0) => match blueprint::load(name) {
                    Ok(clip) => crate::select::place_part(sim, g, clip, name),
                    Err(e) => g.say(format!("Couldn't read {name}: {e}")),
                },
                Some(1) => {
                    let _ = blueprint::delete(name);
                    g.sel.library = None;
                }
                _ => {}
            }
        }
    } else {
        ui.note("Your own parts appear here: select something with Select (S), then Save as part.");
    }
    ui.note(&format!("Parts are kept in {} and work in any scene.", blueprint::parts_dir().display()));
}

/// The Select tool: save the selection as a part for the library.
fn save_part(ui: &mut Gui, sim: &mut Sim, g: &mut Game) {
    use sim_core::blueprint;
    ui.heading("Save as part");
    let resp = ui.text_field("Part name##bpname", &mut g.sel.part_name, "e.g. my heat exchanger");
    let can = g.sel.region.is_some();
    if (ui.button("Save the selection##bpsave") || resp.submitted) && !g.sel.part_name.trim().is_empty() {
        if !can {
            g.say("Select something first (drag a box with the Select tool)");
        } else if let Some(r) = g.sel.region {
            let (clip, _) = sim_core::selection::copy(sim, r, g.sel.kinds);
            match blueprint::save(&g.sel.part_name, &clip, sim.point_nuclei) {
                Ok(p) => g.say(format!("Saved {} ({}) to {}", g.sel.part_name.trim(), clip.summary(), p.display())),
                Err(e) => g.say(format!("Couldn't save: {e}")),
            }
            g.sel.library = None;
        }
    }
    ui.note("Saved parts are placed from the Parts tool (Edit & measure).");
}

/// Tool names for the options heading.
const TOOL_NAMES: [(Tool, &str); 21] = [
    (Tool::Heater, "Plasma heater"),
    (Tool::Converter, "Direct energy converter"),
    (Tool::Select, "Select"),
    (Tool::Parts, "Parts library"),
    (Tool::Nucleus, "Nucleus"),
    (Tool::Electron, "Electron"),
    (Tool::Positron, "Positron"),
    (Tool::Erase, "Erase"),
    (Tool::Wall, "Wall"),
    (Tool::EraseWall, "Erase wall"),
    (Tool::Rod, "Control rod"),
    (Tool::FuelChannel, "Fuel channel"),
    (Tool::Source, "Neutron source"),
    (Tool::Fill, "Fill area"),
    (Tool::Spawner, "Spawner / beam"),
    (Tool::Drain, "Drain"),
    (Tool::Pump, "Pump"),
    (Tool::Force, "Push / pull"),
    (Tool::Inspect, "Inspect"),
    (Tool::Detector, "Detector"),
    (Tool::Field, "E/B field"),
];

/// Choose the nuclide the tool places (or the detector counts). Choosing
/// one never switches tools.
fn nuclide_picker(ui: &mut Gui, sim: &mut Sim, g: &mut Game) {
    ui.heading(match g.tool {
        Tool::Spawner => "Nuclide it fires",
        Tool::Detector => "Nuclide it counts",
        Tool::Fill => "Nuclide to fill with",
        Tool::FuelChannel => "Fuel nuclide",
        _ => "Nuclide",
    });
    let presets: [(&str, u32, u32); 24] = [
        ("n", 0, 1), ("p", 1, 0), ("D", 1, 1), ("T", 1, 2), ("He-3", 2, 1), ("He-4", 2, 2),
        ("Li-6", 3, 3), ("Li-7", 3, 4), ("Be-7", 4, 3), ("B-10", 5, 5), ("C-12", 6, 6), ("C-14", 6, 8),
        ("O-16", 8, 8), ("Fe-56", 26, 30), ("Co-60", 27, 33), ("Sr-90", 38, 52), ("Cd-113", 48, 65), ("Cs-137", 55, 82),
        ("Ra-226", 88, 138), ("Th-232", 90, 142), ("U-235", 92, 143), ("U-238", 92, 146), ("Pu-239", 94, 145), ("Cf-252", 98, 154),
    ];
    let names: Vec<&str> = presets.iter().map(|p| p.0).collect();
    let on = presets.iter().position(|p| (p.1, p.2) == (g.z, g.n));
    if let Some(k) = ui.button_grid(&names, 6, on) {
        let (_, z, n) = presets[k];
        g.choose_nuclide(z, n);
    }
    // Keep the box in step with the choice (unless it's being typed in).
    if !ui.typing() && parse_nuclide(&g.nuclide_text) != Some((g.z, g.n)) {
        g.nuclide_text = nuclide_name(g.z, g.n);
    }
    let r = ui.text_field("Any other", &mut g.nuclide_text, "type one: U-235, Co60, alpha...");
    if r.changed {
        if let Some((z, n)) = parse_nuclide(&g.nuclide_text) {
            g.z = z;
            g.n = n;
        }
    }
    if !g.nuclide_text.trim().is_empty() && parse_nuclide(&g.nuclide_text).is_none() {
        ui.label_col("Not recognised: try \"U-235\", \"Fe56\", \"n\", \"p\", \"alpha\"", col::BAD);
    }
    let (z0, n0) = (g.z, g.n);
    ui.stepper("Protons  Z", &mut g.z, 0, 118);
    ui.stepper("Neutrons  N", &mut g.n, 0, 180);
    if (g.z, g.n) != (z0, n0) {
        g.nuclide_text = nuclide_name(g.z, g.n);
    }
    // Full facts for the Nucleus tool; name and half-life for the others.
    let lines = describe(g.z, g.n, &sim.cfg);
    let shown = if g.tool == Tool::Nucleus { lines.len() } else { 2 };
    if let Some((first, rest)) = lines.split_first() {
        ui.space(2.0);
        ui.label_col(first, col::ACCENT);
        for l in rest.iter().take(shown.saturating_sub(1)) {
            ui.note(l);
        }
    }
    if matches!(g.tool, Tool::Nucleus | Tool::Fill) {
        ui.space(4.0);
        let mut matter = sim.cfg.matter;
        if ui.checkbox("In matter (off: vacuum, bare ions repel)", &mut matter) {
            sim.cfg = sim.cfg.clone().with_medium(matter);
        }
        ui.checkbox("Add electrons with each nucleus", &mut g.with_electrons);
    }
}

/// Thickness of the next wall (only new walls).
fn thickness_slider(ui: &mut Gui, g: &mut Game) {
    let mut t = g.wall.half * 2.0;
    if ui.slider("Thickness of new walls", &mut t, 1.0, 16.0, Scale::Lin, 4.0, |v| format!("{v:.0} px")) {
        g.wall.half = (t * 0.5).max(0.5);
    }
}

/// What a filter wall sorts by, and which way. `key` keeps the widgets of
/// different walls apart.
fn filter_options(ui: &mut Gui, w: &mut WallSpec, loader_z: u32, key: &str) {
    use sim_core::walls::{FilterRule, describe_filter};
    let names: Vec<&str> = FilterRule::ALL.iter().map(|r| r.name()).collect();
    let mut k = FilterRule::ALL.iter().position(|&r| r == w.rule).unwrap_or(0);
    let names: Vec<String> = names.iter().map(|n| format!("{n}##fr{key}")).collect();
    let names: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    if ui.segmented(&names, &mut k, 4) {
        let new = FilterRule::ALL[k];
        if new != w.rule {
            // Sensible starting points: xenon; heavy nuclei (A >= 40).
            w.filter_z = match new {
                FilterRule::Mass => 40,
                _ if w.rule == FilterRule::Mass => 54,
                _ => w.filter_z,
            };
        }
        w.rule = new;
    }
    let senses: [&str; 2] = match w.rule {
        FilterRule::Element => ["Pass all but it", "Pass only it"],
        FilterRule::Charged => ["Pass only neutral", "Pass only charged"],
        FilterRule::Energy => ["Pass only below", "Pass only at or above"],
        FilterRule::Mass => ["Pass all but A ≥", "Pass only A ≥"],
    };
    let mut k = w.only as usize;
    let senses: Vec<String> = senses.iter().map(|n| format!("{n}##fs{key}")).collect();
    let senses: Vec<&str> = senses.iter().map(|s| s.as_str()).collect();
    if ui.segmented(&senses, &mut k, 2) {
        w.only = k == 1;
    }
    match w.rule {
        FilterRule::Element => {
            ui.stepper(&format!("Element  Z (0 = neutrons)##fz{key}"), &mut w.filter_z, 0, 118);
            if ui.button(&format!("Use the loader's element ({})##filterz{key}", nucdata::SYMBOLS.get(loader_z as usize).copied().unwrap_or("n"))) {
                w.filter_z = loader_z;
            }
        }
        FilterRule::Charged => ui.note("Charged: protons, nuclei, electrons, positrons. Neutral: free neutrons and photons (neutrinos pass every wall)."),
        FilterRule::Energy => {
            ui.slider(&format!("Energy threshold##ft{key}"), &mut w.threshold, 1e-9, 200.0, Scale::Log, 1.0, |v| sim_core::nuclear::format_energy(v as f64));
            ui.note("Kinetic energy of the whole particle or nucleus. Thermal neutrons ~25 meV, fission neutrons ~2 MeV, alphas ~5 MeV, fission fragments ~70-100 MeV. Hover a particle to see its energy.");
        }
        FilterRule::Mass => {
            ui.stepper(&format!("Mass number  A##fa{key}"), &mut w.filter_z, 1, 300);
            ui.note("Counts nuclei only (A = protons + neutrons). Free neutrons and protons are A = 1.");
        }
    }
    ui.label_col(&format!("This filter {}", describe_filter(w.rule, w.filter_z, w.threshold, w.only)), col::ACCENT);
}

/// A wall's material and its settings (new walls, or one being edited).
pub fn wall_options(ui: &mut Gui, w: &mut WallSpec, loader_z: u32, key: &str) {
    use sim_core::walls::Engine;
    ui.note("Material");
    let names: Vec<String> = WallKind::ALL.iter().map(|k| format!("{}##wk{key}", k.name())).collect();
    let names: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    let mut k = WallKind::ALL.iter().position(|&x| x == w.kind).unwrap_or(0);
    if ui.segmented(&names, &mut k, 3) && WallKind::ALL[k] != w.kind {
        w.kind = WallKind::ALL[k];
        w.reflect_neutrons = w.kind.reflects_neutrons();
        w.ev = w.kind.default_ev();
    }
    ui.note(match w.kind {
        WallKind::Insulator => "Thick wall: no heat passes.",
        WallKind::Conductor => "Thin metal: takes heat from whatever touches one side and gives it to the other, and along connected conductors.",
        WallKind::FreezePlug => "Frozen salt: conducts like metal and melts away above the melt temperature (Physics tab).",
        WallKind::Filter => "Membrane that sorts what crosses it: what it stops bounces off. Insulating.",
        WallKind::Generator => "The hot side of a heat engine: draws heat from what touches it (and from connected conductors) and makes electricity, at most the Carnot share against a 300 K cold side. Line a coolant loop or the outside of a vessel with it.",
        WallKind::Cell => "Semiconductor cell. Photovoltaic: light above the band gap makes electricity, light below it passes through. Betavoltaic: electrons, positrons and light ions that hit it are absorbed and some of their energy collected. Gamma rays mostly pass.",
        WallKind::Scintillator => "Crystal that absorbs gamma rays, X-rays and light charged particles and gives out ~12 % of their energy as light of one colour. Pair it with a cell tuned to that light: a nuclear battery.",
    });
    match w.kind {
        WallKind::Filter => filter_options(ui, w, loader_z, key),
        WallKind::Generator => {
            let names: Vec<String> = Engine::ALL.iter().map(|e| format!("{}##eng{key}", e.name())).collect();
            let names: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
            let mut k = Engine::ALL.iter().position(|&e| e == w.engine).unwrap_or(0);
            if ui.segmented(&names, &mut k, 2) {
                w.engine = Engine::ALL[k];
            }
            ui.note(match w.engine {
                Engine::Turbine => "Steam turbine: ~65 % of the Carnot efficiency, draws heat fast.",
                Engine::Thermoelectric => "Thermoelectric couples (an RTG): ~15 % of Carnot, slow, no moving parts. Pairs with decay heat (Pu-238, Sr-90).",
            });
        }
        WallKind::Cell => {
            ui.slider(&format!("Band gap##gap{key}"), &mut w.ev, 0.3, 6.0, Scale::Log, sim_core::walls::SILICON_GAP, |v| {
                format!("{v:.2} eV  (blind beyond {:.0} nm)", sim_core::photon::HC_EV_NM / v as f64)
            });
            let presets = [("Ge 0.67", 0.67), ("Si 1.12", 1.12), ("GaAs 1.42", 1.42), ("GaInP 1.9", 1.9), ("SiC 3.2", 3.2), ("Diamond 5.5", 5.5)];
            let names: Vec<String> = presets.iter().map(|p| format!("{}##gp{key}", p.0)).collect();
            let names: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
            if let Some(k) = ui.button_grid(&names, 3, None) {
                w.ev = presets[k].1;
            }
            ui.note("Light just above the gap converts best (~75 % of the gap's worth per photon); far above it the excess is lost as heat. Betavoltaics: ~10-13 % of the particle energy.");
        }
        WallKind::Scintillator => {
            ui.slider(&format!("Light it gives out##sl{key}"), &mut w.ev, 1.5, 4.5, Scale::Lin, sim_core::walls::NAI_LIGHT, |v| sim_core::photon::describe(v as f64 * 1e-6));
            let presets = [("NaI 415 nm", 2.99), ("CsI 550 nm", 2.25), ("Plastic 425 nm", 2.92), ("BGO 480 nm", 2.58), ("LYSO 420 nm", 2.95), ("ZnS 450 nm", 2.76)];
            let names: Vec<String> = presets.iter().map(|p| format!("{}##sp{key}", p.0)).collect();
            let names: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
            if let Some(k) = ui.button_grid(&names, 3, None) {
                w.ev = presets[k].1;
            }
        }
        _ => {}
    }
    if w.kind != WallKind::Filter {
        ui.note("Free neutrons");
        let opts = [format!("Pass through (window)##nw{key}"), format!("Bounce back (reflector)##nr{key}")];
        let opts: Vec<&str> = opts.iter().map(|s| s.as_str()).collect();
        let mut k = w.reflect_neutrons as usize;
        if ui.segmented(&opts, &mut k, 2) {
            w.reflect_neutrons = k == 1;
        }
        if w.reflect_neutrons != w.kind.reflects_neutrons() {
            ui.note(if w.reflect_neutrons { "Drawn with cyan edges." } else { "Drawn with a dashed cyan centre line." });
        }
    }
}

fn reactor_tab(ui: &mut Gui, sim: &mut Sim, ps: &mut PanelState, act: &mut Actions) {
    let re = &sim.reactor;
    let last = |f: &dyn Fn(&Sample) -> f32| -> f32 {
        let k = re.samples.len().min(8);
        if k == 0 { 0.0 } else { re.samples.iter().rev().take(k).map(f).sum::<f32>() / k as f32 }
    };
    let lastw = |f: &dyn Fn(&Sample) -> f64| -> f64 {
        let k = re.samples.len().min(8);
        if k == 0 { 0.0 } else { re.samples.iter().rev().take(k).map(f).sum::<f64>() / k as f64 }
    };
    let fission = last(&|s| s.fission_rate);
    let fusion = last(&|s| s.fusion_rate);
    let breakup = last(&|s| s.breakup_rate);
    let capture = last(&|s| s.capture_rate);
    let decay = last(&|s| s.decay_rate);
    let (released, absorbed, beam) = (lastw(&|s| s.released_w), lastw(&|s| s.absorbed_w), lastw(&|s| s.beam_w));
    let decay_w = lastw(&|s| s.decay_w);
    let net = released - absorbed;
    let neutrons = re.samples.back().map(|s| s.neutrons).unwrap_or(0);
    let recorded = re.recording.len();
    let fission_plant = !re.rods.is_empty() || !re.sites.is_empty();
    let period = re.period();

    // ---- Headline: what kind of nuclear activity, how much power ----
    let (state, sc) = if fission_plant || fission > 0.05 {
        match period {
            _ if (neutrons == 0 && fission == 0.0) || (re.insertion >= 0.99 && !re.rods.is_empty()) => ("FISSION: SHUT DOWN", col::DIM),
            Some(p) if p.is_finite() && p > 0.0 && p < 15.0 => ("FISSION: SUPERCRITICAL", col::BAD),
            Some(p) if p.is_finite() && p < 0.0 && p > -15.0 => ("FISSION: SUBCRITICAL", col::ACCENT),
            Some(_) => ("FISSION: CRITICAL", col::GOOD),
            None => ("FISSION: SOURCE RANGE", col::DIM),
        }
    } else if fusion + breakup > 0.05 {
        if net > 0.0 { ("FUSION: NET ENERGY OUT", col::GOOD) } else { ("COLLISIONS: NET ENERGY IN", col::WARN) }
    } else if capture + decay > 0.05 {
        ("CAPTURES & DECAYS", col::DIM)
    } else {
        ("QUIET", col::DIM)
    };
    let r = ui.alloc(78.0);
    draw_rectangle(r.x, r.y, r.w, r.h - 6.0, col::TRACK);
    draw_rectangle_lines(r.x, r.y, r.w, r.h - 6.0, 1.0, col::EDGE);
    ui.text(state, r.x + 10.0, r.y + 6.0, 17.0, sc);
    let ptxt = signed_watts(net);
    let pw = ui.text_width(&ptxt, 17.0);
    ui.text(&ptxt, r.x + r.w - pw - 10.0, r.y + 6.0, 17.0, if net >= 0.0 { col::TEXT } else { col::WARN });
    let sub = format!("released {}   absorbed {}", short_watts(released), short_watts(absorbed));
    ui.text(&sub, r.x + 10.0, r.y + 30.0, 14.0, col::DIM);
    let third = if beam > 0.0 {
        format!("beams in {}   gain {}", short_watts(beam), if net > 0.0 { format!("{:.2}", net / beam) } else { "0 (net loss)".into() })
    } else if fission_plant || fission > 0.05 {
        format!(
            "{neutrons} free neutrons   period {}",
            match period {
                Some(p) if p.is_finite() => format!("{p:+.0} s"),
                Some(_) => "∞".into(),
                None => "—".into(),
            }
        )
    } else {
        format!("{neutrons} free neutrons")
    };
    let third = if decay_w > 0.0 { format!("{third}   decay heat {}", short_watts(decay_w)) } else { third };
    let (third, _) = ui.fit(&third, r.w - 20.0, 14.0);
    ui.text(&third, r.x + 10.0, r.y + 49.0, 14.0, col::DIM);
    ui.tip_if_hover(r, vec![
        "Reaction power: the Q values of the reactions in the last 2 s, per second.".into(),
        "Released = exothermic (Q > 0: fission, most fusion, captures).".into(),
        "Absorbed = endothermic (Q < 0): energy the collision itself paid.".into(),
        "Beams in = kinetic power put in by spawners. Gain = net ÷ beams in (1 = break-even).".into(),
        "Decay heat (radioactive decays, neutrinos excluded) is shown on its own: it keeps going after a SCRAM.".into(),
        "Watts are per second of sim time.".into(),
    ]);

    // ---- Rates ----
    let chips: [(&str, String, Color); 6] = [
        ("fission", rate_text(fission), kind_color(EventKind::Fission)),
        ("fusion", rate_text(fusion), kind_color(EventKind::Fusion)),
        ("breakup", rate_text(breakup), kind_color(EventKind::Breakup)),
        ("capture", rate_text(capture), kind_color(EventKind::Capture)),
        ("decay", rate_text(decay), kind_color(EventKind::Decay)),
        ("free n", neutrons.to_string(), NEUTRON_COL),
    ];
    let cw = (ui.w - 2.0 * 4.0) / 3.0;
    let row = ui.alloc(2.0 * 38.0 + 4.0);
    for (k, (name, val, c)) in chips.iter().enumerate() {
        let (cx, cy) = (row.x + (k % 3) as f32 * (cw + 4.0), row.y + (k / 3) as f32 * 40.0);
        draw_rectangle(cx, cy, cw, 36.0, col::WIDGET);
        draw_rectangle(cx, cy, 3.0, 36.0, *c);
        ui.text(name, cx + 9.0, cy + 3.0, 12.0, col::DIM);
        ui.text(val, cx + 9.0, cy + 16.0, 16.0, col::TEXT);
    }
    ui.space(4.0);
    ui.note("Per second of sim time, last 2 s. Fusion: nuclei merge into something heavier than either. Breakup: nothing heavier comes out (knock-out, charge exchange, spallation).");

    crate::tabs::power_section(ui, sim);
    crate::tabs::checklist_section(ui, sim);
    plot(ui, sim, ps);
    if ui.button(&format!("Export graphs (CSV, {:.0} s recorded)", recorded as f32 * SAMPLE_DT)) {
        act.export_graphs = true;
    }

    busiest(ui, sim);
    crate::tabs::inventory_section(ui, sim);

    if !fission_plant && sim.reactor.is_empty() && fission + fusion + breakup + capture + decay == 0.0 {
        ui.heading("Get something going");
        ui.note("Launch nuclei at each other (drag with the Nucleus tool, or point two Spawners at each other), or load a reactor.");
        ui.note("Fission:");
        match ui.buttons(&["Heavy-water reactor", "Molten-salt reactor", "Rocket"]) {
            Some(0) => act.preset = Some(3),
            Some(1) => act.preset = Some(scenes::MSR),
            Some(2) => act.preset = Some(scenes::ROCKET),
            _ => {}
        }
        ui.note("Fusion and beams:");
        match ui.buttons(&["D-T plasma", "Magnetic bottle", "Neutron generator", "Collider"]) {
            Some(0) => act.preset = Some(1),
            Some(1) => act.preset = Some(scenes::BOTTLE),
            Some(2) => act.preset = Some(scenes::GENERATOR),
            Some(3) => act.preset = Some(scenes::COLLIDER),
            _ => {}
        }
        return;
    }

    // ---- Plant state (adjust it on the Controls tab) ----
    let re = &sim.reactor;
    if !re.rods.is_empty() || !re.sites.is_empty() {
        ui.heading("Plant");
        if !re.rods.is_empty() {
            let moving = (re.target - re.insertion).abs() > 1e-3;
            ui.kv(
                "Control rods",
                &format!("{:.0}% in{}", re.insertion * 100.0, if re.scram { "  SCRAM" } else if moving { format!("  → {:.0}%", re.target * 100.0).leak() } else { "" }),
                if re.scram { col::BAD } else { col::TEXT },
            );
            ui.kv("Neutrons absorbed by rods", &re.rod_captures.to_string(), col::DIM);
        }
        if !re.sites.is_empty() {
            let fresh = re.sites.iter().filter(|s| s.empty_for == 0.0).count();
            ui.kv("Fuel channels loaded", &format!("{fresh} / {}", re.sites.len()), if fresh == re.sites.len() { col::GOOD } else { col::WARN });
            ui.kv("Channels reloaded", &re.refuels.to_string(), col::TEXT);
            let census = &sim.nuclear.census;
            let count = |z: u32, n: u32| census.iter().find(|c| c.0 == (z, n)).map_or(0, |c| c.1);
            ui.kv("Xe-135 (poison)", &count(54, 81).to_string(), if count(54, 81) > 0 { col::WARN } else { col::DIM });
            ui.kv("Pu-239 (bred)", &count(94, 145).to_string(), col::TEXT);
        }
    }
    flow_tab(ui, sim);
    ui.heading("How to run it");
    let re = &sim.reactor;
    if !fission_plant && re.spawners.iter().any(|s| s.beam) {
        ui.note("Beams: pick the energy per nucleon (Controls tab) to pick the physics. Up to a few MeV/u, light nuclei tunnel and fuse (D + T, p + B-11) and the gain readout says whether you get out more than the beam put in. From ~15 MeV/u collisions start to shatter nuclei, and above ~80 MeV/u they all do: watch the Log fill with fragmentation. Detectors (Measure tab) count what comes out; the automation on the Controls tab can throttle the beams to hold a rate. Charged products circle in your magnetic fields too: give them a drain to end in, or they'll keep crossing the beam.");
    } else if !fission_plant && fusion > 0.0 {
        ui.note("Plasma: fusion comes from the fast tail of the thermal motion tunnelling through the Coulomb barrier. Hotter plasma fuses more; D-T lights at the lowest temperature, then D-D, D-He-3, and p-B-11 needs the most. A magnetic field (Field tool, M) keeps the ions in while the fusion neutrons fly out.");
    } else if re.spawners.iter().any(|s| s.keep > 0) {
        ui.note("Molten salt: the fuel is in the salt, and its concentration (the fuel feed above) sets the power more than the rods do - the salt moderates poorly, so most fissions happen at keV energies where boron is nearly transparent. The salt's heat leaves through the conductor wall into the helium stream. The freeze plug in the floor is the safety: run it flat out (rods out, lots of fuel) for a couple of minutes and the salt gets hot enough to melt it; the salt drains into the tank below and the chain reaction stops. Its melt point is in the Physics tab.");
    } else if re.drains.iter().any(|d| d.filter == sim_core::reactor::DrainFilter::All) && re.spawners.iter().any(|s| s.z + s.n <= 2) {
        ui.note("Rocket: withdraw the rods to heat the core. Fission heat warms the moderator; the moderator heats the conductor plate; the hydrogen pumped under the plate picks the heat up and leaves through the nozzle. The exhaust reading under Drains is your exhaust speed and thrust - more power, hotter plate, faster exhaust.");
    } else if fission_plant {
        ui.note("Withdraw the rods until the period turns positive and power climbs, then insert them a little to hold it level (Controls tab; or let its automation do it). Delayed neutrons from fission products (Br-87, I-137) are what make this possible: watch the period, not the instantaneous count. Xe-135 builds up after a run at power and soaks up neutrons. After a SCRAM the decay heat keeps coming.");
    } else {
        ui.note("Launch nuclei at each other, fill a box with hot plasma, or set up a beam (Spawner tool in beam mode). The Controls tab adjusts what you've built (and can automate it); the Measure tab has detectors and an inspector.");
    }
}

/// Drains and heat (readouts).
fn flow_tab(ui: &mut Gui, sim: &mut Sim) {
    use sim_core::thermal::{format_kelvin, kelvin_of, region_theta};
    use sim_core::walls::WallKind;
    let cfg = sim.cfg.clone();
    let re = &mut sim.reactor;
    if !re.drains.is_empty() {
        ui.heading("Drains & exhausts");
        for d in &re.drains {
            ui.label_col(&format!("{}   {} removed", d.filter.name(), d.removed), col::TEXT);
            ui.note(&format!(
                "{:.1} nuclei/s   {:.0} px/s out   {} per nucleon   thrust {:.0}",
                d.rate,
                d.speed,
                format_energy(d.energy),
                d.thrust
            ));
        }
    }
    let walls = &sim.walls;
    let cond: Vec<f32> = walls.segs.iter().filter(|s| s.kind.conducts()).map(|s| s.theta).collect();
    if !cond.is_empty() {
        ui.heading("Heat");
        let hot = cond.iter().cloned().fold(0.0, f32::max);
        let mean = cond.iter().sum::<f32>() / cond.len() as f32;
        ui.kv("Hottest conductor wall", &format_kelvin(kelvin_of(&cfg, hot)), col::WARN);
        ui.kv("Mean conductor wall", &format_kelvin(kelvin_of(&cfg, mean)), col::TEXT);
        let plugs = walls.segs.iter().filter(|s| s.kind == WallKind::FreezePlug).count();
        if plugs > 0 {
            ui.kv("Freeze plug segments", &format!("{plugs} (melt at {})", format_kelvin(cfg.melt_temp as f64)), col::ACCENT);
        }
    }
    if let Some(t) = region_theta(sim, |_| true) {
        ui.kv("Mean matter temperature", &format_kelvin(kelvin_of(&cfg, t)), col::TEXT);
    }
}

/// Neutron count, fission rate and rod position over the recorded history.
const NEUTRON_COL: Color = Color { r: 0.75, g: 0.78, b: 0.86, a: 1.0 };
const POWER_COL: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };

const DECAY_COL: Color = Color { r: 1.0, g: 0.55, b: 0.75, a: 1.0 };

/// Graph series: name, colour, value of a sample.
const SERIES: [(&str, fn() -> Color, fn(&Sample) -> f32); 10] = [
    ("fission", || kind_color(EventKind::Fission), |s| s.fission_rate),
    ("fusion", || kind_color(EventKind::Fusion), |s| s.fusion_rate),
    ("breakup", || kind_color(EventKind::Breakup), |s| s.breakup_rate),
    ("capture", || kind_color(EventKind::Capture), |s| s.capture_rate),
    ("decay", || kind_color(EventKind::Decay), |s| s.decay_rate),
    ("neutrons", || NEUTRON_COL, |s| s.neutrons as f32),
    ("power", || POWER_COL, |s| s.net_w() as f32),
    ("decay heat", || DECAY_COL, |s| s.decay_w as f32),
    ("electric", || col::GOOD, |s| s.electric_w() as f32),
    ("heating", || col::WARN, |s| s.heater_w as f32),
];

/// The last two minutes: each shown series on its own scale (its maximum
/// is written on its toggle). Rods, if any, as a band from the top.
fn plot(ui: &mut Gui, sim: &Sim, ps: &mut PanelState) {
    // Toggles.
    let cols = 4;
    let gap = 3.0;
    let bw = (ui.w - gap * (cols as f32 - 1.0)) / cols as f32;
    let s = &sim.reactor.samples;
    let n_show = ((120.0 / SAMPLE_DT) as usize).min(s.len());
    let pts: Vec<&Sample> = s.iter().skip(s.len() - n_show).collect();
    let maxes: Vec<f32> = SERIES.iter().map(|(_, _, f)| pts.iter().map(|p| f(p).abs()).fold(0.0, f32::max)).collect();
    let rows = SERIES.len().div_ceil(cols);
    let area = ui.alloc(rows as f32 * 24.0);
    for (k, (name, c, _)) in SERIES.iter().enumerate() {
        let b = Rect::new(area.x + (k % cols) as f32 * (bw + gap), area.y + (k / cols) as f32 * 24.0, bw, 21.0);
        let (clicked, hov, _) = ui.press(&format!("series{k}"), b);
        if clicked {
            ps.series[k] = !ps.series[k];
        }
        let on = ps.series[k];
        draw_rectangle(b.x, b.y, b.w, b.h, if hov { col::HOVER } else { col::WIDGET });
        let c = c();
        draw_rectangle(b.x + 5.0, b.y + 7.0, 8.0, 8.0, if on { c } else { Color::new(c.r, c.g, c.b, 0.25) });
        let m = if matches!(*name, "power" | "decay heat" | "electric" | "heating") { short_watts(maxes[k] as f64) } else if maxes[k] >= 10.0 { format!("{:.0}", maxes[k]) } else { format!("{:.1}", maxes[k]) };
        let label = format!("{name} {m}");
        let (t, _) = ui.fit(&label, b.w - 20.0, 12.0);
        ui.text(&t, b.x + 17.0, b.y + 3.0, 12.0, if on { col::TEXT } else { col::FAINT });
    }
    let r = ui.alloc(118.0);
    let r = Rect::new(r.x, r.y + 2.0, r.w, r.h - 18.0);
    draw_rectangle(r.x, r.y, r.w, r.h, Color::new(0.05, 0.055, 0.075, 1.0));
    draw_rectangle_lines(r.x, r.y, r.w, r.h, 1.0, col::EDGE);
    if pts.len() < 2 {
        return;
    }
    let slots = (n_show.max(40) - 1) as f32;
    let xs = |k: usize| r.x + r.w * k as f32 / slots;
    if !sim.reactor.rods.is_empty() {
        let mut k0 = 0;
        for k in 1..=pts.len() {
            if k == pts.len() || (pts[k].insertion - pts[k0].insertion).abs() > 0.004 {
                let (x0, x1) = (xs(k0).floor(), xs(k.min(pts.len() - 1)).floor());
                let bh = r.h * pts[k0].insertion;
                draw_rectangle(x0, r.y, (x1 - x0).max(1.0), bh, Color::new(0.42, 0.45, 0.56, 0.32));
                draw_line(x0, r.y + bh, x1.max(x0 + 1.0), r.y + bh, 1.0, Color::new(0.62, 0.65, 0.76, 0.9));
                k0 = k;
            }
        }
    }
    // Net power can go negative: its zero line sits mid-height when it does.
    for (k, (name, c, f)) in SERIES.iter().enumerate() {
        if !ps.series[k] || maxes[k] <= 0.0 {
            continue;
        }
        let signed = *name == "power" && pts.iter().any(|p| f(p) < 0.0);
        let top = maxes[k] * 1.15;
        let y_of = |v: f32| if signed { r.y + r.h * 0.5 - r.h * 0.5 * v / top } else { r.y + r.h - r.h * v / top };
        if signed {
            draw_line(r.x, r.y + r.h * 0.5, r.x + r.w, r.y + r.h * 0.5, 1.0, Color::new(1.0, 1.0, 1.0, 0.15));
        }
        let mut smooth = 0.0;
        let mut prev: Option<Vec2> = None;
        for (i, p) in pts.iter().enumerate() {
            let v = f(p);
            smooth = if i == 0 { v } else { smooth * 0.7 + v * 0.3 };
            let q = vec2(xs(i), y_of(smooth));
            if let Some(a) = prev {
                draw_line(a.x, a.y, q.x, q.y, 1.5, c());
            }
            prev = Some(q);
        }
    }
    let secs = n_show as f32 * SAMPLE_DT;
    let note = if sim.reactor.rods.is_empty() { format!("last {secs:.0} s   each line on its own scale") } else { format!("last {secs:.0} s   own scales   grey band = rod insertion") };
    ui.text(&note, r.x, r.y + r.h + 2.0, 12.0, col::FAINT);
}

/// The most frequent reactions of the last 10 s, and a warning when the
/// collisions are beyond what the reaction model is good for.
fn busiest(ui: &mut Gui, sim: &Sim) {
    let st = &sim.nuclear;
    let since = st.time - 10.0;
    let mut by: Vec<(String, EventKind, f64, u32)> = Vec::new();
    let mut per_nucleon: Vec<f64> = Vec::new();
    for ev in st.history.iter().rev().take_while(|e| e.t >= since) {
        if !matches!(ev.kind, EventKind::Fission | EventKind::Fusion | EventKind::Breakup | EventKind::Capture) {
            continue;
        }
        let eq = ev.equation().to_string();
        if let (Some(e), Some((lhs, _))) = (ev.energy(), eq.split_once(" → ")) {
            // Beam-on-target energy per nucleon: E_cm / reduced mass.
            let m: Vec<u32> = lhs.split(" + ").map(mass_number).collect();
            if m.len() == 2 && m[0] > 0 && m[1] > 0 {
                let mu = (m[0] * m[1]) as f64 / (m[0] + m[1]) as f64;
                per_nucleon.push(e / mu);
            }
        }
        match by.iter_mut().find(|x| x.0 == eq) {
            Some(x) => x.3 += 1,
            None => by.push((eq, ev.kind, ev.q().unwrap_or(0.0), 1)),
        }
    }
    if by.is_empty() {
        return;
    }
    by.sort_by(|a, b| b.3.cmp(&a.3));
    ui.heading("Busiest reactions  (last 10 s)");
    for (eq, kind, q, n) in by.iter().take(7) {
        let r = ui.alloc(20.0);
        let c = kind_color(*kind);
        ui.text(&format!("{n}×"), r.x, r.y + 2.0, 13.0, col::DIM);
        let qt = format!("Q {q:+.1} MeV");
        let qw = ui.text_width(&qt, 12.0);
        let (t, _) = ui.fit(eq, r.w - 40.0 - qw - 8.0, 13.0);
        ui.text(&t, r.x + 34.0, r.y + 2.0, 13.0, c);
        ui.text(&qt, r.x + r.w - qw, r.y + 3.0, 12.0, if *q >= 0.0 { col::GOOD } else { col::WARN });
    }
    if !per_nucleon.is_empty() {
        per_nucleon.sort_by(|a, b| a.total_cmp(b));
        let med = per_nucleon[per_nucleon.len() / 2];
        ui.note(&format!("Median collision energy: {}/u (as a beam on a target at rest).", format_energy(med)));
        let (what, c) = crate::tabs::regime(med);
        ui.label_sized(&format!("Regime: {what}"), ui.size - 2.0, c);
        if med >= sim_core::nuclear::FRAG_START {
            ui.note("Fast collisions shatter nuclei here (fragmentation): where they overlap, nucleons and light clusters fly out; the rest of each nucleus carries on, hot, and boils off neutrons. Above ~300 MeV/u real collisions make pions and need relativity - beyond this model.");
        }
    }
}

/// "He-3" -> 3, "n"/"p" -> 1, "2n" -> 2.
fn mass_number(name: &str) -> u32 {
    if let Some((_, a)) = name.trim().rsplit_once('-') {
        return a.parse().unwrap_or(0);
    }
    let name = name.trim();
    let digits: String = name.chars().take_while(|c| c.is_ascii_digit()).collect();
    let k: u32 = digits.parse().unwrap_or(1);
    if matches!(&name[digits.len()..], "n" | "p") { k } else { 0 }
}

fn rate_text(r: f32) -> String {
    if r == 0.0 {
        "0".into()
    } else if r < 10.0 {
        format!("{r:.1}/s")
    } else {
        format!("{r:.0}/s")
    }
}

/// "3.2 pW" (absolute value).
fn short_watts(w: f64) -> String {
    format_watts(w.abs()).trim_end_matches(" thermal").to_string()
}

fn signed_watts(w: f64) -> String {
    if w == 0.0 { "0 W".into() } else { format!("{}{}", if w < 0.0 { "−" } else { "+" }, short_watts(w)) }
}

fn view_tab(ui: &mut Gui, g: &mut Game) {
    ui.heading("Colour by  [V]");
    let modes: Vec<&str> = ViewMode::ALL.iter().map(|m| m.name()).collect();
    let mut k = ViewMode::ALL.iter().position(|&m| m == g.view.mode).unwrap_or(0);
    if ui.segmented(&modes, &mut k, modes.len()) {
        g.view.mode = ViewMode::ALL[k];
    }
    if g.view.mode == ViewMode::Speed {
        ui.slider("Hot speed", &mut g.view.speed_scale, 50.0, 1500.0, Scale::Log, 400.0, |v| format!("{v:.0} px/s"));
    }
    ui.checkbox("Nuclide labels (Element view)", &mut g.view.labels);
    ui.checkbox("Trails  [L]", &mut g.view.trails);
    if g.view.trails {
        ui.slider("Trail fade", &mut g.view.trail_fade, 0.01, 0.5, Scale::Log, 0.08, |v| format!("{v:.2}"));
    }
    ui.heading("Overlay  [O]");
    use sim_core::overlay::OverlayKind;
    let names: Vec<&str> = OverlayKind::ALL.iter().map(|k| k.name()).collect();
    let mut k = OverlayKind::ALL.iter().position(|&o| o == g.view.overlay).unwrap_or(0);
    if ui.segmented(&names, &mut k, 2) {
        g.view.overlay = OverlayKind::ALL[k];
    }
    ui.note(match g.view.overlay {
        OverlayKind::None => "Colour the scene by a field, averaged over the last second or two of sim time.",
        OverlayKind::Temperature => "Temperature of the matter: random motion of the nuclei relative to the local flow (pumped salt isn't counted as hot). Logarithmic scale from the ambient temperature.",
        OverlayKind::Flux => "Where neutrons travel: track length per area per time, all energies. Square-root scale, relative to the brightest spot.",
        OverlayKind::ThermalFlux => "The same for slow neutrons only (below 1 eV): where the moderator has done its job, and what the fuel and the rods see.",
    });
    ui.heading("Zoom  [Z]");
    ui.note("Z opens a magnifier that follows the mouse. Click to lock it; then the mouse works inside the window (place, launch, erase at the zoomed scale). Scroll to change magnification. Z or Esc closes it.");
}

fn scenes_tab(ui: &mut Gui, g: &mut Game, saved: &mut Vec<String>, act: &mut Actions) {
    ui.heading("Scenarios");
    for (k, (name, desc)) in PRESETS.iter().enumerate() {
        if ui.button(name) {
            act.preset = Some(k);
        }
        ui.note(desc);
        ui.space(4.0);
    }
    ui.heading("Save");
    let r = ui.text_field("Name", &mut g.save_name, "my scene");
    if ui.button("Save scene") || r.submitted {
        act.save = true;
    }
    ui.heading("Saved scenes");
    if saved.is_empty() {
        ui.note("(none yet)");
    }
    for name in saved.iter() {
        let row = ui.alloc(28.0);
        ui.space(4.0);
        let (x, y, w) = (row.x, row.y, row.w);
        ui.layout(x, y, w - 120.0);
        if ui.button(&format!("{name}##load{name}")) {
            act.load = Some(name.clone());
        }
        ui.layout(x + w - 114.0, y, 114.0);
        if ui.button(&format!("Delete##del{name}")) {
            act.delete = Some(name.clone());
        }
        ui.layout(x, y + 32.0, w);
    }
    if ui.button("Refresh list") {
        *saved = list_scenes();
    }
    ui.note(&format!("Folder: {}", scene_dir().display()));
}

fn physics_tab(ui: &mut Gui, sim: &mut Sim, act: &mut Actions) {
    let d = sim_core::nuclear::game_config();
    let c = &mut sim.cfg;
    ui.note("Right-click any slider to reset it.");
    ui.heading("World edges");
    let mut k = c.void_edges as usize;
    if ui.segmented(&["Solid", "Void"], &mut k, 2) {
        c.void_edges = k == 1;
    }
    ui.note(if c.void_edges {
        "Open edges (dashed red): whatever crosses one has left for good and is deleted, as if the world went on without end: neutrons and products escape instead of bouncing back in."
    } else {
        "The world's edges reflect everything, neutrons included (a perfect box)."
    });
    if c.void_edges && sim.edge_lost > 0 {
        ui.note(&format!("{} particles have left through the edges.", sim.edge_lost));
    }
    let c = &mut sim.cfg;
    ui.heading("Time");
    ui.note("t here = x · t real ^ exponent   (x = 1, exponent = 1: real time)");
    ui.slider("x", &mut c.decay_scale, 0.01, 20.0, Scale::Log, d.decay_scale, |v| format!("{v:.2}"));
    ui.slider("Exponent", &mut c.time_exponent, 0.1, 1.0, Scale::Lin, d.time_exponent, |v| format!("{v:.2}"));
    ui.note(&format!(
        "free n {}   N-13 {}   H-3 {}   U-235 {}",
        format_time(sim_half_life(609.8, c)),
        format_time(sim_half_life(598.0, c)),
        format_time(sim_half_life(3.888e8, c)),
        format_time(sim_half_life(2.22e16, c)),
    ));
    ui.heading("Energy");
    ui.note("sim speed = v₁ · (E / MeV per nucleon) ^ (exponent / 2)");
    ui.slider("v₁ (speed of a 1 MeV neutron)", &mut c.mev_speed, 100.0, 1000.0, Scale::Lin, d.mev_speed, |v| format!("{v:.0} px/s"));
    ui.slider("Energy exponent", &mut c.energy_exponent, 0.2, 1.0, Scale::Lin, d.energy_exponent, |v| format!("{v:.2}"));
    ui.note(&format!(
        "thermal n {:.0} px/s   1 keV {:.0}   14 MeV {:.0}",
        speed_for(c, reactions::E_THERMAL, 1.0),
        speed_for(c, 1e-3, 1.0),
        speed_for(c, 14.1, 1.0),
    ));
    ui.heading("Interactions");
    ui.slider("Tunnelling boost", &mut c.tunneling, 1.0, 1000.0, Scale::Log, d.tunneling, |v| format!("×{v:.0}"));
    let mut matter = c.matter;
    if ui.checkbox("In matter (screened Coulomb, stopping)", &mut matter) {
        *c = c.clone().with_medium(matter);
    }
    let c = &mut sim.cfg;
    ui.checkbox("Coulomb repulsion", &mut c.coulomb);
    ui.slider("Coulomb k", &mut c.k, 100.0, 100000.0, Scale::Log, d.k, |v| format!("{v:.0}"));
    ui.slider("Stopping (matter)", &mut c.stopping, 0.0, 60.0, Scale::Lin, d.stopping, |v| format!("{v:.0} /s"));
    ui.slider("Temperature", &mut c.temperature, 0.0, 3000.0, Scale::Lin, d.temperature, |v| format!("{v:.0} K"));
    if sim.point_nuclei {
        let c = &mut sim.cfg;
        ui.heading("Point nuclei: neutron interactions");
        ui.note("A free neutron interacts with a nucleus when it passes within  r = scale · σ ^ exponent  (σ = total cross-section in barns at that energy). Then it is absorbed with probability σ_abs / σ, else scattered. The exponent compresses real cross-sections, as energy and time are compressed.");
        ui.slider("Scale", &mut c.xs_scale, 0.5, 15.0, Scale::Log, d.xs_scale, |v| format!("{v:.1} px"));
        ui.slider("Exponent", &mut c.xs_exponent, 0.1, 0.5, Scale::Lin, d.xs_exponent, |v| format!("{v:.2}"));
        let r = |z, n, e| sim_core::nuclear::interaction_radius(c, z, n, e);
        let th = reactions::E_THERMAL;
        ui.note(&format!(
            "thermal n:  D {:.1} px   H {:.1}   C-12 {:.1}   U-238 {:.1}   U-235 {:.0}   B-10 {:.0}",
            r(1, 1, th), r(1, 0, th), r(6, 6, th), r(92, 146, th), r(92, 143, th), r(5, 5, th)
        ));
        ui.note(&format!("2 MeV n:  D {:.1} px   U-235 {:.1}", r(1, 1, 2.0), r(92, 143, 2.0)));
    }
    let c = &mut sim.cfg;
    ui.heading("Heat");
    ui.slider("Cooling to the surroundings", &mut c.cooling, 0.0, 60.0, Scale::Lin, d.cooling, |v| if v == 0.0 { "off (adiabatic)".into() } else { format!("{v:.0} /s") });
    ui.slider("Fission heat kept in matter", &mut c.heat_fraction, 0.0, 0.2, Scale::Lin, d.heat_fraction, |v| format!("{:.1}%", v * 100.0));
    ui.slider("Freeze plug melts at", &mut c.melt_temp, 300.0, 1e6, Scale::Log, d.melt_temp, |v| sim_core::thermal::format_kelvin(v as f64));
    ui.note("With cooling on, matter is held near the temperature above. Turn it off (the rocket and molten-salt scenes do) and heat from fission stays in the matter, moves through conductor walls and leaves through drains.");
    ui.heading("Shape & contacts");
    ui.slider("Roundness", &mut c.roundness, 0.0, 300.0, Scale::Lin, d.roundness, |v| format!("{v:.0}"));
    ui.slider("Internal damping", &mut c.nuclear_damping, 0.0, 30.0, Scale::Lin, d.nuclear_damping, |v| format!("{v:.1}"));
    ui.slider("Restitution", &mut c.restitution, 0.0, 1.0, Scale::Lin, d.restitution, |v| format!("{v:.2}"));
    ui.slider("Drag", &mut c.drag, 0.0, 2.0, Scale::Lin, d.drag, |v| format!("{v:.2}"));
    ui.slider("Light speed", &mut c.light_speed, 400.0, 1500.0, Scale::Lin, d.light_speed, |v| format!("{v:.0} px/s"));
    ui.checkbox("Log instant breakups of unbound nuclei", &mut sim.nuclear.log_breakups);
    ui.space(6.0);
    if ui.button("Reset all to real-world defaults") {
        act.reset_physics = true;
    }
}

fn log_tab(ui: &mut Gui, sim: &mut Sim, ps: &mut PanelState, body: Rect, added: u32, act: &mut Actions) {
    ui.layout(body.x, body.y, body.w - 6.0);
    let ns = &sim.nuclear;
    ui.note(&format!(
        "fission {}   fusion {}   capture {}   annihilation {}   energy {}",
        ns.fissions,
        ns.fusions,
        ns.captures,
        ns.annihilations,
        format_energy(ns.energy_released)
    ));
    let mut counts: Vec<(Mode, u64)> = ns.counts.iter().map(|(m, c)| (*m, *c)).collect();
    counts.sort();
    if !counts.is_empty() {
        let line: Vec<String> = counts.iter().map(|(m, c)| format!("{} {c}", m.short())).collect();
        ui.note(&format!("decays: {}", line.join("   ")));
    }
    let names: Vec<&str> = FILTERS.iter().map(|f| f.0).collect();
    ui.tabs(&names, &mut ps.filter);
    ui.text_field("Search", &mut ps.search, "nuclide or word, e.g. U-235, β⁻, Xe");
    let total = ns.dropped + ns.history.len() as u64;
    match ui.buttons(&["Export all (CSV)", "Export shown", "Clear log"]) {
        Some(0) => act.export = Some(true),
        Some(1) => act.export = Some(false),
        Some(2) => {
            let ns = &mut sim.nuclear;
            ns.history.clear();
            ns.log.clear();
            ns.dropped = 0;
            ps.cache_key = (usize::MAX, String::new());
        }
        _ => {}
    }
    ui.note(&format!(
        "{} events{}, newest first. Hover a row for the full text.",
        total,
        if ps.shown.len() as u64 != total { format!(" ({} shown)", ps.shown.len()) } else { String::new() }
    ));
    let ns = &sim.nuclear;
    let list = Rect::new(body.x, ui.y + 2.0, body.w, body.y + body.h - ui.y - 2.0);
    let row_h = 38.0;
    // Keep the rows under the mouse still while new events arrive.
    {
        let off = ui.scroll_offset("loglist");
        if *off > 0.0 && added > 0 {
            *off += added as f32 * row_h;
        }
    }
    ui.scroll_begin("loglist", list);
    let n = ps.shown.len();
    let top = ui.y;
    let first = (((list.y - top) / row_h).floor().max(0.0)) as usize;
    let last = ((((list.y + list.h) - top) / row_h).ceil() as usize + 1).min(n);
    for k in first..last {
        let g = ps.shown[n - 1 - k];
        let Some(ev) = ns.history.get((g - ns.dropped) as usize) else { continue };
        let r = Rect::new(ui.x(), top + k as f32 * row_h, ui.w, row_h - 2.0);
        let hov = ui.hover(r);
        draw_rectangle(r.x, r.y, r.w, r.h, if hov { col::HOVER } else if k % 2 == 0 { Color::new(1.0, 1.0, 1.0, 0.025) } else { Color::new(0.0, 0.0, 0.0, 0.0) });
        draw_rectangle(r.x, r.y, 3.0, r.h, kind_color(ev.kind));
        let tstr = format!("{:.1} s", ev.t);
        let tw = ui.text_width(&tstr, 12.0);
        ui.text(&tstr, r.x + r.w - tw - 4.0, r.y + 4.0, 12.0, col::FAINT);
        let (eq, cut1) = ui.fit(ev.equation(), r.w - tw - 18.0, 15.0);
        ui.text(&eq, r.x + 9.0, r.y + 2.0, 15.0, col::TEXT);
        let det = format!("{} · {}", ev.kind.name(), ev.details());
        let (det, cut2) = ui.fit(&det, r.w - 14.0, 12.5);
        ui.text(&det, r.x + 9.0, r.y + 20.0, 12.5, kind_color(ev.kind));
        if hov {
            let mut tip = vec![ev.equation().to_string(), ev.details().to_string(), format!("#{}   at t = {:.2} s", g + 1, ev.t)];
            if !(cut1 || cut2) {
                tip.truncate(3);
            }
            ui.tip(tip);
        }
    }
    ui.space(n as f32 * row_h);
    if n == 0 {
        ui.note("No events yet.");
    }
    ui.scroll_end();
}

/// Write the log to a CSV file; returns a message for the status line.
pub fn export(sim: &Sim, ps: &PanelState, all: bool) -> String {
    let ns = &sim.nuclear;
    let path = scenes::log_dir().join(format!("events-{}.csv", scenes::timestamp()));
    let res = if all {
        scenes::write_events_csv(&path, ns.history.iter().enumerate().map(|(k, e)| (ns.dropped + k as u64 + 1, e)))
    } else {
        scenes::write_events_csv(
            &path,
            ps.shown().iter().filter_map(|&g| ns.history.get((g - ns.dropped) as usize).map(|e| (g + 1, e))),
        )
    };
    match res {
        Ok(n) => format!("Exported {n} events to {}", path.display()),
        Err(e) => format!("Export failed: {e}"),
    }
}

/// Seed, fixed time step: runs that repeat exactly.
fn repeatable_section(ui: &mut Gui, sim: &mut Sim, g: &mut Game, ps: &mut PanelState, act: &mut Actions) {
    ui.heading("Repeatable runs");
    if !ui.typing() {
        ps.seed_text = sim.seed.to_string();
    }
    let r = ui.text_field("Seed", &mut ps.seed_text, "number");
    if r.submitted || r.changed {
        if let Ok(v) = ps.seed_text.trim().parse::<u64>() {
            sim.seed = v;
        }
    }
    if ui.button("New seed") {
        act.new_seed = true;
    }
    ui.checkbox("Fixed time step (1/60 s per frame)", &mut g.fixed_step);
    ui.checkbox("Keep this seed when loading a scenario", &mut g.keep_seed);
    ui.note("Every random event (decays, reactions, scattering) is drawn from the seed and the step number. The same scene and seed, run with a fixed time step and without touching it, plays out exactly the same: saved scenes keep their seed, so loading one again replays it. Without the fixed step, the frame rate decides the step sizes.");
}

/// Colour scale of the overlay, bottom right of the screen.
pub fn draw_legend(ui: &Gui, sim: &Sim, overlay: &sim_core::overlay::Overlay) {
    let Some((title, lo, hi)) = overlay.legend(sim) else { return };
    let (w, h) = (230.0, 50.0);
    let (x, y) = (screen_width() - w - 12.0, screen_height() - h - 12.0);
    draw_rectangle(x, y, w, h, Color::new(0.06, 0.065, 0.09, 0.85));
    draw_rectangle_lines(x, y, w, h, 1.0, col::EDGE);
    ui.text(&title, x + 8.0, y + 5.0, 14.0, col::TEXT);
    let (bx, by, bw) = (x + 8.0, y + 24.0, w - 16.0);
    let n = 40;
    for i in 0..n {
        let t = i as f32 / (n - 1) as f32;
        draw_rectangle(bx + bw * i as f32 / n as f32, by, bw / n as f32 + 0.5, 8.0, sim_core::render::heat(t));
    }
    ui.text(&lo, bx, by + 10.0, 12.0, col::DIM);
    let tw = ui.text_width(&hi, 12.0);
    ui.text(&hi, bx + bw - tw, by + 10.0, 12.0, col::DIM);
}
