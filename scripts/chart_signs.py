#!/usr/bin/env python3
"""Take taxiway sign positions from an AIP aerodrome chart (PDF) into a CWP layout.

Usage: python3 scripts/chart_signs.py <AD 2 chart.pdf> assets/airports/engm.json

The chart is tied to the layout by its runways: the two longest grey runway
shapes on the chart are matched to the layout's runway thresholds (southern end
to the 01/02/... threshold) with a least-squares similarity transform. Each
taxiway label on the chart (black Tahoma text naming a taxiway of the layout)
is then moved into layout metres and written to the layout's "signs" list.
Holding point names are left out: the radar labels holding points itself.
Needs PyMuPDF (pip install pymupdf).
"""

import json
import math
import sys

import pymupdf


def points(drawing):
    pts = []
    for item in drawing["items"]:
        for p in item[1:]:
            if isinstance(p, pymupdf.Point):
                pts.append((p.x, p.y))
            elif isinstance(p, pymupdf.Quad):
                pts += [(q.x, q.y) for q in (p.ul, p.ur, p.ll, p.lr)]
            elif isinstance(p, pymupdf.Rect):
                pts += [(p.x0, p.y0), (p.x1, p.y1)]
    return pts


def chart_runways(page):
    """(south end, north end) of each long filled shape, longest first, in page points."""
    found = []
    for d in page.get_drawings():
        pts = points(d)
        if d.get("fill") is None or not 3 <= len(pts) <= 60:
            continue
        a, b = max(((a, b) for a in pts for b in pts), key=lambda ab: math.dist(*ab))
        length = math.dist(a, b)
        if length < 300:
            continue
        ux, uy = (b[0] - a[0]) / length, (b[1] - a[1]) / length
        proj = [(p[0] - a[0]) * ux + (p[1] - a[1]) * uy for p in pts]
        lo, hi = min(proj), max(proj)

        def mean(q):
            return (sum(x for x, _ in q) / len(q), sum(y for _, y in q) / len(q))

        e1 = mean([p for p, s in zip(pts, proj) if s < lo + 3])
        e2 = mean([p for p, s in zip(pts, proj) if s > hi - 3])
        found.append((length, (e1, e2) if e1[1] > e2[1] else (e2, e1)))  # page y grows southwards
    found.sort(key=lambda f: -f[0])
    return [ends for _, ends in found]


def layout_runways(layout):
    """(south threshold, north threshold) of each runway, longest first."""
    out = []
    for r in layout["runways"]:
        a, b = r["ends"]
        if a["y"] > b["y"]:
            a, b = b, a
        out.append((math.dist((a["x"], a["y"]), (b["x"], b["y"])), ((a["x"], a["y"]), (b["x"], b["y"]))))
    out.sort(key=lambda r: -r[0])
    return [ends for _, ends in out]


def main(pdf, dst):
    page = pymupdf.open(pdf)[0]
    layout = json.load(open(dst, encoding="utf-8"))
    pairs = []
    for chart, lay in zip(chart_runways(page), layout_runways(layout)):
        pairs += list(zip(chart, lay))
    if len(pairs) < 2:
        sys.exit("could not find the runways on the chart")

    # Similarity transform with complex numbers: layout = A * (chart - pm) + qm (page y flipped).
    P = [complex(c[0], -c[1]) for c, _ in pairs]
    Q = [complex(*l) for _, l in pairs]
    pm, qm = sum(P) / len(P), sum(Q) / len(Q)
    A = sum((q - qm) * (p - pm).conjugate() for p, q in zip(P, Q)) / sum(abs(p - pm) ** 2 for p in P)
    resid = [abs(A * (p - pm) + qm - q) for p, q in zip(P, Q)]
    print(f"chart scale {abs(A):.3f} m/pt, rotation {math.degrees(math.atan2(A.imag, A.real)):.2f} deg, "
          f"runway end error max {max(resid):.1f} m")

    taxiways = {e["taxiway"] for e in layout["edges"] if e.get("taxiway")} - {"RWY"}
    holdings = {n["name"] for n in layout["nodes"] if n["kind"] == "holding"}
    signs = []
    for block in page.get_text("dict")["blocks"]:
        for line in block.get("lines", []):
            for span in line["spans"]:
                text = span["text"].strip()
                # Taxiway labels are black Tahoma; other text (notes, markings, scale) is not.
                if text not in taxiways or text in holdings or span["font"] != "Tahoma" or span["color"] != 0:
                    continue
                if span["size"] < 7.0 and " " not in text:  # small print, e.g. "JET A-1"; apron lanes are small too
                    continue
                x0, y0, x1, y1 = span["bbox"]
                p = A * (complex((x0 + x1) / 2, -(y0 + y1) / 2) - pm) + qm
                signs.append({"text": text, "x": round(p.real, 1), "y": round(p.imag, 1)})
    signs.sort(key=lambda s: (s["text"], s["x"]))
    layout["signs"] = signs
    write(layout, dst)
    print(f"{dst}: {len(signs)} signs for {len({s['text'] for s in signs})} taxiways")


def write(layout, dst):
    """Same layout as the importer: header indented, one node/edge/sign per line."""
    head = {k: v for k, v in layout.items() if k not in ("nodes", "edges", "signs")}
    with open(dst, "w", encoding="utf-8") as f:
        f.write(json.dumps(head, ensure_ascii=False, indent=1)[:-2])
        for key in ("signs", "nodes", "edges"):
            if key in layout:
                f.write(f',\n "{key}": [\n')
                f.write(",\n".join("  " + json.dumps(x, ensure_ascii=False) for x in layout[key]))
                f.write("\n ]")
        f.write("\n}\n")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(sys.argv[1], sys.argv[2])
