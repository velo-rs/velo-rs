#!/usr/bin/env python3
"""Collects the licences of everything by others that is in the program, for the releases.

usage: tools/licenses.py PROGRAM.elf OUT.txt        in the container of build-firmware.sh, which calls it

What is in it is asked of cargo, and of the program itself: a part of ESP-IDF counts if one of its functions is there. A library
without a text ends the build. For a package that comes without one, put it into tools/licenses/."""
import glob, json, os, re, subprocess, sys
from pathlib import Path

if len(sys.argv) != 3:
    sys.exit(__doc__)
ELF, OUT = sys.argv[1:]
ROOT = Path(__file__).resolve().parent.parent
OWN = ROOT / "tools/licenses"
IDF = Path(os.environ.get("IDF_PATH", "/opt/esp/idf")) / "components"
# Packages without a file of their own, and where the text is instead. None: at the top of the source.
ELSEWHERE = {"embassy-futures": "embassy.txt", "embassy-sync": "embassy.txt", "void": "void.txt", "qrcodegen-no-heap": None}
# Parts of ESP-IDF: a function that shows that it is there, the files with the texts, and whether only their first comment counts.
PARTS = [
    ("The standard library of Rust", "__rust_alloc", ["~rust.txt"], False),
    ("ESP-IDF, with the drivers of the radios", "esp_wifi_init_internal", ["../LICENSE"], False),
    ("FreeRTOS Kernel, Copyright (C) Amazon.com, Inc. or its affiliates", "vTaskSwitchContext", ["freertos/FreeRTOS-Kernel/LICENSE.md"], False),
    ("lwIP", "tcp_input", ["lwip/lwip/COPYING"], False),
    ("Mbed TLS (used under the Apache License 2.0)", "mbedtls_ssl_handshake", ["mbedtls/mbedtls/LICENSE"], False),
    ("Mozilla's list of certificates (MPL 2.0, https://www.mozilla.org/MPL/2.0/), as curl converts it", "esp_crt_bundle_attach", ["mbedtls/esp_crt_bundle/cacrt_all.pem"], "#"),
    ("Apache Mynewt NimBLE", "ble_gap_adv_start", ["bt/host/nimble/nimble/LICENSE", "bt/host/nimble/nimble/NOTICE"], False),
    ("TinyCrypt", "tc_aes_encrypt", ["bt/common/tinycrypt/LICENSE"], False),
    ("wpa_supplicant", "wpa_sm_rx_eapol", ["wpa_supplicant/COPYING"], False),
    ("FatFs", "f_mount", ["fatfs/src/ff.c"], True),
    ("http_parser", "http_parser_execute", ["http_parser/LICENSE.txt"], False),
    ("newlib", "_malloc_r", ["newlib/COPYING.NEWLIB"], False),
    ("TLSF", "tlsf_malloc", ["~tlsf.txt"], False),
    ("Xtensa HAL", "xthal_window_spill", ["xtensa/include/xtensa/hal.h"], True),
    ("TinyUSB", "tud_task_ext", ["@tinyusb/LICENSE"], False),
]


def crates():
    """Name, version, licence and folder of every package that ends up in the program: no tools of the build, no macros."""
    run = ["cargo", "metadata", "--locked", "--offline", "--format-version", "1", "--filter-platform", "xtensa-esp32s3-espidf"]
    m = json.loads(subprocess.run(run, cwd=ROOT / "firmware", check=True, capture_output=True, text=True).stdout)
    packages, nodes = {p["id"]: p for p in m["packages"]}, {n["id"]: n for n in m["resolve"]["nodes"]}
    seen, todo = set(), [m["resolve"]["root"]]
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        for d in nodes[i]["deps"]:
            macro = any("proc-macro" in t["kind"] for t in packages[d["pkg"]]["targets"])
            if not macro and any(k["kind"] is None for k in d["dep_kinds"]):
                todo.append(d["pkg"])
    mine = [packages[i] for i in seen if packages[i]["source"]]
    return sorted((p["name"], p["version"], p["license"], Path(p["manifest_path"]).parent) for p in mine)


def comment(p):
    """The first comment of a source file, without its frame."""
    t = p.read_text(encoding="utf-8", errors="replace")
    c = re.search(r"/\*(.*?)\*/", t, re.S)
    lines = c[1].split("\n") if c else []
    return "\n".join(re.sub(r"^\s*[*/]*[ \t]?|[-*/ ]{8,}$", "", l) for l in lines)


def crate_text(name, folder):
    if name in ELSEWHERE:
        own = ELSEWHERE[name]
        return (OWN / own).read_text(encoding="utf-8") if own else comment(folder / "src/lib.rs")
    files = [f for f in folder.iterdir() if f.name.lower().startswith(("licen", "copying"))]
    # Where one may choose: the shortest terms first. The long one is there anyway, for ESP-IDF.
    order = ["mit", "zlib", "bsd", ""]
    files.sort(key=lambda f: (next(i for i, o in enumerate(order) if o in f.name.lower()), f.name))
    return files[0].read_text(encoding="utf-8") if files else ""


def part_text(files, how):
    found = []
    for f in files:
        if f.startswith("@"):
            hits = glob.glob(str(ROOT / "firmware/target/**/managed_components/*") + f[1:], recursive=True)
            p = Path(hits[0]) if hits else None
        else:
            p = OWN / f[1:] if f.startswith("~") else IDF / f
        if not p or not p.exists():
            return ""
        if how == "#":
            head = p.read_text(encoding="utf-8").split("\n\n")[0:1]
            found.append("\n".join(l.lstrip("# ") for l in "\n".join(head).split("\n") if l.startswith("#")))
        else:
            found.append(comment(p) if how else p.read_text(encoding="utf-8"))
    return "\n\n".join(found)


names = set(subprocess.run(["xtensa-esp32s3-elf-nm", "--defined-only", "-j", ELF], check=True, capture_output=True, text=True).stdout.split())
users, missing = {}, []


def add(who, text):
    text = "\n".join(l.rstrip() for l in text.replace("\r", "").replace("\f", "").strip("\n").split("\n"))
    if len(text) < 200:
        missing.append(who)
    users.setdefault(text, []).append(who)


for name, sign, files, how in PARTS:
    if any(sign in n for n in names) if sign.startswith("__rust") else sign in names:
        add(name, part_text(files, how))
    else:
        print(f"licences: {name} is not in this program")
found = crates()
for name, version, licence, folder in found:
    add(f"{name} {version} ({licence})", crate_text(name, folder))
if missing:
    sys.exit(f"No licence text for: {', '.join(missing)}. Put it into {OWN}.")
rule = "=" * 100
with open(OUT, "w", encoding="utf-8") as o:
    o.write("The firmware contains the following software by others. vélo-rs itself is in the public domain (CC0 1.0): see LICENSE.\n")
    for text, who in users.items():
        o.write(f"\n{rule}\n" + "\n".join(who) + f"\n{rule}\n\n{text}\n")
print(f"licences: {len(found)} libraries and {sum(p[1] in names for p in PARTS)} parts of the system, {len(users)} different texts")
