#!/usr/bin/env python3
"""Checks a finished firmware image before anyone installs it. Reads files only.

usage: tools/check_image.py IMAGE FIRMWARE_DIR SYMBOLS [VARIANT [TARGET_DIR]]"""
import glob, hashlib, os, re, struct, sys
from pathlib import Path

if len(sys.argv) < 4:
    sys.exit(__doc__)
MAX_IMAGE = 0x500000  # maximum firmware image size
bad = []


def check(ok, text):
    print(f"  {'ok ' if ok else 'BAD'} {text}")
    if not ok:
        bad.append(text)


d = open(sys.argv[1], "rb").read()
print(sys.argv[1])
p, c = 24, 0xEF
for _ in range(d[1]):
    _, n = struct.unpack_from("<II", d, p)
    p += 8
    for b in d[p:p + n]:
        c ^= b
    p += n
p += 15 - p % 16
check(d[0] == 0xE9 and struct.unpack_from("<H", d, 12)[0] == 9, "an ESP32-S3 image")
check(d[p] == c, "checksum")
check(d[23] == 1 and hashlib.sha256(d[:p + 1]).digest() == d[p + 1:p + 33], "appended SHA-256")
lo, hi = struct.unpack_from("<HH", d, 15)
check(lo <= 2 <= hi, f"runs on chip revision v0.2 (accepts v{lo // 100}.{lo % 100} to v{hi // 100}.{hi % 100})")
text = lambda o, n: d[o:o + n].split(b"\0")[0].decode("ascii", "replace")
check(struct.unpack_from("<I", d, 32)[0] == 0xABCD5432, f"app description: {text(80, 32)} {text(48, 32)}, IDF {text(144, 32)}")
manifest = Path(sys.argv[2]) / "Cargo.toml"
version = re.search(r'^version\s*=\s*"([^"]+)"\s*$', manifest.read_text(), re.MULTILINE)
check(version is not None and text(48, 32) == version[1], f"app version matches {manifest}")
if len(sys.argv) > 4:
    variant = sys.argv[4]
    check((b"Redraw non-stop" in d) == (variant == "developer"), f"{variant} developer menu")
check(len(d) <= MAX_IMAGE, f"{len(d):,} bytes, within the {MAX_IMAGE >> 20} MB it may have")
check(d[2] == 2, "flash mode DIO, as the stock bootloader uses")

# The settings that could change the chip for good or close the way back in.
target = sys.argv[5] if len(sys.argv) > 5 else os.path.join(sys.argv[2], "target")
configs = glob.glob(os.path.join(target, "*/release/build/esp-idf-sys/*/out/sdkconfig"))
check(bool(configs), "found the build settings")
if configs:
    s = set(open(max(configs, key=os.path.getmtime)).read().split("\n"))
    on = lambda k: f"{k}=y" in s
    check(not on("CONFIG_SECURE_BOOT") and not on("CONFIG_SECURE_FLASH_ENC_ENABLED"), "secure boot and flash encryption are off")
    check(on("CONFIG_ESP_CONSOLE_USB_SERIAL_JTAG"), "the USB serial port stays the console")
    check(not on("CONFIG_ESP_COREDUMP_ENABLE_TO_FLASH"), "crash dumps are not written to flash")
    check(on("CONFIG_SPIRAM_MODE_OCT"), "octal PSRAM")
    check(on("CONFIG_STDATOMIC_S32C1I_SPIRAM_WORKAROUND"), "ESP-IDF counts safely in external memory")
    check(not on("CONFIG_ESP_WIFI_NVS_ENABLED"), "Wi-Fi keeps nothing in the stock firmware's settings area")
    check(not on("CONFIG_BT_NIMBLE_NVS_PERSIST"), "Bluetooth keeps no pairings in the stock firmware's settings area")
    if on("CONFIG_BT_NIMBLE_SECURITY_ENABLE"):
        check(on("CONFIG_BT_NIMBLE_SM_SC") and not on("CONFIG_BT_NIMBLE_SM_LEGACY")
              and not on("CONFIG_BT_NIMBLE_SM_SC_DEBUG_KEYS")
              and "CONFIG_BT_NIMBLE_SM_SC_ONLY=1" in s
              and "CONFIG_BT_NIMBLE_SM_LVL=1" in s,
              "Bluetooth uses Secure Connections and refuses pairing by default")

# What the program contains, by function name.
have = set(open(sys.argv[3]).read().split())
check("esp_partition_write" in have, "the list of functions is complete")
for what, names in {
    "cannot open the stock firmware's settings area": ["nvs_flash_init", "nvs_flash_init_partition", "nvs_flash_erase"],
    "cannot format or partition the storage chip": ["f_mkfs", "f_fdisk", "esp_vfs_fat_sdmmc_mount", "esp_vfs_fat_sdcard_format"],
    "cannot change the chip's permanent settings": ["esp_efuse_write_field_blob", "esp_efuse_write_block", "esp_efuse_batch_write_commit", "esp_efuse_utility_burn_chip"],
    "cannot write to the stock firmware's slot or choose which one starts": ["esp_ota_begin", "esp_ota_set_boot_partition", "esp_ota_mark_app_valid_cancel_rollback"],
    "counts nothing with an instruction that external memory does not know (tools/atomics.py)": ["velo_unsafe_atomics"],
}.items():
    found = [n for n in names if n in have]
    check(not found, what + (f" (found {', '.join(found)})" if found else ""))

# The port that is the way back in. The program may lend it to the USB drive, and has to give it back.
if "usbdrive_start" in have:
    check({"usbdrive_port_back", "usbdrive_stop"} <= have, "gives the USB port back to the console")

print("all good" if not bad else f"{len(bad)} problem(s)")
sys.exit(bool(bad))
