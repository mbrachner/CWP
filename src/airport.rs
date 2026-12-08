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
}

#[derive(Deserialize)]
struct EdgeDef {
    from: String,
    to: String,
    #[serde(default)]
    taxiway: String,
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
    pub runways: Vec<Runway>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    adj: Vec<Vec<(NodeId, usize)>>,
}

impl Airport {
    pub fn from_json(json: &str) -> Result<Self, String> {
        let def: AirportDef = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut index = HashMap::new();
        let nodes: Vec<Node> = def
            .nodes
            .into_iter()
            .enumerate()
            .map(|(i, n)| {
                index.insert(n.id.clone(), i);
                Node { id: n.id, pos: P::new(n.x, n.y), kind: n.kind, name: n.name }
            })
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
        Ok(Self { icao: def.icao, name: def.name, elevation_ft: def.elevation_ft, runways, nodes, edges, adj })
    }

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

    /// The taxiway node a stand's lead-in line connects to.
    pub fn stand_entry(&self, stand: NodeId) -> Option<NodeId> {
        self.neighbors(stand).map(|(m, _)| m).next()
    }

    /// Runway node a holding point gives access to.
    pub fn runway_node_of_holding(&self, h: NodeId) -> Option<NodeId> {
        self.neighbors(h).map(|(m, _)| m).find(|&m| self.nodes[m].kind == NodeKind::Runway)
    }

    /// Holding point at the threshold of a runway end (full-length departure).
    pub fn holding_for_end(&self, end: &RunwayEnd) -> Option<NodeId> {
        let rn = (0..self.nodes.len()).filter(|&i| self.nodes[i].kind == NodeKind::Runway).min_by(|&a, &b| {
            let da = self.nodes[a].pos.dist(end.threshold);
            let db = self.nodes[b].pos.dist(end.threshold);
            da.total_cmp(&db)
        })?;
        self.neighbors(rn).map(|(m, _)| m).find(|&m| self.nodes[m].kind == NodeKind::Holding)
    }

    /// Path off the runway from runway node `rn`: runway node, holding point, first taxiway node.
    pub fn exit_path(&self, rn: NodeId) -> Option<Vec<NodeId>> {
        let h = self.neighbors(rn).map(|(m, _)| m).find(|&m| self.nodes[m].kind == NodeKind::Holding)?;
        let t = self.neighbors(h).map(|(m, _)| m).find(|&m| matches!(self.nodes[m].kind, NodeKind::Taxiway))?;
        Some(vec![rn, h, t])
    }

    /// Shortest taxi route from `from` to `to` (both included), never using the runway.
    /// If `via` is non-empty, only those taxiways are used, plus edges touching the endpoints.
    pub fn route(&self, from: NodeId, to: NodeId, via: &[String]) -> Option<Vec<NodeId>> {
        let n = self.nodes.len();
        let mut dist = vec![u64::MAX; n];
        let mut prev = vec![usize::MAX; n];
        let mut heap = BinaryHeap::new();
        dist[from] = 0;
        heap.push(Reverse((0u64, from)));
        while let Some(Reverse((d, u))) = heap.pop() {
            if u == to {
                break;
            }
            if d > dist[u] {
                continue;
            }
            for &(v, ei) in &self.adj[u] {
                let e = &self.edges[ei];
                if self.nodes[v].kind == NodeKind::Runway || self.nodes[u].kind == NodeKind::Runway {
                    continue;
                }
                // Stands are dead ends: only enter the one we are going to.
                if self.nodes[v].kind == NodeKind::Stand && v != to {
                    continue;
                }
                let touches_end = e.a == from || e.b == from || e.a == to || e.b == to;
                if !via.is_empty() && !e.taxiway.is_empty() && !touches_end && !via.iter().any(|t| t == &e.taxiway) {
                    continue;
                }
                let nd = d + (e.len * 10.0) as u64;
                if nd < dist[v] {
                    dist[v] = nd;
                    prev[v] = u;
                    heap.push(Reverse((nd, v)));
                }
            }
        }
        if dist[to] == u64::MAX {
            return None;
        }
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
}
