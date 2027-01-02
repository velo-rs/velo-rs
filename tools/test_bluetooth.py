#!/usr/bin/env python3
"""Pairs the firmware with an iPhone in the emulator. The unit runs its real Bluetooth stack; its radio and the iPhone are
programs in here, made with Google's Bumble. No radio of this computer is used and no real phone, and whoever writes or calls
is made up.

usage: tools/test_bluetooth.py WORK_DIR [SCENARIO...]

Needs out/velo-blue.bin (tools/build-emulator.sh bluetooth), Docker and mkfs.fat. Bumble is fetched the first time and stays in a
volume of Docker. WORK_DIR gets a folder for each scenario, with the unit's log and pictures of its screen. Without a scenario all of
them run, several at a time; it takes about two minutes."""
import concurrent.futures, os, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCENARIOS = "pair", "music", "again", "small", "address", "stranger", "no", "weak", "hidden", "old", "hang", "sensors"
INSIDE = "--inside"
BUMBLE = "bumble==0.0.236"

if len(sys.argv) < 2 or not set(sys.argv[2:]) <= {*SCENARIOS, INSIDE}:
    sys.exit(__doc__)
if INSIDE not in sys.argv:
    WORK = Path(sys.argv[1]).resolve()
    START = WORK / "start"
    START.mkdir(parents=True, exist_ok=True)
    boot = ROOT / "firmware/target/bluetooth/xtensa-esp32s3-espidf/release/bootloader.bin"
    for old in START.iterdir():
        old.unlink()
    for a in ([ROOT / "tools/blank_flash.py", boot, START / "blank.bin"], [ROOT / "tools/install_files.py", START / "blank.bin", START]):
        subprocess.run([str(x) for x in a], check=True, stdout=subprocess.DEVNULL)
    flash = bytearray((START / "blank.bin").read_bytes())
    for at, file in ((0x7F0000, ROOT / "out/velo-blue.bin"), (0xD000, START / "otadata-ota1.bin")):
        d = file.read_bytes()
        flash[at : at + len(d)] = d
    (START / "flash.bin").write_bytes(flash)
    # Keep room for the journal beyond the firmware's 200 MiB storage reserve.
    with open(START / "chip.img", "wb") as f:
        f.truncate(256 << 20)
    subprocess.run(["mkfs.fat", "-F", "32", str(START / "chip.img")], check=True, stdout=subprocess.DEVNULL)

    def inside(name, *what):
        (WORK / name).mkdir(exist_ok=True)
        return subprocess.run(["docker", "run", "--rm", "--entrypoint", "sh", "--name", f"velo-rs-bluetooth-{os.getpid()}-{name}", "-v", f"{ROOT}:/work:ro", "-v", f"{START}:/start:ro",
            "-v", f"{WORK / name}:/emu", "-e", "LEVEL", "-v", os.environ.get("BUMBLE", "velo-rs-bumble") + ":/bumble", "velo-rs-emulator:9.2.2-20261109", "-c",
            'P=/opt/esp/python_env/idf5.5_py3.12_env/bin/python; ' + what[0], "sh", *what[1:]], capture_output=True, text=True)

    r = inside("start", f'[ -d /bumble/bumble ] || $P -m pip install -q --no-warn-conflicts --target /bumble {BUMBLE}')
    if r.returncode:
        sys.exit(r.stderr)
    names = sys.argv[2:] or SCENARIOS
    with concurrent.futures.ThreadPoolExecutor(min(len(names), max(2, os.cpu_count() // 2))) as all:
        results = {n: all.submit(inside, n, 'PYTHONPATH=/bumble exec $P -u /work/tools/test_bluetooth.py --inside "$1"', n) for n in names}
        for n, r in results.items():
            print(r.result().stdout + r.result().stderr, flush=True)
    bad = [n for n, r in results.items() if r.result().returncode]
    sys.exit(f"something is wrong: {', '.join(bad)}" if bad else print("all well"))

import asyncio, contextlib, logging, re, secrets, shutil, ssl, struct, time, urllib.request, zlib
from bumble import hci, smp
from bumble.att import ATT_Error, Attribute
from bumble.controller import Controller, LegacyAdvertiser
from bumble.core import AdvertisingData, ProtocolError, UUID
from bumble.device import Device, DeviceConfiguration, Peer
from bumble.gatt import GATT_CLIENT_CHARACTERISTIC_CONFIGURATION_DESCRIPTOR as SWITCH, Characteristic, CharacteristicValue, Service
from bumble.host import Host
from bumble.keys import MemoryKeyStore
from bumble.link import LocalLink
from bumble.pairing import PairingConfig, PairingDelegate
from bumble.transport.common import AsyncPipeSink, PacketParser

EMU = Path("/emu")
UNIT = hci.Address("24:58:7C:00:00:01", hci.Address.PUBLIC_DEVICE_ADDRESS)
logging.basicConfig(filename=EMU / "radio.txt", filemode="w", level=os.environ.get("LEVEL", "WARNING"), format="%(relativeCreated)d %(name)s %(message)s")
began, bad = time.time(), []


def check(what, right, seen=""):
    print(f"{'ok ' if right else 'BAD'}  {what}{': ' + str(seen)[:200] if seen != '' else ''}  ({time.time() - began:.0f} s)", flush=True)
    if not right:
        bad.append(what)
    return right


# ---- the air, and the radio of the unit ----


class Air(LocalLink):
    def find_le_controller(self, address):
        # Bumble's own does not know addresses that change.
        return next((c for c in self.controllers if getattr(c, "now", None) == address), None) or super().find_le_controller(address)

    def send_acl_data(self, sender, destination, transport, data):
        # Bumble's own takes everybody for one with a random address.
        c, to = sender.le_connections.get(destination), self.find_le_controller(destination)
        if c and to:
            asyncio.get_running_loop().call_soon(to.on_link_acl_data, c.self_address, transport, data)


class Caller(LegacyAdvertiser):
    """Calls with an address that changes, if the unit wants that."""

    @property
    def address(self):
        return self.controller.now if self.own_address_type == hci.OwnAddressType.RESOLVABLE_OR_PUBLIC else super().address

    def start(self):
        c = self.controller
        # A real radio changes it by the clock. Without the key for that it uses the one that never changes.
        c.now = hci.Address.generate_private_address(c.secret) if c.secret else c.public_address
        super().start()
        c.called.append(self.address)


class UnitRadio(Controller):
    """As a real one it recognises somebody behind a changing address, if it was told how."""

    def __init__(self, air, out):
        super().__init__("unit", link=air, public_address=UNIT)
        self.host, self.known, self.deaf = out, [], False
        # The key for its own address, that address, and all it has ever used.
        self.secret, self.now, self.called = None, None, []
        self.le_legacy_advertiser = Caller(self)
        # The unit's stack is made without the new, longer kind of calls.
        self.le_features &= ~hci.LeFeatureMask.LE_EXTENDED_ADVERTISING

    def on_hci_le_add_device_to_resolving_list_command(self, c):
        self.secret = bytes(c.local_irk)
        if not any(bytes(c.peer_identity_address)):
            # Nobody: the entry for calls to everybody.
            return hci.HCI_StatusReturnParameters(hci.HCI_ErrorCode.SUCCESS)
        self.known.append((bytes(c.peer_irk), hci.Address(bytes(c.peer_identity_address), c.peer_identity_address_type)))
        return hci.HCI_StatusReturnParameters(hci.HCI_ErrorCode.SUCCESS)

    def on_hci_le_remove_device_from_resolving_list_command(self, c):
        # Bumble 0.0.236 delivers this as a generic HCI command.
        if len(c.parameters) == 7:
            addr_type, address = c.parameters[0], c.parameters[1:]
            self.known = [(irk, peer) for irk, peer in self.known if (peer.address_type, bytes(peer)) != (addr_type, address)]
            status = hci.HCI_ErrorCode.SUCCESS
        else:
            status = hci.HCI_ErrorCode.INVALID_COMMAND_PARAMETERS_ERROR
        self.send_hci_packet(hci.HCI_Command_Complete_Event(
            num_hci_command_packets=1, command_opcode=c.op_code, return_parameters=hci.HCI_StatusReturnParameters(status),
        ))

    def on_hci_reset_command(self, c):
        self.drop()
        return super().on_hci_reset_command(c)

    def on_hci_le_clear_resolving_list_command(self, _):
        self.known = []
        return hci.HCI_StatusReturnParameters(hci.HCI_ErrorCode.SUCCESS)

    def on_hci_read_remote_version_information_command(self, c):
        self._send_hci_command_status(hci.HCI_COMMAND_STATUS_PENDING, c.op_code)
        # An iPhone's: Bluetooth 5.3, by Apple.
        self.send_hci_packet(hci.HCI_Read_Remote_Version_Information_Complete_Event(status=0, connection_handle=c.connection_handle, version=12, manufacturer_name=0x4C, subversion=1))

    def on_packet(self, packet):
        if self.deaf:
            # A reset is how the host recovers this radio. Until then commands time out.
            if packet[:3] != struct.pack("<BH", hci.HCI_COMMAND_PACKET, hci.HCI_RESET_COMMAND):
                return
            self.deaf = False
        super().on_packet(packet)

    def send_hci_packet(self, p):
        if isinstance(p, hci.HCI_LE_Connection_Complete_Event) and p.status == 0:
            who = smp.AddressResolver(self.known).resolve(p.peer_address) if self.le_address_resolution else None
            shown, none = who or p.peer_address, hci.Address.ANY
            mine = self.now if p.role == hci.Role.PERIPHERAL and self.le_legacy_advertiser.own_address_type == hci.OwnAddressType.RESOLVABLE_OR_PUBLIC else none
            p = hci.HCI_LE_Enhanced_Connection_Complete_Event(status=0, connection_handle=p.connection_handle, role=p.role, peer_address_type=shown.address_type,
                peer_address=shown, local_resolvable_private_address=mine, peer_resolvable_private_address=p.peer_address if who else none,
                connection_interval=24, peripheral_latency=0, supervision_timeout=72, central_clock_accuracy=1)
        if isinstance(p, hci.HCI_AclDataPacket) and len(p.data) > 251:
            for i in range(0, len(p.data), 251):
                d = p.data[i : i + 251]
                super().send_hci_packet(hci.HCI_AclDataPacket(p.connection_handle, 1 if i else 2, 0, len(d), d))
            return
        super().send_hci_packet(p)

    def gone(self):
        self.drop()
        self.link.remove_controller(self)

    def drop(self):
        """The radio is off: whoever was connected notices it after a while."""
        for c in list(self.le_connections.values()):
            other = self.link.find_le_controller(c.peer_address)
            for d in [d for d in (other.le_connections.values() if other else []) if d.peer_address == c.self_address]:
                other.on_le_disconnected(d, hci.HCI_ErrorCode.CONNECTION_TIMEOUT_ERROR)
        self.le_connections.clear()
        self.le_legacy_advertiser.stop()


# ---- the unit ----


class Unit:
    def __init__(self, air):
        self.air, self.radio, self.lines, self.emulator, self.keys = air, None, [], None, None
        # All the addresses it has ever called with.
        self.called = []
        self.changed = asyncio.Event()

    async def serve(self):
        async def line(reader, writer):
            class Out:
                def on_packet(self, p):
                    if not writer.is_closing():
                        writer.write(p)

            self.radio = r = UnitRadio(self.air, Out())
            r.called = self.called
            parser = PacketParser(r)
            with contextlib.suppress(OSError):
                while d := await reader.read(4096):
                    parser.feed_data(d)
            r.gone()
            self.radio = None if self.radio is r else self.radio
            writer.close()

        await asyncio.start_server(line, "0.0.0.0", 7200)

    async def start(self, fresh=True):
        if fresh:
            shutil.copyfile("/start/flash.bin", EMU / "flash.bin")
            shutil.copyfile("/start/chip.img", EMU / "chip.img")
        self.emulator = await asyncio.create_subprocess_exec("/opt/qemu/bin/qemu-system-xtensa", "-nographic", "-serial", "mon:stdio", "-serial", "tcp:127.0.0.1:7000,server=on,wait=off",
            "-machine", "esp32s3", "-m", "8M", "-global", "driver=ssi_psram,property=is_octal,value=true", "-nic", "user,model=open_eth,hostfwd=tcp:127.0.0.1:8080-:443",
            "-drive", "file=/emu/chip.img,if=sd,format=raw", "-drive", "file=/emu/flash.bin,if=mtd,format=raw", "-global", "driver=timer.esp32s3.timg,property=wdt_disable,value=true",
            stdin=asyncio.subprocess.DEVNULL, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.STDOUT)
        asyncio.create_task(self.read(self.emulator.stdout))
        n = len(self.lines)
        if not await self.says(r"web page code", 90, n):
            return False
        for _ in range(60):
            if self.emulator.returncode is not None:
                return False
            if await self.ask("version"):
                break
            await asyncio.sleep(0.5)
        else:
            return False
        try:
            _, self.keys = await asyncio.open_connection("127.0.0.1", 7000)
        except OSError as e:
            print(f"The emulated button port could not be opened: {e}", flush=True)
            return False
        self.began = time.time() - 2
        return True

    async def stop(self):
        if self.keys is not None:
            self.keys.close()
            self.keys = None
        if self.emulator is not None:
            with contextlib.suppress(ProcessLookupError):
                self.emulator.kill()
            await self.emulator.wait()
        await asyncio.sleep(0.5)

    async def read(self, out):
        with open(EMU / "log.txt", "a") as f:
            while d := await out.readline():
                t = d.decode(errors="replace").replace("\r", "").rstrip("\n")
                self.lines.append(t)
                f.write(f"{time.time() - began:7.1f} {t}\n")
                f.flush()
                self.changed.set()

    @property
    def now(self):
        return len(self.lines)

    async def says(self, pattern, seconds=15, since=0):
        """Waits for a line of its log."""
        end = time.time() + seconds
        while True:
            for t in self.lines[since:]:
                if m := re.search(pattern, t):
                    return m
            since = max(since, len(self.lines))
            left = end - time.time()
            if left <= 0 or (self.emulator and self.emulator.returncode is not None):
                return None
            self.changed.clear()
            with contextlib.suppress(asyncio.TimeoutError):
                await asyncio.wait_for(self.changed.wait(), min(left, 1))

    async def hears(self, pattern, seconds=15, since=0):
        return await self.says("^heard: " + pattern, seconds, since)

    async def ask(self, path, post=False):
        def go():
            with contextlib.suppress(OSError):
                with urllib.request.urlopen(urllib.request.Request("https://127.0.0.1:8080/100001/" + path, method="POST" if post else "GET"), timeout=5, context=ssl._create_unverified_context()) as r:
                    return r.read()
            return b""

        return await asyncio.to_thread(go)

    async def touch(self, *way):
        for x, y in way:
            await self.ask(f"input?touch={x},{y}", True)
            await asyncio.sleep(0.05)
        await self.ask("input?touch=", True)
        await asyncio.sleep(0.5)

    async def press(self, key):
        """A button of the unit itself, as its second processor reports it: 1 is the left one, 2 the right one."""
        f = bytes([0xA5, 12, 0x6F, 0x1F, 2, 16, 0x49, key, 0, 0, 0, 0, 1, 0])
        crc = 0
        for b in f:
            crc ^= b << 8
            for _ in range(8):
                crc = (crc << 1 ^ 0x1021 if crc & 0x8000 else crc << 1) & 0xFFFF
        self.keys.write(bytes(300) + f + crc.to_bytes(2, "little") + bytes(300))
        await self.keys.drain()
        await asyncio.sleep(0.6)

    async def picture(self, name):
        """What is on its screen, as WORK_DIR/name.png."""
        d = await self.ask("screen")
        px = b"".join(n * bytes([(c >> 11) * 255 // 31, (c >> 5 & 63) * 255 // 63, (c & 31) * 255 // 31]) for n, c in struct.iter_unpack("<BH", d))
        if len(px) == 240 * 320 * 3:
            rows = b"".join(b"\0" + px[i : i + 720] for i in range(0, len(px), 720))
            part = lambda kind, d: struct.pack(">I", len(d)) + kind + d + struct.pack(">I", zlib.crc32(kind + d))
            (EMU / f"{name}.png").write_bytes(b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", 240, 320, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(rows)) + part(b"IEND", b""))

    # ---- what its rider does ----

    async def go_home(self):
        """To the home screen from anywhere: the cross closes all pages, and the bar of a riding page opens it."""
        # Nothing opens before the logo is gone.
        await asyncio.sleep(max(0, self.began + 5 - time.time()))
        await self.touch((225, 22))
        await self.touch((20, 8))

    async def open_phone(self):
        """The page for the phone. While none is paired, "Do not disturb" in the control centre leads there."""
        await self.go_home()
        # The control centre is for riding: it comes up on a riding page.
        await self.touch((225, 22))
        await self.touch((120, 316), (120, 290), (120, 250), (120, 210), (120, 170))
        await self.touch((206, 232))

    async def open_sensors(self):
        await self.go_home()
        await self.touch((62, 284))

    async def pair(self):
        """The button is lower down when the page has something to say."""
        for y in (112, 130, 150, 190, 230, 270):
            await self.touch((120, y))
            for _ in range(8):
                # It lets itself be found by everybody.
                if self.radio and self.radio.le_legacy_advertiser.enabled and self.radio.le_legacy_advertiser.advertising_data[:3] == b"\x02\x01\x06":
                    return
                await asyncio.sleep(0.1)


# ---- the iPhone ----

TEXTS, CALLS, WHATSAPP = "com.apple.MobileSMS", "com.apple.mobilephone", "net.whatsapp.WhatsApp"
NAMES = {TEXTS: "Messages", CALLS: "Phone", WHATSAPP: "WhatsApp"}
ADDED, CHANGED, REMOVED = 0, 1, 2
SILENT, OLD = 1, 4
# A call can be answered and declined.
ACTS = 8 | 16
INCOMING, MISSED, SOCIAL = 1, 2, 4
NOTICES = UUID("7905F431-B5CE-4E99-A40F-4B1E122D00D0")


class Notices:
    """Its notifications, as Apple's specification of them says."""

    def __init__(self, phone):
        self.phone, self.held, self.last, self.asked, self.done = phone, {}, 0, [], []
        self.after_subscribe = None
        C = Characteristic
        self.source = C("9FBF120D-6301-42D9-8C58-25E699A21DBD", C.Properties.NOTIFY, C.READABLE, b"")
        self.control = C("69D1D8F3-45E1-49A8-9821-9BBDFDAAD9D9", C.Properties.WRITE, C.WRITEABLE | C.WRITE_REQUIRES_AUTHENTICATION, CharacteristicValue(write=self.on_control))
        self.data = C("22EAC6E9-24D6-4BB5-BE44-B36ACE7C7BFB", C.Properties.NOTIFY, C.READABLE, b"")
        self.source.on("subscription", self.on_switch)

    def show(self):
        server = self.phone.device.gatt_server
        n = len(server.attributes)
        server.add_service(Service(NOTICES, [self.source, self.control, self.data]))
        for a in server.attributes[n:]:
            if a.type == SWITCH:
                a.permissions |= Attribute.WRITE_REQUIRES_AUTHENTICATION

    def on_switch(self, connection, on, _):
        if on:
            # What is there already comes in one go.
            for uid, (app, kind, *_) in self.held.items():
                self.tell(ADDED, OLD, kind, uid)
            if self.after_subscribe is not None:
                send, self.after_subscribe = self.after_subscribe, None
                send()

    def tell(self, event, flags, kind, uid):
        if c := self.phone.connection:
            asyncio.create_task(self.phone.device.notify_subscriber(c, self.source, struct.pack("<BBBBI", event, flags, kind, 1, uid)))

    def post(self, app, title, text, kind=SOCIAL, flags=0, subtitle=""):
        self.last += 1
        self.held[self.last] = (app, kind, title, subtitle, text)
        self.tell(ADDED, flags | (ACTS if kind == INCOMING else 0), kind, self.last)
        return self.last

    def remove(self, uid):
        self.tell(REMOVED, 0, self.held.pop(uid)[1], uid)

    async def changed(self, there):
        """The rider allows it, or takes that back: the service comes or goes, and the iPhone says that something has changed."""
        server = self.phone.device.gatt_server
        if there:
            self.show()
        else:
            at = next(s.handle for s in server.services if s.uuid == NOTICES)
            server.services = [s for s in server.services if s.uuid != NOTICES]
            server.attributes = [a for a in server.attributes if a.handle < at]
            server.attributes_by_handle = {a.handle: a for a in server.attributes}
        await self.phone.device.indicate_subscribers(self.phone.device.gatt_service.service_changed_characteristic, b"\x01\x00\xff\xff")

    async def on_control(self, connection, d):
        self.asked.append(d)
        part = lambda what, t, most=9999: bytes([what]) + struct.pack("<H", len(t.encode()[:most])) + t.encode()[:most]
        if d[0] == 0:
            uid = int.from_bytes(d[1:5], "little")
            if uid not in self.held:
                raise ATT_Error(0xA2)
            app, _, *texts = self.held[uid]
            out, i = d[:5], 5
            while i < len(d):
                if d[i] in (1, 2, 3):
                    out += part(d[i], texts[d[i] - 1], int.from_bytes(d[i + 1 : i + 3], "little"))
                    i += 3
                else:
                    out += part(d[i], app if d[i] == 0 else "")
                    i += 1
        elif d[0] == 1:
            app, what = d[1:].split(b"\0", 1)
            if app.decode() not in NAMES:
                raise ATT_Error(0xA2)
            out = b"\x01" + app + b"\0" + b"".join(part(w, NAMES[app.decode()]) for w in what)
        elif d[0] == 2:
            uid = int.from_bytes(d[1:5], "little")
            if self.held.get(uid, (0, 0))[1] != INCOMING:
                raise ATT_Error(0xA3)
            self.done.append((uid, d[5]))
            return self.remove(uid)
        else:
            raise ATT_Error(0xA0)
        room = connection.att_mtu - 3

        async def answer():
            for i in range(0, len(out), room):
                await self.phone.device.notify_subscriber(connection, self.data, out[i : i + room])

        asyncio.create_task(answer())


class Player:
    """Its music, as Apple's specification of the media service says."""

    TRACKS = ("Morning on the pass", "The Lanterns"), ("Zürich by night", "Café Sonata")

    def __init__(self, phone):
        self.phone, self.track, self.playing, self.volume, self.told, self.pressed = phone, 0, 0, 8, set(), []
        C, write = Characteristic, Characteristic.Properties.WRITE | Characteristic.Properties.NOTIFY
        safe = C.READABLE | C.WRITEABLE | C.WRITE_REQUIRES_AUTHENTICATION
        self.keys = C("9B3C81D8-57B1-4A8A-B8DF-0E56F7CA51C2", write, safe, CharacteristicValue(write=self.on_key))
        self.update = C("2F7CABCE-808D-411F-9A0C-BB92BA96C102", write, safe, CharacteristicValue(write=self.on_update))
        self.more = C("C6B2F38C-23AB-46D8-A6AB-A3A870BBD5D7", C.Properties.READ | C.Properties.WRITE, safe, b"")
        self.keys.on("subscription", lambda c, on, _: on and self.send(self.keys, bytes(range(7))))
        server = phone.device.gatt_server
        n = len(server.attributes)
        server.add_service(Service(UUID("89D3502B-0F36-433A-8EF4-C502AD55F8DC"), [self.keys, self.update, self.more]))
        for a in server.attributes[n:]:
            if a.type == SWITCH:
                a.permissions |= Attribute.WRITE_REQUIRES_AUTHENTICATION

    def send(self, what, d):
        if c := self.phone.connection:
            asyncio.create_task(self.phone.device.notify_subscriber(c, what, d))

    def tell(self, *what):
        title, artist = self.TRACKS[self.track]
        now = {(2, 0): artist, (2, 2): title, (2, 3): "214.0", (0, 1): f"{self.playing},{self.playing}.0,12.5", (0, 2): str(self.volume / 16)}
        for w in what:
            if w in self.told:
                self.send(self.update, bytes([*w, 0]) + now[w].encode())

    async def on_update(self, _, d):
        new = [(d[0], w) for w in d[1:]]
        self.told |= set(new)
        self.tell(*new)

    async def on_key(self, _, d):
        self.pressed.append(d[0])
        if d[0] == 2:
            self.playing ^= 1
            self.tell((0, 1))
        elif d[0] in (3, 4):
            self.track ^= 1
            self.tell((2, 0), (2, 2))
        elif d[0] in (5, 6):
            self.volume += 1 if d[0] == 5 else -1
            self.tell((0, 2))
        else:
            raise ATT_Error(0xA1)


class Owner(PairingDelegate):
    """Who holds the iPhone."""

    def __init__(self, phone, io=PairingDelegate.DISPLAY_OUTPUT_AND_YES_NO_INPUT):
        super().__init__(io)
        self.phone = phone

    async def compare_numbers(self, number, digits):
        self.phone.number.set_result(number)
        return await self.phone.says


class Iphone:
    """One that hides behind changing addresses and connects as an iPhone does."""

    def __init__(self, air, name="iPhone", number=1, shy=False, **pairing):
        at = hci.Address(f"C0:9F:42:00:00:{number:02X}", hci.Address.PUBLIC_DEVICE_ADDRESS)
        self.radio = Controller(name, link=air, public_address=at)
        self.radio.le_acl_data_packet_length = 251
        self.device = Device(config=DeviceConfiguration(name=name, address=hci.Address(f"F0:00:00:00:00:{number:02X}"), irk=secrets.token_bytes(16), le_privacy_enabled=True, le_rpa_timeout=0),
                             host=Host(self.radio, AsyncPipeSink(self.radio)))
        self.device.keystore = MemoryKeyStore()
        io = pairing.pop("io", PairingDelegate.DISPLAY_OUTPUT_AND_YES_NO_INPUT)
        self.device.pairing_config_factory = lambda _: PairingConfig(delegate=Owner(self, io), identity_address_type=PairingConfig.AddressType.PUBLIC, **pairing)
        self.connection, self.left, self.asked_to_be_safe = None, None, 0
        self.player = Player(self)
        self.notices = Notices(self)
        if not shy:
            self.notices.show()
        self.fresh()

    def fresh(self):
        loop = asyncio.get_running_loop()
        self.number, self.says = loop.create_future(), loop.create_future()

    async def on(self):
        await self.device.power_on()
        return self

    async def look(self, seconds=10):
        """What the unit calls, if it does."""
        seen = asyncio.get_running_loop().create_future()

        def on_advertisement(a):
            # Whoever wants an iPhone's notifications.
            if bytes(NOTICES) in bytes(a.data) and not seen.done():
                seen.set_result(a)

        self.device.on("advertisement", on_advertisement)
        await self.device.start_scanning(legacy=True)
        try:
            return await asyncio.wait_for(seen, seconds)
        except asyncio.TimeoutError:
            return None
        finally:
            await self.device.stop_scanning(legacy=True)
            self.device.remove_listener("advertisement", on_advertisement)

    async def come(self, seconds=20):
        """Connects as soon as it hears the unit, with a new address."""
        there = await self.look(seconds)
        if not there:
            return None
        # What it was told when it was paired.
        await self.device.refresh_resolving_list()
        a = self.device.random_address = hci.Address.generate_private_address(self.device.irk)
        await self.device.send_sync_command(hci.HCI_LE_Set_Random_Address_Command(random_address=a))
        c = self.connection = await self.device.connect(there.address)
        self.left, self.asked_to_be_safe = asyncio.get_running_loop().create_future(), 0
        left = self.left

        def on_left(why):
            self.connection = None
            left.set_result(why)

        def on_asked(_):
            self.asked_to_be_safe += 1

        c.on("disconnection", on_left)
        c.on("security_request", on_asked)
        return c

    async def go(self):
        if self.connection:
            await self.connection.disconnect()

    async def gone(self, seconds):
        """Why the unit has ended the connection, and after how long."""
        t = time.time()
        if not self.left:
            return None, 0
        with contextlib.suppress(asyncio.TimeoutError):
            return await asyncio.wait_for(asyncio.shield(self.left), seconds), time.time() - t
        return None, seconds

    async def read_unit(self):
        """Everything the unit lets be read, by the number of its kind; the code of the refusal where it does not."""
        peer, all = Peer(self.connection), {}
        await asyncio.wait_for(peer.request_mtu(517), 5)
        for s in await peer.discover_services():
            for c in await s.discover_characteristics():
                if c.properties & Characteristic.Properties.READ:
                    try:
                        all[c.uuid.to_hex_str()] = await c.read_value()
                    except ProtocolError as e:
                        all[c.uuid.to_hex_str()] = e.error_code
        return all

    async def pair(self, unit, mine=True, theirs=True, seconds=20, photo=None):
        """Both numbers, and what came of it: None if it is paired."""
        self.fresh()
        n = unit.now
        task = asyncio.create_task(self.connection.pair())
        await asyncio.wait([task, self.number], timeout=seconds, return_when=asyncio.FIRST_COMPLETED)
        here = self.number.result() if self.number.done() else None
        there = None
        if here is not None:
            m = await unit.hears(r"Compare\((\d+)\)", 5, n)
            there = int(m[1]) if m else None
            await asyncio.sleep(1)
            if photo:
                await unit.picture(photo)
            self.says.set_result(mine)
            if theirs is not None:
                await unit.press(2 if theirs else 1)
        try:
            await asyncio.wait_for(task, seconds)
            return here, there, None
        except asyncio.TimeoutError:
            return here, there, "nothing happens"
        except (ProtocolError, asyncio.CancelledError, Exception) as e:
            return here, there, getattr(e, "error_name", "") or repr(e)


# ---- what is tried ----


async def paired(unit, phone, photo=False):
    """The usual way: page, button, number, yes."""
    await unit.open_phone()
    if photo:
        await unit.picture("1-phone")
    await unit.pair()
    if photo:
        await unit.picture("2-pair")
    return bool(await phone.come()) and (await phone.pair(unit))[2] is None and bool(await unit.hears(r"Access\(true\)"))


async def pair(unit, air):
    """It is found, compares a number, is paired, and shows what comes."""
    phone = await Iphone(air).on()
    check("nobody can find it before", not await phone.look(4))
    await unit.open_phone()
    await unit.picture("1-phone")
    await unit.pair()
    await unit.picture("2-pair")
    a = await phone.look()
    if not check("then it calls", a):
        return
    d = a.data
    kinds, flags = d.get(AdvertisingData.COMPLETE_LIST_OF_16_BIT_SERVICE_CLASS_UUIDS), d.get(AdvertisingData.FLAGS)
    check("as an input device that wants an iPhone's notifications", kinds and UUID(0x1812) in kinds and bytes(NOTICES) in bytes(d), d)
    check("to everybody, over the new kind of Bluetooth only", int(flags) == 6, flags)
    await phone.come()
    check("it notices", await unit.hears("Near", 5))
    v = await phone.read_unit()
    check("it says what it is", v.get("2A29") == b"velo-rs" and v.get("2A50") and v.get("2A4A"), v)
    check("but shows its battery and its reports to nobody yet", [v.get(k) for k in ("2A19", "2A4B", "2A4D")] == [5, 5, 5], [v.get(k) for k in ("2A19", "2A4B", "2A4D")])
    here, there, why = await phone.pair(unit, photo="3-number")
    check("both show the same number", here is not None and here == there, f"{here} {there}")
    check("and are paired", why is None and await unit.hears("Paired"), why)
    check("it finds the notifications", await unit.hears(r"Access\(true\)"))
    v = await phone.read_unit()
    check("now its battery can be read", isinstance(v.get("2A19"), bytes) and v["2A19"][0] <= 100, v.get("2A19"))
    check("and that it is no keyboard", isinstance(v.get("2A4B"), bytes) and v["2A4B"][:3] == b"\x06\x00\xff", v.get("2A4B"))
    await unit.picture("4-paired")
    await speak(unit, phone)
    await phone.go()


async def speak(unit, phone):
    """Messages, calls and apps."""
    post, n = phone.notices.post, unit.now
    check("nothing is asked about what was there before", not phone.notices.asked, phone.notices.asked)
    post(TEXTS, "Anna", "Are you nearly there? We are sitting outside, by the lake.")
    check("a message comes up", await unit.hears(r"Message\|Anna\|Are you nearly there\? We are sitting outside, by the lake\.\|false", 10, n))
    await asyncio.sleep(0.7)
    await unit.picture("5-message")
    n = unit.now
    post(TEXTS, "Zoé", "Très long. " * 60, flags=SILENT)
    m = await unit.hears(r"Message\|Zoé\|(Très long.*)\|true", 10, n)
    check("a very long one is cut, and silent if it is there", m, len(m[1]) if m else "")
    n = unit.now
    ring = post(CALLS, "Mum", "Incoming Call", INCOMING)
    check("a call rings, and can be answered", await unit.hears(r"Ring\|Mum\|true", 10, n))
    await asyncio.sleep(0.7)
    await unit.picture("6-call")
    phone.notices.remove(ring)
    check("and stops when it is over", await unit.hears("Gone", 10, n))
    for key, action, what in ((1, 1, "declines"), (2, 0, "answers")):
        n = unit.now
        ring = post(CALLS, "Mum", "Incoming Call", INCOMING)
        await unit.hears(r"Ring\|Mum", 10, n)
        await asyncio.sleep(1)
        await unit.press(key)
        check(f"a button {what} it", await unit.hears(rf"Acted\|{'false' if action else 'true'}\|true", 10, n) and phone.notices.done[-1] == (ring, action), phone.notices.done)
    n = unit.now
    post(WHATSAPP, "Ben", "Coffee at the top?")
    check("another app says its name and is heard at once", await unit.hears(r"App\|WhatsApp", 10, n) and await unit.hears(r"Message\|Ben\|Coffee at the top\?\|false", 10, n))
    # Many at the same time.
    n, uids = unit.now, [post(TEXTS, f"N{i}", f"Text {i}") for i in range(12)]
    last = await unit.hears(r"Message\|N11\|Text 11", 30, n)
    check("twelve at once all arrive", last and all([await unit.hears(rf"Message\|N{i}\|", 1, n) for i in range(12)]))
    for u in uids:
        phone.notices.remove(u)


async def music(unit, air):
    """The unit shows what is playing and has the keys for it, also if the notifications are not allowed."""
    phone = await Iphone(air, shy=True).on()
    await unit.open_phone()
    n, r = await attempt(unit, phone)
    check("it is paired", r[2] is None, r[2])
    check("it hears what is playing", await unit.hears(r"Music\|Morning on the pass\|The Lanterns\|false\|Some\(50\)\|Some\(127\)", 10, n))
    check("though it sees no notifications", await unit.hears(r"Access\(false\)", 10, n))
    await phone.notices.changed(True)
    check("then those come as well", await unit.hears(r"Access\(true\)", 15, n))
    await asyncio.sleep(1)
    # "Music" is the third row.
    await unit.touch((120, 44 + 2 + 46 * 2 + 23))
    await unit.picture("1-music")
    play = (120, 219)
    for at, key, shown in ((play, 2, r"Morning on the pass\|The Lanterns\|true"), ((200, 219), 3, r"Zürich by night\|Café Sonata\|true"), ((200, 294), 5, r"Zürich by night\|Café Sonata\|true\|Some\(56\)")):
        n = unit.now
        await unit.touch(at)
        check(f"key {key} works", await unit.hears(rf"Music\|{shown}", 5, n) and phone.player.pressed[-1:] == [key], phone.player.pressed)
    await unit.picture("2-music")
    # Music and messages at the same time.
    n = unit.now
    for i in range(6):
        phone.notices.post(TEXTS, f"N{i}", f"Text {i}")
        await unit.touch(play)
    check("messages come through meanwhile", all([await unit.hears(rf"Message\|N{i}\|", 10, n) for i in range(6)]))
    check("and every key", phone.player.pressed[-6:] == [2] * 6, phone.player.pressed)
    await phone.go()
    check("it is gone with the iPhone", await unit.hears("Down", 10, n))
    n = unit.now
    await phone.come()
    await phone.connection.encrypt()
    check("and back with it", await unit.hears(r"Music\|Zürich", 10, n))


async def again(unit, air):
    """It comes back by itself: after the iPhone was away, after a restart, and only the right one."""
    phone = await Iphone(air).on()
    for i in range(30):
        phone.notices.post(TEXTS, f"Old {i}", "Yesterday's")
    if not check("it is paired", await paired(unit, phone)):
        return
    await asyncio.sleep(3)
    check("thirty old notifications are left alone", not phone.notices.asked, len(phone.notices.asked))
    for i, what in enumerate(("the iPhone goes away and comes back", "and once more")):
        n = unit.now
        await phone.go()
        down = await unit.hears("Down", 10, n)
        a = await phone.look()
        if i == 1:
            # A new one can arrive in the same burst as the old notifications.
            phone.notices.after_subscribe = lambda: phone.notices.post(TEXTS, "Anna", "Back?")
        await phone.come()
        await phone.connection.encrypt()
        check(what, down and await unit.hears(r"Access\(true\)", 10, n), a and a.data.get(AdvertisingData.FLAGS))
    check("and speaks", await unit.hears(r"Message\|Anna\|Back", 10, n))
    check("its keys are put away", await unit.says("settings saved", 20))
    await asyncio.sleep(1)
    await unit.stop()
    n = unit.now
    phone.notices.after_subscribe = lambda: phone.notices.post(TEXTS, "Anna", "Still there?")
    check("the unit starts anew", await unit.start(fresh=False))
    check("the iPhone finds it again", await phone.come(40))
    await phone.connection.encrypt()
    check("without another question", await unit.hears(r"Access\(true\)", 10, n) and not await unit.hears("Compare", 0, n))
    check("and speaks to it", await unit.hears(r"Message\|Anna\|Still there", 10, n))
    saved = (EMU / "flash.bin").read_bytes()
    keys = [k.ltk.value for _, k in await phone.device.keystore.get_all()]
    check("the key lies nowhere in the open", keys and all(k not in saved and k[::-1] not in saved for k in keys) and phone.device.irk not in saved)


async def small(unit, air):
    """Its messages stay as short as they can be. What does not fit is left out, and nothing hangs."""
    phone = await Iphone(air).on()
    phone.device.gatt_server.max_mtu = 23
    if not check("it is paired", await paired(unit, phone)):
        return
    n = unit.now
    phone.notices.post(WHATSAPP, "Ben", "Coffee at the top?")
    check("an app is heard, though there is no room to ask for its name", await unit.hears(r"Message\|Ben\|Coffee at the top\?", 10, n) and not await unit.hears("App", 1, n))
    phone.notices.post(TEXTS, "Anna", "A longer one, which comes in many pieces, for each of them has twenty bytes.")
    check("and a long message is whole", await unit.hears(r"Message\|Anna\|A longer one, .* twenty bytes\.", 10, n))
    check("only a title is cut", await unit.hears(r"Music\|Morning on the pa\|The Lanterns", 5))
    await asyncio.sleep(32)
    check("it is still there after half a minute", phone.connection is not None)


async def address(unit, air):
    """Its address changes, and only the one that is paired can tell that it is the same unit."""
    phone = await Iphone(air).on()
    if not check("it is paired", await paired(unit, phone)):
        return
    told = [(k.irk.value, a) for a, k in await phone.device.keystore.get_all() if k.irk]
    check("the iPhone was told how to recognise it", told and str(told[0][1]).startswith(str(UNIT)[:17]), [a for _, a in told])
    tell = smp.AddressResolver([(k, UNIT) for k, _ in told])
    seen = []
    for i in range(3):
        n = unit.now
        await phone.go()
        await unit.hears("Down", 10, n)
        a = await phone.look()
        seen.append(a.address)
        if i == 1:
            await unit.says("settings saved", 20)
            await asyncio.sleep(1)
            await unit.stop()
            check("the unit starts anew", await unit.start(fresh=False))
            n = unit.now
        check("it comes back", await phone.come(40))
        await phone.connection.encrypt()
        check("safely", await unit.hears(r"Access\(true\)", 10, n))
    check("another address each time", len({bytes(a) for a in seen}) == 3, seen)
    check("never the one that stays the same", all(bytes(a) != bytes(UNIT) for a in unit.called), len(unit.called))
    check("the iPhone recognises all of them", all(tell.resolve(a) for a in unit.called[1:]))
    check("nobody else does", not any(smp.AddressResolver([(secrets.token_bytes(16), UNIT)]).resolve(a) for a in unit.called))
    check("and there is no name in what it calls", a and b"velo" not in bytes(a.data), a.data)


async def stranger(unit, air):
    """Nobody else gets in, not even somebody with the address of the right one."""
    phone = await Iphone(air).on()
    if not check("the right one is paired", await paired(unit, phone)):
        return
    await phone.go()
    other = await Iphone(air, "Stranger", 9).on()
    n = unit.now
    check("a stranger can connect", await other.come())
    v = await other.read_unit()
    check("sees nothing", [v.get(k) for k in ("2A19", "2A4B", "2A4D")] == [5, 5, 5])
    here, _, why = await other.pair(unit)
    check("cannot pair", here is None and why and "NOT_SUPPORTED" in why, why)
    other.notices.post(TEXTS, "Nobody", "Do you hear me?")
    why, after = await other.gone(20)
    check("and is sent away", why is not None and other.asked_to_be_safe, f"{why} after {after:.0f} s")
    check("unheard", not await unit.hears("Up|Message|Compare|Paired|Forgotten", 0, n))
    n = unit.now
    check("the right one still can", await phone.come())
    await phone.connection.encrypt()
    check("and is heard", await unit.hears(r"Access\(true\)", 10, n))
    await phone.go()
    # The rider removes the unit from the iPhone, and then taps it again.
    phone.device.keystore.all_keys.clear()
    n = unit.now
    await phone.come()
    why = (await phone.pair(unit))[2]
    check("one that has forgotten the unit is not paired just like that", why and "NOT_SUPPORTED" in why, why)
    check("but the rider is told", await unit.hears("Forgotten", 20, n))
    await unit.picture("forgotten")


async def attempt(unit, phone, **k):
    n = unit.now
    await unit.pair()
    if not check("it can be found", await phone.come()):
        return n, (None, None, "not found")
    return n, await phone.pair(unit, **k)


async def no(unit, air):
    """Whoever says no, or nothing, is not paired."""
    await unit.open_phone()
    phone = await Iphone(air).on()
    n, r = await attempt(unit, phone, theirs=False)
    check("the rider says no", r[2] and not await unit.hears("Paired", 1, n), r[2])
    await phone.gone(5)
    await unit.picture("rider")
    n, r = await attempt(unit, phone, mine=False)
    check("the iPhone says no", r[2] and await unit.hears(r"Failed\(Declined\)", 5, n), r[2])
    await phone.gone(5)
    n, r = await attempt(unit, phone, theirs=None, seconds=40)
    check("the rider says nothing", r[2] and not await unit.hears("Paired", 1, n), r[2])
    await phone.gone(5)
    await unit.picture("nobody")
    n, r = await attempt(unit, phone)
    check("and after all that it still works", r[2] is None and await unit.hears(r"Access\(true\)", 10, n), r[2])


async def weak(unit, air):
    """Nothing less than comparing numbers will do."""
    await unit.open_phone()
    io = PairingDelegate
    for what, k in (("one that can show nothing", {"io": io.NO_OUTPUT_NO_INPUT}), ("one that asks for digits", {"io": io.KEYBOARD_INPUT_ONLY}), ("one that only shows digits", {"io": io.DISPLAY_OUTPUT_ONLY}),
                    ("the old way of pairing", {"sc": False}), ("one that does not mind who is in between", {"mitm": False, "io": io.NO_OUTPUT_NO_INPUT})):
        other = await Iphone(air, "Other", 7, **k).on()
        n, r = await attempt(unit, other)
        check(f"{what} is refused, and the rider hears why", await unit.hears(r"Failed\(Weak\)", 5, n) and not await unit.hears("Paired", 1, n), r[2])
        check("and sent away", (await other.gone(5))[0] is not None)
    await unit.picture("weak")
    # What such a one has got is worth nothing later.
    phone = await Iphone(air).on()
    n, r = await attempt(unit, phone)
    check("the right one is paired", r[2] is None and await unit.hears(r"Access\(true\)", 10, n), r[2])


async def hidden(unit, air):
    """The rider allows the notifications on the iPhone only later, takes that back, and allows it again."""
    phone = await Iphone(air, shy=True).on()
    await unit.open_phone()
    n, r = await attempt(unit, phone)
    check("it is paired, but sees no notifications", r[2] is None and await unit.hears(r"Access\(false\)", 10, n), r[2])
    await asyncio.sleep(0.7)
    await unit.picture("hint")
    # So long that it would only look again after ten seconds.
    for what in ("allowed", "allowed again"):
        n, t = unit.now, time.time()
        await phone.notices.changed(True)
        check(what, await unit.hears(r"Access\(true\)", 15, n), f"{time.time() - t:.1f} s")
        phone.notices.post(TEXTS, "Anna", what)
        check("it hears", await unit.hears(rf"Message\|Anna\|{what}", 10, n))
        n = unit.now
        await phone.notices.changed(False)
        check("taken back", await unit.hears(r"Access\(false\)", 10, n))


async def old(unit, air):
    """The unit forgets the iPhone, but not the other way round: it can be paired again at once."""
    phone = await Iphone(air).on()
    if not check("it is paired", await paired(unit, phone)):
        return
    # Down to the end of the page, "Forget iPhone", and once more after the question.
    for _ in range(3):
        await unit.touch((120, 290), (120, 200), (120, 100), (120, 60))
    await unit.picture("end")
    await unit.touch((120, 290))
    await unit.picture("forget")
    await unit.touch((120, 220))
    check("it is forgotten", (await phone.gone(5))[0] is not None)
    await unit.picture("forgotten")
    # The unit has another secret now, so it does not look like the one that the iPhone still knows.
    n, r = await attempt(unit, phone)
    check("it is paired again", r[2] is None and await unit.hears(r"Access\(true\)", 10, n), r[2])
    n = unit.now
    await phone.go()
    check("and comes back", await phone.come())
    await phone.connection.encrypt()
    check("with the new keys", await unit.hears(r"Access\(true\)", 10, n))


async def hang(unit, air):
    """Its radio does not answer for a while. It starts it anew and can be found again."""
    phone = await Iphone(air).on()
    if not check("it is paired", await paired(unit, phone)):
        return
    for _ in range(2):
        n = unit.now
        unit.radio.deaf = True
        await phone.go()
        if not check("it resets the unresponsive controller", await unit.says("the radio starts anew", 15, n)):
            return
        check("the radio starts listening again", await unit.says("bluetooth: on", 10, n) and not unit.radio.deaf)
        check("and is there again", await phone.come(30))
        await phone.connection.encrypt()
        check("with its keys", await unit.hears(r"Access\(true\)", 10, n))


class Strap:
    """A heart rate strap. Some ask for a safe connection, though nobody needs one."""

    def __init__(self, air, number, asks=None):
        self.name, self.asks, self.failed = f"Strap {number}", asks, []
        self.radio = Controller(self.name, link=air)
        self.device = Device(config=DeviceConfiguration(name=self.name, address=hci.Address(f"C4:00:00:00:00:{number:02X}")), host=Host(self.radio, AsyncPipeSink(self.radio)))
        self.device.keystore = MemoryKeyStore()
        self.device.pairing_config_factory = lambda _: PairingConfig(**asks)
        self.beat = Characteristic(UUID(0x2A37), Characteristic.Properties.NOTIFY, Characteristic.READABLE, b"")
        self.device.add_service(Service(UUID(0x180D), [self.beat]))
        self.device.on("connection", self.on_connection)

    def on_connection(self, c):
        c.on("pairing_failure", self.failed.append)
        if self.asks is not None:
            self.device.request_pairing(c)

    async def on(self):
        await self.device.power_on()
        D = AdvertisingData
        self.call = bytes(D([(D.FLAGS, b"\x06"), (D.COMPLETE_LIST_OF_16_BIT_SERVICE_CLASS_UUIDS, struct.pack("<H", 0x180D)), (D.COMPLETE_LOCAL_NAME, self.name.encode())]))
        await self.device.start_advertising(auto_restart=True, advertising_data=self.call)
        asyncio.create_task(self.beats())
        return self

    async def beats(self):
        while True:
            await self.device.notify_subscribers(self.beat, bytes([0, 120]))
            await asyncio.sleep(0.5)


async def sensors(unit, air):
    """Four straps keep sending measurements beside a paired iPhone."""
    phone = await Iphone(air).on()
    if not check("the iPhone is paired", await paired(unit, phone)):
        return
    io = PairingDelegate
    straps = [await Strap(air, n, a).on() for n, a in ((1, None), (2, {"delegate": io(io.NO_OUTPUT_NO_INPUT), "mitm": False}), (3, {"delegate": io(io.NO_OUTPUT_NO_INPUT), "sc": False, "mitm": False}),
                                                         (4, {"delegate": io(io.DISPLAY_OUTPUT_AND_YES_NO_INPUT)}))]
    await unit.open_sensors()
    await unit.picture("1-sensors")
    await unit.touch((120, 75))
    await asyncio.sleep(6)
    await unit.picture("2-found")
    n = unit.now
    for i, _ in enumerate(straps):
        # Those that are known stand above those that are left.
        since = unit.now
        await unit.touch((120, 99 + 46 * i))
        check(f"strap {i + 1} is connected", await unit.says(f"a sensor is connected, {i + 1} now", 8, since))
        check(f"strap {i + 1} sends measurements", await unit.says("the first measurement", 5, since))
        await asyncio.sleep(1)
    await unit.picture("3-known")
    own = {str(c.peer_address) for s in straps for c in s.radio.le_connections.values()}
    check("and all of them see one that is made up", len(own) == 1 and str(UNIT)[:17] not in str(own), own)
    # Longer than pairing may take: thirty seconds without an answer.
    await asyncio.sleep(35)
    check("all of them go on", not await unit.says("a sensor is gone", 0, n), [s.failed for s in straps])
    check("the iPhone stays connected beside all four straps", phone.connection is not None)
    journal = (await unit.ask("log")).decode(errors="replace")
    memory = [line for line in journal.splitlines() if "memory:" in line and "stack never used:" in line]
    check("Bluetooth stack headroom is recorded", any(re.search(r", bluetooth [1-9]\d*", line) for line in memory))
    least = {}
    for task, left in re.findall(r"(\w+) (\d+)", " ".join(line.split("stack never used:")[1].split(";")[0] for line in memory)):
        least[task] = min(int(left), least.get(task, 1 << 20))
    check("every task has 3 KB of its stack left", "page" in least and min(least.values()) >= 3000, least)
    (EMU / "memory.txt").write_text("\n".join(memory) + "\n")
    await unit.picture("4-later")


async def main():
    (EMU / "log.txt").write_text("")
    name = sys.argv[sys.argv.index(INSIDE) + 1]
    scenario = globals()[name]
    print(f"---- {name}: {scenario.__doc__}", flush=True)
    air = Air()
    unit = Unit(air)
    await unit.serve()
    try:
        started = await unit.start()
        failure = " | ".join(unit.lines[-3:]) if not started else ""
        if check("the unit starts", started, failure):
            await asyncio.wait_for(scenario(unit, air), 240)
    finally:
        crashes = [t for t in unit.lines if re.search(r"panicked|Guru|stack overflow|abort\(\)|no memory(?!: went)", t)]
        check("nothing crashed", not crashes, crashes[:3] if crashes else "")
        await unit.picture("end")
        await unit.stop()
    sys.exit(bool(bad))


asyncio.run(main())
