//! Nuclear Game: a sandbox for nuclear physics with real nuclide data.
//!
//! Run: cargo run --release

mod controls;
mod draw;
mod select;
mod edit;
mod panel;
mod tabs;
use sim_core::gui;
use sim_core::history::History;
use sim_core::zoom::{Zoom, ZoomState};

use sim_core::game_scenes as scenes;

use macroquad::prelude::*;
use sim_core::nuclear::{energy_of, format_energy, place_nucleus};
use sim_core::reactor::{Drain, DrainFilter, Pump, Rod, Site, Spawner};
use sim_core::walls::{WallKind, WallSpec};
use sim_core::render::{Renderer, View, ViewMode};
use sim_core::sim::{MouseForce, Sim};
use sim_core::types::ids;
use std::time::Instant;

fn conf() -> Conf {
    Conf {
        window_title: "Nuclear Game".to_owned(),
        window_width: 1600,
        window_height: 900,
        window_resizable: true,
        // Starts fullscreen (NUCLEAR_GAME_WINDOWED=1 for a window; the
        // automated screenshots also use one, for a fixed size).
        fullscreen: std::env::var("NUCLEAR_GAME_WINDOWED").is_err() && std::env::var("PARTICLE_SIM_SHOT").is_err(),
        high_dpi: false,
        platform: miniquad::conf::Platform {
            linux_backend: if std::env::var("PARTICLE_SIM_X11").is_ok() {
                miniquad::conf::LinuxBackend::X11Only
            } else {
                miniquad::conf::LinuxBackend::WaylandWithX11Fallback
            },
            ..Default::default()
        },
        ..Default::default()
    }
}

pub use sim_core::nuclear::game_config;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Nucleus,
    Electron,
    Positron,
    Erase,
    Wall,
    EraseWall,
    Rod,
    FuelChannel,
    Source,
    Fill,
    Spawner,
    Drain,
    Pump,
    Force,
    Inspect,
    Detector,
    Field,
    Select,
    Heater,
    Converter,
    /// The parts library: ready-made parts and saved blueprints.
    Parts,
}

const TOOL_KEYS: [(KeyCode, Tool); 9] = [
    (KeyCode::Key1, Tool::Nucleus),
    (KeyCode::Key2, Tool::Erase),
    (KeyCode::Key3, Tool::Wall),
    (KeyCode::Key4, Tool::Fill),
    (KeyCode::Key5, Tool::Rod),
    (KeyCode::Key6, Tool::FuelChannel),
    (KeyCode::Key7, Tool::Source),
    (KeyCode::Key8, Tool::Spawner),
    (KeyCode::Key9, Tool::Drain),
];

/// Tools laid out by dragging a rectangle.
fn rect_tool(t: Tool) -> bool {
    matches!(t, Tool::Fill | Tool::Drain | Tool::Pump | Tool::Rod | Tool::Detector | Tool::Field | Tool::Heater | Tool::Converter)
}

/// Where a rectangle-tool drag ends: on the grid; with Ctrl a square (a
/// detector line instead snaps its angle).
fn rect_end(g: &Game, a: Vec2, mouse: Vec2, ctrl: bool) -> Vec2 {
    if g.tool == Tool::Detector && g.det_line {
        return g.snap.end(a, mouse, ctrl);
    }
    let b = g.snap.point(mouse);
    if ctrl && g.tool != Tool::Rod {
        let s = (b.x - a.x).abs().max((b.y - a.y).abs());
        return vec2(a.x + s * (b.x - a.x).signum(), a.y + s * (b.y - a.y).signum());
    }
    b
}

/// Fill a rectangle with nuclide (z, n) on a hexagonal lattice, `gap` px
/// between surfaces. Returns how many were placed.
fn fill(sim: &mut Sim, r: Rect, z: u32, n: u32, gap: f32) -> u32 {
    let a = (z + n).max(1);
    let rn = sim.types[ids::NEUTRON as usize].radius;
    let radius = if sim.point_nuclei && a >= 2 { sim_core::nuclear::POINT_RADIUS + 0.5 } else { rn * (a as f32 / 0.9069).sqrt() + rn };
    let d = 2.0 * radius + gap;
    let mut placed = 0;
    let mut y = r.y + radius;
    let mut row = 0;
    while y <= r.y + r.h - radius {
        let mut x = r.x + radius + if row % 2 == 1 { d * 0.5 } else { 0.0 };
        while x <= r.x + r.w - radius {
            if place_nucleus(sim, vec2(x, y), z, n, Vec2::ZERO) {
                placed += 1;
            }
            x += d;
        }
        y += d * 0.866;
        row += 1;
    }
    placed
}

pub struct Game {
    pub panel_open: bool,
    pub paused: bool,
    pub step_once: bool,
    pub time_scale: f32,
    pub tool: Tool,
    pub z: u32,
    pub n: u32,
    pub nuclide_text: String,
    pub last_text: String,
    pub with_electrons: bool,
    pub brush_radius: f32,
    /// Everything about the next wall drawn (kind, thickness, neutrons,
    /// filter rule). Walls already drawn keep their own.
    pub wall: WallSpec,
    pub spawn_rate: f32,
    pub drain_filter: DrainFilter,
    pub pump_speed: f32,
    /// Walls along a new pump's sides: None (open) or their kind.
    pub pump_walls: Option<WallKind>,
    pub fill_gap: f32,
    /// Mouse force: pull (px/s^2 at the centre) and reach (screen px).
    pub force_strength: f32,
    pub force_radius: f32,
    pub view: View,
    pub save_name: String,
    pub message: Option<(String, f64)>,
    pub step_ms: f32,
    /// Undo / redo snapshots of the scene.
    pub history: History,
    /// Step by exactly 1/60 s × speed each frame, whatever the frame rate:
    /// with the seed, runs repeat exactly.
    pub fixed_step: bool,
    /// Keep the current seed when a scenario is loaded (else a new one is drawn).
    pub keep_seed: bool,
    /// Next spawner: a beam (energy per nucleon, width, spread, divergence
    /// in degrees, pulses) rather than a feed.
    pub beam: bool,
    pub beam_mev: f32,
    pub beam_width: f32,
    pub beam_spread: f32,
    pub beam_div: f32,
    pub beam_pulse: f32,
    pub beam_pulse_len: f32,
    /// Next spawner fires these nuclides (Z, N, weight), in turn or at
    /// random; empty = the loader's nuclide.
    pub mix: Vec<(u32, u32, u8)>,
    pub mix_random: bool,
    /// Next detector: a line (else a box), its filter (DetectFilter index)
    /// and whether it counts photons and neutrinos.
    pub det_line: bool,
    pub det_filter: usize,
    pub det_light: bool,
    /// Next field region: E (px/s² on a proton) and its direction (0 right,
    /// 1 down, 2 left, 3 up), B (a proton's turn rate, rad/s).
    pub field_e: f32,
    pub field_dir: usize,
    pub field_b: f32,
    /// Its shape, a ring's hole, B at the rim (×(1 + gradient)) and the
    /// pull towards its centre (px/s² on a proton at the rim).
    pub field_shape: sim_core::field::FieldShape,
    pub field_hole: f32,
    pub field_gradient: f32,
    pub field_radial: f32,
    /// Next heater: target ion temperature (keV) and rate (1/s).
    pub heater_kev: f32,
    pub heater_rate: f32,
    /// Next direct converter: efficiency, and whether it collects what it
    /// has slowed.
    pub conv_eff: f32,
    pub conv_collect: bool,
    /// The part being edited in place (Inspect tool), and its popup.
    pub edit: edit::EditState,
    /// Inspector: the nucleus (tag) being looked at, its last (Z, N).
    pub selected: Option<u32>,
    pub sel_last: Option<(u32, u32)>,
    pub follow: bool,
    pub follow_products: bool,
    /// Wall drawing: the shape, a circle's number of sides, and snapping
    /// (grid: G, angle: hold Ctrl).
    pub wall_shape: draw::Shape,
    pub circle_sides: u32,
    pub snap: draw::Snap,
    /// Select tool: the selection, the clipboard, what's being carried.
    pub sel: select::SelState,
}

impl Game {
    fn say(&mut self, s: impl Into<String>) {
        self.message = Some((s.into(), get_time() + 5.0));
    }

    /// Does the current tool place or use the chosen nuclide?
    pub fn uses_nuclide(&self) -> bool {
        matches!(self.tool, Tool::Nucleus | Tool::Fill | Tool::Spawner | Tool::FuelChannel)
            || (self.tool == Tool::Detector && self.det_filter >= 5)
    }

    /// Choose nuclide (z, n). A tool that uses it keeps going (a spawner
    /// stays a spawner); any other switches to placing nuclei.
    pub fn choose_nuclide(&mut self, z: u32, n: u32) {
        self.z = z;
        self.n = n;
        self.nuclide_text = sim_core::nucdata::nuclide_name(z, n);
        if !self.uses_nuclide() {
            self.tool = Tool::Nucleus;
        }
    }
}

fn new_sim() -> Sim {
    // Nuclear-only world (n, p, e-, e+, photon, neutrino) at game size.
    sim_core::nuclear::game_sim(screen_width(), screen_height())
}

/// Nucleus (Z, N, member indices) containing particle i.
fn nucleus_of(sim: &Sim, i: usize) -> (u32, u32, Vec<usize>) {
    let t = sim.tag[i];
    let members: Vec<usize> = (0..sim.len()).filter(|&j| sim.is_nuclear(j) && sim.tag[j] == t).collect();
    let (z, n) = members.iter().map(|&j| sim.zn_of(j)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    (z, n, members)
}

/// Launch velocity from a drag vector (screen px): gentle near zero so slow
/// (thermal) speeds are reachable, steep further out.
fn launch_velocity(drag: Vec2, vmax: f32) -> Vec2 {
    let len = drag.length();
    if len < 3.0 {
        return Vec2::ZERO;
    }
    let speed = (3.0 * len * (1.0 + len / 100.0)).min(vmax);
    drag / len * speed
}

/// Hover text for walls and reactor parts at p.
fn part_info(sim: &Sim, p: Vec2, pick: f32) -> Option<Vec<String>> {
    use sim_core::thermal::{format_kelvin, kelvin_of};
    use sim_core::nuclear::format_energy;
    let re = &sim.reactor;
    if let Some((sk, sp)) = re.spawners.iter().enumerate().find(|(_, s)| s.pos.distance(p) < pick + 5.0) {
        let mut l = vec![
            format!("S{}  {}: {}", sk + 1, if sp.beam { "Beam" } else { "Spawner" }, sp.label()),
            if sp.keep > 0 {
                format!("keeps {} of them in its area ({} added)", sp.keep, sp.spawned)
            } else if sp.beam {
                format!("{}/u, {:.1} per s, {:.0} px wide   ({} fired)", format_energy(sp.energy_per_nucleon(&sim.cfg)), sp.rate, sp.width, sp.spawned)
            } else {
                format!("{:.2} per s at {:.0} px/s   ({} so far)", sp.rate, sp.vel.length(), sp.spawned)
            },
        ];
        if sp.pulse_period > 0.0 {
            l.push(format!("pulsed: {:.2} s every {:.1} s", sp.pulse_len, sp.pulse_period));
        }
        l.push("Adjust it on the Controls tab, or click it with Inspect (I).".into());
        return Some(l);
    }
    for (k, d) in re.detectors.iter().enumerate() {
        let near = match d.shape {
            sim_core::detector::DetShape::Box(r) => {
                let inner = Rect::new(r.x + pick, r.y + pick, (r.w - 2.0 * pick).max(0.0), (r.h - 2.0 * pick).max(0.0));
                r.contains(p) && !inner.contains(p)
            }
            sim_core::detector::DetShape::Line(a, b) => {
                let ab = b - a;
                let t = ((p - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
                (a + ab * t).distance(p) < pick
            }
        };
        if near {
            let mut l = d.summary(sim.nuclear.time);
            l[0] = format!("D{} · {}", k + 1, l[0]);
            return Some(l);
        }
    }
    if let Some((k, h)) = re.heaters.iter().enumerate().find(|(_, h)| h.rect.contains(p)) {
        return Some(vec![
            format!("H{}  plasma heater{}", k + 1, if h.on { "" } else { " (off)" }),
            format!("heats ions towards {:.1} keV at {:.2}/s", h.target_kev, h.rate),
            format!("putting in {}", sim_core::control::watts(h.power_w)),
        ]);
    }
    if let Some((k, c)) = re.converters.iter().enumerate().find(|(_, c)| c.rect.contains(p)) {
        return Some(vec![
            format!("C{}  direct energy converter", k + 1),
            format!("{:.0} % efficient{}", c.efficiency * 100.0, if c.collect { ", collects what it slows" } else { "" }),
            format!("making {}", sim_core::control::watts(c.power_w)),
        ]);
    }
    if let Some((fk, f)) = re.fields.iter().enumerate().find(|(_, f)| f.contains(p)) {
        return Some(vec![format!("F{}  {} field region", fk + 1, f.shape.name().to_lowercase()), f.describe(), "Adjust it on the Controls tab, or click it with Inspect (I).".into()]);
    }
    if re.sources.iter().any(|s| s.distance(p) < pick + 4.0) {
        return Some(vec!["Am-Be neutron source".into(), format!("{:.2} neutrons/s, 1-8 MeV", re.source_rate)]);
    }
    if let Some(k) = sim.walls.nearest(p, pick * 0.5) {
        let w = &sim.walls.segs[k];
        let mut l = vec![format!("{} wall, {:.0} px thick", w.kind.name(), w.half * 2.0)];
        let neutrons = if w.reflect_neutrons { "reflects neutrons" } else { "neutrons pass through" };
        match w.kind {
            WallKind::Insulator => l.push(format!("no heat passes; {neutrons}")),
            WallKind::Filter => {
                l.push(w.filter_text());
                l.push("insulating; reflects what it stops".into());
            }
            WallKind::Cell => {
                l.push(format!("band gap {:.2} eV: light shorter than {:.0} nm makes electricity", w.ev, sim_core::photon::HC_EV_NM / w.ev as f64));
                l.push("absorbs electrons, positrons and light ions (betavoltaic)".into());
            }
            WallKind::Scintillator => {
                l.push(format!("turns gamma rays and fast particles into {}", sim_core::photon::describe(w.ev as f64 * 1e-6)));
            }
            WallKind::Generator => {
                l.push(format!("{} heat engine, hot side at {}", w.engine.name(), format_kelvin(kelvin_of(&sim.cfg, w.theta))));
                l.push(format!("electricity so far: {}", sim_core::nuclear::format_energy(sim.reactor.power.turbine + sim.reactor.power.thermo)));
            }
            _ => {
                l.push(format!("temperature {}", format_kelvin(kelvin_of(&sim.cfg, w.theta))));
                l.push(neutrons.into());
                if w.kind == WallKind::FreezePlug {
                    l.push(format!("melts above {}", format_kelvin(sim.cfg.melt_temp as f64)));
                }
            }
        }
        return Some(l);
    }
    if let Some(d) = re.drains.iter().find(|d| d.rect.contains(p)) {
        return Some(vec![
            format!("Drain: {}", d.filter.name()),
            format!("{} removed   {:.1}/s", d.removed, d.rate),
            format!("outflow {:.0} px/s, {} per nucleon", d.speed, format_energy(d.energy)),
        ]);
    }
    if let Some(pm) = re.pumps.iter().find(|q| q.rect.contains(p)) {
        return Some(vec!["Pump".into(), format!("pushes matter to {:.0} px/s (neutrons unaffected)", pm.speed)]);
    }
    None
}

/// Switch the nucleus model, converting the scene.
/// A fresh random seed (from the clock).
pub fn new_seed() -> u64 {
    sim_core::rng::mix(miniquad::date::now().to_bits()) % 1_000_000
}

/// Snapshot the scene for undo, before changing it.
pub fn snapshot(sim: &Sim, g: &mut Game) {
    g.history.record(scenes::to_text(sim));
}

/// Put back a snapshot, keeping the event log, the counters and the
/// reactor graphs (undo rewinds the scene, not the record of what happened).
fn restore(sim: &mut Sim, text: &str) {
    let old = std::mem::take(&mut sim.nuclear);
    let samples = std::mem::take(&mut sim.reactor.samples);
    let recording = std::mem::take(&mut sim.reactor.recording);
    if let Err(e) = scenes::from_text(sim, text) {
        eprintln!("undo: {e}");
    }
    let ns = &mut sim.nuclear;
    ns.counts = old.counts;
    ns.captures = old.captures;
    ns.fusions = old.fusions;
    ns.fissions = old.fissions;
    ns.annihilations = old.annihilations;
    ns.energy_released = old.energy_released;
    ns.breakups = old.breakups;
    ns.q_released = old.q_released;
    ns.q_absorbed = old.q_absorbed;
    ns.decay_heat = old.decay_heat;
    ns.log = old.log;
    ns.history = old.history;
    ns.dropped = old.dropped;
    ns.time = old.time;
    ns.log_breakups = old.log_breakups;
    sim.reactor.samples = samples;
    sim.reactor.recording = recording;
    sim.index_nuclei();
}

fn undo(sim: &mut Sim, g: &mut Game, redo: bool) {
    let now = scenes::to_text(sim);
    let state = if redo { g.history.redo(now) } else { g.history.undo(now) };
    match state {
        Some(t) => {
            restore(sim, &t);
            g.say(if redo { "Redo" } else { "Undo" });
        }
        None => g.say(if redo { "Nothing to redo" } else { "Nothing to undo" }),
    }
}

fn set_points(sim: &mut Sim, g: &mut Game, on: bool) {
    let lost = sim_core::nuclear::set_point_mode(sim, on);
    g.say(match (on, lost) {
        (true, _) => "Point nuclei: every nucleus is one particle; neutron interactions come from cross-sections.".to_string(),
        (false, 0) => "Nucleon clusters: nuclei are built from their protons and neutrons.".to_string(),
        (false, k) => format!("Nucleon clusters: {k} nuclei didn't fit at full size and were removed."),
    });
}

#[macroquad::main(conf)]
async fn main() {
    rand::srand(miniquad::date::now() as u64);
    let mut renderer = Renderer::new();
    let mut ui = gui::Gui::new();
    let mut ps = panel::PanelState::default();
    let mut sim = new_sim();
    let mut g = Game {
        panel_open: true,
        paused: false,
        step_once: false,
        time_scale: 1.0,
        tool: Tool::Nucleus,
        z: 92,
        n: 143,
        nuclide_text: "U-235".into(),
        last_text: "U-235".into(),
        with_electrons: false,
        brush_radius: 20.0,
        wall: WallSpec { filter_z: 54, ..WallSpec::new(WallKind::Insulator, 2.0) },
        spawn_rate: 2.0,
        drain_filter: DrainFilter::All,
        pump_speed: 40.0,
        pump_walls: None,
        fill_gap: 4.0,
        force_strength: 3000.0,
        force_radius: 150.0,
        view: View { mode: ViewMode::Element, ..View::default() },
        save_name: "my scene".into(),
        message: None,
        step_ms: 0.0,
        history: History::default(),
        fixed_step: false,
        keep_seed: false,
        beam: false,
        beam_mev: 1.0,
        beam_width: 12.0,
        beam_spread: 0.0,
        beam_div: 0.0,
        beam_pulse: 0.0,
        beam_pulse_len: 0.5,
        mix: Vec::new(),
        mix_random: false,
        det_line: false,
        det_filter: 0,
        det_light: false,
        field_e: 0.0,
        field_dir: 0,
        field_b: 2.0,
        field_shape: sim_core::field::FieldShape::Rect,
        field_hole: 0.5,
        field_gradient: 0.0,
        field_radial: 0.0,
        heater_kev: 15.0,
        heater_rate: 2.0,
        conv_eff: 0.7,
        conv_collect: true,
        edit: edit::EditState::default(),
        selected: None,
        sel_last: None,
        follow: false,
        follow_products: true,
        wall_shape: draw::Shape::Freehand,
        circle_sides: 32,
        snap: draw::Snap::default(),
        sel: select::SelState::default(),
    };
    let mut saved = scenes::list_scenes();
    let mut zoom = Zoom::default();
    let mut drag_start: Option<(Vec2, Vec2)> = None; // (world, screen)
    let mut wall_last: Option<Vec2> = None;
    let mut wall_start: Option<Vec2> = None;
    let mut rect_start: Option<Vec2> = None;
    // Polygon walls: the corners so far, and the last click (double-click ends).
    let mut poly: Vec<Vec2> = Vec::new();
    let mut last_click: (f64, Vec2) = (-1.0, Vec2::ZERO);

    // Dev automation (see the sandbox): PARTICLE_SIM_SCENE=<preset index>,
    // PARTICLE_SIM_ZOOM=1 opens a locked zoom, PARTICLE_SIM_SHOT=<png>.
    let auto_shot = std::env::var("PARTICLE_SIM_SHOT").ok();
    let shot_frame: u64 = std::env::var("PARTICLE_SIM_FRAMES").ok().and_then(|s| s.parse().ok()).unwrap_or(240);
    sim.point_nuclei = std::env::var("PARTICLE_SIM_POINTS").is_ok();
    // PARTICLE_SIM_SEED=<n> fixes the seed (repeatable automation).
    sim.seed = std::env::var("PARTICLE_SIM_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(new_seed);
    if let Some(k) = std::env::var("PARTICLE_SIM_SCENE").ok().and_then(|s| s.parse::<usize>().ok()) {
        scenes::load_preset(&mut sim, k);
    } else {
        scenes::load_preset(&mut sim, 4);
    }
    // PARTICLE_SIM_LOAD=<saved scene name>
    if let Ok(name) = std::env::var("PARTICLE_SIM_LOAD") {
        if let Err(e) = scenes::load(&mut sim, &name) {
            eprintln!("load {name}: {e}");
        }
    }
    // PARTICLE_SIM_BEAMS=<MeV per nucleon>: two He-4 beams head-on in an
    // empty box (vacuum).
    if let Some(e) = std::env::var("PARTICLE_SIM_BEAMS").ok().and_then(|s| s.parse::<f64>().ok()) {
        sim.clear();
        sim.walls.clear();
        sim.nuclear.reset();
        sim.reactor.clear();
        sim.cfg = sim.cfg.clone().with_medium(false);
        let v = sim_core::nuclear::speed_for(&sim.cfg, e * 4.0, 4.0);
        let (w, h) = (sim.width, sim.height);
        sim.reactor.spawners.push(Spawner::new(vec2(w * 0.35, h * 0.5), 2, 2, vec2(v, 0.0), 12.0));
        sim.reactor.spawners.push(Spawner::new(vec2(w * 0.95, h * 0.5), 2, 2, vec2(-v, 0.0), 12.0));
    }
    // PARTICLE_SIM_OVERLAY=temp|flux|thermal
    g.view.overlay = match std::env::var("PARTICLE_SIM_OVERLAY").as_deref() {
        Ok("temp") => sim_core::overlay::OverlayKind::Temperature,
        Ok("flux") => sim_core::overlay::OverlayKind::Flux,
        Ok("thermal") => sim_core::overlay::OverlayKind::ThermalFlux,
        _ => sim_core::overlay::OverlayKind::None,
    };
    if let Ok(t) = std::env::var("PARTICLE_SIM_TAB") {
        ps.tab = match t.as_str() {
            "reactor" => panel::Tab::Reactor,
            "controls" | "auto" => panel::Tab::Controls,
            "measure" => panel::Tab::Measure,
            "isotopes" => panel::Tab::Isotopes,
            "view" => panel::Tab::View,
            "scenes" => panel::Tab::Scenes,
            "physics" => panel::Tab::Physics,
            "log" => panel::Tab::Log,
            _ => panel::Tab::Build,
        };
    }
    // PARTICLE_SIM_SECTIONS=auto,-spawners: open (or, with -, close) panel
    // sections (screenshots).
    if let Ok(list) = std::env::var("PARTICLE_SIM_SECTIONS") {
        const KEYS: [&str; 8] = ["spawners", "fields", "rods", "fuel", "sources", "pumps", "auto", "rule_builder"];
        for item in list.split(',') {
            let (open, name) = match item.strip_prefix('-') { Some(n) => (false, n), None => (true, item) };
            if let Some(k) = KEYS.iter().find(|k| **k == name) {
                ps.open.insert(k, open);
            }
        }
    }
    // PARTICLE_SIM_TOOL=force|filter|pump selects a tool (filter also draws
    // two demo filter walls).
    match std::env::var("PARTICLE_SIM_TOOL").as_deref() {
        Ok("force") => g.tool = Tool::Force,
        Ok("beam") => {
            g.tool = Tool::Spawner;
            g.beam = true;
            g.z = 2;
            g.n = 2;
            g.beam_mev = 30.0;
        }
        Ok("mix") => {
            g.tool = Tool::Spawner;
            g.beam = true;
            g.beam_mev = 0.5;
            g.mix = vec![(1, 1, 1), (1, 2, 2)];
            g.mix_random = true;
            let mut b = Spawner::beam(&sim.cfg, vec2(700.0, 450.0), 1, 1, Vec2::X, 0.5, 10.0);
            b.width = 80.0;
            b.set_mix(&g.mix);
            sim.reactor.spawners.push(b);
        }
        Ok("detector") => g.tool = Tool::Detector,
        Ok("library") => g.tool = Tool::Parts,
        Ok("select") => {
            // Select the left half, turn it a quarter, and paste a mirrored
            // copy of it to the right (screenshots).
            g.tool = Tool::Select;
            let r = Rect::new(panel::PANEL_W, 0.0, (sim.width - panel::PANEL_W) * 0.5, sim.height);
            g.sel.region = Some(r);
            select::op(&mut sim, &mut g, select::Op::Copy, Vec2::ZERO);
            if let Some(mut c) = g.sel.clip.clone() {
                c.flip_x();
                let at = vec2(sim.width * 0.78, sim.height * 0.5);
                sim_core::selection::place(&mut sim, &c, at);
            }
            g.sel.region = Some(r);
            select::op(&mut sim, &mut g, select::Op::Rotate(std::f32::consts::FRAC_PI_2), Vec2::ZERO);
        }
        Ok("paste") => {
            // Copy the middle of the scene and carry a paste of it
            // (screenshots: pausing, and the preview in the zoom window).
            g.tool = Tool::Select;
            g.sel.region = Some(Rect::new(sim.width * 0.5 - 60.0, sim.height * 0.5 - 60.0, 120.0, 120.0));
            select::op(&mut sim, &mut g, select::Op::Copy, Vec2::ZERO);
            select::op(&mut sim, &mut g, select::Op::Paste, Vec2::ZERO);
        }
        Ok("wall") => {
            g.tool = Tool::Wall;
            g.wall_shape = draw::Shape::Circle;
            g.snap.grid_on = true;
            // A demo of the shapes (screenshots).
            let spec = g.wall;
            for (a, b) in draw::segments(draw::Shape::Circle, vec2(900.0, 450.0), vec2(1060.0, 450.0), 12, false)
                .into_iter()
                .chain(draw::segments(draw::Shape::Rect, vec2(1200.0, 300.0), vec2(1400.0, 600.0), 0, false))
            {
                sim.walls.add_spec(a, b, &spec);
            }
        }
        Ok("field") => g.tool = Tool::Field,
        Ok("pump") => {
            g.tool = Tool::Pump;
            g.pump_walls = Some(WallKind::Conductor);
        }
        Ok("filter") => {
            g.tool = Tool::Wall;
            g.wall.kind = WallKind::Filter;
            sim.walls.half = 3.0;
            sim.walls.add_filter(vec2(700.0, 120.0), vec2(1500.0, 120.0), 54, true);
            sim.walls.add_filter(vec2(700.0, 160.0), vec2(1500.0, 160.0), 0, false);
            use sim_core::walls::FilterRule;
            let f = |rule, z, threshold, only| WallSpec { rule, filter_z: z, threshold, only, ..WallSpec::new(WallKind::Filter, 3.0) };
            sim.walls.add_spec(vec2(700.0, 200.0), vec2(1500.0, 200.0), &f(FilterRule::Charged, 0, 0.0, true));
            sim.walls.add_spec(vec2(700.0, 240.0), vec2(1500.0, 240.0), &f(FilterRule::Energy, 0, 1.0, true));
            sim.walls.add_spec(vec2(700.0, 280.0), vec2(1500.0, 280.0), &f(FilterRule::Mass, 40, 0.0, true));
            let reflector = WallSpec { reflect_neutrons: true, ..WallSpec::new(WallKind::Conductor, 5.0) };
            sim.walls.add_spec(vec2(700.0, 330.0), vec2(1500.0, 330.0), &reflector);
            sim.walls.add_spec(vec2(700.0, 370.0), vec2(1500.0, 370.0), &WallSpec::new(WallKind::Conductor, 1.0));
            sim.walls.add_spec(vec2(700.0, 400.0), vec2(1500.0, 400.0), &WallSpec { reflect_neutrons: false, ..WallSpec::new(WallKind::Insulator, 4.0) });
            g.wall.rule = FilterRule::Energy;
            g.wall.only = true;
        }
        _ => {}
    }
    if let Some(r) = std::env::var("PARTICLE_SIM_ROD").ok().and_then(|s| s.parse::<f32>().ok()) {
        sim.reactor.insertion = r;
        sim.reactor.target = r;
    }
    if std::env::var("PARTICLE_SIM_ZOOM").is_ok() {
        zoom.state = ZoomState::Locked;
        zoom.center = vec2(screen_width() * 0.5, screen_height() * 0.5);
    }
    // PARTICLE_SIM_EDIT=heater|field|wall|spawner|converter: open the
    // in-place editor on the first one (screenshots).
    if let Ok(what) = std::env::var("PARTICLE_SIM_EDIT") {
        g.tool = Tool::Inspect;
        g.edit.part = match what.as_str() {
            "heater" => Some(edit::Part::Heater(0)),
            "field" => Some(edit::Part::Field(0)),
            "converter" => Some(edit::Part::Converter(0)),
            "spawner" => Some(edit::Part::Spawner(0)),
            _ => Some(edit::Part::Wall(0)),
        };
    }
    // PARTICLE_SIM_MOUSE=x,y pins the mouse (screenshots of previews).
    let mouse_override: Option<Vec2> = std::env::var("PARTICLE_SIM_MOUSE").ok().and_then(|s| {
        let (x, y) = s.split_once(',')?;
        Some(vec2(x.trim().parse().ok()?, y.trim().parse().ok()?))
    });
    let mut frame: u64 = 0;

    loop {
        frame += 1;
        sim.width = screen_width();
        sim.height = screen_height();
        if g.message.as_ref().is_some_and(|m| get_time() > m.1) {
            g.message = None;
        }

        let shift = is_key_down(KeyCode::LeftShift) || is_key_down(KeyCode::RightShift);
        // Hold Ctrl: directions snap to the angle step.
        let ctrl = is_key_down(KeyCode::LeftControl) || is_key_down(KeyCode::RightControl);
        let screen_mouse: Vec2 = mouse_override.unwrap_or_else(|| mouse_position().into());

        // ---- Zoom & mouse mapping ----
        ui.begin();
        let over_ui = panel::area(&g).contains(screen_mouse) || g.edit.popup.is_some_and(|r| r.contains(screen_mouse)) || ui.dragging();
        let wheel = mouse_wheel().1;
        let mut click_used = false;
        if zoom.state == ZoomState::Aiming {
            zoom.center = screen_mouse;
            if !over_ui && is_mouse_button_pressed(MouseButton::Left) {
                zoom.state = ZoomState::Locked;
                click_used = true;
            }
        }
        let left = if g.panel_open { panel::PANEL_W } else { 0.0 };
        let screen_rect = Rect::new(0.0, 0.0, screen_width(), screen_height());
        let dst = zoom.dst(left, screen_rect);
        let in_window = zoom.state == ZoomState::Locked && dst.contains(screen_mouse);
        if zoom.state != ZoomState::Off && wheel != 0.0 && !over_ui && (zoom.state == ZoomState::Aiming || in_window) {
            zoom.factor = (zoom.factor * if wheel > 0.0 { 1.25 } else { 0.8 }).clamp(1.5, 24.0);
        }
        zoom.clamp_center(sim.width, sim.height);
        let src = zoom.src();
        let to_world = |p: Vec2| if in_window { src.point() + (p - dst.point()) / zoom.factor } else { p };
        let mouse = to_world(screen_mouse);
        // Over the panel, or over the zoom window while merely aiming: no tools.
        let blocked = over_ui || click_used || (zoom.state == ZoomState::Aiming);
        let world_scale = if in_window { zoom.factor } else { 1.0 };

        // ---- Tools ----
        let lmb_pressed = !blocked && is_mouse_button_pressed(MouseButton::Left);
        let lmb_down = !blocked && is_mouse_button_down(MouseButton::Left);
        // Anything the left button does to the scene can be undone.
        if lmb_pressed && !matches!(g.tool, Tool::Force | Tool::Inspect | Tool::Select | Tool::Parts) {
            snapshot(&sim, &mut g);
        }
        match g.tool {
            Tool::Nucleus | Tool::Electron | Tool::Positron | Tool::Spawner => {
                if lmb_pressed {
                    drag_start = Some((g.snap.point(mouse), screen_mouse));
                }
                if is_mouse_button_released(MouseButton::Left) {
                    if let Some((at, s0)) = drag_start.take() {
                        let aim = if ctrl { g.snap.angle(screen_mouse - s0) } else { screen_mouse - s0 };
                        let v = launch_velocity(aim, sim.cfg.max_speed);
                        let ok = match g.tool {
                            Tool::Nucleus => {
                                let ok = place_nucleus(&mut sim, at, g.z, g.n, v);
                                if ok && g.with_electrons && g.z > 0 {
                                    scenes::add_electrons(&mut sim, at, g.z + g.n, g.z);
                                }
                                ok
                            }
                            Tool::Spawner => {
                                if g.z + g.n > 0 || !g.mix.is_empty() {
                                    if g.beam {
                                        let dir = if aim.length() > 3.0 { aim.normalize() } else { Vec2::X };
                                        let mut b = Spawner::beam(&sim.cfg, at, g.z, g.n, dir, g.beam_mev as f64, g.spawn_rate);
                                        b.width = g.beam_width;
                                        b.energy_spread = g.beam_spread;
                                        b.divergence = g.beam_div.to_radians();
                                        b.pulse_period = g.beam_pulse;
                                        b.pulse_len = g.beam_pulse_len;
                                        b.set_mix(&g.mix);
                                        b.mix_random = g.mix_random;
                                        sim.reactor.spawners.push(b);
                                    } else {
                                        let mut b = Spawner::new(at, g.z, g.n, v, g.spawn_rate);
                                        b.set_mix(&g.mix);
                                        b.mix_random = g.mix_random;
                                        sim.reactor.spawners.push(b);
                                    }
                                }
                                true
                            }
                            t => {
                                let kind = if t == Tool::Electron { ids::ELECTRON } else { ids::POSITRON };
                                sim.add(at, v, kind);
                                true
                            }
                        };
                        if !ok {
                            g.say("No room there (or the nucleus is empty).");
                        } else {
                            sim.index_nuclei();
                        }
                    }
                }
            }
            Tool::Erase => {
                if lmb_down {
                    let r = g.brush_radius / world_scale;
                    let hit: Vec<u32> = (0..sim.len())
                        .filter(|&i| sim.is_nuclear(i) && sim.pos[i].distance(mouse) < r)
                        .map(|i| sim.tag[i])
                        .collect();
                    let nuclear: Vec<bool> = (0..sim.len()).map(|i| sim.is_nuclear(i)).collect();
                    let (pos, tag) = (sim.pos.clone(), sim.tag.clone());
                    sim.retain(|i| {
                        if nuclear[i] { !hit.contains(&tag[i]) } else { pos[i].distance(mouse) >= r }
                    });
                    sim.index_nuclei();
                    let near_rect = |c: Rect| {
                        let q = vec2(mouse.x.clamp(c.x, c.x + c.w), mouse.y.clamp(c.y, c.y + c.h));
                        q.distance(mouse) < r
                    };
                    let re = &mut sim.reactor;
                    re.rods.retain(|rod| !near_rect(rod.inserted(1.0)));
                    re.sites.retain(|s| s.pos.distance(mouse) >= r);
                    re.sources.retain(|p| p.distance(mouse) >= r);
                    re.spawners.retain(|s| s.pos.distance(mouse) >= r);
                    re.drains.retain(|d| !near_rect(d.rect));
                    re.pumps.retain(|p| !near_rect(p.rect));
                    re.fields.retain(|f| !near_rect(f.rect));
                    re.heaters.retain(|h| !near_rect(h.rect));
                    re.converters.retain(|c| !near_rect(c.rect));
                    re.detectors.retain(|d| match d.shape {
                        sim_core::detector::DetShape::Box(b) => !near_rect(b),
                        sim_core::detector::DetShape::Line(a, b) => {
                            let ab = b - a;
                            let t = ((mouse - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
                            (a + ab * t).distance(mouse) >= r
                        }
                    });
                }
            }
            Tool::FuelChannel => {
                if lmb_pressed && g.z + g.n > 0 {
                    if place_nucleus(&mut sim, mouse, g.z, g.n, Vec2::ZERO) {
                        sim.reactor.sites.push(Site { pos: mouse, z: g.z, n: g.n, empty_for: 0.0 });
                        sim.index_nuclei();
                    } else {
                        g.say("No room for the fuel there.");
                    }
                }
            }
            Tool::Source => {
                if lmb_pressed {
                    sim.reactor.sources.push(mouse);
                    if sim.reactor.source_rate <= 0.0 {
                        sim.reactor.source_rate = 0.5;
                    }
                }
            }
            Tool::Fill | Tool::Drain | Tool::Pump | Tool::Rod | Tool::Detector | Tool::Field | Tool::Heater | Tool::Converter => {
                if lmb_pressed {
                    rect_start = Some(g.snap.point(mouse));
                }
                if !is_mouse_button_down(MouseButton::Left) {
                    if let Some(a) = rect_start.take() {
                        let mouse = rect_end(&g, a, mouse, ctrl);
                        let r = Rect::new(a.x.min(mouse.x), a.y.min(mouse.y), (a.x - mouse.x).abs(), (a.y - mouse.y).abs());
                        let drag = mouse - a;
                        let rn = sim.types[ids::NEUTRON as usize].radius;
                        match g.tool {
                            Tool::Fill if r.w > 2.0 && r.h > 2.0 => {
                                let k = fill(&mut sim, r, g.z, g.n, g.fill_gap);
                                sim.index_nuclei();
                                g.say(format!("Filled with {k} × {}", sim_core::nucdata::nuclide_name(g.z, g.n)));
                            }
                            Tool::Drain if r.w > 2.0 && r.h > 2.0 => sim.reactor.drains.push(Drain::new(r, g.drain_filter)),
                            Tool::Pump if r.w > 2.0 && r.h > 2.0 => {
                                // Flow along the drag, on its longer axis.
                                let dir = if drag.x.abs() >= drag.y.abs() { vec2(drag.x.signum(), 0.0) } else { vec2(0.0, drag.y.signum()) };
                                sim.reactor.pumps.push(Pump { rect: r, dir, speed: g.pump_speed });
                                if let Some(kind) = g.pump_walls {
                                    // Walls along the two sides parallel to the flow: a duct.
                                    let spec = WallSpec::new(kind, g.wall.half);
                                    let h = spec.half;
                                    if dir.x != 0.0 {
                                        sim.walls.add_spec(vec2(r.x, r.y - h), vec2(r.x + r.w, r.y - h), &spec);
                                        sim.walls.add_spec(vec2(r.x, r.y + r.h + h), vec2(r.x + r.w, r.y + r.h + h), &spec);
                                    } else {
                                        sim.walls.add_spec(vec2(r.x - h, r.y), vec2(r.x - h, r.y + r.h), &spec);
                                        sim.walls.add_spec(vec2(r.x + r.w + h, r.y), vec2(r.x + r.w + h, r.y + r.h), &spec);
                                    }
                                }
                            }
                            Tool::Detector if g.det_line && drag.length() > 4.0 => {
                                let f = sim_core::detector::DetectFilter::from_index(g.det_filter, g.z, g.n);
                                let mut d = sim_core::detector::Detector::new(sim_core::detector::DetShape::Line(a, mouse), f, g.det_light);
                                d.since = sim.nuclear.time;
                                sim.reactor.detectors.push(d);
                            }
                            Tool::Detector if !g.det_line && r.w > 4.0 && r.h > 4.0 => {
                                let f = sim_core::detector::DetectFilter::from_index(g.det_filter, g.z, g.n);
                                let mut d = sim_core::detector::Detector::new(sim_core::detector::DetShape::Box(r), f, g.det_light);
                                d.since = sim.nuclear.time;
                                sim.reactor.detectors.push(d);
                            }
                            Tool::Field if r.w > 4.0 && r.h > 4.0 => {
                                let dir = [vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(-1.0, 0.0), vec2(0.0, -1.0)][g.field_dir.min(3)];
                                let mut f = sim_core::field::Field::new(r, dir * g.field_e, g.field_b);
                                f.shape = g.field_shape;
                                f.hole = g.field_hole;
                                f.gradient = g.field_gradient;
                                f.radial = g.field_radial;
                                sim.reactor.fields.push(f);
                            }
                            Tool::Heater if r.w > 4.0 && r.h > 4.0 => {
                                let mut h = sim_core::power::Heater::new(r);
                                h.target_kev = g.heater_kev;
                                h.rate = g.heater_rate;
                                sim.reactor.heaters.push(h);
                            }
                            Tool::Converter if r.w > 4.0 && r.h > 4.0 => {
                                let mut c = sim_core::power::Converter::new(r);
                                c.efficiency = g.conv_eff;
                                c.collect = g.conv_collect;
                                sim.reactor.converters.push(c);
                            }
                            Tool::Rod if r.h > 10.0 => {
                                let re = &mut sim.reactor;
                                if re.rods.is_empty() && re.sites.is_empty() {
                                    // A new reactor starts shut down.
                                    re.insertion = 1.0;
                                    re.target = 1.0;
                                }
                                re.rods.push(Rod { x: a.x, top: r.y, len: r.h, half_w: 1.25 * rn });
                            }
                            _ => {}
                        }
                    }
                }
            }
            Tool::Wall => {
                let spec = g.wall;
                let add = |sim: &mut Sim, a: Vec2, b: Vec2| sim.walls.add_spec(a, b, &spec);
                match g.wall_shape {
                    draw::Shape::Freehand => {
                        if lmb_pressed {
                            wall_last = Some(mouse);
                            wall_start = Some(mouse);
                        }
                        if lmb_down && !shift {
                            if let Some(last) = wall_last {
                                if last.distance(mouse) > 8.0 / world_scale {
                                    add(&mut sim, last, mouse);
                                    wall_last = Some(mouse);
                                }
                            }
                            wall_start = wall_last;
                        }
                        if !is_mouse_button_down(MouseButton::Left) {
                            match (wall_start, shift, wall_last) {
                                (Some(a), true, _) if a.distance(mouse) > 2.0 => add(&mut sim, a, g.snap.end(a, mouse, ctrl)),
                                (_, false, Some(last)) if last.distance(mouse) > 1.0 => add(&mut sim, last, mouse),
                                _ => {}
                            }
                            wall_last = None;
                            wall_start = None;
                        }
                    }
                    draw::Shape::Polygon => {
                        if lmb_pressed {
                            let now = get_time();
                            let p = match poly.last() {
                                Some(&prev) => g.snap.end(prev, mouse, ctrl),
                                None => g.snap.point(mouse),
                            };
                            let double = now - last_click.0 < 0.35 && last_click.1.distance(screen_mouse) < 6.0;
                            last_click = (now, screen_mouse);
                            if double {
                                poly.clear(); // double-click: done (open shape)
                            } else if poly.len() >= 2 && p.distance(poly[0]) < 10.0 / world_scale {
                                add(&mut sim, *poly.last().unwrap(), poly[0]); // closed
                                poly.clear();
                            } else {
                                if let Some(&prev) = poly.last() {
                                    if prev.distance(p) > 1.0 {
                                        add(&mut sim, prev, p);
                                    }
                                }
                                poly.push(p);
                            }
                        }
                    }
                    shape => {
                        if lmb_pressed {
                            wall_start = Some(g.snap.point(mouse));
                        }
                        if !is_mouse_button_down(MouseButton::Left) {
                            if let Some(a) = wall_start.take() {
                                let b = g.snap.end(a, mouse, ctrl && shape != draw::Shape::Rect);
                                if a.distance(b) > 2.0 {
                                    for (p, q) in draw::segments(shape, a, b, g.circle_sides, ctrl) {
                                        add(&mut sim, p, q);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Tool::EraseWall => {
                if lmb_down {
                    sim.walls.erase_near(mouse, g.brush_radius / world_scale);
                }
            }
            Tool::Force | Tool::Parts => {} // (below; parts are placed like a paste)
            Tool::Select => {
                let released = is_mouse_button_released(MouseButton::Left);
                select::mouse(&mut sim, &mut g, mouse, lmb_pressed, released, shift);
            }
            Tool::Inspect => {
                // A part being edited takes the drag (resize, move).
                let used = edit::mouse(&mut sim, &mut g, mouse, lmb_pressed, lmb_down, world_scale);
                if lmb_pressed && !used {
                    let pick = 10.0 / world_scale;
                    let best = (0..sim.len())
                        .filter(|&i| sim.is_nuclear(i) && sim.pos[i].distance(mouse) < pick + sim.types[sim.kind[i] as usize].radius)
                        .min_by(|&a, &b| sim.pos[a].distance(mouse).total_cmp(&sim.pos[b].distance(mouse)));
                    g.selected = best.map(|i| sim.tag[i]);
                    g.sel_last = best.map(|i| nucleus_of(&sim, i)).map(|(z, n, _)| (z, n));
                    if g.selected.is_some() {
                        ps.tab = panel::Tab::Measure;
                        g.edit.close();
                    } else {
                        // No nucleus there: a part to edit?
                        g.edit.close();
                        g.edit.part = edit::pick(&sim, mouse, 2.0 / world_scale);
                    }
                }
            }
        }
        if !matches!(g.tool, Tool::Nucleus | Tool::Electron | Tool::Positron | Tool::Spawner) {
            drag_start = None;
        }
        // Leaving the Select tool: a paste is dropped, a move put back.
        if g.tool != Tool::Select {
            if g.sel.floating.is_some() {
                select::op(&mut sim, &mut g, select::Op::Cancel, mouse);
            }
            g.sel.region = None;
            g.sel.start = None;
        }
        if !rect_tool(g.tool) {
            rect_start = None;
        }
        // Selecting and pasting pause the game; it runs again afterwards if
        // it was running (unless Space was pressed meanwhile).
        if g.tool != Tool::Select {
            g.sel.last_tool = Some(g.tool);
        }
        let sel_busy = g.sel.busy(g.tool);
        if sel_busy && !g.sel.was_busy && !g.paused {
            g.paused = true;
            g.sel.resume = true;
        }
        if !sel_busy && g.sel.was_busy {
            if std::mem::take(&mut g.sel.resume) {
                g.paused = false;
            }
        }
        g.sel.was_busy = sel_busy;
        if g.tool != Tool::Wall || g.wall_shape != draw::Shape::Polygon {
            poly.clear();
        }
        // Mouse force: right button with any tool, left with the Force tool.
        let pushing = !blocked && (is_mouse_button_down(MouseButton::Right) || (g.tool == Tool::Force && lmb_down));
        let force = if pushing {
            let sign = if shift { -1.0 } else { 1.0 };
            Some(MouseForce { pos: mouse, strength: sign * g.force_strength, radius: g.force_radius / world_scale })
        } else {
            None
        };

        // ---- Simulate ----
        if !g.paused || g.step_once {
            let frame_dt = if g.fixed_step { 1.0 / 60.0 } else { get_frame_time().clamp(1.0 / 240.0, 1.0 / 30.0) };
            let dt = frame_dt * if g.step_once { 1.0 } else { g.time_scale };
            let t0 = Instant::now();
            sim.step(dt, force);
            g.step_ms = g.step_ms * 0.9 + t0.elapsed().as_secs_f32() * 100.0;
            g.step_once = false;
        }

        // Rules can pause the game and leave messages.
        if std::mem::take(&mut sim.reactor.pause_request) {
            g.paused = true;
        }
        if let Some(m) = sim.reactor.notices.drain(..).last() {
            g.say(m);
        }
        // Inspector: keep track of the selected nucleus (and its products).
        let mut sel_pos = None;
        if let Some(tag) = g.selected {
            let bodies = sim.bodies();
            match bodies.get(&tag) {
                Some(b) => sel_pos = Some((b.pos, b.a())),
                None if g.follow_products => {
                    let next = sim.nuclear.children(tag).into_iter().filter_map(|(t, _)| bodies.get(&t).map(|b| (t, b.a()))).max_by_key(|x| x.1);
                    if let Some((t, _)) = next {
                        g.selected = Some(t);
                    }
                }
                None => {}
            }
            if let (true, Some((p, _))) = (g.follow, sel_pos) {
                zoom.state = ZoomState::Locked;
                zoom.center = p;
            }
        }

        // ---- Draw ----
        renderer.draw(&sim, &g.view);
        // Previews in world coordinates: drawn on the main view, then again
        // inside the zoom window. `px` = world units per screen pixel there.
        let world_marks = |px: f32, left: f32| {
            draw::draw_grid(&g.snap, sim.width, sim.height, left, px);
            edit::draw(&sim, &g, px);
            if g.tool == Tool::Select {
                select::draw(&sim, &g, mouse, px);
            }
            if let Some((p, a)) = sel_pos {
                let r = if sim.point_nuclei { 9.0 } else { sim.types[ids::NEUTRON as usize].radius * (a as f32 / 0.9069).sqrt() + 6.0 };
                let pulse = 0.6 + 0.3 * (get_time() as f32 * 5.0).sin();
                draw_circle_lines(p.x, p.y, r, 1.5 * px, Color::new(0.55, 1.0, 0.6, pulse));
                draw_circle_lines(p.x, p.y, r + 4.0 * px, 1.0 * px, Color::new(0.55, 1.0, 0.6, pulse * 0.4));
            }
            if g.tool == Tool::Wall {
                let w = g.wall.half * 2.0;
                match (g.wall_shape, wall_start) {
                    (draw::Shape::Freehand, Some(a)) if shift => draw::preview(&[(a, g.snap.end(a, mouse, ctrl))], w, px),
                    (draw::Shape::Line | draw::Shape::Rect | draw::Shape::Circle, Some(a)) => {
                        let shape = g.wall_shape;
                        let b = g.snap.end(a, mouse, ctrl && shape != draw::Shape::Rect);
                        draw::preview(&draw::segments(shape, a, b, g.circle_sides, ctrl), w, px);
                        if shape == draw::Shape::Circle {
                            draw_circle(a.x, a.y, 2.0 * px, Color::new(0.6, 0.65, 0.8, 0.8));
                        }
                    }
                    (draw::Shape::Polygon, _) => {
                        if let Some(&prev) = poly.last() {
                            let b = g.snap.end(prev, mouse, ctrl);
                            draw::preview(&[(prev, b)], w, px);
                            let close = poly.len() >= 2 && b.distance(poly[0]) < 10.0 / world_scale;
                            draw_circle_lines(poly[0].x, poly[0].y, 6.0 * px, px, Color::new(0.6, 1.0, 0.7, if close { 0.9 } else { 0.4 }));
                        }
                        for p in &poly {
                            draw_circle(p.x, p.y, 2.5 * px, Color::new(0.6, 0.65, 0.8, 0.9));
                        }
                    }
                    _ => {}
                }
                if !over_ui && wall_start.is_none() && poly.is_empty() && g.wall_shape != draw::Shape::Freehand {
                    let p = g.snap.point(mouse);
                    draw_circle_lines(p.x, p.y, 3.0 * px, px, Color::new(0.6, 0.65, 0.8, 0.6));
                }
            }
            if let Some(a) = rect_start {
                let mouse = rect_end(&g, a, mouse, ctrl);
                let rn = sim.types[ids::NEUTRON as usize].radius;
                let col = Color::new(0.8, 0.82, 0.9, 0.7);
                if g.tool == Tool::Detector && g.det_line {
                    draw_line(a.x, a.y, mouse.x, mouse.y, 1.5 * px, Color::new(0.55, 1.0, 0.6, 0.8));
                } else if g.tool == Tool::Rod {
                    let (top, bottom) = (a.y.min(mouse.y), a.y.max(mouse.y));
                    draw_rectangle_lines(a.x - 1.25 * rn, top, 2.5 * rn, bottom - top, px, col);
                } else {
                    let r = Rect::new(a.x.min(mouse.x), a.y.min(mouse.y), (a.x - mouse.x).abs(), (a.y - mouse.y).abs());
                    draw_rectangle_lines(r.x, r.y, r.w, r.h, px, col);
                    if g.tool == Tool::Pump {
                        let d = mouse - a;
                        let dir = if d.x.abs() >= d.y.abs() { vec2(d.x.signum(), 0.0) } else { vec2(0.0, d.y.signum()) };
                        let c = r.center();
                        draw_line(c.x, c.y, c.x + dir.x * 14.0 * px, c.y + dir.y * 14.0 * px, 2.0 * px, col);
                    }
                }
            }
        };
        world_marks(1.0, left);
        zoom.draw(&mut renderer, &sim, &g.view, left, screen_rect);
        if let Some(cam) = zoom.camera(left, screen_rect) {
            set_camera(&cam);
            world_marks(1.0 / zoom.factor, 0.0);
            set_default_camera();
        }

        // Screen-space previews (on top of the zoom window).
        // Drag-to-launch: the arrow starts where the nucleus will appear.
        if let Some((at, s0)) = drag_start {
            let aim = if ctrl { g.snap.angle(screen_mouse - s0) } else { screen_mouse - s0 };
            let v = launch_velocity(aim, sim.cfg.max_speed);
            let a = match g.tool {
                Tool::Nucleus | Tool::Spawner => (g.z + g.n).max(1) as f32,
                _ => sim.types[ids::ELECTRON as usize].mass,
            };
            let e = energy_of(&sim.cfg, v.length(), a);
            let start = if in_window { dst.point() + (at - src.point()) * zoom.factor } else { at };
            let tip = start + aim;
            draw_line(start.x, start.y, tip.x, tip.y, 2.0, Color::new(1.0, 0.85, 0.3, 0.8));
            draw_circle(start.x, start.y, 4.0, Color::new(1.0, 0.85, 0.3, 0.8));
            let label = if g.tool == Tool::Spawner && g.beam {
                format!("beam: {}/u   {} total", format_energy(g.beam_mev as f64), format_energy(g.beam_mev as f64 * a as f64))
            } else if v == Vec2::ZERO {
                "at rest".to_string()
            } else {
                format!("{:.0} px/s   {}", v.length(), format_energy(e))
            };
            draw_text(&label, screen_mouse.x + 12.0, screen_mouse.y - 10.0, 18.0, Color::new(1.0, 0.9, 0.5, 1.0));
        }
        if g.tool == Tool::Wall {
            match (g.wall_shape, wall_start) {
                (draw::Shape::Freehand, Some(a)) if shift => {
                    draw::label(&draw::readout(draw::Shape::Line, a, g.snap.end(a, mouse, ctrl), 0, ctrl), screen_mouse);
                }
                (draw::Shape::Line | draw::Shape::Rect | draw::Shape::Circle, Some(a)) => {
                    let shape = g.wall_shape;
                    let b = g.snap.end(a, mouse, ctrl && shape != draw::Shape::Rect);
                    draw::label(&draw::readout(shape, a, b, g.circle_sides, ctrl), screen_mouse);
                }
                (draw::Shape::Polygon, _) => {
                    if let Some(&prev) = poly.last() {
                        let b = g.snap.end(prev, mouse, ctrl);
                        let close = poly.len() >= 2 && b.distance(poly[0]) < 10.0 / world_scale;
                        let tip = if close { "click: close the shape".to_string() } else { draw::readout(draw::Shape::Line, prev, b, 0, ctrl) };
                        draw::label(&tip, screen_mouse);
                    }
                }
                _ => {}
            }
        }
        if let (Some(a), Tool::Detector, true) = (rect_start, g.tool, g.det_line) {
            draw::label(&draw::readout(draw::Shape::Line, a, rect_end(&g, a, mouse, ctrl), 0, ctrl), screen_mouse);
        }

        // Cursor.
        if !over_ui && zoom.state != ZoomState::Aiming {
            let ring = Color::new(1.0, 1.0, 1.0, 0.3);
            match g.tool {
                Tool::Erase | Tool::EraseWall => {
                    draw_circle_lines(screen_mouse.x, screen_mouse.y, g.brush_radius, 1.0, Color::new(1.0, 0.45, 0.4, 0.6))
                }
                _ if pushing || g.tool == Tool::Force => {
                    let a = if pushing { 0.7 } else { 0.3 };
                    let c = if shift { Color::new(1.0, 0.55, 0.35, a) } else { Color::new(0.45, 0.8, 1.0, a) };
                    draw_circle_lines(screen_mouse.x, screen_mouse.y, g.force_radius, 1.0, c);
                    draw_circle(screen_mouse.x, screen_mouse.y, 2.5, c);
                }
                _ => draw_circle_lines(screen_mouse.x, screen_mouse.y, 4.0, 1.0, ring),
            }
        }

        // Hover tooltip: what is under the mouse?
        if !over_ui && drag_start.is_none() && zoom.state != ZoomState::Aiming {
            let pick = 8.0 / world_scale;
            let mut best: Option<(usize, f32)> = None;
            for i in 0..sim.len() {
                let d = sim.pos[i].distance(mouse);
                if d < pick + sim.types[sim.kind[i] as usize].radius && best.is_none_or(|b| d < b.1) {
                    best = Some((i, d));
                }
            }
            if let Some((i, _)) = best {
                let k = sim.kind[i];
                let lines = if sim.is_nuclear(i) {
                    let (z, n, members) = nucleus_of(&sim, i);
                    let v = members.iter().map(|&j| sim.vel[j]).sum::<Vec2>() / members.len() as f32;
                    let mut l = panel::describe(z, n, &sim.cfg);
                    let e = energy_of(&sim.cfg, v.length(), (z + n) as f32);
                    l.push(format!("moving {:.0} px/s = {}", v.length(), format_energy(e)));
                    l
                } else if k == ids::PHOTON {
                    let ph = sim.nuclear.photons.get(&sim.tag[i]).copied().unwrap_or(sim_core::photon::Photon::new(sim_core::photon::DEFAULT_E as f64, 1.0));
                    let mut l = vec![format!("Photon: {}", sim_core::photon::describe(ph.e as f64))];
                    if ph.w > 1.5 {
                        l.push(format!("a packet of {:.3e} photons, {} in all", ph.w, format_energy(ph.total())));
                    }
                    l
                } else {
                    let t = &sim.types[k as usize];
                    let v = sim.vel[i].length();
                    let mut l = vec![t.name.clone(), format!("speed {:.0} px/s ({:.2} c)", v, v / sim.cfg.light_speed)];
                    if k == ids::ELECTRON || k == ids::POSITRON {
                        l.push(format!("kinetic energy {}", format_energy(sim_core::power::lepton_energy(&sim.cfg, v))));
                    }
                    l
                };
                ui.draw_tooltip(&lines);
            } else if let Some(lines) = part_info(&sim, mouse, pick) {
                ui.draw_tooltip(&lines);
            }
        }

        panel::draw_legend(&ui, &sim, &renderer.overlay);

        // ---- Panel ----
        let act = panel::draw(&mut ui, &mut sim, &mut g, &mut ps, &mut saved);
        if g.tool != Tool::Inspect {
            g.edit.close();
        }
        edit::popup(&mut ui, &mut sim, &mut g, &mut ps);
        if let Some(t) = ui.tooltip.take() {
            ui.draw_tooltip(&t);
        }
        let typing = ui.typing();
        ui.end();

        // ---- Keyboard (after the panel: no shortcuts while typing a name
        // like "Co-60" into a text field) ----
        if !typing {
            if is_key_pressed(KeyCode::Tab) { g.panel_open = !g.panel_open; }
            if is_key_pressed(KeyCode::Space) {
                g.paused = !g.paused;
                g.sel.resume = false;
            }
            if is_key_pressed(KeyCode::Period) { g.step_once = true; }
            let ctrl = is_key_down(KeyCode::LeftControl) || is_key_down(KeyCode::RightControl);
            let sel_used = select::keys(&mut sim, &mut g, mouse, ctrl, shift);
            if is_key_pressed(KeyCode::S) && !ctrl { g.tool = Tool::Select; }
            if ctrl && is_key_pressed(KeyCode::Z) {
                undo(&mut sim, &mut g, shift);
            }
            if ctrl && is_key_pressed(KeyCode::Y) {
                undo(&mut sim, &mut g, true);
            }
            if is_key_pressed(KeyCode::C) && !ctrl {
                snapshot(&sim, &mut g);
                sim.clear();
                sim.nuclear.reset();
                sim.reactor.samples.clear();
                sim.reactor.recording.clear();
            }
            if is_key_pressed(KeyCode::V) && !ctrl {
                let all = ViewMode::ALL;
                let k = all.iter().position(|&m| m == g.view.mode).unwrap_or(0);
                g.view.mode = all[(k + 1) % all.len()];
            }
            if is_key_pressed(KeyCode::L) { g.view.trails = !g.view.trails; }
            if is_key_pressed(KeyCode::O) {
                use sim_core::overlay::OverlayKind;
                let all = OverlayKind::ALL;
                let k = all.iter().position(|&o| o == g.view.overlay).unwrap_or(0);
                g.view.overlay = all[(k + 1) % all.len()];
            }
            if is_key_pressed(KeyCode::F) { g.tool = Tool::Force; }
            if is_key_pressed(KeyCode::I) { g.tool = Tool::Inspect; }
            if is_key_pressed(KeyCode::H) && !ctrl && !sel_used && g.tool != Tool::Select && g.sel.floating.is_none() {
                g.tool = Tool::Heater;
            }
            if is_key_pressed(KeyCode::G) {
                g.snap.grid_on = !g.snap.grid_on;
                g.say(if g.snap.grid_on { format!("Grid snap on ({:.0} px)", g.snap.grid) } else { "Grid snap off".to_string() });
            }
            if is_key_pressed(KeyCode::Enter) || is_key_pressed(KeyCode::KpEnter) {
                poly.clear();
            }
            if is_key_pressed(KeyCode::K) { g.tool = Tool::Detector; }
            if is_key_pressed(KeyCode::M) { g.tool = Tool::Field; }
            if is_key_pressed(KeyCode::P) {
                snapshot(&sim, &mut g);
                let on = !sim.point_nuclei;
                set_points(&mut sim, &mut g, on);
            }
            if is_key_pressed(KeyCode::LeftBracket) { g.time_scale = (g.time_scale / 1.5).max(0.05); }
            if is_key_pressed(KeyCode::RightBracket) { g.time_scale = (g.time_scale * 1.5).min(2.0); }
            for (k, t) in TOOL_KEYS {
                if is_key_pressed(k) { g.tool = t; }
            }
            if is_key_pressed(KeyCode::Z) && !ctrl {
                zoom.toggle();
            }
            if is_key_pressed(KeyCode::Escape) && !sel_used {
                if g.edit.part.is_some() {
                    g.edit.close();
                } else if poly.is_empty() {
                    zoom.state = ZoomState::Off;
                } else {
                    poly.clear();
                }
            }
            // Rod bank: arrows drive the rods in 5% steps, X scrams.
            let re = &mut sim.reactor;
            if !re.rods.is_empty() {
                if is_key_pressed(KeyCode::Up) {
                    re.target = (re.target - 0.05).max(0.0);
                    re.scram = false;
                }
                if is_key_pressed(KeyCode::Down) { re.target = (re.target + 0.05).min(1.0); }
                if is_key_pressed(KeyCode::X) && !ctrl {
                    re.scram();
                    g.say("SCRAM: all rods in");
                }
            }
        }
        if let Some(all) = act.export {
            let msg = panel::export(&sim, &ps, all);
            println!("{msg}");
            g.say(msg);
        }
        if act.undo {
            undo(&mut sim, &mut g, false);
        }
        if act.redo {
            undo(&mut sim, &mut g, true);
        }
        if act.new_seed {
            sim.seed = new_seed();
            g.say(format!("New seed {}", sim.seed));
        }
        if act.export_graphs {
            let path = scenes::log_dir().join(format!("reactor-{}.csv", scenes::timestamp()));
            let msg = match sim_core::reactor::write_samples_csv(&path, &sim.reactor.recording) {
                Ok(n) => format!("Exported {n} samples ({:.0} s) to {}", n as f32 * sim_core::reactor::SAMPLE_DT, path.display()),
                Err(e) => format!("Export failed: {e}"),
            };
            println!("{msg}");
            g.say(msg);
        }
        if let Some(on) = act.point_mode {
            snapshot(&sim, &mut g);
            set_points(&mut sim, &mut g, on);
        }
        if act.refuel_all {
            sim.reactor.reload_now = true;
        }
        if act.clear {
            snapshot(&sim, &mut g);
            sim.clear();
            sim.nuclear.reset();
            sim.reactor.samples.clear();
            sim.reactor.recording.clear();
        }
        if let Some(k) = act.preset {
            snapshot(&sim, &mut g);
            if !g.keep_seed {
                sim.seed = new_seed();
            }
            scenes::load_preset(&mut sim, k);
            g.say(format!("Loaded: {} - {}", scenes::PRESETS[k].0, scenes::PRESETS[k].1));
        }
        if act.save {
            match scenes::save(&sim, &g.save_name) {
                Ok(p) => g.say(format!("Saved {}", p.display())),
                Err(e) => g.say(format!("Save failed: {e}")),
            }
            saved = scenes::list_scenes();
        }
        if let Some(name) = act.load {
            snapshot(&sim, &mut g);
            match scenes::load(&mut sim, &name) {
                Ok(()) => g.say(format!("Loaded {name}")),
                Err(e) => g.say(format!("Load failed: {e}")),
            }
        }
        if let Some(name) = act.delete {
            scenes::delete(&name);
            saved = scenes::list_scenes();
            g.say(format!("Deleted {name}"));
        }
        if act.reset_physics {
            let keep = (sim.cfg.substeps, sim.cfg.iterations);
            sim.cfg = game_config();
            (sim.cfg.substeps, sim.cfg.iterations) = keep;
            g.say("Physics reset to real-world defaults");
        }

        // PARTICLE_SIM_INSPECT=<frame>: inspect the heaviest nucleus then.
        if std::env::var("PARTICLE_SIM_INSPECT").ok().and_then(|s| s.parse::<u64>().ok()) == Some(frame) {
            if let Some((t, _)) = sim.bodies().into_iter().max_by_key(|(_, b)| b.a()) {
                g.selected = Some(t);
                g.follow = std::env::var("PARTICLE_SIM_FOLLOW").is_ok();
            }
        }
        if let Some(p) = &auto_shot {
            if frame == shot_frame {
                get_screen_data().export_png(p);
                println!("frame {:.2} ms (physics {:.2} ms) at {} particles", get_frame_time() * 1000.0, g.step_ms, sim.len());
                for l in sim.nuclear.log.iter().take(8) {
                    println!("  {l}");
                }
                break;
            }
        }
        next_frame().await;
    }
}
