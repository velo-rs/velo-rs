#!/usr/bin/env python3
"""Traces a climb along one numbered road out of OpenStreetMap roads (Overpass JSON, or `mapc roads`), and adds
heights from the Copernicus model (Open-Meteo).

usage: tools/make_demo_route.py ROADS.json "Alpe d'Huez (demo)" D211 45.0553,6.0303 45.0945,6.0715 OUT.gpx

Several numbers go with commas: the D902 takes a tunnel under the Galibier, the D902B goes over it."""
import heapq, json, math, sys, urllib.request
from xml.sax.saxutils import escape
if len(sys.argv) != 7:
    sys.exit(__doc__)
roads, name, number, start, end, out = sys.argv[1:]
START, END = (tuple(map(float, p.split(","))) for p in (start, end))
j = json.load(open(roads))
at = {e["id"]: (e["lat"], e["lon"]) for e in j["elements"] if e["type"] == "node"}
def m(a, b): return math.hypot((b[0] - a[0]) * 111195, (b[1] - a[1]) * 111195 * math.cos(math.radians(a[0])))
g, main, every = {}, set(), set()
for w in j["elements"]:
    if w["type"] != "way" or w["tags"]["highway"] in ("footway", "path", "steps", "track", "service", "pedestrian", "cycleway"): continue
    t = w["tags"]; ours = bool(set(number.split(",")) & set(t.get("ref", "").replace(" ", "").split(";"))); ring = t.get("junction") == "roundabout"
    cost = 1 if ours else 1.2 if ring else 6
    every.update(w["nodes"])
    for a, b in zip(w["nodes"], w["nodes"][1:]):
        d = m(at[a], at[b]) * cost
        g.setdefault(a, []).append((b, d))
        if not (ring or t.get("oneway") == "yes"): g.setdefault(b, []).append((a, d))
    if ours: main.update(w["nodes"])
near = lambda p, of: min(of, key=lambda n: m(at[n], p))
# It may begin on another road, but it ends on this one.
s, e = near(START, every), near(END, main); best, prev, q = {s: 0}, {}, [(0, s)]
while q:
    d, n = heapq.heappop(q)
    if n == e: break
    if d > best[n]: continue
    for k, c in g.get(n, []):
        if d + c < best.get(k, 1e18): best[k] = d + c; prev[k] = n; heapq.heappush(q, (d + c, k))
path = [e]
while path[-1] != s: path.append(prev[path[-1]])
p = [at[n] for n in reversed(path)]; dist = [0]
for a, b in zip(p, p[1:]): dist.append(dist[-1] + m(a, b))
# a height every 120 m, evened out over 400 m, then one for every point
n = int(dist[-1] / 120) + 1; marks = [dist[-1] * i / n for i in range(n + 1)]
def place(x):
    i = max(1, next((k for k, v in enumerate(dist) if v >= x), len(p) - 1)); f = (x - dist[i - 1]) / max(dist[i] - dist[i - 1], .01)
    return p[i - 1][0] + (p[i][0] - p[i - 1][0]) * f, p[i - 1][1] + (p[i][1] - p[i - 1][1]) * f
c, h = [place(x) for x in marks], []
for i in range(0, len(c), 100):
    u = "https://api.open-meteo.com/v1/elevation?latitude=" + ",".join("%.5f" % q[0] for q in c[i:i+100]) + "&longitude=" + ",".join("%.5f" % q[1] for q in c[i:i+100])
    h += json.load(urllib.request.urlopen(urllib.request.Request(u, headers={"User-Agent": "elevation-client/1.0"}), timeout=30))["elevation"]
# As far to one side as to the other, or both ends would be pulled down or up.
def even(i): k = min(i, len(h) - 1 - i, 2); v = h[i-k:i+k+1]; return sum(v) / len(v)
h = [even(i) for i in range(len(h))]
def height(x): k = min(int(x / dist[-1] * n), n - 1); f = x / dist[-1] * n - k; return h[k] + (h[k + 1] - h[k]) * f
with open(out, "w") as o:
    o.write('<?xml version="1.0" encoding="UTF-8"?>\n<!-- Road from OpenStreetMap contributors (ODbL); heights from the Copernicus DEM via Open-Meteo -->\n<gpx version="1.1" creator="velo-rs" xmlns="http://www.topografix.com/GPX/1/1"><trk><name>' + escape(name) + '</name><trkseg>\n')
    for q, x in zip(p, dist): o.write(f'<trkpt lat="{q[0]:.6f}" lon="{q[1]:.6f}"><ele>{height(x):.1f}</ele></trkpt>\n')
    o.write("</trkseg></trk></gpx>\n")
print(f"{dist[-1]/1000:.1f} km, {len(p)} points, {h[0]:.0f} m to {h[-1]:.0f} m")
