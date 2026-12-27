# Developing vélo-rs

For everybody who wants to change, build, test or release vélo-rs. The [README](../README.md#install) explains how to install it, and the [manual](MANUAL.md) how to use it.

- [What you need](#what-you-need)
- [How it is laid out](#how-it-is-laid-out)
- [Changing something](#changing-something): [Looking at it](#looking-at-it) · [Testing it](#testing-it) · [Simulating rides](#simulating-rides) · [Working out the turns of a track](#working-out-the-turns-of-a-track) · [Drawing the pictures](#drawing-the-pictures)
- [Making maps and routes](#making-maps-and-routes)
- [Building the firmware](#building-the-firmware): [Reading the log](#reading-the-log) · [Finding a crash](#finding-a-crash) · [Finding what takes time](#finding-what-takes-time) · [Testing it in the emulator](#testing-it-in-the-emulator)
- [What runs on GitHub](#what-runs-on-github): [Making a release](#making-a-release) · [The key of the releases](#the-key-of-the-releases)
- [Updates over Wi-Fi](#updates-over-wi-fi): [How an update goes](#how-an-update-goes) · [The web page](#the-web-page) · [The Wi-Fi password](#the-wi-fi-password) · [After a crash](#after-a-crash)

## What you need

| For | You need |
| --- | --- |
| Everything | [Rust](https://rustup.rs), the current stable version |
| The firmware, also for the emulator | Docker. The build image takes about 20 GB, and is made the first time. |
| The scripts in `tools/` | Python 3 |
| The tests in the emulator | mtools and dosfstools |
| The pictures of the documents | ImageMagick with librsvg, the font Inter, and Chromium for the web page |

Run all commands in the top folder of the project.

## How it is laid out

`velo-core` is the whole program without the hardware. It takes touches, buttons, GPS lines, messages of the co-processor, and answers from the network and the storage, and it draws the screen into memory. The firmware runs it on the unit, and the simulator runs it on a computer. So what the simulator shows is what the unit shows.

| Folder | What is in it |
| --- | --- |
| `crates/velo-core` | Screens, map format, drawing, routes, navigation, rides, and all messages. `no_std`, and no `unsafe`. |
| `crates/library` | The files on the storage chip: maps, routes, regions, rides, letters, and parts of the program. The only code that writes there. |
| `crates/debug-page` | The unit's web page, and the server behind it |
| `crates/sim` | The simulator: in a browser, as pictures, and for simulated rides |
| `crates/mapc` | Makes maps and routes from OpenStreetMap extracts and GPX files. Also draws the letters and icons for the unit. |
| `crates/maps` | Makes the maps of whole countries and brings them to the unit. `tools/maps.sh` starts it. |
| `crates/ota` | Makes the keys, signs the firmware and the web page, and sends them to the unit |
| `crates/visit` | The encrypted connection from these two to the unit |
| `firmware` | The program for the ESP32-S3: display, touch, serial lines, radios, storage and USB. It is a workspace of its own, because it needs Espressif's toolchain. |
| `docker` | The image that the firmware is built in |
| `tools` | Tests, checks, pictures, and `maps.sh` |
| `demo` | [Your own maps](../demo/README.md) to try it with. Git ignores them. |

There are two builds. **Standard** is what most people install. **Developer** has the feature `developer` and adds:

- on the unit, **Settings > Developer**: the frame rate, what the map and the GPS are doing, the log on the storage chip, and the demo ride,
- on the web page, the tab **Developer** with the log, and the profiler.

`build-firmware.sh` makes the standard build unless you ask for the other one. The programs for the computer have the developer build in them, unless you turn it off with `--no-default-features`.

## Changing something

### Looking at it

```sh
cargo build --release
target/release/sim live MAP.vpak --gps                  # the unit at http://127.0.0.1:8123/sim/, riding along the route of the map
target/release/sim shot MAP.vpak shot.png --at 1.2      # one screen, 1.2 km into the route
```

`sim shot` takes these options, among others:

| Option | What it does |
| --- | --- |
| `--at KM`, `--pos LAT,LON` | Where the unit is, along the route or anywhere |
| `--ridden KM` | How much of that is ridden so far: 0.4 km without it |
| `--page NAME` | A page of the menu, such as `settings`, `maps` or `sensors`. The names are in [main.rs](../crates/sim/src/main.rs). |
| `--idea N` | A riding page: 0 figures, 1 map, 2 map with figures, 3 climb, 4 route profile, 5 laps, 6 heart and power, 7 graphs, 8 music |
| `--grid 2:Speed/4:Map` | A riding page of your own: the rows from the top, each with its height |
| `--press left,right,hold-left` | Presses the buttons |
| `--tap "120,200;60,150"` | Taps the screen. Four numbers, `120,200,90,150`, drag a finger from one place to the other. |
| `--night`, `--control` | Dark colours, the control centre |
| `--body`, `--radar` | Sensors for heart rate, power and cadence, or a radar and gears |
| `--phone` | A paired iPhone. With it: `--call NAME`, `--message "NAME\|TEXT"`, `--music "TITLE\|ARTIST"` |
| `--set AutoLap=1` | Changes a setting |
| `--storage FOLDER` | A folder that stands for the storage chip. For letters that the program does not have, `FOLDER/VELO/LETTERS` holds the fonts of [letters.rs](../crates/velo-core/src/letters.rs). |

### Testing it

```sh
cargo test --locked --profile strict --workspace
cargo test --locked --profile strict -p velo-core -p library -p debug-page --no-default-features
cargo test --locked --profile strict -p sim --no-default-features --test riders
cargo clippy --locked --workspace --all-targets
```

The first line runs all tests with the developer build. The next two run the standard build and its rider simulations. The profile `strict` is as fast as a release, but stops at every overflow and every wrong assumption.

[manual.rs](../crates/velo-core/src/manual.rs) reads the [manual](MANUAL.md) and tries what it says: its tables, its paths through the menus, its presses, times and numbers. If one of these tests fails, look first which of the two is right, and change the other one.

[cuts.rs](../crates/library/src/cuts.rs) cuts the power after every single step of writing a file, and fills the storage. Whoever adds something that is written there adds it to these tests.

Clippy has nothing to say, and should keep it that way. Four of its lints are a matter of taste, and are turned off in [Cargo.toml](../Cargo.toml).

The code is laid out by hand. Do not run `cargo fmt`.

### Simulating rides

The [rider tests](../crates/sim/tests/riders) follow a task from Home with the same buttons and touches as on the unit. Some of them are whole rides: through an unfamiliar town, down a pass with calls and cars, a long day with a restart, and home to the web page. They draw the screens and check the files in a temporary folder. GPS, sensors, Wi-Fi and phone replies are simulated. To see the inputs in order, run

```sh
cargo test --locked --profile strict -p sim --test riders -- --nocapture --test-threads 1
```

For example, the button test starts a ride with two presses, travels 200 m and saves it with six. A second run delivers a message just before the last press. Only dismissing it should cost an extra press.

To look at the screens too, set `PICTURES` to a folder for them.

The longer simulation runs rides, loops, repeated rides, searches, turns, imprecise maps, lost satellites, random users, damaged files and a ride of 72 hours side by side.

```sh
cargo build --locked --release --workspace --bins
tools/test_map.py out/test                              # a small map of Liechtenstein
tools/simulate.sh out/test/test.vpak out/simulated      # a number at the end: so many times more
```

Liechtenstein is too small for ways of more than 20 km. The simulation says what it could not try.

You can also run one of them alone:

| Command | What it does |
| --- | --- |
| `sim monkey MAP.vpak` | Somebody who presses everything. `--seed N` and `--steps N` choose another one. |
| `sim fuzz MAP.vpak` | Reads a clean offline package before trying damaged copies. Uses locally generated tiles when no samples are supplied. |
| `sim long` | Checks the ride list, FIT times, laps, sensor readings and the route made from a 72-hour ride with interrupted writes. |
| `sim long 40` | The memory that a ride of 40 hours needs |
| `sim ride MAP.vpak FOLDER --every 10` | The whole ride, with a picture every 10 seconds |
| `sim loops MAP.vpak` | Loops that are begun at their start, elsewhere, or the other way round. `--seed N` and `--n N` choose others. |
| `sim again` | Loops that were recorded and are repeated from the history. Nothing may be over before the start, and it is over at the end. |
| `sim shifted MAP.vpak` | The same rides on lines that run 0 to 40 m beside the road: false alarms, wrong roads, and where the ride ends |
| `sim turns MAPS --error 5` | Which turns a track gets that was recorded 5 m beside the road, and how many of them are right |
| `sim real RIDES MAPS` | Real rides on real maps: what somebody recorded on one day is followed on another one |
| `sim climb MAP.vpak FOLDER --watts 230` | Somebody rides up, and what the unit shows |
| `sim replay MAP.vpak TRACK.gpx` | Checks the navigation on a recorded track |
| `sim pace RIDE.gpx` | How good the time to go would have been on a recorded ride |
| `sim way MAP.vpak WAY.png --pos LAT,LON --to LAT,LON` | One search for a way |
| `sim far MAPS.vpak…` | Many searches between random places on roads |

For `sim far`, use neighbouring maps that are large enough for detours, for example:

```sh
target/release/sim far maps/VELO/MAPS/*.vpak --only 55 --seed 31 --n 12 --best --lean 2
```

| Option | What it does |
| --- | --- |
| `--only KM` | The distance in a straight line |
| `--lean N` | 0 for Balanced, 1 for Quiet, 2 for Direct |
| `--free KIB` | How much memory is free, before the reserve: 2,700 KiB without it |
| `--best` | Adds a perfect search for comparison. Its time and memory do not count, and only pairs with both results are compared. |

The same maps in the same order with the same seed give the same pairs.

`sim real` needs rides of people who took the same way twice. In the folder RIDES, a file `pairs.tsv` names two of them on each line, and each ride is a file with `seconds latitude longitude metres` on every line. MAPS is a folder with `VELO/MAPS` in it. Where somebody rode is private: keep such files out of the repository, also if they are public.

### Working out the turns of a track

GPX and FIT files often have no turns, and neither has a ride that is repeated. [snap.rs](../crates/velo-core/src/snap.rs) looks for them on the map:

1. Every 12 metres along the track, it takes all roads that are up to 35 metres away.
2. Of all chains of connected roads, it chooses the one that stays closest to the track, goes in the same direction and is about as long. This is a hidden Markov model, as [Newson and Krumm](https://www.microsoft.com/research/publication/hidden-markov-map-matching-noise-sparseness/) have described it. A road wins over a path beside it, and riding against a one-way street costs something.
3. Where no road fits, it takes the rider at their word: there is none on the map, and no turn.
4. At every junction on the chain, it compares the roads there as they are on the map, not as the track wobbles. Only a real choice becomes a turn.

So the receiver may be off by the width of a street, on both days. `sim turns` measures how well that works.

### Drawing the pictures

[tools/screens.sh](../tools/screens.sh) draws all pictures in `docs/images` from the simulator. If a change alters one of them, draw them again. A picture is a plain screenshot, unless a button is to be pressed: then the unit is drawn around it, from [tools/unit.svg](../tools/unit.svg).

```sh
tools/screens.sh                        # needs only the demo map
tools/screens.sh STORAGE GEO            # the pictures around Annecy: needs a storage folder with that map, and the region files
ALL=1 tools/screens.sh STORAGE GEO      # out/screens-all.png: every screen there is on one sheet, to look at after a change
```

## Making maps and routes

Extracts and outlines (`.poly`) come from <https://download.geofabrik.de>.

```sh
# A map with a route from an extract. A square of 47 km in the Alps is 5 MB.
target/release/mapc build --osm data/rhone-alpes-latest.osm.pbf --centre 45.08,6.05 --km 47 --gpx ROUTE.gpx --out "My map.vpak"

# The same without an extract, from OpenFreeMap.
target/release/mapc online --centre 45.08,6.05 --km 25 --out "My map.vpak"

# All squares of a region.
target/release/mapc region --osm data/rhone-alpes-latest.osm.pbf --poly rhone-alpes.poly --out out/rhone-alpes

# A climb along numbered roads, as a route with heights. Several numbers go with commas: at the Galibier,
# the D902 takes the tunnel, and the D902B goes over the pass.
target/release/mapc roads --osm data/rhone-alpes-latest.osm.pbf --centre 45.142,6.445 --km 26 --out roads.json
tools/make_demo_route.py roads.json "Col du Galibier" D902,D902B 45.2157,6.4749 45.0641,6.4079 galibier.gpx
```

Without `--centre`, a map covers the route and `--margin` km around it. `--cues` lists the turns.

To use a map on the unit, upload it on the web page under **Maps**. For whole countries, use `tools/maps.sh` ([Sending maps from a computer](MANUAL.md#sending-maps-from-a-computer)).

## Building the firmware

```sh
target/release/ota keygen          # once, before the first build
./build-firmware.sh                # standard, into out/
./build-firmware.sh developer      # developer, into out/developer/
```

| File | What it is |
| --- | --- |
| `velo-fw.bin` | The firmware, up to 5 MB |
| `velo-page.bin` | The matching web page |
| `velo-fw-VERSION.elf` | The names behind the addresses of this build. Keep it, to read crash reports. |

Every image has to pass [tools/check_image.py](../tools/check_image.py). It has to fit the chip and its slot and to keep the way back by USB open. It must not contain any function that could write to the stock firmware or its settings, choose which firmware starts, format the storage, or change the chip for good.

### Reading the log

With the unit on a USB cable:

```sh
pyserial-miniterm --dtr 0 --rts 0 /dev/ttyACM0 115200
```

The developer build also shows the log on the web page, and keeps it in `VELO/LOG` if **Log to storage** is on.

### Finding a crash

This turns the addresses of a crash report into names. The file has to be from the same build.

```sh
docker run --rm -v "$PWD/out":/o:ro velo-rs-build:idf5.5.6 sh -c \
  '. /opt/rust/export-esp.sh > /dev/null 2>&1; xtensa-esp32s3-elf-addr2line -pfiaC -e /o/velo-fw-VERSION.elf 0x42012345'
```

### Finding what takes time

```sh
tools/profile.py https://192.168.1.50/123456 20 out/developer/velo-fw-VERSION.elf     # 20 seconds on the unit
target/release/sim bench MAP.vpak                                                     # one frame, on the computer
```

`profile.py` shows what the two processor cores are busy with. It needs the developer build on the unit.

### Testing it in the emulator

This starts the real firmware in Espressif's emulator, without a unit and without anything from one. It needs the programs and the map from [Simulating rides](#simulating-rides).

```sh
tools/build-emulator.sh                              # out/velo-emu.bin
tools/test_emulator.py out/test/test.vpak out/emulated

tools/build-emulator.sh bluetooth                    # out/velo-blue.bin
tools/test_bluetooth.py out/bluetooth                # all scenarios, or only some: ... music address
```

The first test compares the screens with those of the simulator, records a ride, uses the web page, takes an update, and lets the firmware crash six times in a row. The second one pairs the firmware with a virtual iPhone and virtual sensors, and lets connections fail.

Never install one of these two images on a unit.

## What runs on GitHub

Every push to `master` and every pull request starts these jobs:

| Job | What it does |
| --- | --- |
| [Tests](../.github/workflows/tests.yml) | The tests of both builds, and whether a private file was added by mistake |
| Simulation, in the same file | [Simulated rides](#simulating-rides) on the map of Liechtenstein |
| [Firmware](../.github/workflows/firmware.yml) | Builds both firmwares, checks them, and runs each in the emulator. Not if only documents changed. |

The emulator test signs its updates with a key that is made for it and thrown away.

### Making a release

1. Set the same version in [Cargo.toml](../Cargo.toml) and [firmware/Cargo.toml](../firmware/Cargo.toml), and add a row for it to the [version history](HISTORY.md).
2. Push a tag with that version, such as `v1.2.3`.

If all jobs pass, GitHub signs both builds, and publishes a ZIP file for each and `SHA256SUMS`. Each ZIP file has the three files from [Building the firmware](#building-the-firmware), the signatures `velo-fw.sig` and `velo-page.sig`, the README and the licences. With the signatures, everybody can [send a release to a unit](MANUAL.md#updating-vélo-rs) that has one already.

### The key of the releases

The releases have a key of their own, so that yours stays on your computer. The firmware of a release contains the public half, [release-ota.pub](../firmware/release-ota.pub). The private half is a secret on GitHub, which only the job that signs gets to see. This makes both, once:

```sh
target/release/ota keygen release                                 # keys/release-ota.key and firmware/release-ota.pub
gh api -X PUT 'repos/{owner}/{repo}/environments/release'
gh secret set OTA_KEY --env release < keys/release-ota.key
```

Commit `release-ota.pub`. Keep a copy of `release-ota.key`: GitHub does not show it again, and a unit with a release accepts nothing else over Wi-Fi. On GitHub, under **Settings > Environments > release**, allow only tags that begin with `v`.

## Updates over Wi-Fi

```sh
target/release/ota push https://192.168.1.50/123456     # the firmware in out/, and then the web page
target/release/ota page https://192.168.1.50/123456     # only the web page
```

The address is under **Settings > Web page** on the unit.

`ota keygen` makes two keys. `firmware/ota.pub` is built into the firmware. `keys/ota.key` signs what the unit should accept: keep it to yourself, and keep a copy. If you lose it, you can update only by cable, with a firmware that has a new key.

`ota sign FOLDER` signs a firmware and its web page ahead of time, for people without the key. The two `.sig` files are the headers of the request, so `curl` can send them. If they are beside a file, `ota push` and `ota page` try them first, and then your own key.

### How an update goes

1. The computer signs an offer: where the file should go, how long it is, and the signature of the file. It sends the offer and waits for [100 Continue](https://www.rfc-editor.org/rfc/rfc9110.html#name-expect).
2. The unit checks the offer, and asks **Allow upload?** on its screen. It takes no byte of the file before that. An answer counts for one upload only.
3. The unit checks the signature of the whole file. For a firmware, it shows the version and asks **Install update?**
4. The unit writes the firmware to its slot and reads it back. Only then can it start.
5. After the restart, the unit opens the web page again, and asks for the matching page file.

### The web page

The web page is not part of the firmware, because the firmware runs from the memory that it shares with the maps. It is a signed file on the storage chip, `VELO/PROGRAM/page.vprt`, and is in memory only while somebody uses it. If it is missing, the address shows how to send it.

The connection is encrypted with TLS 1.2 from Mbed TLS, in `firmware/src/tls.rs`. The simulator serves the page without encryption, and only to the computer it runs on.

- No authority signs certificates for addresses in a home network, so the unit signs its own. The key is derived from `wifi.key`, and the certificate from the key and the address. So nothing new is stored, and the certificate stays the same after a restart: the browser asks only once for each address.
- A browser keeps its connection. Otherwise it would calculate new keys for each picture of the live screen. Up to three stay connected, and one is let go after 20 seconds without a question.
- Port 80 only leads to the encrypted page. It shows nothing, and does not look at the code.
- `ota`, `maps` and `profile.py` accept the certificate of any unit. Without `https://` before the address, the first two also find a unit whose page is not encrypted yet.
- The encryption keeps out those who listen. Somebody who can answer in place of the unit could still pretend to be it. Updates are safe from both, because the unit checks their signatures.

### The Wi-Fi password

The name and the password of the network are encrypted with ChaCha20-Poly1305 from Mbed TLS.

- The key has 256 random bits. It is on the storage chip, apart from the settings in the flash. It has nothing to do with the key for updates, and is never part of a firmware.
- The random numbers come from the [generator of the ESP32-S3](https://docs.espressif.com/projects/esp-idf/en/stable/esp32s3/api-reference/system/random.html), with the source that it has before the radios start.
- Every start begins with a new 96-bit nonce, and counts it up for each encryption.
- The settings contain the nonce, the tag and the encrypted text, in the format `VSEC`. All other settings are readable, also for the USB drive mode, which needs those of the display.
- Every write is read back before the older copy is erased.
- Without the key, or if the check fails, the unit stays offline. If it has to start without the storage chip, it leaves the encrypted text as it is. Without a key, it saves no new password.

This protects a backup of the flash alone. Somebody with both chips, or with a program of their own on the unit, can still read the password.

### After a crash

If a new version crashes three times in a row, it starts without the storage, so that you can send another update. The key of the saved Wi-Fi is on the storage: enter the password once more. After a minute without a crash, the next start is a normal one. After six times, it makes its own slot invalid, and the stock firmware starts.
