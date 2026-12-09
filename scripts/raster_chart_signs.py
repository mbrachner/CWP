#!/usr/bin/env python3
"""Place taxiway signs from an aerodrome chart that is a scanned image (no text in the PDF).

    python3 scripts/raster_chart_signs.py <AD 2 chart.pdf> assets/airports/enbr.json

For charts with real text, use chart_signs.py. Here the label positions were read once from the
chart and are kept below, in pixels of the page rendered at 200 dpi: white boxes with a black
border were found automatically and their text read by eye. The script finds the runway in the
image (the long grey strip near the seed points), ties its two pavement ends to the airport's
runway ends, and moves every label into layout metres with that similarity transform.
Holding point names are left out: the radar labels holding points itself.

Needs: pip install pymupdf numpy
"""

import json
import sys

import numpy as np
import pymupdf

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from import_airportsim import write  # noqa: E402

DPI = 200

CHARTS = {
    # AD 2 ENBR 2-1, Aerodrome Chart (AIRAC 26 NOV 2026).
    "ENBR": {
        "runway_seed": [(1062, 1111), (1273, 3022)],  # rough points on the runway, north first
        "labels": [
            ("A1", 1087, 923), ("A2", 1110, 1116), ("A3", 1146, 1460), ("A4", 1178, 1752),
            ("A5", 1210, 2042), ("A6", 1255, 2458), ("A7", 1279, 2676), ("A8", 1316, 3010),
            # The chart's third B (1706, 1268), near the GA area, is left out: the OSM
            # taxiway B stops about 200 m before it.
            ("A9", 1341, 3219), ("B", 1551, 1652), ("B", 1303, 1750),
            ("C", 1328, 2033), ("D", 1366, 2315), ("E", 1378, 2439), ("F", 1392, 2559),
            ("G", 1404, 2664), ("H", 1438, 2998), ("J", 1399, 1889), ("M", 1482, 2634),
            ("N", 1488, 2686), ("R", 1542, 2668), ("U", 1444, 1822), ("W", 1340, 1840),
            ("W", 1402, 2375), ("W", 1452, 2856), ("Y", 1258, 1589), ("Y", 1324, 2191),
            ("Y", 1397, 2864),
        ],
    },
}


def runway_ends(img, seed):
    """Pavement ends of the runway: fit a line to the grey runway pixels near the seed line,
    then take where the grey strip starts and stops along it."""
    r, g, b = (img[..., i].astype(int) for i in range(3))
    grey = (abs(r - g) < 10) & (abs(g - b) < 10) & (r > 55) & (r < 125)
    ys, xs = np.nonzero(grey)
    pts = np.c_[xs, ys].astype(float)
    p1, p2 = (np.array(p, float) for p in seed)
    c, d = (p1 + p2) / 2, (p2 - p1) / np.linalg.norm(p2 - p1)
    length = np.linalg.norm(p2 - p1)
    for band in (40, 25, 18, 18):
        n = np.array([-d[1], d[0]])
        sel = pts[(abs((pts - c) @ n) < band) & (abs((pts - c) @ d) < length * 0.5)]
        c = sel.mean(0)
        d = np.linalg.svd(sel - c, full_matrices=False)[2][0]
        d = d * np.sign(d[1])  # pointing down the page (south)
    # The whole strip along the fitted line (the seed may cover only part of it).
    n = np.array([-d[1], d[0]])
    t = (pts - c) @ d
    t = t[(abs((pts - c) @ n) < 18) & (abs(t) < length)]
    bins = np.arange(t.min() - 10, t.max() + 20, 10)
    h, _ = np.histogram(t, bins)
    full = [bins[i] for i in range(len(h)) if h[i] > 60]
    # The longest run of grey bins (markings break it for a few bins; clearway outlines,
    # localizer and other grey shapes beyond the ends are separate runs).
    runs, start = [], full[0]
    for a, b in zip(full, full[1:]):
        if b - a > 150:
            runs.append((start, a))
            start = b
    runs.append((start, full[-1]))
    first, last = max(runs, key=lambda r: r[1] - r[0])
    return c + d * first, c + d * (last + 10)


def main(pdf, dst):
    airport = json.load(open(dst, encoding="utf-8"))
    chart = CHARTS[airport["icao"]]
    pix = pymupdf.open(pdf)[0].get_pixmap(dpi=DPI)
    img = np.frombuffer(pix.samples, dtype=np.uint8).reshape(pix.h, pix.w, pix.n)[..., :3]
    north, south = runway_ends(img, chart["runway_seed"])

    # Airport runway ends, north end first (layout y points north).
    ends = sorted((complex(e["x"], e["y"]) for e in airport["runways"][0]["ends"]), key=lambda z: -z.imag)
    # Page pixels (y down) as complex numbers with y up, then layout = a * (p - p0) + q0.
    img_z = [complex(p[0], -p[1]) for p in (north, south)]
    a = (ends[1] - ends[0]) / (img_z[1] - img_z[0])
    to_layout = lambda x, y: a * (complex(x, -y) - img_z[0]) + ends[0]  # noqa: E731
    print(f"chart scale {abs(a):.3f} m/px, runway {abs(img_z[1] - img_z[0]) * abs(a):.0f} m")

    # Holding point names are left out: the radar labels holding points itself.
    holdings = {n["name"] for n in airport["nodes"] if n["kind"] == "holding"}
    signs = []
    for text, x, y in chart["labels"]:
        if text in holdings:
            continue
        p = to_layout(x, y)
        signs.append({"text": text, "x": round(p.real, 1), "y": round(p.imag, 1)})
    signs.sort(key=lambda s: (s["text"], s["x"]))
    airport["signs"] = signs
    write(airport, dst)
    print(f"{dst}: {len(signs)} signs for {len({s['text'] for s in signs})} taxiways")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(sys.argv[1], sys.argv[2])
