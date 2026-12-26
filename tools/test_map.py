#!/usr/bin/env python3
"""Makes a small map with a climb for the tests, out of public data: Liechtenstein, and the road from Vaduz to Malbun.

usage: tools/test_map.py FOLDER      makes FOLDER/test.vpak; needs target/release/mapc and target/release/sim

The extract is one of a fixed day, so the map is the same every time. The heights are made up."""
import hashlib, math, re, subprocess, sys
from pathlib import Path

SHA256 = "38c281920dcf599754a1e58f399b88c35d18b40dff932bd4dd926aa1a79cda76"
AREA = ["--centre", "47.14,9.53", "--km", "22x30"]

if len(sys.argv) != 2:
    sys.exit(__doc__)
here = Path(__file__).resolve().parent
tools, out = here.parent / "target/release", Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
osm = here / "fixtures/liechtenstein-260101.osm.pbf"
if hashlib.sha256(osm.read_bytes()).hexdigest() != SHA256:
    sys.exit(f"{osm.name} does not match the pinned fixture")


def run(*a):
    r = subprocess.run([str(x) for x in a], capture_output=True, text=True)
    if r.returncode:
        sys.exit(f"{a[0]} {a[1]}: {r.stdout}{r.stderr}")
    return r.stdout


run(tools / "mapc", "build", "--osm", osm, *AREA, "--out", out / "roads.vpak")
run(tools / "sim", "way", out / "roads.vpak", out / "way.png", "--pos", "47.1410,9.5209", "--to", "47.1025,9.6105", "--gpx", out / "way.gpx")
pts = [tuple(map(float, p)) for p in re.findall(r'lat="([-.\d]+)" lon="([-.\d]+)"', (out / "way.gpx").read_text())]
along = [0.0]
for a, b in zip(pts, pts[1:]):
    along.append(along[-1] + math.hypot((b[0] - a[0]) * 111195, (b[1] - a[1]) * 111195 * math.cos(math.radians(a[0]))))
# From 455 m to about 1,600 m, steeper and flatter in turns.
height = lambda m: 455 + 1145 * m / along[-1] + 25 * math.sin(m / 450)
with open(out / "climb.gpx", "w") as f:
    f.write('<?xml version="1.0" encoding="UTF-8"?>\n<gpx version="1.1" creator="velo-rs"><trk><name>Malbun</name><trkseg>\n')
    f.writelines(f'<trkpt lat="{p[0]:.6f}" lon="{p[1]:.6f}"><ele>{height(m):.1f}</ele></trkpt>\n' for p, m in zip(pts, along))
    f.write("</trkseg></trk></gpx>\n")
print(run(tools / "mapc", "build", "--osm", osm, *AREA, "--gpx", out / "climb.gpx", "--out", out / "test.vpak").strip().splitlines()[-1])
print(f"the climb: {along[-1] / 1000:.1f} km, {len(pts)} points")
