//! Ground / tower radar display.

use cwp::airport::NodeKind;
use cwp::geo::{KT, NM, P};
use cwp::sim::{Aircraft, Kind, Phase, Sim};
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2, pos2, vec2};

pub const BG: Color32 = Color32::from_rgb(24, 30, 34);
const TWY: Color32 = Color32::from_rgb(58, 64, 70);
const TWY_LINE: Color32 = Color32::from_rgb(150, 135, 60);
const RWY: Color32 = Color32::from_rgb(80, 82, 88);
const STAND: Color32 = Color32::from_rgb(110, 116, 124);
const HOLD: Color32 = Color32::from_rgb(230, 60, 60);
pub const DEP: Color32 = Color32::from_rgb(120, 190, 255);
pub const ARR: Color32 = Color32::from_rgb(255, 205, 110);
const LABEL_BG: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 150);

pub struct RadarView {
    pub center: P,
    /// Pixels per metre.
    pub scale: f32,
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
        Self { center: P::default(), scale: 0.3, fit_request: Some(Preset::Ground) }
    }
}

impl RadarView {
    fn to_screen(&self, rect: Rect, p: P) -> Pos2 {
        pos2(rect.center().x + (p.x - self.center.x) * self.scale, rect.center().y - (p.y - self.center.y) * self.scale)
    }

    fn to_world(&self, rect: Rect, s: Pos2) -> P {
        P::new(
            self.center.x + (s.x - rect.center().x) / self.scale,
            self.center.y - (s.y - rect.center().y) / self.scale,
        )
    }

    fn fit(&mut self, rect: Rect, lo: P, hi: P) {
        self.center = P::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0);
        let w = (hi.x - lo.x).max(1.0);
        let h = (hi.y - lo.y).max(1.0);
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
pub fn show(ui: &mut egui::Ui, sim: &Sim, view: &mut RadarView, selected: &mut Option<u32>) -> Option<String> {
    let rect = ui.max_rect();
    let response = ui.allocate_rect(rect, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let ap = &sim.airport;

    if let Some(p) = view.fit_request.take() {
        let (lo, hi) = ap.bounds();
        let pad = P::new(150.0, 150.0);
        match p {
            Preset::Ground => view.fit(rect, lo - pad, hi + pad),
            Preset::Tower => view.fit(rect, lo - P::new(2500.0, 2500.0), hi + P::new(2500.0, 2500.0)),
            Preset::Approach => view.fit(rect, P::new(-12.0 * NM, -6.0 * NM), P::new(12.0 * NM, 6.0 * NM)),
        }
    }

    // Pan and zoom.
    if response.dragged() {
        let d = response.drag_delta();
        view.center += P::new(-d.x / view.scale, d.y / view.scale);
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
            if !named_hp {
                sign(&painter, s(mid), &e.taxiway);
            }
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
                        let side = if perp.x >= 0.0 { Align2::LEFT_CENTER } else { Align2::RIGHT_CENTER };
                        painter.text(
                            s(n.pos + perp * half) + vec2(if perp.x >= 0.0 { 4.0 } else { -4.0 }, 0.0),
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

    // Aircraft.
    // Moving and selected traffic gets first pick of label positions; parked traffic last.
    let mut order: Vec<&Aircraft> = sim.aircraft.iter().collect();
    order.sort_by_key(|a| (*selected != Some(a.id), parked(a)));
    let mut hit: Vec<(u32, Rect)> = Vec::new();
    let mut placed: Vec<Rect> = Vec::new();
    for a in order {
        let r = draw_aircraft(&painter, view, rect, a, *selected == Some(a.id), sim.time, &mut placed);
        hit.push((a.id, r));
    }

    // Alerts.
    let mut y = rect.top() + 8.0;
    let blink = (sim.time * 2.0) as i64 % 2 == 0;
    for a in &sim.alerts {
        let col = if blink { Color32::from_rgb(255, 70, 70) } else { Color32::from_rgb(200, 40, 40) };
        let r = label(&painter, pos2(rect.left() + 10.0, y), a.clone(), col, 15.0);
        y = r.bottom() + 6.0;
    }

    // Scale bar.
    let bar_m = [50.0, 100.0, 250.0, 500.0, 1000.0, 2000.0, 5000.0, NM, 5.0 * NM, 10.0 * NM]
        .into_iter()
        .find(|m| m * view.scale > 80.0)
        .unwrap_or(10.0 * NM);
    let o = pos2(rect.left() + 14.0, rect.bottom() - 16.0);
    painter.line_segment([o, o + vec2(bar_m * view.scale, 0.0)], Stroke::new(2.0, Color32::GRAY));
    let txt = if bar_m >= NM { format!("{:.0} NM", bar_m / NM) } else { format!("{bar_m:.0} m") };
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
) -> Rect {
    let base = match a.kind {
        Kind::Departure => DEP,
        Kind::Arrival => ARR,
    };
    let color = if sel { Color32::WHITE } else { base };
    let c = view.to_screen(rect, a.pos);
    let h = a.heading.to_radians();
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

    let target_rect = if a.on_ground() {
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

    let flag = if a.request.is_some() && (time * 2.0) as i64 % 2 == 0 { " !" } else { "" };
    let text = if parked(a) && !sel {
        if view.scale < 0.12 {
            return target_rect;
        }
        format!("{}{flag}", a.callsign)
    } else if a.on_ground() {
        format!("{}{flag}\n{} {}", a.callsign, a.actype, a.phase.label())
    } else {
        let alt = (a.alt / 100.0).round() as i32;
        format!("{}{flag}\nA{alt:03} {:03} {}", a.callsign, (a.gs / KT).round() as i32, a.phase.label())
    };
    let galley = painter.layout_no_wrap(text.clone(), FontId::monospace(12.0), color);
    let size = galley.size();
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
    let lr = label(painter, lpos, text, color, 12.0);
    if sel {
        painter.rect_stroke(lr.expand(3.0), 2.0, Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Middle);
    }
    target_rect.union(lr)
}
