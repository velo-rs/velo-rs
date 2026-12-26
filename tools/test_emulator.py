#!/usr/bin/env python3
"""Starts the firmware in the emulator and tries what a unit does: draw the screens, answer the web page, take an update.

usage: tools/test_emulator.py MAP.vpak WORK_DIR [PORT]

Needs out/velo-emu.bin (tools/build-emulator.sh), the programs sim, maps and ota (cargo build --release), Docker, mkfs.fat and
mtools. It builds its web page from the current source and needs no files from a unit."""
import gzip, json, os, re, shutil, socket, subprocess, sys, threading, time, urllib.error, urllib.request
from pathlib import Path

if len(sys.argv) < 3:
    sys.exit(__doc__)
ROOT = Path(__file__).resolve().parent.parent
MAP, WORK, PORT = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), sys.argv[3] if len(sys.argv) > 3 else "8180"
UPDATE = WORK / "update"
IMAGE, PAGE, LOG = UPDATE / "velo-emu.bin", UPDATE / "velo-page.bin", WORK / "log.txt"
BOOT = ROOT / "firmware/target/emulator/xtensa-esp32s3-espidf/release/bootloader.bin"
UPDATE.mkdir(parents=True, exist_ok=True)
for old in ("blank.bin", "chip.img", "otadata.bin", "otadata-ota1.bin", "ota1-stock.bin"):
    (WORK / old).unlink(missing_ok=True)


def run(*a, **k):
    return subprocess.run([str(x) for x in a], check=True, capture_output=True, text=True, **k).stdout


shutil.copyfile(ROOT / "out/velo-emu.bin", IMAGE)
run(sys.executable, "-I", ROOT / "tools/pack_page.py", ROOT / "crates/debug-page/src/page.html", ROOT / "firmware/Cargo.toml", PAGE)
run(ROOT / "tools/blank_flash.py", BOOT, WORK / "blank.bin")
run(ROOT / "tools/install_files.py", WORK / "blank.bin", WORK)
# The synthetic app slot starts blank. The emulator saves its own test credential in its last two sectors.
end = 0x7F0000 + 0x7D0000
password = b"emulator credential"
chip = WORK / "chip.img"
with open(chip, "wb") as f:
    f.truncate(256 << 20)
run("mkfs.fat", "-F", "32", chip)
run("mmd", "-i", chip, "::VELO", "::VELO/MAPS")
run("mcopy", "-i", chip, MAP, "::VELO/MAPS/Test.vpak")

began, bad = time.time(), []


def check(what, right, seen=""):
    print(f"{'ok ' if right else 'BAD'}  {what}{': ' + str(seen)[:150] if seen != '' else ''}  ({time.time() - began:.0f} s)", flush=True)
    if not right:
        bad.append(what)
    return right


def log():
    return LOG.read_text(errors="replace").replace("\r", "")


def wait(pattern, seconds, start=0):
    end = time.time() + seconds
    while time.time() < end:
        if m := re.search(pattern, log()[start:]):
            return m
        if emulator.poll() is not None:
            break
        time.sleep(0.5)
    return None


def ask(path, data=None, headers={}, seconds=60):
    """The status and the answer."""
    q = urllib.request.Request(page + path, data=data, headers=headers, method="GET" if data is None else "POST")
    try:
        with urllib.request.urlopen(q, timeout=seconds) as r:
            return r.status, r.read()
    except urllib.error.HTTPError as e:
        return e.code, e.read()
    except OSError as e:
        return 0, str(e).encode()


def version(seconds=60):
    end, a = time.time() + seconds, (0, b"")
    while time.time() < end and a[0] != 200:
        a = ask("version", seconds=5)
        time.sleep(0.5)
    return a[1].decode(errors="replace").strip() if a[0] == 200 else ""


def press(key):
    """One of the unit's own buttons, as its second processor reports them: 1 is the left one, 2 the right one. The zeros
    mean nothing: the first bytes of all are lost. Nothing may be sent during a restart, or the emulated port hangs."""
    f = bytes([0xA5, 12, 0x6F, 0x1F, 2, 16, 0x49, key, 0, 0, 0, 0, 1, 0])
    crc = 0
    for b in f:
        crc ^= b << 8
        for _ in range(8):
            crc = (crc << 1 ^ 0x1021 if crc & 0x8000 else crc << 1) & 0xFFFF
    buttons.sendall(bytes(300) + f + crc.to_bytes(2, "little") + bytes(300))


def push(keys, command="push"):
    """Answer each physical prompt independently. Stop pressing before a reboot."""
    args = [ROOT / "target/release/ota", command, page.rstrip("/"), IMAGE if command == "push" else PAGE]
    r = subprocess.Popen(args, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    said, asked = [], []

    def answer(key, over):
        while not over.wait(3) and r.poll() is None:
            press(key)

    over = threading.Event()
    for line in r.stdout:
        said.append(line.strip())
        if "Waiting for permission" in line or "asks on its screen" in line:
            if len(asked) >= len(keys):
                r.kill()
                break
            over = threading.Event()
            threading.Thread(target=answer, args=(keys[len(asked)], over), daemon=True).start()
            asked.append(line.strip())
        elif "Upload approved" in line or "the unit says" in line:
            over.set()
    over.set()
    return r.wait(), len(asked) == len(keys), " | ".join(said[-3:])


emulator = subprocess.Popen([ROOT / "tools/emulate.sh", WORK / "blank.bin", WORK / "otadata-ota1.bin", IMAGE, WORK, "600"],
                            env=dict(os.environ, PORT=PORT, REBOOT=" ", NRF=str(int(PORT) + 1000)), stdout=open(LOG, "wb"), stderr=subprocess.STDOUT)
try:
    check("it starts from its own slot", wait(r"running from 0x7f0000", 90))
    trial = wait(r"no memory: went (well|wrong): (.*)", 30)
    check("without any memory left it goes on", trial and trial[1] == "well", trial[2] if trial else "")
    check("the self-test ends", wait(r"self-test finished", 180))
    check("what is sealed comes back, and no change goes unnoticed", "sealing checked" in log())
    saved = (WORK / "flash.bin").read_bytes()[end - 8192:end]
    check("the test Wi-Fi password is sealed in both sectors", password not in saved
          and all(saved[i:i+4] == b"VSEC" and int.from_bytes(saved[i+10:i+12], "little") > len(password) for i in (0, 4096)))
    want = run(ROOT / "target/release/sim", "selftest", MAP).split("\n")
    want = [l for l in want if l.startswith("screen")]
    have = re.findall(r"^screen .*$", log(), re.M)
    other = [w for w, h in zip(want, have) if w != h]
    check("every screen is drawn as on the computer", want and want == have, f"{len(want)} screens" if want == have else f"{len(have)} of {len(want)}, not the same: {other[:4]}")
    check("a ride is recorded and read again", wait(r"ride: Some\(.*\) in \d+ ms", 60) and not re.search(r"ride: failed", log()))
    code = wait(r"debug page code (\d+)", 90)
    page = f"http://127.0.0.1:{PORT}/{code[1] if code else 0}/"
    first = version()
    check("the web page answers", first, first)
    wrong = page
    page = f"http://127.0.0.1:{PORT}/000000/"
    check("but not with a wrong code", ask("state")[0] not in (0, 200), ask("state")[0])
    page = wrong
    for path, there in (("state", "battery"), ("storage", "maps")):
        status, a = ask(path)
        check(f"it tells its {path}", status == 200 and there in json.loads(a), status)
    developer = os.environ.get("VELO_VARIANT", "developer") == "developer"
    check("developer options match the build", json.loads(ask("state")[1]).get("developer") is developer)
    check("web diagnostics match the build", ask("text")[0] == (200 if developer else 404))
    if not developer:
        for action in ("demo=1", "bench", "tone=1"):
            status, _ = ask(f"input?{action}", b"")
            check(f"standard firmware rejects {action}", status >= 400, status)
    maps = [m["name"] for m in json.loads(ask("storage")[1])["maps"]]
    check("the map is on the storage chip", maps == ["Test"], maps)
    computer = WORK / "computer"
    shutil.rmtree(computer, ignore_errors=True)
    (computer / "VELO/MAPS").mkdir(parents=True)
    shutil.copy(MAP, computer / "VELO/MAPS/From a computer.vpak")
    r = subprocess.run([ROOT / "target/release/maps", "send", page, "--folder", computer], capture_output=True, text=True, timeout=300)
    check("a computer sends it maps", r.returncode == 0 and "everything is on the unit" in r.stdout, (r.stdout.strip().split("\n") or [""])[-1] if r.returncode == 0 else r.stderr[-150:])
    back = ask("map?From%20a%20computer", seconds=300)[1]
    check("which are the same there, bit by bit", back == MAP.read_bytes(), f"{len(back)} bytes")
    for path in ("part", "update"):
        status, a = ask(path, b"x", {"X-Signature": "ab" * 64})
        check(f"{path} without permission is refused", status == 422, status)
    check("and it goes on", version() == first)
    buttons = socket.create_connection(("127.0.0.1", int(PORT) + 1000), 5)
    for command in ("page", "push"):
        ok, asked, said = push([1], command)
        check(f"the unit can decline {command} before transfer", asked and ok != 0 and "declined on the unit" in said and "Upload approved" not in said, said)
    ok, asked, said = push([2, 1])
    check("installation needs its own answer", asked)
    check("a no is a no", ok != 0 and "declined on the unit" in said, said)
    check("and it still runs", version() == first)
    n = len(log())
    ok, asked, said = push([2, 2, 2])
    check("with a yes its own update is taken", ok == 0 and asked, said)
    check("it starts anew after that", wait(r"running from 0x7f0000", 120, n))
    code = wait(r"debug page code (\d+)", 240, n)
    check("and has the same address again", code and code[1] in page)
    # Behind the version stands a number that is another one after each start.
    again = version(90)
    check("with the version that was sent", again.split(" ")[0] == first.split(" ")[0] and again != first, again)
    check("the saved network survived the update", "saved Wi-Fi unavailable" not in log() and "settings restored" in log()[n:])
    status, a = ask("")
    a = gzip.decompress(a) if a[:2] == b"\x1f\x8b" else a
    check("the page itself came along", status == 200 and b"<html" in a[:200].lower(), f"{len(a)} bytes")
    crashes = re.findall(r"panicked[^\n]*|Guru[^\n]*|stack overflow[^\n]*|abort\(\)[^\n]*|no memory(?!: went)[^\n]*", log())
    check("nothing crashed", not crashes, crashes[:3] if crashes else "")
finally:
    subprocess.run(["docker", "kill", f"velo-rs-emulator-{PORT}"], capture_output=True)
    emulator.wait()
if bad:
    print("---- the end of its log")
    print("\n".join(l for l in log().split("\n") if "RX frame dropped" not in l)[-5000:])
    sys.exit(f"something is wrong: {', '.join(bad)}")
print("all well")
