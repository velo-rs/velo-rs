# vélo-rs

Custom cycling computer firmware for the GEOID CC700 Pro, written in Rust from scratch, with maps from OpenStreetMap.

![Four screens side by side: the next turn on the map, the climb ahead, three ways to a village, and a page of figures in dark colours](docs/images/overview.png)

*The next turn, the climb ahead, three ways to a village, and a page of figures in dark colours. The screens in all pictures come from the simulator, which runs the same program as the unit.*

> **An independent project.** vélo-rs is not connected with the maker of the unit and comes without any warranty. It is installed beside the stock firmware, the one the unit was sold with, and can be removed again. Make the [backup](#2-back-up-the-unit) first.

## What it does

- **Finds the way without a network.** Search for towns, streets, passes and what there is nearby. Choose between a balanced, a quiet and a direct way, also through several places. If you leave the route, it finds a new one.
- **Knows the hills.** The climb page opens by itself, the arrival time counts the climbing ahead, and you are warned before sharp bends.
- **Shows a map you can read.** Zoom and move it with a finger, in light or dark colours, with relief and contour lines if you like. Get maps [by country, by region or around you](docs/MANUAL.md#three-ways-to-get-maps).
- **Works with gloves and in rain.** [Three buttons](docs/MANUAL.md#using-the-three-buttons) are enough for everything, even for typing and browsing the map.
- **Shows what you want to see.** Each profile has its own pages. Arrange them on the unit or [in a browser](docs/MANUAL.md#using-the-web-page).
- **Listens to your sensors.** Heart rate, power, cadence and speed over ANT+ and Bluetooth, radar and electronic gears over ANT+.
- **Works with your iPhone.** Answer or decline calls, read messages, and control the [music](docs/MANUAL.md#music).
- **Keeps your rides.** They are FIT files, written every five seconds. If the unit restarts on the way, the ride goes on. It adds them up, and can show the roads you have ridden on the map.
- **Speaks your language,** if it is English, German, French, Italian or Chinese.
- **Keeps to itself.** No account, no app, and it sends no statistics. It goes online only for maps, letters and updates, and only when you ask for them.

The **[manual](docs/MANUAL.md)** explains everything, from the first ride to the last setting.

## Try it without a unit

The simulator shows the unit in your browser. You need [Rust](https://rustup.rs) and a route or ride of yours as a GPX file. In this folder:

```sh
cargo build --release
target/release/mapc online --gpx RIDE.gpx --out demo/ride.vpak     # gets the map around it
target/release/sim live demo/ride.vpak --gps
```

Then open <http://127.0.0.1:8123/sim/>. To make the demo ride up to Alpe d'Huez, see [demo/README.md](demo/README.md).

## Install

You need a GEOID CC700 Pro, a USB cable, Python 3, [esptool](https://docs.espressif.com/projects/esptool/) 5 or newer, and this folder on your computer. Run all commands in this folder. `/dev/ttyACM0` is the name of the unit on Linux. On macOS it begins with `/dev/cu.usbmodem`, and on Windows with `COM`.

### 1. Get the firmware

**Download a release.** Get the file that ends in `standard.zip` from the [releases](../../releases), and unpack it into a folder `out` here.

**Or build it yourself.** This also needs [Rust](https://rustup.rs), Docker, and about 20 GB of free space for the build image.

```sh
cargo build --release            # the tools for the computer
target/release/ota keygen        # once: your own keys, which updates are signed with
./build-firmware.sh              # makes out/velo-fw.bin and out/velo-page.bin
```

Keep `keys/ota.key` to yourself, and keep a copy. Without it, you can update only by cable.

There are two builds. **Standard** is for riding. **Developer** adds a demo ride and tools for testing. To build it, run `./build-firmware.sh developer`, which makes `out/developer/velo-fw.bin`.

### 2. Back up the unit

```sh
mkdir -p ../unit-backup
esptool --chip esp32s3 -p /dev/ttyACM0 read-flash 0 0x1000000 ../unit-backup/original-flash.bin
tools/install_files.py ../unit-backup/original-flash.bin ../unit-backup
```

The last command makes three files from the backup, for installing and for going back. If it says that the flash is laid out differently, do not install: vélo-rs does not fit this unit.

Keep the backup to yourself. It holds your Wi-Fi password and whatever else the stock firmware has saved.

### 3. Write it to the unit

```sh
esptool --chip esp32s3 -p /dev/ttyACM0 write-flash \
  0x7f0000 out/velo-fw.bin 0xd000 ../unit-backup/otadata-ota1.bin
```

The unit then starts with vélo-rs. If something interrupts the command, the stock firmware still starts, because the choice between the two is written last.

### 4. Set it up

Follow [Getting started](docs/MANUAL.md#getting-started) in the manual: Wi-Fi, maps, sensors, and the first ride.

Then send the web page once. On the unit, turn on **Settings > Web page**. On the computer, use the address that the unit shows, and select **Allow** on the unit:

```sh
cd out                           # with a release; on Windows, write curl.exe instead of curl
curl -k -H "@velo-page.sig" --expect100-timeout 120 --data-binary "@velo-page.bin" https://192.168.1.50/123456/part
```

```sh
target/release/ota page https://192.168.1.50/123456       # with your own build
```

Later versions come over Wi-Fi: [Updating vélo-rs](docs/MANUAL.md#updating-vélo-rs).

## Go back to the stock firmware

```sh
esptool --chip esp32s3 -p /dev/ttyACM0 write-flash \
  0xd000 ../unit-backup/otadata.bin 0x7f0000 ../unit-backup/ota1-stock.bin
```

The unit has room for two firmwares. vélo-rs writes only to the second one and to the folder `VELO` on the storage. The stock firmware, its settings and its rides stay as they are. Its country maps go only if you delete them yourself.

## Documents

| Document | What it is about |
| --- | --- |
| [Manual](docs/MANUAL.md) | How to use the unit. |
| [Developing](docs/DEVELOPING.md) | How it works, and how it is laid out, built, tested and released. |
| [Demo maps](demo/README.md) | How to make a map to try it with. |
| [Version history](docs/HISTORY.md) | What each version brought. |

## License and credits

The code of this project is dedicated to the public domain under [CC0 1.0 Universal](LICENSE). What comes from others has its own terms:

| What | From | Terms |
| --- | --- | --- |
| Map data, also in the pictures, in the time zone borders and in the test route `tools/fixtures/loop.vrte` | © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright) | Open Database Licence |
| Single maps | [OpenFreeMap](https://openfreemap.org), © [OpenMapTiles](https://openmaptiles.org) | Data from OpenStreetMap |
| Maps of regions | [Geofabrik GmbH](https://download.geofabrik.de) | Data from OpenStreetMap |
| Relief, contour lines and heights | [Terrain Tiles](https://registry.opendata.aws/terrain-tiles), made by Mapzen from many open sources | [Full attribution](https://github.com/tilezen/joerd/blob/master/docs/attribution.md) |
| Heights of the demo ride, also in the pictures | Copernicus DEM, through [Open-Meteo](https://open-meteo.com) | [demo/README.md](demo/README.md) |
| Time zone borders, `tools/zones.bin` | [timezone-boundary-builder](https://github.com/evansiroky/timezone-boundary-builder) | Open Database Licence |
| Map for the tests | [Liechtenstein, from Geofabrik](tools/fixtures/README.md) | Open Database Licence |
| Text and figures | Inter and Barlow Condensed, in `crates/velo-core/fonts/` | SIL Open Font Licence |
| Most icons | Google's [Material Symbols](https://fonts.google.com/icons), in [crates/velo-core/icons/](crates/velo-core/icons/README.md) | Apache License 2.0 |
| Signs of apps in messages | [Simple Icons](https://simpleicons.org) 16.41.0 | CC0 1.0. App names and logos are trademarks of their owners. |
| Libraries in the firmware: Espressif's ESP-IDF with what it brings, Rust packages, and Project Nayuki's [QR Code generator](https://www.nayuki.io/page/qr-code-generator-library) | Their authors, each named in `licenses/LIBRARIES.txt` of a [release](docs/DEVELOPING.md#making-a-release) | MIT, Apache 2.0, BSD, Zlib and similar |
| Ferris the crab | Drawn by Karen Rustad Tölva. The one on the start screen is drawn anew from the unit's own shapes. | CC0 |
| Chinese, Japanese and Korean letters | [Noto Sans CJK](https://github.com/notofonts/noto-cjk) 2.004. Not included: the unit downloads them if you want them, or if you choose Chinese. | SIL Open Font Licence |
| Emoji | [Noto Color Emoji](https://github.com/googlefonts/noto-emoji) 2.047. Not included either. | SIL Open Font Licence |

The turn arrows are our own.

The pins and the message formats of the co-processor are facts that these projects have documented: [cycling3000](https://github.com/daniellawrence38/cycling3000), [c606-oss](https://github.com/HighwayStar/c606-oss), [C700-pro-oss](https://github.com/dhiwarya/C700-pro-oss), [openvelo](https://github.com/FAKKIUZ/openvelo) and [cycling](https://github.com/patrikduksin/cycling). The code here is separate.
