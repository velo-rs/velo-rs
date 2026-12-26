#!/usr/bin/env python3
"""Makes the web page a part of the program that is kept on the storage chip.

usage: tools/pack_page.py crates/debug-page/src/page.html firmware/Cargo.toml out/velo-page.bin

"VPRT", 1; the name and the version, each with its length before it; the borders of the time zones (u32 length, then
tools/zones.bin); the page, compressed. `ota` adds the signature.
"""
import gzip, re, sys

if len(sys.argv) != 4:
    sys.exit(__doc__)
page, project, out = sys.argv[1:]
version = re.search(r'^version = "(.+?)"', open(project).read(), re.M).group(1)
head = b"VPRT\x01" + b"".join(bytes([len(t)]) + t.encode() for t in ("page", version))
zones = open(__file__.replace("pack_page.py", "zones.bin"), "rb").read()
d = head + len(zones).to_bytes(4, "little") + zones + gzip.compress(open(page, "rb").read(), 9, mtime=0)
open(out, "wb").write(d)
print(f"{out}: the web page of {version}, {len(d):,} bytes")
