#!/usr/bin/env python3
"""Makes the files for installing, and for going back, from a backup of the whole flash.

usage: tools/install_files.py BACKUP.bin FOLDER

  otadata.bin        which slot starts, as it is in the backup
  otadata-ota1.bin   the same, but the second slot starts
  ota1-stock.bin     what was in the second slot

Only reads the backup, and never overwrites a file. It touches no unit."""
import struct, sys, zlib
from pathlib import Path

FLASH, OTADATA, SLOT = 0x1000000, 0xD000, 0x7F0000


def partitions(flash):
    for at in range(0x8000, 0x8C00, 32):
        magic, kind, sub, start, size = struct.unpack("<HBBII", flash[at:at + 12])
        if magic != 0x50AA:
            return
        yield (kind, sub), (start, size)


def entry(number):
    n = struct.pack("<I", number)
    return n + b"\xff" * 24 + struct.pack("<I", zlib.crc32(n, 0xFFFFFFFF))


def second_slot(otadata):
    """The slot is the number of the newest valid entry, counted from one, modulo the two slots."""
    numbers = []
    for at in (0, 0x1000):
        n, crc = struct.unpack("<I24xI", otadata[at:at + 32])
        numbers.append(n if n != 0xFFFFFFFF and struct.pack("<I", crc) == entry(n)[28:] else 0)
    newest = max(numbers)
    number = newest + 1 if newest % 2 else newest + 2
    at = 0x1000 * numbers.index(min(numbers))
    return otadata[:at] + entry(number) + otadata[at + 32:]


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    flash, folder = Path(sys.argv[1]).read_bytes(), Path(sys.argv[2])
    if len(flash) != FLASH:
        sys.exit("this is not a backup of the whole flash: it has to be 16 MB")
    parts = dict(partitions(flash))
    if parts.get((1, 0)) != (OTADATA, 0x2000) or parts.get((0, 0x11), (0,))[0] != SLOT:
        sys.exit("this unit's flash is laid out differently: do not install")
    otadata, size = flash[OTADATA:OTADATA + 0x2000], parts[(0, 0x11)][1]
    for name, data in ("otadata.bin", otadata), ("otadata-ota1.bin", second_slot(otadata)), ("ota1-stock.bin", flash[SLOT:SLOT + size]):
        try:
            with open(folder / name, "xb") as f:
                f.write(data)
            print(f"{folder / name}: {len(data)} bytes")
        except FileExistsError:
            print(f"{folder / name} is there already", "and is the same" if (folder / name).read_bytes() == data else "and is DIFFERENT; left as it is")


main()
