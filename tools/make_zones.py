#!/usr/bin/env python3
"""Makes the time zones: which rules there are, and where each of them applies.

usage: tools/make_zones.py timezones-now.geojson.zip

The borders are from github.com/evansiroky/timezone-boundary-builder (made from OpenStreetMap, ODbL), the rules from
the time zone database of this computer. Writes crates/velo-core/src/zone_list.rs, which is in the program, and
tools/zones.bin, which goes to the storage chip with the web page: "VZON", 1, then compressed, for each tenth of a degree
from the south pole on: u16 count, count x { u16 tenths of a degree from 180 west, u8 zone }.
"""
import json, os, re, struct, sys, zipfile, zlib

if len(sys.argv) != 2:
    sys.exit(__doc__)

W, H = 3600, 1800
RULES = next(d for d in ("/usr/share/zoneinfo", "/etc/zoneinfo") if os.path.isdir(d))
z = zipfile.ZipFile(sys.argv[1])
features = json.loads(z.read(z.namelist()[0]))["features"]

def rule(name):
    d = open(f"{RULES}/{name}", "rb").read()
    return d[d[:-1].rfind(b"\n") + 1:-1].decode()

def ahead(r):
    s, h, m = re.match(r"(?:<.*?>|[A-Z]+)([-+]?)(\d+)(?::(\d+))?", r).groups()
    return (1 if s == "-" else -1) * (int(h) * 60 + int(m or 0))

# Better known than the one the borders are called by.
BETTER = {"Manila": "Beijing"}

def label(n):
    n = n.split("/")[-1].replace("_", " ")
    return BETTER.get(n, n)

names = sorted({f["properties"]["tzid"] for f in features}, key=lambda n: (ahead(rule(n)), label(n)))
with open("crates/velo-core/src/zone_list.rs", "w") as o:
    o.write("//! Made by tools/make_zones.py: a place in each time zone, and the zone's rule as in the TZ variable of Unix.\n")
    o.write(f"pub const ZONES: [(&str, &str); {len(names)}] = [\n")
    o.writelines(f'    ("{label(n)}", "{rule(n)}"),\n' for n in names)
    o.write("];\n")

grid = [bytearray(W) for _ in range(H)]
for f in features:
    n, g = names.index(f["properties"]["tzid"]) + 1, f["geometry"]
    cuts = {}
    for ring in (r for p in (g["coordinates"] if g["type"] == "MultiPolygon" else [g["coordinates"]]) for r in p):
        for (x0, y0), (x1, y1) in zip(ring, ring[1:]):
            a, b = (y0 + 90) * 10 - 0.5, (y1 + 90) * 10 - 0.5
            lo, hi = min(a, b), max(a, b)
            for i in range(max(0, int(lo // 1) + 1), min(H - 1, int(hi // 1)) + 1):
                cuts.setdefault(i, []).append(x0 + (x1 - x0) * (i - a) / (b - a))
    for i, xs in cuts.items():
        xs.sort()
        for a, b in zip(xs[::2], xs[1::2]):
            a, b = max(0, int((a + 180) * 10 + 0.5)), min(W, int((b + 180) * 10 + 0.5))
            grid[i][a:b] = bytes([n]) * (b - a)

out = bytearray()
for row in grid:
    # Where there is none, at sea, the one to the west goes on.
    runs, last = [], 0
    for x, n in enumerate(row):
        if n and n != last:
            runs.append((x, n))
            last = n
    out += struct.pack("<H", len(runs)) + b"".join(struct.pack("<HB", *r) for r in runs)
d = b"VZON\x01" + zlib.compress(bytes(out), 9)
open("tools/zones.bin", "wb").write(d)
print(f"{len(names)} zones, {len(d):,} bytes, {len(out):,} unpacked")
