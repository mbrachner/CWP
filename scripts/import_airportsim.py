#!/usr/bin/env python3
"""Convert an AirportSim layout (`airportsim-layout` v1) into a CWP airport file.

    python3 scripts/import_airportsim.py ../airportsim/data/layout/engm-layout.json assets/airports/engm.json

What is kept:
- runways (threshold to threshold) and the default runway configuration from the AIP data
- the taxi graph; curved edge geometry becomes intermediate taxiway points
- runway holding positions (named after the taxiway they sit on), with the runway node they protect
- stands of AIP category "stand" with their lead-in entry point and wingspan limit
  (de-ice bays and unlisted stands become ordinary taxi points)

Approach / departure fixes are dropped: the CWP computes its own final approach.
If the destination file exists, its "traffic", "signs" and "radio_name" (not part of the layout) are kept.
"""

import json
import math
import sys
from collections import Counter, defaultdict

A = 6378137.0
F = 1 / 298.257223563
E2 = F * (2 - F)


def projection(lon0, lat0):
    phi = math.radians(lat0)
    s = math.sin(phi)
    w = math.sqrt(1 - E2 * s * s)
    kx = A / w * math.cos(phi) * math.pi / 180
    ky = A * (1 - E2) / w**3 * math.pi / 180
    return lambda lon, lat: ((lon - lon0) * kx, (lat - lat0) * ky)


def radar_up_heading(runways):
    """Heading to show at the top of the radar so that the longest runway lies
    horizontally with its northern end on the right (e.g. 286 for runways 01/19
    on a 016 degree grid heading)."""
    best = None
    for r in runways:
        (a, b) = r["ends"]
        dx, dy = b["x"] - a["x"], b["y"] - a["y"]
        length = math.hypot(dx, dy)
        heading = math.degrees(math.atan2(dx, dy)) % 360
        if 90 < heading < 270:  # use the direction that points north
            heading = (heading + 180) % 360
        if best is None or length > best[0]:
            best = (length, heading)
    return None if best is None else round(best[1] - 90) % 360


# Keys of a CWP airport file that are not made from the layout.
KEEP = ("traffic", "signs", "radio_name")


def write(layout, dst):
    """Header indented, then one sign / node / edge per line: compact but still diffable."""
    head = {k: v for k, v in layout.items() if k not in ("nodes", "edges", "signs")}
    with open(dst, "w", encoding="utf-8") as f:
        f.write(json.dumps(head, ensure_ascii=False, indent=1)[:-2])
        for key in ("signs", "nodes", "edges"):
            if key in layout:
                f.write(f',\n "{key}": [\n')
                f.write(",\n".join("  " + json.dumps(x, ensure_ascii=False) for x in layout[key]))
                f.write("\n ]")
        f.write("\n}\n")


def main(src, dst):
    d = json.load(open(src))
    if d.get("format") != "airportsim-layout":
        sys.exit("not an airportsim-layout file")
    o = d["projection"]["origin"]
    to_xy = projection(o["lon"], o["lat"])
    nodes = {n["id"]: n for n in d["nodes"]}
    edges = [e for e in d["edges"] if e["kind"] in ("runway", "taxiway", "taxilane", "stand")]

    # Stands: only real (AIP) stands become parking positions.
    stands_at = defaultdict(list)
    for s in d["stands"]:
        if s.get("category", "stand") == "stand":
            stands_at[s["node"]].append(s)

    # Runway holding positions and the names of the taxiways they sit on.
    holds = {h["node"]: h for h in d["holding_positions"] if h["type"] == "runway" and h.get("protects")}
    hold_name = {}
    for rwy in d["runways"]:
        for end in rwy["ends"]:
            for en in end.get("entries", []):
                h = en.get("holding_position")
                if h in holds and en.get("taxiway"):
                    hold_name.setdefault(h, en["taxiway"])
    for e in edges:
        for n in (e["from"], e["to"]):
            if n in holds and n not in hold_name and e.get("ref"):
                hold_name[n] = e["ref"]
    seen = Counter()
    for h in sorted(holds, key=lambda h: (hold_name.get(h, "HP"), h)):
        base = holds[h].get("name") or hold_name.get(h) or "HP"
        seen[base] += 1
        hold_name[h] = base if seen[base] == 1 else f"{base}-{seen[base]}"

    runway_nodes = {n["id"] for n in d["nodes"] if n["type"] in ("threshold", "runway_intersection")}
    used = {e["from"] for e in edges} | {e["to"] for e in edges}

    out_nodes = []
    for nid in sorted(used):
        n = nodes[nid]
        rec = {"id": nid, "x": round(n["x"], 1), "y": round(n["y"], 1)}
        if nid in runway_nodes:
            rec["kind"] = "runway"
        elif nid in holds:
            rec.update(kind="holding", name=hold_name[nid], runway_node=holds[nid]["protects"])
        elif nid in stands_at:
            st = stands_at[nid]
            rec.update(kind="stand", name=st[0]["id"])
            spans = [s["max_wingspan_m"] for s in st if s.get("max_wingspan_m")]
            if spans:
                rec["max_wingspan"] = max(spans)
            lead = [e for e in edges if e["kind"] == "stand" and nid in (e["from"], e["to"])]
            if lead:
                e = lead[0]
                rec["entry"] = e["to"] if e["from"] == nid else e["from"]
        else:
            rec["kind"] = "taxiway"
        out_nodes.append(rec)

    out_edges = []
    for e in edges:
        name = "RWY" if e["kind"] == "runway" else ("" if e["kind"] == "stand" else (e.get("ref") or ""))
        inner_kind = "runway" if e["kind"] == "runway" else "taxiway"
        chain = [e["from"]]
        last = (nodes[e["from"]]["x"], nodes[e["from"]]["y"])
        end = (nodes[e["to"]]["x"], nodes[e["to"]]["y"])
        for k, (lon, lat) in enumerate(e.get("geometry", [])[1:-1]):
            x, y = to_xy(lon, lat)
            if math.dist((x, y), last) < 4.0 or math.dist((x, y), end) < 4.0:
                continue
            pid = f"{e['id']}_{k}"
            out_nodes.append({"id": pid, "x": round(x, 1), "y": round(y, 1), "kind": inner_kind})
            chain.append(pid)
            last = (x, y)
        chain.append(e["to"])
        for a, b in zip(chain, chain[1:]):
            rec = {"from": a, "to": b}
            if name:
                rec["taxiway"] = name
            out_edges.append(rec)

    runways = []
    for r in d["runways"]:
        ends = []
        for end in r["ends"]:
            t = nodes[end["threshold_node"]]
            ends.append({"name": end["designator"], "x": round(t["x"], 1), "y": round(t["y"], 1)})
        runways.append({"width": r.get("width_m", 45), "ends": ends})

    cfg = (d.get("aip", {}).get("runway_configurations") or [{}])[0]
    ap = d["airport"]
    out = {
        "icao": ap["icao"],
        "name": ap["name"],
        "elevation_ft": round(ap["elevation_m"] / 0.3048),
        "radio_name": ap["name"].split(",")[-1].strip(),
        "attribution": "Map data © OpenStreetMap contributors (ODbL); AIP Norway data, not for navigation",
        "departure_runway": (cfg.get("departures") or [None])[0],
        "arrival_runway": (cfg.get("arrivals") or [None])[0],
        "radar_up_heading": radar_up_heading(runways),
        "runways": runways,
        "nodes": out_nodes,
        "edges": out_edges,
    }
    # Stands that can only be reached by crossing a runway are left out: the CWP has no runway
    # crossing clearance yet. They stay in the map as ordinary taxi points.
    kind = {n["id"]: n["kind"] for n in out_nodes}
    adj = defaultdict(set)
    for e in out_edges:
        adj[e["from"]].add(e["to"])
        adj[e["to"]].add(e["from"])
    comp, sizes = {}, Counter()
    for start in kind:
        if start in comp or kind[start] in ("runway", "stand"):
            continue
        comp[start], stack = start, [start]
        while stack:
            u = stack.pop()
            sizes[start] += 1
            for v in adj[u]:
                if v not in comp and kind[v] not in ("runway", "stand"):
                    comp[v] = start
                    stack.append(v)
    main_comp = sizes.most_common(1)[0][0]
    dropped = []
    for n in out_nodes:
        if n["kind"] == "stand" and comp.get(n.get("entry")) != main_comp:
            dropped.append(n["name"])
            for k in ("name", "max_wingspan", "entry"):
                n.pop(k, None)
            n["kind"] = "taxiway"
        elif n["kind"] == "holding" and not any(comp.get(v) == main_comp for v in adj[n["id"]]):
            dropped.append(n["name"])
            n.pop("name", None)
            n.pop("runway_node", None)
            n["kind"] = "taxiway"
    if dropped:
        print("left out (only reachable across a runway):", ", ".join(sorted(dropped)))
    # Hand-made parts of an existing file (traffic mix, chart signs) are kept.
    try:
        old = json.load(open(dst, encoding="utf-8"))
    except (OSError, ValueError):
        old = {}
    kept = [k for k in KEEP if k in old]
    for k in kept:
        out[k] = old[k]
    if kept:
        print("kept from the existing file:", ", ".join(kept))
    write(out, dst)
    kinds = Counter(n["kind"] for n in out_nodes)
    print(f"{dst}: {len(out_nodes)} nodes {dict(kinds)}, {len(out_edges)} edges, {len(runways)} runways")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(sys.argv[1], sys.argv[2])
