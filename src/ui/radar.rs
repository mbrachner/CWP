//! Ground / tower radar display.

use cwp::airport::NodeKind;
use cwp::geo::{KT, NM, P};
use cwp::sim::{Aircraft, Alert, Kind, Phase, Sim, Stage};
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2, pos2, vec2};
use std::collections::HashSet;

pub const BG: Color32 = Color32::from_rgb(24, 30, 34);
const TWY: Color32 = Color32::from_rgb(58, 64, 70);
const TWY_LINE: Color32 = Color32::from_rgb(150, 135, 60);
const RWY: Color32 = Color32::from_rgb(80, 82, 88);
const STAND: Color32 = Color32::from_rgb(110, 116, 124);
const HOLD: Color32 = Color32::from_rgb(230, 60, 60);
pub const DEP: Color32 = Color32::from_rgb(120, 190, 255);
pub const ARR: Color32 = Color32::from_rgb(255, 205, 110);
/// Traffic without a flight plan.
pub const UNKNOWN: Color32 = Color32::from_gray(170);
const LABEL_BG: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 150);

pub struct RadarView {
    pub center: P,
    /// Pixels per metre.
    pub scale: f32,
    /// Heading shown at the top of the screen, degrees (0 = north up). None: the airport's default.
    pub up: Option<f32>,
    pub fit_request: Option<Preset>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Ground,
    Tower,
    Approach,
}

impl Default for RadarView {
    fn default() -> Self {
        Self { center: P::default(), scale: 0.3, up: None, fit_request: Some(Preset::Ground) }
    }
}

impl RadarView {
    pub fn up(&self) -> f32 {
        self.up.unwrap_or(0.0)
    }

    /// Rotate the map by `deg` (positive: clockwise), keeping the centre.
    pub fn rotate(&mut self, deg: f32) {
        self.up = Some(cwp::geo::norm_deg(self.up() - deg));
    }

    /// World unit vectors pointing to the right of and up the screen.
    fn axes(&self) -> (P, P) {
        let up = self.up();
        (P::from_heading(up + 90.0), P::from_heading(up))
    }

    fn to_screen(&self, rect: Rect, p: P) -> Pos2 {
        let (right, up) = self.axes();
        let d = p - self.center;
        pos2(rect.center().x + d.dot(right) * self.scale, rect.center().y - d.dot(up) * self.scale)
    }

    fn to_world(&self, rect: Rect, s: Pos2) -> P {
        let (right, up) = self.axes();
        self.center + right * ((s.x - rect.center().x) / self.scale) + up * (-(s.y - rect.center().y) / self.scale)
    }

    /// Show all `points` plus `pad` metres on each side, as the screen is turned.
    fn fit(&mut self, rect: Rect, points: impl Iterator<Item = P>, pad: f32) {
        let (right, up) = self.axes();
        let (mut x0, mut x1, mut y0, mut y1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for p in points {
            let (x, y) = (p.dot(right), p.dot(up));
            (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
        }
        if x0 > x1 {
            return;
        }
        self.center = right * ((x0 + x1) / 2.0) + up * ((y0 + y1) / 2.0);
        let w = (x1 - x0 + 2.0 * pad).max(1.0);
        let h = (y1 - y0 + 2.0 * pad).max(1.0);
        self.scale = (rect.width() / w).min(rect.height() / h) * 0.9;
    }
}

fn label(painter: &egui::Painter, pos: Pos2, text: String, color: Color32, size: f32) -> Rect {
    let galley = painter.layout_no_wrap(text, FontId::monospace(size), color);
    let r = Rect::from_min_size(pos, galley.size());
    painter.rect_filled(r.expand(2.0), 2.0, LABEL_BG);
    painter.galley(pos, galley, color);
    r
}

fn sign(painter: &egui::Painter, pos: Pos2, text: &str) {
    let galley = painter.layout_no_wrap(text.to_string(), FontId::monospace(11.0), Color32::BLACK);
    let r = Rect::from_center_size(pos, galley.size() + vec2(6.0, 2.0));
    painter.rect_filled(r, 1.0, Color32::from_rgb(235, 200, 40));
    painter.galley(r.min + vec2(3.0, 1.0), galley, Color32::BLACK);
}

/// Draw the radar and handle mouse interaction. Returns a command chosen from the context menu.
pub fn show(
    ui: &mut egui::Ui,
    sim: &Sim,
    view: &mut RadarView,
    selected: &mut Option<u32>,
    silenced: &mut HashSet<String>,
) -> Option<String> {
    let rect = ui.max_rect();
    let response = ui.allocate_rect(rect, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let ap = &sim.airport;

    if view.up.is_none() {
        view.up = Some(ap.radar_up);
    }
    if let Some(p) = view.fit_request.take() {
        let pts = || ap.nodes.iter().map(|n| n.pos).chain(ap.runways.iter().flat_map(|r| r.ends));
        match p {
            Preset::Ground => view.fit(rect, pts(), 150.0),
            Preset::Tower => view.fit(rect, pts(), 2500.0),
            Preset::Approach => view.fit(rect, [P::default()].into_iter(), 9.0 * NM),
        }
    }

    // Pan and zoom.
    if response.dragged() {
        let d = response.drag_delta();
        let (right, up) = view.axes();
        view.center += up * (d.y / view.scale) - right * (d.x / view.scale);
    }
    if response.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0
            && let Some(mouse) = response.hover_pos()
        {
            let before = view.to_world(rect, mouse);
            view.scale = (view.scale * (scroll * 0.002).exp()).clamp(0.005, 8.0);
            let after = view.to_world(rect, mouse);
            view.center += before - after;
        }
    }

    painter.rect_filled(rect, 0.0, BG);
    let s = |p: P| view.to_screen(rect, p);
    let px = |m: f32| (m * view.scale).max(1.0);

    // Extended centreline of the arrival runway.
    if let Some(end) = ap.runway_end(&sim.arr_runway) {
        let far = end.threshold - end.dir * (12.0 * NM);
        painter.extend(Shape::dashed_line(
            &[s(end.threshold), s(far)],
            Stroke::new(1.0, Color32::from_rgb(70, 90, 100)),
            8.0,
            8.0,
        ));
        let perp = P::new(-end.dir.y, end.dir.x);
        for nm in 1..=12 {
            let c = end.threshold - end.dir * (nm as f32 * NM);
            let half = if nm % 5 == 0 { 9.0 } else { 4.0 } / view.scale;
            painter.line_segment(
                [s(c - perp * half), s(c + perp * half)],
                Stroke::new(1.0, Color32::from_rgb(70, 90, 100)),
            );
        }
    }

    // Taxiways.
    for e in &ap.edges {
        let (a, b) = (&ap.nodes[e.a], &ap.nodes[e.b]);
        if a.kind == NodeKind::Runway && b.kind == NodeKind::Runway {
            continue;
        }
        let width = if e.taxiway.is_empty() { 12.0 } else { 23.0 };
        painter.line_segment([s(a.pos), s(b.pos)], Stroke::new(px(width).max(2.0), TWY));
    }
    for n in &ap.nodes {
        if n.kind != NodeKind::Stand {
            painter.circle_filled(s(n.pos), px(11.5).max(1.0), TWY);
        }
    }

    // Runways.
    for r in &ap.runways {
        let d = (r.ends[1] - r.ends[0]).norm();
        let perp = P::new(-d.y, d.x) * (r.width / 2.0);
        let pts = vec![s(r.ends[0] + perp), s(r.ends[1] + perp), s(r.ends[1] - perp), s(r.ends[0] - perp)];
        painter.add(Shape::convex_polygon(pts, RWY, Stroke::new(1.0, Color32::from_rgb(140, 140, 150))));
        painter.extend(Shape::dashed_line(
            &[s(r.ends[0] + d * 60.0), s(r.ends[1] - d * 60.0)],
            Stroke::new(1.0, Color32::from_rgb(220, 220, 220)),
            px(30.0).max(3.0),
            px(20.0).max(3.0),
        ));
        for k in 0..2 {
            let inward = if k == 0 { d } else { -d };
            let pos = s(r.ends[k] - inward * 30.0);
            let name = &r.names[k];
            let (text, color) = match (*name == sim.dep_runway, *name == sim.arr_runway) {
                (true, true) => (name.clone(), Color32::from_rgb(120, 255, 140)),
                (true, false) => (format!("{name} DEP"), DEP),
                (false, true) => (format!("{name} ARR"), ARR),
                _ => (name.clone(), Color32::WHITE),
            };
            painter.text(pos, Align2::CENTER_CENTER, text, FontId::monospace(14.0), color);
        }
    }

    // Taxiway centrelines and signs.
    if view.scale > 0.15 {
        for e in &ap.edges {
            let (a, b) = (&ap.nodes[e.a], &ap.nodes[e.b]);
            if a.kind == NodeKind::Runway && b.kind == NodeKind::Runway {
                continue;
            }
            painter.line_segment([s(a.pos), s(b.pos)], Stroke::new(1.0, TWY_LINE));
        }
        let mut done: Vec<&str> = Vec::new();
        for e in &ap.edges {
            if e.taxiway.is_empty() || e.taxiway == "RWY" || done.contains(&e.taxiway.as_str()) {
                continue;
            }
            let longest =
                ap.edges.iter().filter(|o| o.taxiway == e.taxiway).max_by(|x, y| x.len.total_cmp(&y.len)).unwrap_or(e);
            done.push(&e.taxiway);
            let mid = (ap.nodes[longest.a].pos + ap.nodes[longest.b].pos) * 0.5;
            let named_hp = ap.nodes.iter().any(|n| n.kind == NodeKind::Holding && n.name == e.taxiway);
            // Taxiways with signs from the layout (the AIP chart) are drawn below.
            let charted = ap.signs.iter().any(|(t, _)| *t == e.taxiway);
            if !named_hp && !charted {
                sign(&painter, s(mid), &e.taxiway);
            }
        }
        for (text, p) in &ap.signs {
            sign(&painter, s(*p), text);
        }
    }

    // Holding points and stands.
    for (i, n) in ap.nodes.iter().enumerate() {
        match n.kind {
            NodeKind::Holding => {
                if let Some(d) = ap.holding_dir(i) {
                    let half = 18.0_f32.max(7.0 / view.scale);
                    let perp = P::new(-d.y, d.x);
                    painter.line_segment(
                        [s(n.pos - perp * half), s(n.pos + perp * half)],
                        Stroke::new(px(4.0).max(2.5), HOLD),
                    );
                    if view.scale > 0.12 {
                        let end = s(n.pos + perp * half);
                        let rightward = end.x >= s(n.pos).x;
                        let side = if rightward { Align2::LEFT_CENTER } else { Align2::RIGHT_CENTER };
                        painter.text(
                            end + vec2(if rightward { 4.0 } else { -4.0 }, 0.0),
                            side,
                            &n.name,
                            FontId::monospace(11.0),
                            Color32::from_rgb(255, 140, 140),
                        );
                    }
                }
            }
            NodeKind::Stand => {
                painter.circle_stroke(s(n.pos), px(18.0).max(3.0), Stroke::new(1.0, STAND));
                if view.scale > 0.3 {
                    let nose = P::from_heading(ap.stand_heading(i));
                    painter.text(
                        s(n.pos + nose * 30.0_f32.max(14.0 / view.scale)),
                        Align2::CENTER_CENTER,
                        &n.name,
                        FontId::monospace(11.0),
                        STAND,
                    );
                }
            }
            _ => {}
        }
    }

    // Selected aircraft's taxi route.
    if let Some(a) = selected.and_then(|id| sim.get(id))
        && !a.route.is_empty()
    {
        let mut pts = vec![s(a.pos)];
        pts.extend(a.route.iter().map(|&n| s(ap.nodes[n].pos)));
        painter.extend(Shape::dashed_line(&pts, Stroke::new(2.0, Color32::from_rgb(80, 230, 230)), 6.0, 4.0));
    }

    // An ALARM that is still sounding (not silenced, sim running) blinks its identification.
    let chiming = |al: &Alert| al.stage == Stage::Alarm && !sim.paused && !silenced.contains(&al.key());
    let now = ui.input(|i| i.time);
    let blink_off = (now * 2.0) as i64 % 2 == 1;
    if sim.alerts.iter().any(chiming) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }

    // Aircraft.
    // Moving and selected traffic gets first pick of label positions; parked traffic last.
    let mut order: Vec<&Aircraft> = sim.aircraft.iter().collect();
    order.sort_by_key(|a| (*selected != Some(a.id), parked(a)));
    let mut hit: Vec<(u32, Rect)> = Vec::new();
    let mut placed: Vec<Rect> = Vec::new();
    for a in order {
        let r = draw_aircraft(
            &painter,
            view,
            rect,
            a,
            *selected == Some(a.id),
            sim.time,
            &mut placed,
            sim.alert_for(a.id),
            sim.alert_for(a.id).is_some_and(|al| chiming(al) && blink_off),
        );
        // Unknown traffic has nothing to select: no flight plan, no instructions.
        if !a.unknown {
            hit.push((a.id, r));
        }
    }

    // Notices (late hand-offs, ...).
    let mut y = rect.top() + 8.0;
    let blink = (sim.time * 2.0) as i64 % 2 == 0;
    for n in &sim.notices {
        let col = if blink { Color32::from_rgb(255, 70, 70) } else { Color32::from_rgb(200, 40, 40) };
        let r = label(&painter, pos2(rect.left() + 10.0, y), n.clone(), col, 15.0);
        y = r.bottom() + 6.0;
    }

    // Alert window (as in the EUROCONTROL SMAS specification, figure 12): one row per alert
    // with location, identification on the alert colour, alert text and the audible-warning
    // button (ALARM only) that silences it.
    let speakers = alert_window(&painter, rect, &sim.alerts, silenced, |al| chiming(al) && blink_off);
    if response.clicked()
        && let Some(pos) = response.interact_pointer_pos()
        && let Some((key, _)) = speakers.iter().find(|(_, r)| r.contains(pos))
    {
        if !silenced.remove(key) {
            silenced.insert(key.clone());
        }
        return None;
    }

    // Scale bar.
    let bar_m = [50.0, 100.0, 250.0, 500.0, 1000.0, 2000.0, 5000.0, NM, 5.0 * NM, 10.0 * NM]
        .into_iter()
        .find(|m| m * view.scale > 80.0)
        .unwrap_or(10.0 * NM);
    let o = pos2(rect.left() + 14.0, rect.bottom() - 16.0);
    painter.line_segment([o, o + vec2(bar_m * view.scale, 0.0)], Stroke::new(2.0, Color32::GRAY));
    let txt = if bar_m >= NM { format!("{:.0} NM", bar_m / NM) } else { format!("{bar_m:.0} m") };
    north_arrow(&painter, rect.left_bottom() + vec2(30.0, -60.0), view.up());
    painter.text(o + vec2(0.0, -4.0), Align2::LEFT_BOTTOM, txt, FontId::monospace(11.0), Color32::GRAY);
    if !ap.attribution.is_empty() {
        painter.text(
            rect.right_bottom() + vec2(-10.0, -8.0),
            Align2::RIGHT_BOTTOM,
            &ap.attribution,
            FontId::proportional(11.0),
            Color32::from_gray(120),
        );
    }

    // Selection.
    let pick = |pos: Pos2| -> Option<u32> {
        hit.iter()
            .filter(|(_, r)| r.expand(6.0).contains(pos))
            .min_by(|x, y| x.1.center().distance(pos).total_cmp(&y.1.center().distance(pos)))
            .map(|(id, _)| *id)
    };
    if response.clicked() {
        *selected = response.interact_pointer_pos().and_then(pick);
    }
    if response.secondary_clicked()
        && let Some(id) = response.interact_pointer_pos().and_then(pick)
    {
        *selected = Some(id);
    }

    let mut out = None;
    if let Some(a) = selected.and_then(|id| sim.get(id)) {
        response.context_menu(|ui| {
            ui.label(egui::RichText::new(&a.callsign).strong().monospace());
            ui.separator();
            for act in sim.actions(a) {
                if ui.button(act.label()).clicked() {
                    out = Some(format!("{} {}", a.callsign, act.command()));
                    ui.close();
                }
            }
            if sim.actions(a).is_empty() {
                ui.label("No instructions available");
            }
        });
    }
    out
}

/// Side view of a sleigh pulled by two reindeer, centred on `c`, facing right on screen if
/// `right`, else left. `k` is pixels per drawing unit (the picture is 48 units long).
fn draw_sleigh(painter: &egui::Painter, c: Pos2, right: bool, k: f32, color: Color32) -> Rect {
    let red = Color32::from_rgb(230, 40, 40);
    let dir = if right { 1.0 } else { -1.0 };
    // Drawing units: u forward, v up; the picture spans u -24..24, v 0..21.
    let p = |u: f32, v: f32| c + vec2(u * dir * k, -(v - 10.0) * k);
    let line = |pts: &[(f32, f32)], w: f32| {
        let pts: Vec<Pos2> = pts.iter().map(|&(u, v)| p(u, v)).collect();
        painter.add(Shape::line(pts, Stroke::new(w, color)));
    };
    // Sleigh: runner curling up at the front, body, backrest, Santa with his hat.
    line(&[(-25.0, 1.0), (-23.0, 0.0), (-7.0, 0.0), (-5.0, 2.0), (-6.0, 4.0)], 1.5 * k.min(1.5));
    line(&[(-20.0, 0.0), (-20.0, 3.0)], 1.0);
    line(&[(-11.0, 0.0), (-11.0, 3.0)], 1.0);
    painter.add(Shape::convex_polygon(
        vec![p(-23.0, 3.0), p(-8.0, 3.0), p(-7.0, 8.0), p(-17.0, 8.0), p(-21.0, 12.0), p(-24.0, 12.0)],
        color,
        Stroke::NONE,
    ));
    painter.circle_filled(p(-14.0, 11.0), 2.6 * k, red);
    painter.add(Shape::convex_polygon(vec![p(-16.5, 13.0), p(-11.5, 13.0), p(-15.0, 17.0)], red, Stroke::NONE));
    painter.circle_filled(p(-15.0, 17.0), 0.8 * k, Color32::WHITE);
    // Reins from the sleigh to the lead reindeer.
    line(&[(-12.0, 10.0), (4.0, 12.0), (18.0, 13.0)], 1.0);
    // Two reindeer: body, legs at full gallop, neck, head, antlers; the lead one has a red nose.
    for (u0, lead) in [(-3.0, false), (11.0, true)] {
        painter.add(Shape::convex_polygon(
            vec![p(u0, 7.0), p(u0 + 8.0, 7.0), p(u0 + 9.0, 9.0), p(u0 + 8.0, 11.0), p(u0, 11.0), p(u0 - 1.0, 9.0)],
            color,
            Stroke::NONE,
        ));
        for (a, b) in [(0.5, -2.0), (2.0, 0.5), (6.5, 9.0), (8.0, 11.0)] {
            line(&[(u0 + a, 7.5), (u0 + b, 1.0)], 1.2);
        }
        line(&[(u0 + 8.0, 10.0), (u0 + 10.0, 14.0)], 2.0 * k.min(1.5));
        painter.circle_filled(p(u0 + 11.0, 14.5), 1.6 * k, color);
        line(&[(u0 + 10.0, 15.5), (u0 + 8.5, 20.0), (u0 + 7.0, 21.0)], 1.0);
        line(&[(u0 + 9.2, 18.0), (u0 + 10.5, 19.5)], 1.0);
        line(&[(u0 + 11.0, 15.5), (u0 + 11.5, 20.0), (u0 + 13.0, 21.0)], 1.0);
        if lead {
            painter.circle_filled(p(u0 + 12.8, 14.3), 0.9 * k.max(1.2), red);
        }
    }
    Rect::from_two_pos(p(-25.0, 0.0), p(24.0, 21.0))
}

fn parked(a: &Aircraft) -> bool {
    matches!(a.phase, Phase::AtStand | Phase::Cleared | Phase::Parked)
}

#[allow(clippy::too_many_arguments)]
fn draw_aircraft(
    painter: &egui::Painter,
    view: &RadarView,
    rect: Rect,
    a: &Aircraft,
    sel: bool,
    time: f64,
    placed: &mut Vec<Rect>,
    alert: Option<&Alert>,
    // The blinking identification of a sounding ALARM, in its dark half: no box.
    ident_dark: bool,
) -> Rect {
    let base = match a.kind {
        _ if a.unknown => UNKNOWN,
        Kind::Departure => DEP,
        Kind::Arrival => ARR,
    };
    let color = if sel { Color32::WHITE } else { base };
    let c = view.to_screen(rect, a.pos);
    let h = (a.heading - view.up()).to_radians();
    let fwd = vec2(h.sin(), -h.cos());
    let right = vec2(h.cos(), h.sin());

    for (k, p) in a.trail.iter().enumerate() {
        let alpha = 40 + 30 * k as u8;
        painter.circle_filled(
            view.to_screen(rect, *p),
            1.8,
            Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha),
        );
    }

    let target_rect = if a.actype == "SLEI" {
        if !a.on_ground() {
            let ahead = view.to_screen(rect, a.pos + P::from_heading(a.heading) * (a.gs * 30.0));
            painter.line_segment([c, ahead], Stroke::new(1.0, color));
        }
        // Life size the team is about 25 m long; never smaller than a readable icon.
        let k = (25.0 * view.scale / 48.0).max(1.2);
        draw_sleigh(painter, c, fwd.x >= 0.0, k, color)
    } else if a.on_ground() {
        let span_px = (40.0 * view.scale).max(16.0);
        let k = span_px / 40.0;
        let tf = |x: f32, y: f32| c + right * (x * k) + fwd * (y * k);
        let fill = if a.blocked { Color32::from_rgb(255, 120, 60) } else { color };
        let shapes = [
            vec![tf(0.0, 22.0), tf(2.4, 16.0), tf(2.4, -18.0), tf(-2.4, -18.0), tf(-2.4, 16.0)],
            vec![tf(-20.0, -4.0), tf(-2.0, 6.0), tf(2.0, 6.0), tf(20.0, -4.0)],
            vec![tf(-7.0, -19.0), tf(-1.5, -13.0), tf(1.5, -13.0), tf(7.0, -19.0)],
        ];
        for pts in shapes {
            painter.add(Shape::convex_polygon(pts, fill, Stroke::NONE));
        }
        Rect::from_center_size(c, Vec2::splat(span_px))
    } else {
        // Speed vector: position in 30 seconds.
        let ahead = view.to_screen(rect, a.pos + P::from_heading(a.heading) * (a.gs * 30.0));
        painter.line_segment([c, ahead], Stroke::new(1.0, color));
        let r = Rect::from_center_size(c, Vec2::splat(9.0));
        painter.rect_stroke(r, 0.0, Stroke::new(1.5, color), egui::StrokeKind::Middle);
        r
    };

    if let Some(al) = alert {
        // The target is ringed in the alert colour.
        let r = target_rect.width().max(target_rect.height()) / 2.0 + 5.0;
        painter.circle_stroke(c, r, Stroke::new(2.0, stage_color(al.stage)));
    }
    let flag = if a.request.is_some() && (time * 2.0) as i64 % 2 == 0 { " !" } else { "" };
    // Lines under the identification; parked traffic only shows its identification.
    let rest = if a.unknown {
        // Non-cooperative: no flight plan, nothing to show but the alert.
        String::new()
    } else if parked(a) && !sel {
        if view.scale < 0.12 && alert.is_none() {
            return target_rect;
        }
        String::new()
    } else if a.on_ground() {
        format!("{} {}", a.actype, a.phase.label())
    } else {
        let alt = (a.alt / 100.0).round() as i32;
        format!("A{alt:03} {:03} {}", (a.gs / KT).round() as i32, a.phase.label())
    };
    let ident = format!("{}{flag}", a.shown_name());
    let font = FontId::monospace(12.0);
    // SMAS style (EUROCONTROL SMAS specification, figure 12): the alert text above the label,
    // the identification on a box in the alert colour (red ALARM, yellow INFORMATION).
    let head = alert.map(|al| painter.layout_no_wrap(al.text.clone(), font.clone(), stage_color(al.stage)));
    let ident_color = match alert.map(|al| al.stage) {
        Some(st) if ident_dark => stage_color(st),
        Some(Stage::Alarm) => Color32::WHITE,
        Some(Stage::Information) => Color32::BLACK,
        None => color,
    };
    let g_ident = painter.layout_no_wrap(ident, font.clone(), ident_color);
    let g_rest = (!rest.is_empty()).then(|| painter.layout_no_wrap(rest, font, color));
    let rows: Vec<Vec2> =
        [head.as_ref(), Some(&g_ident), g_rest.as_ref()].into_iter().flatten().map(|g| g.size()).collect();
    let size = vec2(rows.iter().map(|r| r.x).fold(0.0, f32::max), rows.iter().map(|r| r.y + 2.0).sum::<f32>());
    let gap = target_rect.width() / 2.0 + 6.0;
    let candidates = [
        c + vec2(gap, -size.y - 6.0),
        c + vec2(gap, 6.0),
        c + vec2(-gap - size.x, -size.y - 6.0),
        c + vec2(-gap - size.x, 6.0),
        c + vec2(gap, -size.y - 40.0),
        c + vec2(gap, 40.0),
    ];
    let lpos = candidates
        .iter()
        .copied()
        .find(|p| {
            let r = Rect::from_min_size(*p, size).expand(3.0);
            !placed.iter().any(|o| o.intersects(r))
        })
        .unwrap_or(candidates[0]);
    let lrect = Rect::from_min_size(lpos, size);
    placed.push(lrect.expand(2.0));
    placed.push(target_rect);
    let anchor = pos2(lrect.center().x.clamp(lrect.left(), lrect.right()), lrect.center().y);
    let anchor = if anchor.x > c.x { pos2(lrect.left() - 2.0, anchor.y) } else { pos2(lrect.right() + 2.0, anchor.y) };
    painter.line_segment([c, anchor], Stroke::new(1.0, Color32::from_gray(110)));
    painter.rect_filled(lrect.expand(2.0), 2.0, LABEL_BG);
    let mut y = lpos.y;
    if let Some(g) = head {
        let h = g.size().y;
        painter.galley(pos2(lpos.x, y), g, Color32::WHITE);
        y += h + 2.0;
    }
    let ir = Rect::from_min_size(pos2(lpos.x, y), g_ident.size());
    if let Some(al) = alert
        && !ident_dark
    {
        painter.rect_filled(ir.expand2(vec2(2.0, 0.0)), 0.0, stage_color(al.stage));
    }
    painter.galley(ir.min, g_ident, Color32::WHITE);
    y = ir.bottom() + 2.0;
    if let Some(g) = g_rest {
        painter.galley(pos2(lpos.x, y), g, Color32::WHITE);
    }
    if sel {
        painter.rect_stroke(lrect.expand(3.0), 2.0, Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Middle);
    }
    target_rect.union(lrect)
}

/// Draw the alert window at the top centre of the radar. Returns the audible-warning buttons
/// (alert key, rect).
fn alert_window(
    painter: &egui::Painter,
    rect: Rect,
    alerts: &[Alert],
    silenced: &HashSet<String>,
    // Whether an alert's identification is in the dark half of its blink.
    dark: impl Fn(&Alert) -> bool,
) -> Vec<(String, Rect)> {
    let font = FontId::monospace(12.0);
    let (w, row) = (430.0, 18.0);
    let top = pos2(rect.center().x - w / 2.0, rect.top() + 6.0);
    let head = Rect::from_min_size(top, vec2(w, row));
    painter.rect_filled(head, 0.0, Color32::from_rgb(100, 130, 160));
    painter.text(head.center(), Align2::CENTER_CENTER, "ALERT WINDOW", font.clone(), Color32::BLACK);
    let body = Rect::from_min_size(head.left_bottom(), vec2(w, row * alerts.len().max(1) as f32));
    painter.rect_filled(body, 0.0, Color32::from_rgb(70, 74, 80));
    painter.rect_stroke(head.union(body), 0.0, Stroke::new(1.0, Color32::from_gray(30)), egui::StrokeKind::Outside);
    let mut buttons = Vec::new();
    for (i, al) in alerts.iter().enumerate() {
        let y = body.top() + row * i as f32;
        let mid = y + row / 2.0;
        let col = stage_color(al.stage);
        painter.text(
            pos2(body.left() + 6.0, mid),
            Align2::LEFT_CENTER,
            &al.location,
            font.clone(),
            Color32::from_gray(225),
        );
        let mut x = body.left() + 96.0;
        for name in &al.names {
            let g = painter.layout_no_wrap(name.clone(), font.clone(), Color32::WHITE);
            let r = Rect::from_min_size(pos2(x, y + 2.0), vec2(g.size().x + 8.0, row - 4.0));
            let dark = dark(al);
            if !dark {
                painter.rect_filled(r, 0.0, col);
            }
            let fg = match al.stage {
                _ if dark => col,
                Stage::Alarm => Color32::WHITE,
                Stage::Information => Color32::BLACK,
            };
            painter.text(r.center(), Align2::CENTER_CENTER, name, font.clone(), fg);
            x = r.right() + 4.0;
        }
        painter.text(
            pos2(body.left() + 270.0, mid),
            Align2::CENTER_CENTER,
            &al.text,
            font.clone(),
            Color32::from_gray(235),
        );
        if al.stage == Stage::Alarm {
            let key = al.key();
            let off = silenced.contains(&key);
            let r = Rect::from_center_size(pos2(body.right() - 16.0, mid), vec2(22.0, row - 4.0));
            painter.rect_filled(r, 2.0, if off { Color32::from_gray(110) } else { col });
            painter.text(
                r.center(),
                Align2::CENTER_CENTER,
                if off { "🔇" } else { "🔊" },
                FontId::proportional(12.0),
                Color32::WHITE,
            );
            buttons.push((key, r));
        }
    }
    if alerts.is_empty() {
        painter.text(body.center(), Align2::CENTER_CENTER, "no alerts", font, Color32::from_gray(150));
    }
    buttons
}

/// Alert colours of the SMAS specification: red ALARM, yellow INFORMATION.
pub fn stage_color(stage: Stage) -> Color32 {
    match stage {
        Stage::Alarm => Color32::from_rgb(230, 30, 30),
        Stage::Information => Color32::from_rgb(250, 220, 0),
    }
}

/// Small compass needle showing where north is on the turned map.
fn north_arrow(painter: &egui::Painter, c: Pos2, up: f32) {
    let a = (-up).to_radians();
    let dir = vec2(a.sin(), -a.cos());
    let side = vec2(-dir.y, dir.x);
    let col = Color32::from_gray(170);
    painter.add(Shape::convex_polygon(
        vec![c + dir * 16.0, c + side * 5.0 - dir * 6.0, c - side * 5.0 - dir * 6.0],
        col,
        Stroke::NONE,
    ));
    painter.line_segment([c - dir * 12.0, c], Stroke::new(1.5, col));
    painter.text(c + dir * 26.0, Align2::CENTER_CENTER, "N", FontId::monospace(12.0), col);
}
