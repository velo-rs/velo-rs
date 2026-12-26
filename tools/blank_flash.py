#!/usr/bin/env python3
"""Makes a flash image for the emulator without a backup of a unit: laid out like the unit's, with ESP-IDF's own bootloader,
and nothing in the stock slot.

usage: tools/blank_flash.py BOOTLOADER.bin FLASH.bin

tools/install_files.py then makes the other files from it, as it does from a real backup."""
import hashlib, struct, sys, zlib
from pathlib import Path

LAYOUT = [("nvs", 1, 2, 0x9000, 0x4000), ("otadata", 1, 0, 0xD000, 0x2000), ("phy_init", 1, 1, 0xF000, 0x1000), ("coredump", 1, 3, 0x10000, 0x10000),
          ("ota_0", 0, 0x10, 0x20000, 0x7D0000), ("ota_1", 0, 0x11, 0x7F0000, 0x7D0000)]

if len(sys.argv) != 3:
    sys.exit(__doc__)
flash = bytearray(b"\xff" * 0x1000000)
boot = Path(sys.argv[1]).read_bytes()
if boot[:1] != b"\xe9" or len(boot) > 0x8000:
    sys.exit(f"{sys.argv[1]} is not a bootloader")
flash[:len(boot)] = boot
table = b"".join(struct.pack("<HBBII16sI", 0x50AA, kind, sub, at, size, name.encode(), 0) for name, kind, sub, at, size in LAYOUT)
table += b"\xeb\xeb" + b"\xff" * 14 + hashlib.md5(table).digest()
flash[0x8000:0x8000 + len(table)] = table
number = struct.pack("<I", 1)
flash[0xD000:0xD020] = number + b"\xff" * 24 + struct.pack("<I", zlib.crc32(number, 0xFFFFFFFF))
Path(sys.argv[2]).write_bytes(flash)
