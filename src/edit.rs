//! Editing what's already built, where it is: with the Inspect tool, click
//! a part (spawner, field, heater, converter, drain, pump, detector, rod or
//! wall) to open its settings beside it. Drag a corner to resize it, the
//! inside to move it, a wall's ends to move them.

use crate::gui::{Gui, Scale, col};
use crate::panel::PanelState;
use crate::{Game, snapshot};
use macroquad::prelude::*;
use sim_core::detector::DetShape;
use sim_core::sim::Sim;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Spawner(usize),
    Field(usize),
    Detector(usize),
    Drain(usize),
    Pump(usize),
    Rod(usize),
    Heater(usize),
    Converter(usize),
    Wall(usize),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Handle {
    /// A rectangle's corner (0 top-left, clockwise) or a wall's end (0, 1).
    Corner(usize),
    /// The whole part, grabbed this far from its anchor.
    Move(Vec2),
}

#[derive(Default)]
pub struct EditState {
    pub part: Option<Part>,
    drag: Option<Handle>,
    /// The popup on screen last frame (the mouse over it belongs to it).
    pub popup: Option<Rect>,
    height: f32,
}

impl EditState {
    pub fn close(&mut self) {
        self.part = None;
        self.drag = None;
        self.popup = None;
    }
}

/// Short name: "H2 heater".
pub fn label(sim: &Sim, p: Part) -> String {
    match p {
        Part::Spawner(k) => format!("S{} {}", k + 1, sim.reactor.spawners.get(k).map_or(String::new(), |s| s.label())),
        Part::Field(k) => format!("F{} field", k + 1),
        Part::Detector(k) => format!("D{} detector", k + 1),
        Part::Drain(k) => format!("Drain {}", k + 1),
        Part::Pump(k) => format!("Pump {}", k + 1),
        Part::Rod(k) => format!("Control rod {}", k + 1),
        Part::Heater(k) => format!("H{} heater", k + 1),
        Part::Converter(k) => format!("C{} direct converter", k + 1),
        Part::Wall(k) => sim.walls.segs.get(k).map_or("Wall".into(), |w| format!("{} wall", w.kind.name())),
    }
}

fn exists(sim: &Sim, p: Part) -> bool {
    let re = &sim.reactor;
    match p {
        Part::Spawner(k) => k < re.spawners.len(),
        Part::Field(k) => k < re.fields.len(),
        Part::Detector(k) => k < re.detectors.len(),
        Part::Drain(k) => k < re.drains.len(),
        Part::Pump(k) => k < re.pumps.len(),
        Part::Rod(k) => k < re.rods.len(),
        Part::Heater(k) => k < re.heaters.len(),
        Part::Converter(k) => k < re.converters.len(),
        Part::Wall(k) => k < sim.walls.segs.len(),
    }
}

/// The part's rectangle (rectangle parts only).
fn rect(sim: &Sim, p: Part) -> Option<Rect> {
    let re = &sim.reactor;
    match p {
        Part::Field(k) => re.fields.get(k).map(|f| f.rect),
        Part::Detector(k) => re.detectors.get(k).and_then(|d| if let DetShape::Box(r) = d.shape { Some(r) } else { None }),
        Part::Drain(k) => re.drains.get(k).map(|d| d.rect),
        Part::Pump(k) => re.pumps.get(k).map(|d| d.rect),
        Part::Rod(k) => re.rods.get(k).map(|r| r.inserted(1.0)),
        Part::Heater(k) => re.heaters.get(k).map(|h| h.rect),
        Part::Converter(k) => re.converters.get(k).map(|c| c.rect),
        _ => None,
    }
}

fn set_rect(sim: &mut Sim, p: Part, r: Rect) {
    let re = &mut sim.reactor;
    match p {
        Part::Field(k) => re.fields[k].rect = r,
        Part::Detector(k) => re.detectors[k].shape = DetShape::Box(r),
        Part::Drain(k) => re.drains[k].rect = r,
        Part::Pump(k) => re.pumps[k].rect = r,
        Part::Rod(k) => {
            let rod = &mut re.rods[k];
            rod.x = r.center().x;
            rod.top = r.y;
            rod.len = r.h.max(4.0);
        }
        Part::Heater(k) => re.heaters[k].rect = r,
        Part::Converter(k) => re.converters[k].rect = r,
        _ => {}
    }
}

/// Points that can be dragged: a rectangle's corners, a wall's or a
/// detector line's ends.
fn handles(sim: &Sim, p: Part) -> Vec<Vec2> {
    if let Some(r) = rect(sim, p) {
        return vec![vec2(r.x, r.y), vec2(r.right(), r.y), vec2(r.right(), r.bottom()), vec2(r.x, r.bottom())];
    }
    match p {
        Part::Wall(k) => sim.walls.segs.get(k).map_or(Vec::new(), |w| vec![w.a, w.b]),
        Part::Detector(k) => match sim.reactor.detectors.get(k).map(|d| d.shape) {
            Some(DetShape::Line(a, b)) => vec![a, b],
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Where the part is (what a move drags).
fn anchor(sim: &Sim, p: Part) -> Vec2 {
    if let Some(r) = rect(sim, p) {
        return vec2(r.x, r.y);
    }
    match p {
        Part::Spawner(k) => sim.reactor.spawners[k].pos,
        Part::Wall(k) => sim.walls.segs[k].a,
        Part::Detector(k) => match sim.reactor.detectors[k].shape {
            DetShape::Line(a, _) => a,
            DetShape::Box(r) => vec2(r.x, r.y),
        },
        _ => Vec2::ZERO,
    }
}

fn move_to(sim: &mut Sim, p: Part, at: Vec2) {
    let d = at - anchor(sim, p);
    if let Some(r) = rect(sim, p) {
        set_rect(sim, p, Rect::new(r.x + d.x, r.y + d.y, r.w, r.h));
        return;
    }
    match p {
        Part::Spawner(k) => {
            let s = &mut sim.reactor.spawners[k];
            s.pos += d;
            s.area = s.area.map(|a| Rect::new(a.x + d.x, a.y + d.y, a.w, a.h));
        }
        Part::Wall(k) => {
            let w = &mut sim.walls.segs[k];
            w.a += d;
            w.b += d;
            sim.walls.touch();
        }
        Part::Detector(k) => {
            if let DetShape::Line(a, b) = sim.reactor.detectors[k].shape {
                sim.reactor.detectors[k].shape = DetShape::Line(a + d, b + d);
            }
        }
        _ => {}
    }
}

/// What's at `p` (`tol` px of slack): a spawner, then a wall under the
/// mouse, then the smallest rectangle part around it.
pub fn pick(sim: &Sim, p: Vec2, tol: f32) -> Option<Part> {
    let re = &sim.reactor;
    if let Some(k) = (0..re.spawners.len()).filter(|&k| re.spawners[k].pos.distance(p) < 8.0 + tol).min_by(|&a, &b| re.spawners[a].pos.distance(p).total_cmp(&re.spawners[b].pos.distance(p))) {
        return Some(Part::Spawner(k));
    }
    for (k, d) in re.detectors.iter().enumerate() {
        if let DetShape::Line(a, b) = d.shape {
            let ab = b - a;
            let t = ((p - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
            if (a + ab * t).distance(p) < 4.0 + tol {
                return Some(Part::Detector(k));
            }
        }
    }
    if let Some(s) = sim.walls.nearest(p, sim.walls.max_half() + 3.0 + tol) {
        if sim.walls.distance_to(s, p).0 < sim.walls.segs[s].half + 3.0 + tol {
            return Some(Part::Wall(s));
        }
    }
    let mut best: Option<(Part, f32)> = None;
    let mut consider = |part: Part, r: Rect| {
        let grown = Rect::new(r.x - tol, r.y - tol, r.w + 2.0 * tol, r.h + 2.0 * tol);
        if grown.contains(p) && best.is_none_or(|b| r.w * r.h < b.1) {
            best = Some((part, r.w * r.h));
        }
    };
    for (k, f) in re.fields.iter().enumerate() {
        if f.contains(p) || f.shape == sim_core::field::FieldShape::Rect {
            consider(Part::Field(k), f.rect);
        }
    }
    for (k, d) in re.detectors.iter().enumerate() {
        if let DetShape::Box(r) = d.shape {
            consider(Part::Detector(k), r);
        }
    }
    for (k, d) in re.drains.iter().enumerate() {
        consider(Part::Drain(k), d.rect);
    }
    for (k, d) in re.pumps.iter().enumerate() {
        consider(Part::Pump(k), d.rect);
    }
    for (k, r) in re.rods.iter().enumerate() {
        consider(Part::Rod(k), r.inserted(1.0));
    }
    for (k, h) in re.heaters.iter().enumerate() {
        consider(Part::Heater(k), h.rect);
    }
    for (k, c) in re.converters.iter().enumerate() {
        consider(Part::Converter(k), c.rect);
    }
    best.map(|b| b.0)
}

/// The mouse with the Inspect tool while a part is open, or to open one.
/// Returns true when it used the click (the inspector shouldn't).
pub fn mouse(sim: &mut Sim, g: &mut Game, mouse: Vec2, pressed: bool, down: bool, scale: f32) -> bool {
    if let Some(p) = g.edit.part {
        if !exists(sim, p) {
            g.edit.close();
        }
    }
    let grab = 7.0 / scale;
    if pressed {
        if let Some(p) = g.edit.part {
            let hs = handles(sim, p);
            if let Some(k) = (0..hs.len()).find(|&k| hs[k].distance(mouse) < grab) {
                snapshot(sim, g);
                g.edit.drag = Some(Handle::Corner(k));
                return true;
            }
            if pick(sim, mouse, 0.0) == Some(p) {
                snapshot(sim, g);
                g.edit.drag = Some(Handle::Move(mouse - anchor(sim, p)));
                return true;
            }
        }
        return false;
    }
    let (Some(p), Some(h)) = (g.edit.part, g.edit.drag) else { return false };
    if !down {
        g.edit.drag = None;
        return true;
    }
    let m = g.snap.point(mouse);
    match h {
        Handle::Move(off) => move_to(sim, p, if g.snap.grid_on { g.snap.point(mouse - off) } else { mouse - off }),
        Handle::Corner(k) => {
            if let Some(r) = rect(sim, p) {
                let c = [vec2(r.x, r.y), vec2(r.right(), r.y), vec2(r.right(), r.bottom()), vec2(r.x, r.bottom())];
                let fixed = c[(k + 2) % 4];
                let nr = Rect::new(fixed.x.min(m.x), fixed.y.min(m.y), (fixed.x - m.x).abs().max(4.0), (fixed.y - m.y).abs().max(4.0));
                set_rect(sim, p, nr);
            } else if let Part::Wall(s) = p {
                if k == 0 { sim.walls.segs[s].a = m } else { sim.walls.segs[s].b = m }
                sim.walls.touch();
            } else if let Part::Detector(d) = p {
                if let DetShape::Line(a, b) = sim.reactor.detectors[d].shape {
                    sim.reactor.detectors[d].shape = if k == 0 { DetShape::Line(m, b) } else { DetShape::Line(a, m) };
                }
            }
        }
    }
    true
}

/// Outline and handles of the part being edited (world coordinates; `px`
/// = world units per screen pixel).
pub fn draw(sim: &Sim, g: &Game, px: f32) {
    let Some(p) = g.edit.part else { return };
    if !exists(sim, p) {
        return;
    }
    let c = Color::new(1.0, 0.95, 0.5, 0.95);
    if let Some(r) = rect(sim, p) {
        draw_rectangle_lines(r.x - 2.0 * px, r.y - 2.0 * px, r.w + 4.0 * px, r.h + 4.0 * px, 1.5 * px, c);
    }
    match p {
        Part::Spawner(k) => {
            let s = sim.reactor.spawners[k].pos;
            draw_circle_lines(s.x, s.y, 9.0 * px, 1.5 * px, c);
        }
        Part::Wall(k) => {
            let w = &sim.walls.segs[k];
            draw_line(w.a.x, w.a.y, w.b.x, w.b.y, (w.half * 2.0 + 4.0 * px).max(px), Color::new(1.0, 0.95, 0.5, 0.25));
        }
        _ => {}
    }
    for h in handles(sim, p) {
        draw_rectangle(h.x - 3.5 * px, h.y - 3.5 * px, 7.0 * px, 7.0 * px, Color::new(0.1, 0.1, 0.12, 0.9));
        draw_rectangle_lines(h.x - 3.5 * px, h.y - 3.5 * px, 7.0 * px, 7.0 * px, 1.5 * px, c);
    }
}

/// Screen box around the part (for placing the popup beside it).
fn bounds(sim: &Sim, p: Part) -> Rect {
    if let Some(r) = rect(sim, p) {
        return r;
    }
    match p {
        Part::Spawner(k) => {
            let s = sim.reactor.spawners[k].pos;
            Rect::new(s.x - 8.0, s.y - 8.0, 16.0, 16.0)
        }
        Part::Wall(k) => {
            let w = &sim.walls.segs[k];
            Rect::new(w.a.x.min(w.b.x), w.a.y.min(w.b.y), (w.a.x - w.b.x).abs(), (w.a.y - w.b.y).abs())
        }
        Part::Detector(k) => match sim.reactor.detectors[k].shape {
            DetShape::Line(a, b) => Rect::new(a.x.min(b.x), a.y.min(b.y), (a.x - b.x).abs(), (a.y - b.y).abs()),
            DetShape::Box(r) => r,
        },
        _ => Rect::new(0.0, 0.0, 1.0, 1.0),
    }
}

pub const POPUP_W: f32 = 330.0;

/// The settings popup beside the part being edited (draw after the panel).
pub fn popup(ui: &mut Gui, sim: &mut Sim, g: &mut Game, ps: &mut PanelState) {
    let Some(p) = g.edit.part else {
        g.edit.popup = None;
        return;
    };
    if !exists(sim, p) {
        g.edit.close();
        return;
    }
    let b = bounds(sim, p);
    let left = crate::panel::area(g).right();
    let h = g.edit.height.max(80.0).min(screen_height() - 20.0);
    let mut x = b.right() + 16.0;
    if x + POPUP_W > screen_width() - 8.0 {
        x = b.x - 16.0 - POPUP_W;
    }
    let x = x.clamp(left + 8.0, (screen_width() - POPUP_W - 8.0).max(left + 8.0));
    let y = (b.y).clamp(8.0, (screen_height() - h - 8.0).max(8.0));
    let r = Rect::new(x, y, POPUP_W, h);
    draw_rectangle(r.x, r.y, r.w, r.h, col::PANEL);
    draw_rectangle_lines(r.x, r.y, r.w, r.h, 1.0, Color::new(1.0, 0.95, 0.5, 0.6));
    ui.layout(x + 10.0, y + 8.0, POPUP_W - 20.0);
    ui.label_col(&label(sim, p), col::ACCENT);
    let mut close = false;
    let mut delete = false;
    let key = format!("{p:?}");
    match p {
        Part::Spawner(k) => match crate::controls::spawner_body(ui, sim, ps, k) {
            Some(crate::controls::SpawnerAct::Remove) => delete = true,
            Some(crate::controls::SpawnerAct::Mirror) => {
                let meet = vec2((crate::panel::PANEL_W + sim.width) * 0.5, sim.height * 0.5);
                let m = sim.reactor.spawners[k].mirrored(meet);
                sim.reactor.spawners.push(m);
            }
            None => {}
        },
        Part::Field(k) => crate::controls::field_body(ui, &mut sim.reactor.fields[k], k),
        Part::Heater(k) => crate::controls::heater_body(ui, &mut sim.reactor.heaters[k], k),
        Part::Converter(k) => crate::controls::converter_body(ui, &mut sim.reactor.converters[k], k),
        Part::Drain(k) => {
            use sim_core::reactor::DrainFilter;
            let d = &mut sim.reactor.drains[k];
            let names: Vec<String> = DrainFilter::ALL.iter().map(|f| format!("{}##df{key}", f.name())).collect();
            let names: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
            let mut i = DrainFilter::ALL.iter().position(|&f| f == d.filter).unwrap_or(0);
            if ui.segmented(&names, &mut i, 2) {
                d.filter = DrainFilter::ALL[i];
            }
            ui.slider(&format!("Processing##dp{key}"), &mut d.per_second, 0.0, 5.0, Scale::Lin, 0.0, |v| if v <= 0.0 { "at once".into() } else { format!("{:.0}% per s", v * 100.0) });
            ui.note(&format!("Removed {} so far; {:.1}/s, mean {}/u.", d.removed, d.rate, sim_core::nuclear::format_energy(d.energy)));
        }
        Part::Pump(k) => {
            let pm = &mut sim.reactor.pumps[k];
            ui.slider(&format!("Speed##ps{key}"), &mut pm.speed, 0.0, 200.0, Scale::Lin, 40.0, |v| format!("{v:.0} px/s"));
            let dirs = [vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(-1.0, 0.0), vec2(0.0, -1.0)];
            let mut i = dirs.iter().position(|d| d.dot(pm.dir) > 0.9).unwrap_or(0);
            let names = [format!("→##pd{key}"), format!("↓##pd{key}"), format!("←##pd{key}"), format!("↑##pd{key}")];
            let names: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
            if ui.segmented(&names, &mut i, 4) {
                pm.dir = dirs[i];
            }
        }
        Part::Detector(k) => {
            let d = &mut sim.reactor.detectors[k];
            ui.note(&format!("Counts {} — {} so far. Spectra and settings on the Measure tab.", d.filter.describe(), d.count));
            if ui.button(&format!("Reset the count##dr{key}")) {
                d.reset(sim.nuclear.time);
            }
        }
        Part::Rod(_) => {
            let re = &mut sim.reactor;
            ui.slider(&format!("Bank insertion##ri{key}"), &mut re.target, 0.0, 1.0, Scale::Lin, 1.0, |v| format!("{:.0}% in", v * 100.0));
            ui.note("All rods move together (Controls tab: drive speed, SCRAM).");
        }
        Part::Wall(k) => {
            let mut spec = sim.walls.segs[k].spec();
            let before = spec;
            crate::panel::wall_options(ui, &mut spec, g.z, &key);
            let mut t = spec.half * 2.0;
            if ui.slider(&format!("Thickness##wt{key}"), &mut t, 1.0, 24.0, Scale::Lin, 4.0, |v| format!("{v:.0} px")) {
                spec.half = (t * 0.5).max(0.5);
            }
            if spec != before {
                apply_spec(sim, &[k], &spec);
            }
            let chain = connected(sim, k);
            if chain.len() > 1 && ui.button(&format!("Make all {} connected walls like this##wc{key}", chain.len())) {
                snapshot(sim, g);
                apply_spec(sim, &chain, &spec);
            }
        }
    }
    ui.space(4.0);
    match ui.buttons(&[&format!("Delete##del{key}"), &format!("Done##done{key}")]) {
        Some(0) => delete = true,
        Some(1) => close = true,
        _ => {}
    }
    let end = ui.alloc(0.0).y;
    g.edit.height = end - y + 8.0;
    g.edit.popup = Some(r);
    if delete {
        snapshot(sim, g);
        let re = &mut sim.reactor;
        match p {
            Part::Spawner(k) => drop(re.spawners.remove(k)),
            Part::Field(k) => drop(re.fields.remove(k)),
            Part::Detector(k) => drop(re.detectors.remove(k)),
            Part::Drain(k) => drop(re.drains.remove(k)),
            Part::Pump(k) => drop(re.pumps.remove(k)),
            Part::Rod(k) => drop(re.rods.remove(k)),
            Part::Heater(k) => drop(re.heaters.remove(k)),
            Part::Converter(k) => drop(re.converters.remove(k)),
            Part::Wall(k) => {
                sim.walls.segs.remove(k);
                sim.walls.touch();
            }
        }
        ps.spawner_open.clear();
        close = true;
    }
    if close {
        g.edit.close();
    }
}

/// Give walls `ks` the settings `spec` (they keep their ends and heat).
fn apply_spec(sim: &mut Sim, ks: &[usize], spec: &sim_core::walls::WallSpec) {
    for &k in ks {
        let w = sim.walls.segs[k];
        let mut n = sim_core::walls::Seg::new(w.a, w.b, spec, w.theta);
        n.theta = w.theta;
        sim.walls.segs[k] = n;
    }
    sim.walls.touch();
}

/// Walls joined end to end with wall `k` (a drawn shape).
fn connected(sim: &Sim, k: usize) -> Vec<usize> {
    let segs = &sim.walls.segs;
    let mut out = vec![k];
    let mut i = 0;
    while i < out.len() {
        let w = segs[out[i]];
        for (j, s) in segs.iter().enumerate() {
            if out.contains(&j) {
                continue;
            }
            let near = |p: Vec2| p.distance(s.a) < 1.5 || p.distance(s.b) < 1.5;
            if near(w.a) || near(w.b) {
                out.push(j);
            }
        }
        i += 1;
        if out.len() > 2000 {
            break;
        }
    }
    out
}
