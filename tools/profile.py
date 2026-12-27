#!/usr/bin/env python3
"""Where the unit's processor spends its time.

usage: tools/profile.py ADDRESS SECONDS out/velo-fw-X.elf     takes a profile over the web page and prints it
       tools/profile.py FILE out/velo-fw-X.elf                prints one that was kept

ADDRESS is the web page's, such as https://192.168.1.50/123456. Needs the developer build on the unit, and the Docker image
the firmware is built with."""
import bisect, collections, os, ssl, struct, subprocess, sys, time, urllib.request

def post(url):
    # The unit has signed its certificate itself.
    return urllib.request.urlopen(urllib.request.Request(url, data=b"", method="POST"), timeout=60, context=ssl._create_unverified_context()).read()

def names(elf, places):
    """The function of each place, by the program's own table of symbols."""
    d, f = os.path.split(os.path.abspath(elf))
    out = subprocess.run(["docker", "run", "--rm", "-v", d + ":/o:ro", "velo-rs-build:idf5.5.6", "sh", "-c", ". /opt/rust/export-esp.sh 2>/dev/null; xtensa-esp32s3-elf-nm -n -C --defined-only /o/" + f], capture_output=True, text=True).stdout
    table = sorted({(int(l.split(" ", 2)[0], 16), l.split(" ", 2)[2]) for l in out.splitlines() if len(l.split(" ", 2)) == 3 and l[8:9] == " " and l[:2] in ("40", "42", "43")})
    # Two well-known functions of the chip's ROM that have no name of their own in the program.
    table = sorted(table + [(0x40031400, "ROM: unpack"), (0x40031d00, "ROM"), (0x40056e00, "ROM: memory copy"), (0x400570a0, "ROM: memory set"), (0x40057200, "ROM")])
    at = [t[0] for t in table]
    return {p: table[bisect.bisect_right(at, p) - 1][1] if bisect.bisect_right(at, p) else hex(p) for p in places}

def main(a):
    if a[0].startswith("http"):
        base, secs, elf = a[0].rstrip("/"), float(a[1]), a[2]
        print(post(base + "/profile?start").decode().strip()); time.sleep(secs); b = post(base + "/profile?stop")
        open("profile.bin", "wb").write(b)
    else:
        b, elf = open(a[0], "rb").read(), a[1]
    tasks = [b[i * 12:i * 12 + 12].split(b"\0")[0].decode(errors="replace") for i in range(48)]
    code = lambda p: 0x40000000 | p & 0x3ffffff
    s = [(tasks[p >> 26], code(p), code(c), c >> 31, code(d), code(e)) for p, c, d, e in struct.iter_unpack("<4I", b[576:])]
    n = names(elf, {a for x in s for a in (x[1], x[2], x[4], x[5])})
    # The clock cannot interrupt while interrupts are locked. It comes when they are allowed again: at this place in ROM.
    lock = lambda x: x[1] >> 6 == 0x400559c0 >> 6
    f = lambda x: "(interrupts were locked)" if lock(x) else n[x[1]]
    who = lambda x: " < ".join(n[a][:40] for a in ((x[4], x[5]) if lock(x) else (x[2], x[4])))
    per_core = max(sum(x[3] == 0 for x in s), 1)
    print(len(s), "places; percent of one core")
    for t, c in collections.Counter(x[0] for x in s).most_common(9):
        print(f"\n{100 * c / per_core:5.1f} {t}")
        if t.startswith("IDLE"):
            continue
        for g, k in collections.Counter(f(x)[:80] for x in s if x[0] == t).most_common(12):
            print(f"      {100 * k / per_core:5.1f} {g}")
            for w, m in collections.Counter(who(x) for x in s if x[0] == t and f(x)[:80] == g).most_common(6 if g[0] == "(" else 2):
                print(f"            {100 * m / per_core:5.1f} < {w}")

main(sys.argv[1:]) if len(sys.argv) > 2 else print(__doc__)
