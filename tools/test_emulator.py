#!/usr/bin/env python3
"""Starts the firmware in the emulator and tries what a unit does: draw the screens, answer the web page, take a release and an
update of one's own, and get over crashes.

usage: tools/test_emulator.py MAP.vpak WORK_DIR [PORT]

Needs out/velo-emu.bin (tools/build-emulator.sh), the programs sim, maps and ota (cargo build --release), Docker, mkfs.fat and
mtools. It builds its web page from the current source and needs no files from a unit."""
import contextlib, gzip, hashlib, http.client, json, os, re, shutil, socket, ssl, subprocess, sys, threading, time, urllib.error, urllib.request
from pathlib import Path

if len(sys.argv) < 3:
    sys.exit(__doc__)
ROOT = Path(__file__).resolve().parent.parent
MAP, WORK, PORT = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), sys.argv[3] if len(sys.argv) > 3 else "8180"
UPDATE = WORK / "update"
IMAGE, PAGE, LOG = UPDATE / "velo-fw.bin", UPDATE / "velo-page.bin", WORK / "log.txt"
BOOT = ROOT / "firmware/target/emulator/xtensa-esp32s3-espidf/release/bootloader.bin"
GITHUB = WORK / "github"
UPDATE.mkdir(parents=True, exist_ok=True)
shutil.rmtree(GITHUB, ignore_errors=True)
GITHUB.mkdir()
for old in ("blank.bin", "chip.img", "otadata.bin", "otadata-ota1.bin", "ota1-stock.bin", "update/velo-fw.sig", "update/velo-page.sig"):
    (WORK / old).unlink(missing_ok=True)


def run(*a, **k):
    return subprocess.run([str(x) for x in a], check=True, capture_output=True, text=True, **k).stdout


shutil.copyfile(ROOT / "out/velo-emu.bin", IMAGE)
run(sys.executable, "-I", ROOT / "tools/pack_page.py", ROOT / "crates/web-page/src/page.html", ROOT / "firmware/Cargo.toml", PAGE)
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



def newer(version):
    """The same program and page as in UPDATE, but with this version."""
    d = bytearray((ROOT / "out/velo-emu.bin").read_bytes())
    d[48:80] = version.encode().ljust(32, b"\0")
    # The checksum of all segments, at the end of a block of 16 bytes, and the SHA-256.
    at, sum_ = 24, 0xEF
    for _ in range(d[1]):
        n = int.from_bytes(d[at + 4:at + 8], "little")
        for b in d[at + 8:at + 8 + n]:
            sum_ ^= b
        at += 8 + n
    end = at + 16 - at % 16
    d[end - 1] = sum_
    d[end:end + 32] = hashlib.sha256(d[:end]).digest()
    IMAGE.write_bytes(d)
    project = WORK / "Cargo.toml"
    project.write_text(f'version = "{version}"\n')
    run(sys.executable, "-I", ROOT / "tools/pack_page.py", ROOT / "crates/web-page/src/page.html", project, PAGE)


def publish(version):
    """What the workflow does with a release."""
    run(ROOT / "target/release/ota", "sign", UPDATE, cwd=ROOT)
    for f in UPDATE.glob("velo-*-*.bin"):
        shutil.copy(f, GITHUB)
    shutil.copy(next(UPDATE.glob("velo-*.list")), GITHUB)
    (GITHUB / "version.txt").write_text(version)


began, bad = time.time(), []
# The unit has signed its certificate itself.
ANY = ssl._create_unverified_context()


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
        with urllib.request.urlopen(q, timeout=seconds, context=ANY) as r:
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


def press(*keys):
    """The unit's own buttons, as its second processor reports them: 1 is the left one, 2 the right one; several are pressed at
    the same time. The zeros mean nothing: the first bytes of all are lost. Nothing may be sent during a restart, or the
    emulated port hangs."""
    said = b""
    for key in keys:
        f = bytes([0xA5, 12, 0x6F, 0x1F, 2, 16, 0x49, key, 0, 0, 0, 0, 1, 0])
        crc = 0
        for b in f:
            crc ^= b << 8
            for _ in range(8):
                crc = (crc << 1 ^ 0x1021 if crc & 0x8000 else crc << 1) & 0xFFFF
        said += f + crc.to_bytes(2, "little")
    buttons.sendall(bytes(300) + said + bytes(300))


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


def follow(line):
    """Runs a command of the manual where the release lies, and says yes to whatever the unit asks. What the command prints."""
    r = subprocess.Popen(line.replace("https://192.168.1.50/123456/", page), shell=True, cwd=UPDATE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    for _ in range(60):
        with contextlib.suppress(subprocess.TimeoutExpired):
            return r.communicate(timeout=3)[0]
        press(2)
    r.kill()
    return "no answer"


def processors():
    """What both processors are doing, from the emulator's own console: with its watchdogs off, a unit that stands still says
    nothing itself."""
    seen = []
    with contextlib.suppress(OSError), socket.create_connection(("127.0.0.1", int(PORT) + 2000), 5) as s:
        s.settimeout(0.5)
        for _ in range(6):
            s.sendall(b"info registers -a\n")
            text = b""
            with contextlib.suppress(TimeoutError):
                while d := s.recv(1 << 16):
                    text += d
            # A return address has the size of the caller's window in its two highest bits.
            seen += [(cpu.decode(), int(pc, 16), int(a0, 16) & 0x3FFFFFFF | 0x40000000)
                     for cpu, pc, a0 in re.findall(rb"CPU#(\d).*?\sPC=(\w+).*?\sA00=(\w+)", text, re.S)]
    if not seen:
        return "the emulator's console does not answer"
    names = subprocess.run(["docker", "run", "--rm", "-v", f"{BOOT.parent}:/o:ro", "velo-rs-build:idf5.5.6", "sh", "-c", '. /opt/rust/export-esp.sh > /dev/null 2>&1; '
                            'xtensa-esp32s3-elf-addr2line -pfC -e /o/velo-fw "$@"', "sh", *(hex(a) for _, *at in seen for a in at)], capture_output=True, text=True).stdout.splitlines()
    return "\n".join(f"processor {cpu}: {pc} from {a0}" for (cpu, *_), pc, a0 in zip(seen, names[::2], names[1::2]))


def crash():
    """Lets the first processor go on at address 0, where there is no program, with the emulator's debugger."""
    def console(line):
        with socket.create_connection(("127.0.0.1", int(PORT) + 2000), 5) as s:
            s.sendall(line)
            time.sleep(1)

    console(b"gdbserver tcp:0.0.0.0:7002\n")
    with contextlib.suppress(OSError), socket.create_connection(("127.0.0.1", int(PORT) + 3000), 10) as s:
        s.settimeout(5)
        for said in (b"?", b"P0=00000000", b"c", b"D"):
            s.sendall(b"+$%s#%02x" % (said, sum(said) % 256))
            if said not in (b"c", b"D"):
                s.recv(4096)
            time.sleep(0.5)
    console(b"gdbserver none\n")


emulator = subprocess.Popen([ROOT / "tools/emulate.sh", WORK / "blank.bin", WORK / "otadata-ota1.bin", IMAGE, WORK, "900"],
                            env=dict(os.environ, PORT=PORT, REBOOT=" ", NRF=str(int(PORT) + 1000), MON=str(int(PORT) + 2000), GDB=str(int(PORT) + 3000), PLAIN=str(int(PORT) + 4000)), stdout=open(LOG, "wb"), stderr=subprocess.STDOUT)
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
    code = wait(r"web page code (\d+)", 90)
    page = f"https://127.0.0.1:{PORT}/{code[1] if code else 0}/"
    first = version()
    check("the web page answers", first, first)
    wrong = page
    page = f"https://127.0.0.1:{PORT}/000000/"
    check("but not with a wrong code", ask("state")[0] not in (0, 200), ask("state")[0])
    page = wrong
    certificate = ssl.get_server_certificate(("127.0.0.1", int(PORT)))
    c = http.client.HTTPConnection("127.0.0.1", int(PORT) + 4000, timeout=20)
    c.request("GET", page[page.index("/", 9):] + "version")
    r = c.getresponse()
    check("the address without https leads to the one with it", (r.status, r.headers["Location"]) == (307, f"https://127.0.0.1{page[page.index('/', 9):]}version"), r.headers["Location"])
    c, times = http.client.HTTPSConnection("127.0.0.1", int(PORT), timeout=20, context=ANY), []
    for _ in range(20):
        t = time.time()
        c.request("GET", page[page.index("/", 9):] + "version", headers={"Connection": "keep-alive"})
        right = c.getresponse().read().decode().startswith(first[:12])
        times.append(time.time() - t if right and c.sock else 99)
    check("a browser agrees on the encryption once and then asks quickly", max(times[1:]) < 1, f"{times[0] * 1000:.0f} ms, then {sum(times[1:]) / 19 * 1000:.0f} ms")
    c.close()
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
    # The emulated port can keep what it gets until more follows, so press as often as it takes.
    n, together = len(log()), None
    for _ in range(10):
        press(1, 2)
        if together := wait(r"left and right \d+ ms apart, together the power button", 3, n):
            break
    check("left and right together are a press of the power button", together)
    for command in ("page", "push"):
        ok, asked, said = push([1], command)
        check(f"the unit can decline {command} before transfer", asked and ok != 0 and "declined on the unit" in said and "Upload approved" not in said, said)
    ok, asked, said = push([2, 1])
    check("installation needs its own answer", asked)
    check("a no is a no", ok != 0 and "declined on the unit" in said, said)
    check("and it still runs", version() == first)

    def restarted(before, n, number=first.split(" ")[0]):
        check("it starts anew after that", wait(r"running from 0x7f0000", 120, n))
        code = wait(r"web page code (\d+)", 240, n)
        check("and has the same address again", code and code[1] in page)
        check("and the same certificate, so that a browser does not ask again", version() and ssl.get_server_certificate(("127.0.0.1", int(PORT))) == certificate)
        # Behind the version stands a number that is another one after each start.
        again = version(90)
        check("with the version that was sent", again.split(" ")[0] == number and again != before, again)
        check("the saved network survived the update", "saved Wi-Fi unavailable" not in log() and "settings restored" in log()[n:])
        return again

    def shown():
        status, a = ask("")
        return (gzip.decompress(a) if a[:2] == b"\x1f\x8b" else a) if status == 200 else b""

    # A release: signed once, and then sent by people who have no key.
    check("without its web page, the unit says how to send it", b"velo-page.sig" in shown())
    run(ROOT / "target/release/ota", "sign", UPDATE, cwd=ROOT)
    firmware, web = re.findall(r"^ *(curl .*)$", (ROOT / "docs/MANUAL.md").read_text(), re.M)
    n = len(log())
    said = follow(firmware)
    check("a release is taken with the command of the manual", said and "signature" not in said and "declined" not in said, said)
    first = restarted(first, n)
    said = follow(web)
    a = shown()
    check("and its web page with the other one", b"<html" in a[:200].lower(), f"{said}: {len(a)} bytes")
    # A build of one's own: signed with the key in this folder.
    for file in UPDATE.glob("*.sig"):
        file.unlink()
    run(sys.executable, "-I", ROOT / "tools/pack_page.py", ROOT / "crates/web-page/src/page.html", ROOT / "firmware/Cargo.toml", PAGE)
    n = len(log())
    ok, asked, said = push([2, 2, 2])
    check("with a yes its own update is taken", ok == 0 and asked, said)
    restarted(first, n)
    a = shown()
    check("the page itself came along", b"<html" in a[:200].lower(), f"{len(a)} bytes")

    # The newest release from the internet. The unit asks only when somebody opens the page for it.
    def order(row):
        status = ask(f"input?touch=0,0;239,{row}", b"")[0]
        assert status == 200, f"the unit did not take the order: {status}"

    # What it asked for tells more than its log, whose last line may wait in the emulator until the next one comes.
    def asked(pattern, seconds=0, before=0):
        """How often it has asked for this, once that is more than before or the time is over."""
        end = time.time() + seconds
        while True:
            n = len(re.findall(pattern, (GITHUB / "asked.txt").read_text() if (GITHUB / "asked.txt").exists() else ""))
            if n > before or time.time() > end:
                return n
            time.sleep(0.5)

    number = first.split(" ")[0]
    listed, files = r"/files/velo-\w+\.list", r"/files/velo-(fw|page)"
    check("so far it has not asked for a release", asked("/") == 0)
    order(312)
    check("without any release it goes on", asked("/latest/", 60) == 1 and version().startswith(number))
    time.sleep(3)
    publish(number)
    order(312)
    check("it finds the newest release", asked(listed, 60) == 1)
    time.sleep(3)
    order(311)
    time.sleep(3)
    check("which is the one it has, so it does not fetch it", asked(files) == 0)
    *head, last = number.split(".")
    number = ".".join([*head, str(int(last) + 1)])
    newer(number)
    publish(number)
    n = len(log())
    order(312)
    check("it finds a newer one", asked(listed, 60, 1) == 2)
    time.sleep(3)
    order(311)
    time.sleep(3)
    check("and waits for a yes", asked(files) == 0)
    for _ in range(20):
        press(2)
        if asked(files, 2):
            break
    check("it fetches its page and its firmware", asked("/files/velo-page", 60) and asked("/files/velo-fw", 60))
    check("and goes on where it broke off", asked(r"/files/velo-fw[^\n]* bytes=[1-9]", 120, 2) >= 3, asked(r"/files/velo-fw"))
    restarted(first, n, number)
    a = shown()
    check("the page is the new one, without sending it", b"<html" in a[:200].lower() and ask("parts")[1].split()[1:] == [number.encode(), b"there"], ask("parts")[1])
    crashes = re.findall(r"panicked[^\n]*|Guru[^\n]*|stack overflow[^\n]*|abort\(\)[^\n]*|no memory(?!: went)[^\n]*", log())
    check("nothing crashed", not crashes, crashes[:3] if crashes else "")
    # From the third crash in a row on it starts without its storage, and after the sixth it leaves the unit to the other firmware.
    for i in range(1, 7):
        n = len(log())
        crash()
        noticed = wait(rf"a restart after a crash, number {i} in a row", 90, n)
        if i < 6:
            up = wait(r"wifi: \d+ network", 120, n)
            maps = "map(s) opened" in log()[n:]
            check(f"after crash {i} it starts {'with' if i < 3 else 'without'} its maps", noticed and up and maps == (i < 3))
        else:
            check("after crash 6 the other firmware's turn has come", noticed and wait("slot 1 is not bootable", 60, n))
finally:
    wrong = bad or sys.exc_info()[0]
    if wrong:
        print("---- both processors", processors(), sep="\n")
    subprocess.run(["docker", "kill", f"velo-rs-emulator-{PORT}"], capture_output=True)
    emulator.wait()
    if wrong:
        lines = log().split("\n")
        rest = [l for l in lines if "RX frame dropped" not in l]
        print(f"---- the end of its log, without {len(lines) - len(rest)} lines about lost network packets", "\n".join(rest)[-5000:], sep="\n")
if bad:
    sys.exit(f"something is wrong: {', '.join(bad)}")
print("all well")
