#!/usr/bin/env python3
"""Prints a name for tools/check_image.py if one of our own functions uses the chip's instruction for atomic operations,
which does not work in external memory, where our heap is. Runs in the image that the firmware is built in.

usage: tools/atomics.py PROGRAM.elf"""
import bisect, re, subprocess, sys

if len(sys.argv) != 2:
    sys.exit(__doc__)

def out(*a):
    return subprocess.run(["xtensa-esp32s3-elf-" + a[0], *a[1:]], capture_output=True, text=True, check=True).stdout

places = []
for l in out("nm", "-S", sys.argv[1]).splitlines():
    p = l.split()
    if len(p) == 4 and p[2] in "tTwW":
        places.append((int(p[0], 16), int(p[1], 16), p[3]))
places.sort()
starts = [p[0] for p in places]
ours = {}
for l in out("objdump", "-d", "--no-show-raw-insn", sys.argv[1]).splitlines():
    m = re.match(r"\s*([0-9a-f]+):\ts32c1i\s", l)
    if not m:
        continue
    at = int(m[1], 16)
    i = bisect.bisect_right(starts, at) - 1
    # C++ names look much like the older ones of Rust, which end with a number of 16 digits.
    # What lies behind the end of a function is C code whose name was not kept.
    if i >= 0 and at < places[i][0] + places[i][1] and re.search(r"^_R|17h[0-9a-f]{16}E", places[i][2]):
        ours[places[i][2]] = ours.get(places[i][2], 0) + 1
print(f"{sum(ours.values())} unsafe atomic operations in {len(ours)} functions", file=sys.stderr)
if ours:
    print("velo_unsafe_atomics")
