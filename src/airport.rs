//! Airport layout: runways and the taxi graph, loaded from JSON.

use crate::geo::P;
use serde::Deserialize;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

pub type NodeId = usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    /// Ordinary taxiway point.
    Taxiway,
    /// Runway holding point (stop bar).
    Holding,
    /// Point on a runway centreline.
    Runway,
    /// Parking stand.
    Stand,
}

#[derive(Deserialize)]
struct NodeDef {
    id: String,
    x: f32,
    y: f32,
    kind: NodeKind,
    #[serde(default)]
    name: String,
    /// Holding points: id of the runway node they protect (else the nearest one reachable).
    #[serde(default)]
    runway_node: Option<String>,
    /// Stands: id of the taxi node where the lead-in line starts (pushback ends there).
    #[serde(default)]
    entry: Option<String>,
    /// Stands: largest wingspan in metres.
    #[serde(default)]
    max_wingspan: Option<f32>,
}

#[derive(Deserialize)]
struct EdgeDef {
    from: String,
    to: String,
    #[serde(default)]
    taxiway: String,
}

#[derive(Deserialize)]
struct SignDef {
    text: String,
    x: f32,
    y: f32,
}

/// Traffic of the airport's scenario. Empty lists use the simulator's defaults.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Traffic {
    /// ICAO airline designators for callsigns.
    pub airlines: Vec<String>,
    /// ICAO codes of the other airports.
    pub destinations: Vec<String>,
    /// ICAO aircraft types (must be known to the simulator).
    pub types: Vec<String>,
    /// First fixes of the standard departures.
    pub sid_fixes: Vec<String>,
}

#[derive(Deserialize)]
struct RunwayEndDef {
    name: String,
    x: f32,
    y: f32,
}

#[derive(Deserialize)]
struct RunwayDef {
    width: f32,
    ends: [RunwayEndDef; 2],
}

#[derive(Deserialize)]
struct AirportDef {
    icao: String,
    name: String,
    elevation_ft: f32,
    #[serde(default)]
    attribution: String,
    /// Radio name of the aerodrome ("Gardermoen"), if different from `name`.
    #[serde(default)]
    radio_name: Option<String>,
    #[serde(default)]
    departure_runway: Option<String>,
    #[serde(default)]
    arrival_runway: Option<String>,
    /// Heading shown at the top of the radar (0 = north up).
    #[serde(default)]
    radar_up_heading: Option<f32>,
    /// Taxiway sign positions (e.g. from the AIP aerodrome chart).
    #[serde(default)]
    signs: Vec<SignDef>,
    /// Airlines, destinations, types and SIDs of the traffic.
    #[serde(default)]
    traffic: Traffic,
    runways: Vec<RunwayDef>,
    nodes: Vec<NodeDef>,
    edges: Vec<EdgeDef>,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub id: String,
    pub pos: P,
    pub kind: NodeKind,
    /// Display name (stand number, holding point designator).
    pub name: String,
    /// Stands: largest wingspan in metres, if limited.
    pub max_wingspan: Option<f32>,
}

/// A runway holding point and how it connects to its runway.
#[derive(Clone, Debug)]
pub struct Hold {
    /// Runway centre-line node reached from the holding point.
    pub runway_node: NodeId,
    /// Index into `Airport::runways`.
    pub runway: usize,
    /// Taxi path from the holding point (first) to the runway node (last).
    pub path: Vec<NodeId>,
    /// First node past the holding point, away from the runway (where vacating aircraft stop).
    pub beyond: Option<NodeId>,
}

#[derive(Clone, Debug)]
pub struct Edge {
    pub a: NodeId,
    pub b: NodeId,
    /// Taxiway designator ("A", "B", "RWY", or empty for stand lead-ins).
    pub taxiway: String,
    pub len: f32,
}

#[derive(Clone, Debug)]
pub struct Runway {
    pub ends: [P; 2],
    pub names: [String; 2],
    pub width: f32,
}

/// One usable direction of a runway.
#[derive(Clone, Debug)]
pub struct RunwayEnd {
    pub name: String,
    pub runway: usize,
    pub threshold: P,
    /// The opposite end.
    pub far: P,
    /// Unit vector in the take-off / landing direction.
    pub dir: P,
    pub heading: f32,
    pub length: f32,
}

#[derive(Clone, Debug)]
pub struct Airport {
    pub icao: String,
    pub name: String,
    pub elevation_ft: f32,
    /// Data source credit to show on the display.
    pub attribution: String,
    /// Name used on the radio ("Gardermoen Tower").
    pub radio_name: String,
    pub default_departure: Option<String>,
    pub default_arrival: Option<String>,
    /// Heading shown at the top of the radar by default (0 = north up).
    pub radar_up: f32,
    /// Taxiway signs at fixed positions: text and place. Taxiways without one get an automatic sign.
    pub signs: Vec<(String, P)>,
    /// Traffic mix of the scenario.
    pub traffic: Traffic,
    pub runways: Vec<Runway>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    adj: Vec<Vec<(NodeId, usize)>>,
    holds: Vec<Option<Hold>>,
    stand_entries: Vec<Option<NodeId>>,
    stand_headings: Vec<f32>,
}

impl Airport {
    pub fn from_json(json: &str) -> Result<Self, String> {
        let def: AirportDef = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut index = HashMap::new();
        for (i, n) in def.nodes.iter().enumerate() {
            if index.insert(n.id.clone(), i).is_some() {
                return Err(format!("duplicate node id {}", n.id));
            }
        }
        let lookup = |id: &Option<String>| -> Result<Option<NodeId>, String> {
            id.as_ref().map(|s| index.get(s).copied().ok_or_else(|| format!("unknown node {s}"))).transpose()
        };
        let mut hold_targets = Vec::new();
        let mut stand_entries = Vec::new();
        for n in &def.nodes {
            hold_targets.push(lookup(&n.runway_node)?);
            stand_entries.push(lookup(&n.entry)?);
        }
        let nodes: Vec<Node> = def
            .nodes
            .into_iter()
            .map(|n| Node { id: n.id, pos: P::new(n.x, n.y), kind: n.kind, name: n.name, max_wingspan: n.max_wingspan })
            .collect();
        let mut edges = Vec::new();
        let mut adj = vec![Vec::new(); nodes.len()];
        for e in def.edges {
            let a = *index.get(&e.from).ok_or_else(|| format!("unknown node {}", e.from))?;
            let b = *index.get(&e.to).ok_or_else(|| format!("unknown node {}", e.to))?;
            let len = nodes[a].pos.dist(nodes[b].pos);
            adj[a].push((b, edges.len()));
            adj[b].push((a, edges.len()));
            edges.push(Edge { a, b, taxiway: e.taxiway.to_uppercase(), len });
        }
        let runways = def
            .runways
            .into_iter()
            .map(|r| Runway {
                ends: [P::new(r.ends[0].x, r.ends[0].y), P::new(r.ends[1].x, r.ends[1].y)],
                names: [r.ends[0].name.clone(), r.ends[1].name.clone()],
                width: r.width,
            })
            .collect();
        let radio_name =
            def.radio_name.clone().unwrap_or_else(|| def.name.split(',').next_back().unwrap_or("").trim().to_string());
        let mut ap = Self {
            icao: def.icao,
            name: def.name,
            elevation_ft: def.elevation_ft,
            attribution: def.attribution,
            radio_name,
            default_departure: def.departure_runway,
            default_arrival: def.arrival_runway,
            radar_up: def.radar_up_heading.unwrap_or(0.0).rem_euclid(360.0),
            signs: def.signs.into_iter().map(|s| (s.text, P::new(s.x, s.y))).collect(),
            traffic: def.traffic,
            runways,
            nodes,
            edges,
            adj,
            holds: Vec::new(),
            stand_entries: Vec::new(),
            stand_headings: Vec::new(),
        };
        if ap.runways.is_empty() {
            return Err("airport has no runway".into());
        }
        for (i, e) in stand_entries.iter_mut().enumerate() {
            if ap.nodes[i].kind == NodeKind::Stand && e.is_none() {
                *e = ap.neighbors(i).map(|(m, _)| m).next();
            }
        }
        ap.stand_entries = stand_entries;
        ap.stand_headings = (0..ap.nodes.len())
            .map(|i| {
                if ap.nodes[i].kind != NodeKind::Stand {
                    return 0.0;
                }
                ap.pushback_path(i)
                    .and_then(|p| p.first().copied())
                    .map(|n| (ap.nodes[i].pos - ap.nodes[n].pos).heading())
                    .unwrap_or(0.0)
            })
            .collect();
        ap.holds = (0..ap.nodes.len())
            .map(|i| if ap.nodes[i].kind == NodeKind::Holding { ap.compute_hold(i, hold_targets[i]) } else { None })
            .collect();
        for name in [&ap.default_departure, &ap.default_arrival].into_iter().flatten() {
            if ap.runway_end(name).is_none() {
                return Err(format!("default runway {name} does not exist"));
            }
        }
        Ok(ap)
    }

    fn compute_hold(&self, h: NodeId, target: Option<NodeId>) -> Option<Hold> {
        let is_target = |v: NodeId| match target {
            Some(t) => v == t,
            None => self.nodes[v].kind == NodeKind::Runway,
        };
        let path = self.search(
            h,
            is_target,
            |v| self.nodes[v].kind != NodeKind::Stand && (self.nodes[v].kind != NodeKind::Runway || is_target(v)),
            |_| true,
            800.0,
        )?;
        let rn = *path.last()?;
        let runway = self.runway_at(self.nodes[rn].pos, 10.0)?;
        let next = path.get(1).copied();
        let beyond = self
            .neighbors(h)
            .map(|(m, _)| m)
            .filter(|&m| Some(m) != next && matches!(self.nodes[m].kind, NodeKind::Taxiway | NodeKind::Holding))
            .max_by(|&a, &b| {
                let da = self.nodes[a].pos.dist(self.nodes[rn].pos);
                let db = self.nodes[b].pos.dist(self.nodes[rn].pos);
                da.total_cmp(&db)
            });
        Some(Hold { runway_node: rn, runway, path, beyond })
    }

    /// Built-in airports: (file name, JSON). The first one opens by default.
    pub const BUILTIN: &'static [(&'static str, &'static str)] = &[
        ("ENBR Bergen Flesland", include_str!("../assets/airports/enbr.json")),
        ("ENTC Tromsø Langnes", include_str!("../assets/airports/entc.json")),
        ("ENGM Oslo Gardermoen", include_str!("../assets/airports/engm.json")),
        ("ZZDF Demo Field", include_str!("../assets/airports/demo.json")),
    ];

    /// The built-in demo airport.
    pub fn demo() -> Self {
        Self::from_json(include_str!("../assets/airports/demo.json")).expect("demo airport is valid")
    }

    pub fn runway_end(&self, name: &str) -> Option<RunwayEnd> {
        for (ri, r) in self.runways.iter().enumerate() {
            for e in 0..2 {
                if r.names[e].eq_ignore_ascii_case(name) {
                    let threshold = r.ends[e];
                    let far = r.ends[1 - e];
                    let v = far - threshold;
                    return Some(RunwayEnd {
                        name: r.names[e].clone(),
                        runway: ri,
                        threshold,
                        far,
                        dir: v.norm(),
                        heading: v.heading(),
                        length: v.len(),
                    });
                }
            }
        }
        None
    }

    pub fn runway_end_names(&self) -> Vec<String> {
        self.runways.iter().flat_map(|r| r.names.iter().cloned()).collect()
    }

    pub fn neighbors(&self, n: NodeId) -> impl Iterator<Item = (NodeId, &Edge)> + '_ {
        self.adj[n].iter().map(move |&(m, e)| (m, &self.edges[e]))
    }

    pub fn edge_between(&self, a: NodeId, b: NodeId) -> Option<&Edge> {
        self.neighbors(a).find(|(m, _)| *m == b).map(|(_, e)| e)
    }

    pub fn find_node(&self, kind: NodeKind, name: &str) -> Option<NodeId> {
        self.nodes.iter().position(|n| n.kind == kind && n.name.eq_ignore_ascii_case(name))
    }

    pub fn stands(&self) -> Vec<NodeId> {
        (0..self.nodes.len()).filter(|&i| self.nodes[i].kind == NodeKind::Stand).collect()
    }

    /// The taxi node where a stand's lead-in line starts.
    pub fn stand_entry(&self, stand: NodeId) -> Option<NodeId> {
        self.stand_entries.get(stand).copied().flatten()
    }

    /// Pushback path from a stand to its entry node (stand excluded).
    pub fn pushback_path(&self, stand: NodeId) -> Option<Vec<NodeId>> {
        let entry = self.stand_entry(stand)?;
        let path = self.route(stand, entry, &[])?;
        Some(path[1..].to_vec())
    }

    /// Nose heading of an aircraft parked on a stand (direction of travel at the end of the lead-in).
    pub fn stand_heading(&self, stand: NodeId) -> f32 {
        self.stand_headings.get(stand).copied().unwrap_or(0.0)
    }

    pub fn hold(&self, h: NodeId) -> Option<&Hold> {
        self.holds.get(h).and_then(|x| x.as_ref())
    }

    /// Unit vector from a holding point toward its runway (for drawing the stop bar).
    pub fn holding_dir(&self, h: NodeId) -> Option<P> {
        let hold = self.hold(h)?;
        let next = *hold.path.get(1)?;
        Some((self.nodes[next].pos - self.nodes[h].pos).norm())
    }

    /// Take-off run available from a holding point's runway node in the direction of `end`.
    pub fn remaining_from(&self, h: NodeId, end: &RunwayEnd) -> f32 {
        match self.hold(h) {
            Some(hold) if hold.runway == end.runway => (end.far - self.nodes[hold.runway_node].pos).dot(end.dir),
            _ => 0.0,
        }
    }

    /// Whether an aircraft can turn from the holding point onto the runway in the direction of `end`.
    fn line_up_ok(&self, hold: &Hold, end: &RunwayEnd) -> bool {
        let n = hold.path.len();
        if n < 2 {
            return false;
        }
        let last = (self.nodes[hold.path[n - 1]].pos - self.nodes[hold.path[n - 2]].pos).heading();
        crate::geo::angle_diff(last, end.heading).abs() <= 120.0
    }

    /// Holding point for a full-length departure from `end`.
    pub fn holding_for_end(&self, end: &RunwayEnd) -> Option<NodeId> {
        (0..self.nodes.len())
            .filter_map(|h| self.hold(h).map(|hold| (h, hold)))
            .filter(|(_, hold)| hold.runway == end.runway && self.line_up_ok(hold, end))
            .map(|(h, _)| (h, self.remaining_from(h, end)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, _)| h)
    }

    /// Path from a holding point onto its runway (holding point excluded).
    pub fn line_up_path(&self, h: NodeId) -> Option<Vec<NodeId>> {
        self.hold(h).map(|hold| hold.path[1..].to_vec())
    }

    /// Path from a holding point onto its runway and back along the centre line to the runway
    /// node closest to the threshold of `end` (holding point excluded), for airports whose
    /// runway ends have no taxiway: the aircraft backtracks and turns on the pad.
    /// None if the runway has no node behind the holding point's entry.
    pub fn backtrack_path(&self, h: NodeId, end: &RunwayEnd) -> Option<Vec<NodeId>> {
        let hold = self.hold(h).filter(|hold| hold.runway == end.runway)?;
        let along = |v: NodeId| (self.nodes[v].pos - end.threshold).dot(end.dir);
        let on_runway = |v: NodeId| {
            self.nodes[v].kind == NodeKind::Runway && self.runway_at(self.nodes[v].pos, 10.0) == Some(end.runway)
        };
        let first = (0..self.nodes.len()).filter(|&v| on_runway(v)).min_by(|&a, &b| along(a).total_cmp(&along(b)))?;
        if along(hold.runway_node) - along(first) < 50.0 {
            return None;
        }
        let back = self.search(hold.runway_node, |v| v == first, on_runway, |_| true, f32::INFINITY)?;
        let mut path = hold.path[1..].to_vec();
        path.extend(&back[1..]);
        Some(path)
    }

    /// The first usable exit more than `min_ahead` metres ahead of `pos` for an aircraft rolling
    /// along `end`. Returns the path from the runway node to just past the holding point, and
    /// the holding point.
    pub fn exit_ahead(&self, end: &RunwayEnd, pos: P, min_ahead: f32) -> Option<(Vec<NodeId>, NodeId)> {
        (0..self.nodes.len())
            .filter_map(|h| self.hold(h).map(|hold| (h, hold)))
            .filter(|(_, hold)| hold.runway == end.runway && hold.beyond.is_some() && hold.path.len() >= 2)
            .filter_map(|(h, hold)| {
                let rn = self.nodes[hold.runway_node].pos;
                let ahead = (rn - pos).dot(end.dir);
                let n = hold.path.len();
                let out = (self.nodes[hold.path[n - 2]].pos - rn).heading();
                let ok = ahead > min_ahead && crate::geo::angle_diff(end.heading, out).abs() <= 120.0;
                ok.then_some((h, hold, ahead))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(h, hold, _)| {
                let mut path: Vec<NodeId> = hold.path.iter().rev().copied().collect();
                path.extend(hold.beyond);
                (path, h)
            })
    }

    /// Shortest taxi route from `from` to `to` (both included), never using the runway.
    ///
    /// With a `via` list the route uses those taxiways in that order. As in a real clearance,
    /// what joins them need not be named: apron lanes, the taxiway the aircraft starts on, the
    /// lead-in named like the destination (taxiway A9 into holding point A9) and short
    /// connectors between two listed taxiways (W to Y over H at Bergen). Taxiways that are not
    /// listed cost `OFF_VIA` times their length, so the route keeps them as short as it can.
    /// None if no route uses every listed taxiway in order.
    pub fn route(&self, from: NodeId, to: NodeId, via: &[String]) -> Option<Vec<NodeId>> {
        /// Cost factor for a named taxiway that is not in the clearance.
        const OFF_VIA: f32 = 8.0;
        let passable = |v: NodeId| {
            // Stands are dead ends: only enter the one we are going to.
            self.nodes[v].kind != NodeKind::Runway && (self.nodes[v].kind != NodeKind::Stand || v == to)
        };
        if via.is_empty() {
            return self.search(from, |v| v == to, passable, |_| true, f32::INFINITY);
        }
        let start: Vec<&str> = self.adj[from].iter().map(|&(_, ei)| self.edges[ei].taxiway.as_str()).collect();
        let dest = self.nodes[to].name.as_str();
        // Dijkstra over (node, number of listed taxiways reached so far).
        let k_max = via.len();
        let state = |v: NodeId, k: usize| v * (k_max + 1) + k;
        let mut dist = vec![f32::INFINITY; self.nodes.len() * (k_max + 1)];
        let mut prev = vec![usize::MAX; dist.len()];
        let mut heap = BinaryHeap::new();
        dist[state(from, 0)] = 0.0;
        heap.push(Reverse((0u64, from, 0usize)));
        let mut found = None;
        while let Some(Reverse((key, u, k))) = heap.pop() {
            let d = dist[state(u, k)];
            if ((d * 10.0) as u64) < key {
                continue; // stale entry
            }
            if u == to && k == k_max {
                found = Some(state(u, k));
                break;
            }
            for &(v, ei) in &self.adj[u] {
                if !passable(v) {
                    continue;
                }
                let e = &self.edges[ei];
                let t = e.taxiway.as_str();
                let (nk, factor) = if k < k_max && t == via[k] {
                    (k + 1, 1.0)
                } else if (k > 0 && t == via[k - 1]) || t.is_empty() || t == dest || start.contains(&t) {
                    (k, 1.0)
                } else {
                    (k, OFF_VIA)
                };
                let nd = d + e.len * factor;
                let ns = state(v, nk);
                if nd < dist[ns] {
                    dist[ns] = nd;
                    prev[ns] = state(u, k);
                    heap.push(Reverse(((nd * 10.0) as u64, v, nk)));
                }
            }
        }
        let mut cur = found?;
        let mut path = vec![cur / (k_max + 1)];
        while cur != state(from, 0) {
            cur = prev[cur];
            path.push(cur / (k_max + 1));
        }
        path.reverse();
        Some(path)
    }

    /// Dijkstra from `from` to the nearest node satisfying `is_target`, entering only `passable`
    /// nodes and using only `edge_ok` edges, up to `max_len` metres.
    fn search(
        &self,
        from: NodeId,
        is_target: impl Fn(NodeId) -> bool,
        passable: impl Fn(NodeId) -> bool,
        edge_ok: impl Fn(&Edge) -> bool,
        max_len: f32,
    ) -> Option<Vec<NodeId>> {
        let n = self.nodes.len();
        let max = if max_len.is_finite() { (max_len * 10.0) as u64 } else { u64::MAX };
        let mut dist = vec![u64::MAX; n];
        let mut prev = vec![usize::MAX; n];
        let mut heap = BinaryHeap::new();
        dist[from] = 0;
        heap.push(Reverse((0u64, from)));
        let mut found = None;
        while let Some(Reverse((d, u))) = heap.pop() {
            if d > dist[u] {
                continue;
            }
            if u != from && is_target(u) {
                found = Some(u);
                break;
            }
            for &(v, ei) in &self.adj[u] {
                let e = &self.edges[ei];
                if !passable(v) || !edge_ok(e) {
                    continue;
                }
                let nd = d + (e.len * 10.0) as u64;
                if nd < dist[v] && nd <= max {
                    dist[v] = nd;
                    prev[v] = u;
                    heap.push(Reverse((nd, v)));
                }
            }
        }
        let to = found?;
        let mut path = vec![to];
        let mut cur = to;
        while cur != from {
            cur = prev[cur];
            path.push(cur);
        }
        path.reverse();
        Some(path)
    }

    /// Taxiway names along a route, consecutive duplicates removed.
    pub fn route_taxiways(&self, route: &[NodeId]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for w in route.windows(2) {
            if let Some(e) = self.edge_between(w[0], w[1])
                && !e.taxiway.is_empty()
                && out.last() != Some(&e.taxiway)
            {
                out.push(e.taxiway.clone());
            }
        }
        out
    }

    /// Index of the runway whose surface contains `p` (with extra margin in metres).
    pub fn runway_at(&self, p: P, margin: f32) -> Option<usize> {
        self.runways.iter().position(|r| {
            let v = r.ends[1] - r.ends[0];
            let len = v.len();
            let d = v.norm();
            let rel = p - r.ends[0];
            let along = rel.dot(d);
            let across = (rel - d * along).len();
            along >= -margin && along <= len + margin && across <= r.width / 2.0 + margin
        })
    }

    /// Bounding box of everything drawn on the ground.
    pub fn bounds(&self) -> (P, P) {
        let mut lo = P::new(f32::MAX, f32::MAX);
        let mut hi = P::new(f32::MIN, f32::MIN);
        let pts = self.nodes.iter().map(|n| n.pos).chain(self.runways.iter().flat_map(|r| r.ends));
        for p in pts {
            lo = P::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = P::new(hi.x.max(p.x), hi.y.max(p.y));
        }
        (lo, hi)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_routes() {
        let ap = Airport::demo();
        let s12 = ap.find_node(NodeKind::Stand, "12").unwrap();
        let end = ap.runway_end("27").unwrap();
        let hp = ap.holding_for_end(&end).unwrap();
        assert_eq!(ap.nodes[hp].name, "A7");
        let entry = ap.stand_entry(s12).unwrap();
        let r = ap.route(entry, hp, &[]).unwrap();
        assert_eq!(ap.route_taxiways(&r), vec!["B", "D", "A", "A7"]);
        // Forcing taxiway C sends the aircraft the long way round.
        let r = ap.route(entry, hp, &["B".into(), "C".into(), "A".into()]).unwrap();
        assert_eq!(ap.route_taxiways(&r), vec!["B", "C", "A", "A7"]);
        // Routes never use the runway.
        assert!(r.iter().all(|&n| ap.nodes[n].kind != NodeKind::Runway));
    }

    fn engm() -> Airport {
        Airport::from_json(include_str!("../assets/airports/engm.json")).unwrap()
    }

    fn enbr() -> Airport {
        Airport::from_json(include_str!("../assets/airports/enbr.json")).unwrap()
    }

    #[test]
    fn enbr_loads() {
        let ap = enbr();
        assert_eq!((ap.icao.as_str(), ap.radio_name.as_str()), ("ENBR", "Flesland"));
        // Bergen is the default airport.
        assert_eq!(Airport::from_json(Airport::BUILTIN[0].1).unwrap().icao, "ENBR");
        assert_eq!(ap.runways.len(), 1);
        assert!(ap.stands().len() >= 30);
        assert_eq!(ap.traffic.sid_fixes.len(), 7);
        // 35 points to the right of the screen (north on the right).
        let rel = crate::geo::angle_diff(ap.runway_end("35").unwrap().heading, ap.radar_up + 90.0);
        assert!(rel.abs() < 1.0, "{rel}");
    }

    #[test]
    fn enbr_full_length_and_every_stand() {
        let ap = enbr();
        for (rwy, hp) in [("17", "A1"), ("35", "A9")] {
            let end = ap.runway_end(rwy).unwrap();
            let h = ap.holding_for_end(&end).unwrap();
            assert_eq!(ap.nodes[h].name, hp, "runway {rwy}");
            assert!(ap.remaining_from(h, &end) > 2700.0);
            for s in ap.stands() {
                let entry = ap.stand_entry(s).unwrap_or_else(|| panic!("stand {} has no entry", ap.nodes[s].name));
                assert!(ap.route(entry, h, &[]).is_some(), "stand {} cannot taxi to {rwy}", ap.nodes[s].name);
                assert!(ap.pushback_path(s).is_some(), "stand {} cannot push back", ap.nodes[s].name);
            }
            let (path, _) = ap.exit_ahead(&end, end.threshold + end.dir * 1500.0, 15.0).unwrap();
            assert!(ap.runway_at(ap.nodes[*path.last().unwrap()].pos, 5.0).is_none(), "{rwy}: exit ends on the runway");
        }
    }

    fn entc() -> Airport {
        Airport::from_json(include_str!("../assets/airports/entc.json")).unwrap()
    }

    /// A clearance names the taxiways but not the lead-in to the holding point, which carries
    /// the holding point's name (A9 at Bergen, A at Tromsø).
    #[test]
    fn via_without_the_holding_points_own_taxiway() {
        for (name, json) in Airport::BUILTIN {
            let ap = Airport::from_json(json).unwrap();
            for end in ap.runways.iter().flat_map(|r| r.names.clone()) {
                let e = ap.runway_end(&end).unwrap();
                let h = ap.holding_for_end(&e).unwrap();
                let hp = &ap.nodes[h].name;
                for s in ap.stands() {
                    let Some(entry) = ap.stand_entry(s) else { continue };
                    let Some(r) = ap.route(entry, h, &[]) else { continue };
                    let via: Vec<String> = ap.route_taxiways(&r).into_iter().filter(|t| t != hp).collect();
                    assert!(
                        ap.route(entry, h, &via).is_some(),
                        "{name}: stand {} to {hp} via {via:?}",
                        ap.nodes[s].name
                    );
                }
            }
        }
    }

    #[test]
    fn via_fills_in_connectors_and_keeps_the_order() {
        let ap = enbr();
        let s = ap.find_node(NodeKind::Stand, "23").unwrap();
        let from = *ap.pushback_path(s).unwrap().last().unwrap();
        let h = ap.find_node(NodeKind::Holding, "A9").unwrap();
        let via = |v: &[&str]| v.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        // W and Y only meet through the connectors B-H: one of them is added.
        let r = ap.route(from, h, &via(&["M", "W", "Y"])).expect("M W Y");
        let names = ap.route_taxiways(&r);
        let pos = |t: &str| names.iter().position(|n| n == t).unwrap_or_else(|| panic!("{t} not in {names:?}"));
        assert!(pos("M") < pos("W") && pos("W") < pos("Y"), "{names:?}");
        assert_eq!(names.len(), 5, "one connector only: {names:?}");
        // An unknown taxiway is refused.
        assert!(ap.route(from, h, &via(&["M", "Q"])).is_none());
    }

    #[test]
    fn entc_loads() {
        let ap = entc();
        assert_eq!((ap.icao.as_str(), ap.radio_name.as_str()), ("ENTC", "Tromsø"));
        assert_eq!(ap.runways.len(), 1);
        assert_eq!(ap.stands().len(), 19);
        assert_eq!(ap.traffic.sid_fixes.len(), 8);
        let rel = crate::geo::angle_diff(ap.runway_end("36").unwrap().heading, ap.radar_up + 90.0);
        assert!(rel.abs() < 1.0, "{rel}");
        assert!(ap.signs.len() >= 7);
        signs_near_their_taxiways(&ap, 25.0);
    }

    #[test]
    fn entc_departure_holds_and_every_stand() {
        let ap = entc();
        // The runway ends have no parallel taxiway: departures use A (36) and E (18), as the AIP's declared TORA.
        for (rwy, hp, tora) in [("18", "E", 1685.0), ("36", "A", 2033.0)] {
            let end = ap.runway_end(rwy).unwrap();
            let h = ap.holding_for_end(&end).unwrap();
            assert_eq!(ap.nodes[h].name, hp, "runway {rwy}");
            assert!((ap.remaining_from(h, &end) - tora).abs() < 60.0, "runway {rwy}");
            for s in ap.stands() {
                let entry = ap.stand_entry(s).unwrap_or_else(|| panic!("stand {} has no entry", ap.nodes[s].name));
                assert!(ap.route(entry, h, &[]).is_some(), "stand {} cannot taxi to {rwy}", ap.nodes[s].name);
                assert!(ap.pushback_path(s).is_some(), "stand {} cannot push back", ap.nodes[s].name);
            }
            let (path, _) = ap.exit_ahead(&end, end.threshold + end.dir * 1200.0, 15.0).unwrap();
            assert!(ap.runway_at(ap.nodes[*path.last().unwrap()].pos, 5.0).is_none(), "{rwy}: exit ends on the runway");
        }
    }

    #[test]
    fn engm_radar_shows_runways_horizontally() {
        let ap = engm();
        assert_eq!(ap.radar_up, 286.0);
        // 01L points to the right of the screen: 90 degrees clockwise from the top.
        let rel = crate::geo::angle_diff(ap.runway_end("01L").unwrap().heading, ap.radar_up + 90.0);
        assert!(rel.abs() < 1.0, "{rel}");
        assert_eq!(Airport::demo().radar_up, 0.0);
    }

    #[test]
    fn engm_signs_from_the_chart() {
        let ap = engm();
        assert!(ap.signs.len() > 70);
        signs_near_their_taxiways(&ap, 100.0);
    }

    #[test]
    fn enbr_signs_from_the_chart() {
        let ap = enbr();
        assert!(ap.signs.len() >= 19);
        signs_near_their_taxiways(&ap, 25.0);
    }

    /// Each sign names a taxiway of the layout and sits close to it.
    fn signs_near_their_taxiways(ap: &Airport, max: f32) {
        for (text, p) in &ap.signs {
            let near = ap
                .edges
                .iter()
                .filter(|e| &e.taxiway == text)
                .map(|e| {
                    let (a, b) = (ap.nodes[e.a].pos, ap.nodes[e.b].pos);
                    let d = b - a;
                    let t = ((*p - a).dot(d) / d.dot(d).max(1e-6)).clamp(0.0, 1.0);
                    p.dist(a + d * t)
                })
                .fold(f32::MAX, f32::min);
            assert!(near < max, "{}: sign {text} is {near} m from its taxiway", ap.icao);
        }
    }

    #[test]
    fn engm_loads() {
        let ap = engm();
        assert_eq!(ap.icao, "ENGM");
        assert_eq!(ap.runways.len(), 2);
        assert!(ap.stands().len() > 80);
        let holds = (0..ap.nodes.len()).filter(|&h| ap.hold(h).is_some()).count();
        assert!(holds >= 18, "only {holds} holding points connect to a runway");
    }

    #[test]
    fn engm_full_length_holding_points() {
        let ap = engm();
        for (rwy, hp) in [("01L", "A1"), ("19R", "A9"), ("01R", "B1"), ("19L", "B9")] {
            let end = ap.runway_end(rwy).unwrap();
            let h = ap.holding_for_end(&end).unwrap();
            assert_eq!(ap.nodes[h].name, hp, "runway {rwy}");
            assert!(ap.remaining_from(h, &end) > 2500.0);
        }
    }

    #[test]
    fn engm_every_stand_reaches_every_runway() {
        let ap = engm();
        for rwy in ["01L", "19R", "01R", "19L"] {
            let end = ap.runway_end(rwy).unwrap();
            let h = ap.holding_for_end(&end).unwrap();
            for s in ap.stands() {
                let entry = ap.stand_entry(s).unwrap_or_else(|| panic!("stand {} has no entry", ap.nodes[s].name));
                assert!(ap.route(entry, h, &[]).is_some(), "stand {} cannot taxi to {rwy}", ap.nodes[s].name);
                assert!(ap.pushback_path(s).is_some(), "stand {} cannot push back", ap.nodes[s].name);
            }
        }
    }

    #[test]
    fn engm_landing_exits() {
        let ap = engm();
        for rwy in ["01L", "19R", "01R", "19L"] {
            let end = ap.runway_end(rwy).unwrap();
            // An aircraft slowed down 1500 m from the threshold finds an exit ahead.
            let (path, _) = ap.exit_ahead(&end, end.threshold + end.dir * 1500.0, 15.0).unwrap();
            let last = *path.last().unwrap();
            assert!(ap.runway_at(ap.nodes[last].pos, 5.0).is_none(), "{rwy}: exit ends on the runway");
        }
    }
}
