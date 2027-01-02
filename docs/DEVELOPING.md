# Developing vélo-rs

For everybody who wants to understand, change, build, test or release vélo-rs. The [README](../README.md#install) explains how to install it, and the [manual](MANUAL.md) how to use it.

For a first change, the first two chapters are enough. The others are there to look something up.

- [Getting started](#getting-started)
- [How it is laid out](#how-it-is-laid-out): [Where to look](#where-to-look) · [Rules that hold everywhere](#rules-that-hold-everywhere) · [The two builds](#the-two-builds)
- [How it works](#how-it-works): [The map](#the-map) · [Following a route](#following-a-route) · [Finding a way](#finding-a-way) · [Turns for a route that has none](#turns-for-a-route-that-has-none) · [Climbing and arrival](#climbing-and-arrival) · [Recording a ride](#recording-a-ride) · [Memory](#memory) · [The hardware](#the-hardware) · [The battery](#the-battery) · [Where the numbers come from](#where-the-numbers-come-from)
- [Changing something](#changing-something): [Looking at it](#looking-at-it) · [Testing it](#testing-it) · [Simulating rides](#simulating-rides) · [Drawing the pictures](#drawing-the-pictures)
- [Making maps and routes](#making-maps-and-routes)
- [Building the firmware](#building-the-firmware): [Reading the log](#reading-the-log) · [Finding a crash](#finding-a-crash) · [Finding what takes time](#finding-what-takes-time) · [Testing it in the emulator](#testing-it-in-the-emulator)
- [What runs on GitHub](#what-runs-on-github): [Making a release](#making-a-release) · [The key of the releases](#the-key-of-the-releases)
- [Updates over Wi-Fi](#updates-over-wi-fi): [How an update goes](#how-an-update-goes) · [The newest release](#the-newest-release) · [The web page](#the-web-page) · [The Wi-Fi password](#the-wi-fi-password) · [After a crash](#after-a-crash)

## Getting started

You need [Rust](https://rustup.rs) and Python 3, but neither a unit nor Espressif's tools. In the top folder of the project, this makes a small map of Liechtenstein and starts the unit in your browser:

```sh
cargo build --locked --release --workspace --bins
tools/test_map.py out/test
target/release/sim live out/test/test.vpak --gps        # http://127.0.0.1:8123/sim/
```

It is the same program as on the unit, with the same screens, and it rides along a route by itself. Change something, build again, and look at it. `cargo test --locked --profile strict --workspace` runs all tests.

Some things need more:

| For | You need |
| --- | --- |
| The firmware, also for the emulator | Docker. The build image takes about 20 GB, and is made the first time. |
| The tests in the emulator | mtools and dosfstools |
| The pictures of the documents | ImageMagick with librsvg, the font Inter, and Chromium for the web page |

## How it is laid out

`velo-core` is the whole program without the hardware. It takes what happens as events, and draws the screen into memory. The firmware runs it on the unit, and the simulator gives it the same events on a computer. So what the simulator shows is what the unit shows.

```mermaid
flowchart LR
  gps[GPS receiver] --> app
  nrf[Co-processor: buttons, barometer, motion, light, ANT+] --> app
  touch[Touch panel] --> app
  ble[Bluetooth: sensors, iPhone] --> app
  app[velo-core: the app] --> picture[Picture] --> screen[Screen]
  app -- requests --> desk[library: files, searches]
  app -- requests --> net[Wi-Fi: downloads, web page]
  desk -- answers --> app
  net -- answers --> app
```

| Folder | What is in it |
| --- | --- |
| `crates/velo-core` | Screens, map format, drawing, routes, navigation, rides, and all messages. `no_std`, and no `unsafe`. |
| `crates/library` | The files on the storage chip: maps, routes, regions, rides, letters, and parts of the program. The only code that writes there. |
| `crates/web-page` | The unit's web page, and the server behind it |
| `crates/sim` | The simulator: in a browser, as pictures, and for simulated rides |
| `crates/mapc` | Makes maps and routes from OpenStreetMap extracts and GPX files. Also draws the letters and icons for the unit. |
| `crates/maps` | Makes the maps of whole countries and brings them to the unit. `tools/maps.sh` starts it. |
| `crates/ota` | Makes the keys, signs the firmware and the web page, and sends them to the unit |
| `crates/visit` | The encrypted connection from these two to the unit |
| `firmware` | The program for the ESP32-S3: display, touch, serial lines, radios, storage and USB. `main.rs` is the start, `rounds.rs` what the main task does again and again, `unit.rs` what the app cannot do itself. It is a workspace of its own, because it needs Espressif's toolchain. |
| `docker` | The image that the firmware is built in |
| `tools` | Tests, checks, pictures, and `maps.sh` |
| `demo` | [Your own maps](../demo/README.md) to try it with. Git ignores them. |

The larger parts of a module are in a folder of its name, and its tests in `tests.rs` there. `pages.rs`, for example, lists the pages of the menu, and `pages/` has one file for rides, routes, maps and the unit.

On the unit, one task owns the app and draws. In each round it takes everything that has happened, lets the app think, and draws one picture if something has changed.

| Priority | Task |
| --- | --- |
| 7 | Fingers, buttons and the GPS receiver. They take next to no time. |
| 6 | The app and its pictures |
| 5 | The network |
| 4 | Searches, the web page, and fetching maps |
| 3 | Converting maps, on both cores |
| 2 | The log |

### Where to look

Every source file, apart from the tests, begins with a comment that says what it is for, and often why it is done in this way. These are in `crates/velo-core/src`, unless there is a folder before the name:

| What | Where |
| --- | --- |
| What a button or a finger does | `buttons.rs`, `ui.rs`, `actions.rs` |
| Riding pages and their figures | `faces.rs`, `figures.rs` |
| The menu, settings, the control centre | `pages.rs`, `setup.rs`, `control.rs` |
| Texts in other languages | `lang.rs`, and one file for each language in `crates/velo-core/lang` |
| Colours, sizes of letters and rows | `theme.rs` |
| How the map looks | `render.rs`, and `overview.rs` for far away |
| Guidance along a route | `nav.rs`, `laps.rs`, `guide.rs`, `arrive.rs`, `trip.rs`, `bends.rs` |
| Finding places and ways, saved places | `search.rs`, `sketch.rs`, `roads.rs`, `saved.rs` |
| The current ride, its log and its file | `ride.rs`, `log.rs`, `fit.rs` |
| Zones, weighted power, best minutes | `training.rs` |
| Totals and records | `totals.rs` |
| Roads that were ridden | `ridden.rs`, and `crates/library/src/ridden.rs` for their files |
| Battery, battery saver | `power.rs`, `saver.rs` |
| Sensors, iPhone | `sensors.rs`, `ant.rs`, `phone.rs`, `ancs.rs` |
| Files on the storage chip | `crates/library` |
| The web page and its server | `crates/web-page/src/page.html`, `lib.rs` |
| Screen, touch panel, radios, updates | `firmware/src/display.rs`, `touch.rs`, `ble.rs`, `net.rs`, `updates.rs`, `release.rs` |

### Rules that hold everywhere

Most of them say what the code does not do, and that is hard to see from reading it.

- **`velo-core` knows no hardware, no files, no network and no clock.** The time comes in with each call. That is why nearly everything can be tested on a computer.
- **No `unsafe` in `velo-core`:** the compiler refuses it. In the firmware, each block says why it is safe.
- **The task that draws never waits.** Whatever takes long becomes a request, and the answer comes back as an event. So a button works at once, also during a search or a download.
- **Only `library` writes files, and never over an old one.** A power cut at any moment must leave the old file or the new one.
- **What has been saved keeps its meaning.** Settings are saved by their number, so new ones go at the end. The files of the first release always open.
- **Whoever needs much memory asks first,** and can be refused. A Rust program that gets no memory ends.
- **Nothing that comes from outside is trusted:** maps, routes, tiles, sensors and visitors may send anything. `sim fuzz` tries it with damaged maps.
- **The stock firmware and its settings are never written to,** and the chip is never changed for good. The build checks this.

### The two builds

**Standard** is what most people install. **Developer** has the feature `developer` and adds:

- on the unit, **Settings > Developer**: the frame rate, what the map and the GPS are doing, the log on the storage chip, and the demo ride,
- on the web page, the tab **Developer** with the log, and the profiler.

`build-firmware.sh` makes the standard build unless you ask for the other one. The programs for the computer have the developer build in them, unless you turn it off with `--no-default-features`.

## How it works

From a satellite to an arrow on the screen: which algorithms do it, and why these.

### The map

**Format.** A [map](../crates/velo-core/src/map.rs) is a grid of tiles at three levels of detail. In the finest one, a step is about 40 cm. A tile holds areas, lines and places as small differences between points, so the unit reads only the few tiles it needs, and only what can be seen at the present scale.

**Overview.** The usual tiles for far-away scales leave out cycleways and small streets, and roads end in the middle of nothing. So vélo-rs makes its [overview](../crates/velo-core/src/overview.rs) from the detailed roads, as a cartographer would. It follows each road across its junctions for as long as it goes straight on. The longer it is, the farther away it stays visible. Of streets side by side, only some stay. Each detailed tile has its own drawing of a road, so one that goes over the edge at a flat angle is cut off at two places there, up to 60 m apart. Both halves are put together again, or a long way could not use that road.

**One-way roads.** Neither the packages nor the map server say which one-way roads bicycles may ride in both directions, and in a city these are many. So OpenStreetMap's query service is asked for them, as it is for peaks and passes ([extras.rs](../crates/velo-core/src/extras.rs)). It answers with lines. While a tile is made, a one-way road loses its mark where it runs along such a line, in the same direction and no more than 5 m beside it ([both_ways.rs](../crates/velo-core/src/both_ways.rs)). Only what somebody has recorded counts. A road that says nothing about bicycles stays one-way, even where a law opens most of them. In Lyon, Grenoble and Annecy, this opened all of the 463 km that are open in the raw data, and 1.5 km too many.

**Drawing.** The [renderer](../crates/velo-core/src/render.rs) draws lines with soft edges straight into the picture, in the order of what matters to a rider. Tiles that have been read stay in memory while there is room.

**Ridden roads.** Every ride is added once to small files, one for each square of the map ([ridden.rs](../crates/velo-core/src/ridden.rs)). It is looked at every 12 m. Within 20 m of a road that is in the file already, it is the same road, in whichever direction. Away from it for less than 60 m is a poor position, and on it for less than 80 m is a crossing. So the file grows with the roads and not with the rides: 661 rides take less than 1 MB. For a map that is zoomed out it holds the same lines once more, with fewer points. The files can be made again from the rides at any time, and that is what happens when a ride is deleted.

### Following a route

[nav.rs](../crates/velo-core/src/nav.rs) looks for the nearest point of the route, but only on the stretch around the last position. So a route that crosses itself, or runs out and back on one road, stays on the right part. The direction of travel decides when two parts are equally near.

Neither the map nor the receiver is exact, so no single position decides anything ([why these numbers](#where-the-numbers-come-from)):

| What | When |
| --- | --- |
| Off the route | Three positions in a row that are more than 35 m away. Somebody who rides steadily beside the line has 50 m. |
| Back on it | Two positions in a row within 22 m |
| Wrong way | After 60 m against its direction |
| A new way back | After eight seconds off the route, and not again at once |
| Arrived | Within 40 m of the end with no turn left, or within 80 m for somebody who stops there |

- **Loops** ([round.rs](../crates/velo-core/src/round.rs)) may be begun anywhere, and are over where you came onto them. They cannot be over before you have ridden on them.
- **Laps** ([laps.rs](../crates/velo-core/src/laps.rs)): all laps of a circuit are on the same road, and which line is nearest is chance. So the way there decides: each possible lap costs something for every metre that does not fit the metres ridden, and the cheapest one wins. Whoever goes aside comes back to the same lap. If somebody rides fewer laps than the route has, the unit can only guess until they leave the circuit.
- **A way back** ([guide.rs](../crates/velo-core/src/guide.rs)) may lead to any place on the next kilometres of the route. They count from the place beside the rider, not from where the route was left, because most riders who leave it come back farther on. The first way may well begin with turning round: after a missed turn, that is right. But each way that the rider does not take makes turning round cost more, so nobody is sent back again and again.
- **Arrival** ([arrive.rs](../crates/velo-core/src/arrive.rs)): near is near enough, because the map may have the end some metres beside the door. Where the route makes a zigzag just before it, its last piece may be nearer to the rider than the one they are on, and the place on the route leaps ahead. Then they have to ride these metres, or stop there, before they have arrived.
- **Several places** ([trip.rs](../crates/velo-core/src/trip.rs)): each leg is a way of its own, so one search never has to hold more than one of them. The way onwards is looked for 1.5 km before a stop, and shown where the rider is as near to it as the road goes. A stop is passed more easily than a destination, within 50 m on any road, because the ride goes on anyway and being sent back is worse. Nothing happens as long as they are still on their way to it: then it may be on the other bank of a river.
- **Without satellites** ([reckon.rs](../crates/velo-core/src/reckon.rs)) the position goes on along the route, at the speed of the wheel sensor or at the last speed, for a limited time. The motion sensor tells riding from standing, because the road shakes a bicycle that rolls.

### Finding a way

The map is made for drawing, and does not say where roads meet. [roads.rs](../crates/velo-core/src/roads.rs) finds the junctions again: lines that touch or cross are joined, unless only one of them is on a bridge or in a tunnel.

At the edge of a tile, the two drawings of a road may be some metres apart, and a bridge may end just there. Then the road goes on where one of the same kind leads away from the edge in the same direction.

The search then has two steps, so that even a long way needs no more than about 1.6 MB:

1. [sketch.rs](../crates/velo-core/src/sketch.rs) finds the junctions and the tiles that the way goes through. It is an A* search: it goes on from the junction where the cost so far, plus the straight line to the goal, is least. It reads a tile only when it gets to its border, and keeps only real junctions.
2. `trace` then reads the tiles along that way once more, with everything in them, and finds the exact line and its turns.

In the centre of a large city, the tiles hold so many roads that not all of them fit into the memory at once. Then only proper roads count at both ends too.

Both ends of a way are places beside a road. All roads close by are tried, not only the nearest one: that may be a slip road, or the wrong side of a dual carriageway. In the middle of a long way only proper roads count, and tracks and paths near both ends. If there is no way like that, as in a large forest, a second search takes tracks from farther around.

The cost is metres as they feel: a busy road counts for more than a quiet one, and how much more depends on the way: **Balanced**, **Quiet** or **Direct**. If the search has read very many tiles, or if memory runs low, it hurries. The straight line then counts double, and small streets are left out. The way may be a little longer, but it is found.

**Why not something faster?** Large route planners prepare shortcuts for the whole network on a computer (contraction hierarchies, landmarks). That would have to be done again for each map, for each style and after each download, and it takes more memory than the unit has. A search from both ends visits fewer junctions, but it reads tiles around both ends, and working out their junctions is what takes the time here.

### Turns for a route that has none

GPX and FIT files often have no turns, and neither has a ride that is repeated. They are only a line, and the line is some metres off. [snap.rs](../crates/velo-core/src/snap.rs) looks for them on the map:

1. Every 12 metres along the track, it takes all roads that are up to 35 metres away.
2. Of all chains of connected roads, it chooses the one that stays closest to the track, goes in the same direction and is about as long. This is a hidden Markov model, as [Newson and Krumm](https://www.microsoft.com/research/publication/hidden-markov-map-matching-noise-sparseness/) have described it. A road wins over a path beside it, and riding against a one-way street costs something.
3. Where no road fits, it takes the rider at their word: there is none on the map, and no turn.
4. At every junction on the chain, it compares the roads there as they are on the map, not as the track wobbles. Only a real choice becomes a turn.

`sim turns` measures how well that works.

### Climbing and arrival

**Climbing** ([climbs.rs](../crates/velo-core/src/climbs.rs)) is counted from each valley to the next peak. A change of direction counts only when it goes on for more than the noise: 2 m with the barometer, 10 m with the satellites, 5 m for the heights of a route. Counting in steps instead adds the noise again and again: with an error of 0.4 m in each reading, a steady climb of 1,000 m became 1,183 m.

**Height** comes from the air pressure, which feels every metre but not where zero is. The satellites tell that, slowly.

**Time to go** ([pace.rs](../crates/velo-core/src/pace.rs)): the average speed says little in the mountains. The effort of a rider changes much less, so that is what the unit learns: watts for each kilogram, from speed, gradient, rolling resistance and air. Everybody pushes harder uphill, by about 5 % for each percent of gradient. The heights of the route then say how fast that effort is on each 100 m. Downhill, it learns the speed itself.

On 168 recorded rides of more than 50 km, the time to go was off by 7.8 % on average, and by 9.5 % on the hilly ones. With the average speed alone, it would be 12.2 and 18.3 %, and with the same effort everywhere 8.5 and 11.2 %.

**Heart rate and power** ([training.rs](../crates/velo-core/src/training.rs)) are worked out twice: live from each second for the fields, and from the FIT file for the page of a ride, so that rides of older versions and of other devices have them too.

- **Zones** need one number from the rider. For the heart they are [steps of 10 % of the highest rate](https://web.archive.org/web/20261124125926/https://www.frontiersin.org/journals/psychology/articles/10.3389/fpsyg.2017.00878/full), and for power [seven levels of the threshold power](https://web.archive.org/web/20230130122700/https://www.trainingpeaks.com/blog/power-training-levels/). The guess for the highest rate comes from [a study of its fall with age](https://web.archive.org/web/20210113193306/https://pubmed.ncbi.nlm.nih.gov/11153730/).
- **Weighted power** is the [mean over 30 seconds, to the fourth power, the mean of all that, and its fourth root](https://web.archive.org/web/20240229124308/https://www.trainerroad.com/blog/normalized-power-what-it-is-and-how-to-use-it/). Rolling counts as zero, and a pause does not count.
- **Energy** in kilocalories is the same number as the work in kilojoules: the body turns [a little less than a quarter](https://web.archive.org/web/20260412224451/https://pubmed.ncbi.nlm.nih.gov/23470312/) of its energy into work, and a kilocalorie is 4.2 kilojoules. Without a power meter there is no such figure, because a guess from the heart rate can be far off.
- **Estimated from the climbs:** uphill, nearly all power goes into lifting the weight. So where a road climbs at 5 % or more for five minutes, height and time give the watts for each kilogram, with the tyres and the air added as in [this model](https://web.archive.org/web/20211130005942/https://collections.lib.utah.edu/ark:/87278/s6jd5f71). The threshold is 95 % of the best 20 minutes.

On 1,497 public rides with a power meter, a separate program came to the same zones, weighted power and work. The estimate cannot be checked in the same way, because nobody wrote down their weight. But the weight that follows from it is plausible, and much the same from ride to ride: for each of five riders, half of the rides were within about 7 %.

**Sharp bends** ([bends.rs](../crates/velo-core/src/bends.rs)) are found in the shape of the route: how tight they are, how far they turn, and whether the road goes down before them. The card appears only while there is still something to slow down for.

### Recording a ride

Every second becomes a line of 26 bytes, and every five seconds the lines go to the storage chip ([log.rs](../crates/velo-core/src/log.rs)). The file only ever grows. If the battery runs out, all but the last seconds is there, and the ride goes on at the next start. At the end it becomes a [FIT file](../crates/velo-core/src/fit.rs).

A new file is written beside the old one, checked, and then takes its name. A [test](../crates/library/src/cuts.rs) cuts the power after every single step of that. The files in [samples](../crates/library/samples) are from the first release, and another test makes sure that they always open.

### Memory

The unit has 8 MB, and the program itself runs from it, because that is faster than the flash. So every kilobyte of firmware is one less to work with. About 4.6 MB are left, 30 KB less in another language than English, and about 410 KB less in Chinese. A tile of a city centre can need 2 MB while it is converted.

- [memory.rs](../crates/velo-core/src/memory.rs) shares it out. If there is not enough, a search ends with a message, and a download waits. Before a search reads a tile, it estimates from the size of the tile and its number of roads whether there is room for it.
- [heap.rs](../firmware/src/heap.rs) keeps a reserve for all small requests.
- [guard.rs](../firmware/src/guard.rs) restarts the unit if the screen stands still, and the ride goes on. After several crashes in a row it starts without the storage, and in the end the stock firmware starts.

### The hardware

| Part | How it is used |
| --- | --- |
| ESP32-S3, two cores at 240 MHz | The app and its pictures on one, radios on the other, and map conversion on both |
| 8 MB of external memory, 16 MB of flash | Program, maps and pictures of the map. The flash is written only for settings and updates. |
| Encryption and random numbers in the chip | Downloads, the web page, and the saved Wi-Fi password |
| Display, 240 × 320 | Eight data lines at 15 MHz, as fast as the panel allows. The bus sends a picture by itself in 10 ms. |
| Storage, 4 GB | Four data lines at 40 MHz, or 20 if that fails |
| GPS receiver | All satellite systems that it is set to, corrections from geostationary satellites, a filter against interference, and orbits that it predicts itself for a faster start |
| Co-processor | Buttons, barometer, thermometer, motion, light, tones, battery, clock, and ANT+ sensors |
| Radio | Wi-Fi for maps, updates and the web page. Bluetooth for up to four sensors and an iPhone. |

Two things stay off on purpose. **Secure boot and flash encryption** would change the chip for good, and there would be no way back to the stock firmware. **The low-power mode of the GPS receiver** switches the corrections off, and with them goes some of the accuracy that navigation needs.

### The battery

The light of the screen takes the most, then the processor and the radios. So whoever has nothing to do sleeps, and only news wakes them. Nothing is drawn if nothing has changed.

- **Light:** it follows the light sensor. After two minutes without movement, a finger or a button, it goes down to a third, and it comes back at once. Turning cranks count as movement, so it stays bright on a trainer.
- **Battery saver:** the light is off until there is something to see, and no picture is drawn meanwhile ([saver.rs](../crates/velo-core/src/saver.rs)). Whatever has a tone brings the light back, and so does a turn as soon as it is announced: 16 seconds or 110 metres ahead, whichever comes first. On 48 recorded rides along a route, the screen was light for 13 % of the time. It came less than five seconds before "turn now" only where the unit had just found a new way, or right after a break.
- **Processor:** without work it runs at 80 MHz instead of 240. The clock of the system interrupts it 250 times a second, because each interruption brings it back to full speed.
- **Serial lines, touch panel:** the tasks wait for the first byte instead of asking again and again. The panel is read about 60 times a second while somebody uses it, half as often after five seconds, and less when the screen is locked.
- **Bluetooth:** the radio sleeps between two messages. Sensors that have told everything about themselves meet the unit about nine times a second, instead of 25.
- **Wi-Fi:** off, unless a download or the web page needs it.

The processor cannot sleep more deeply during a ride. The GPS receiver and the co-processor speak all the time, and the first letters after such a sleep would be lost.

**Settings > Battery** shows how much the unit uses in an hour. That is the way to see on a real ride whether a change helps.

### Where the numbers come from

The limits are checked against 173 public recordings of real rides, 13,097 km in all, and against what other navigation programs, bicycle computers and studies use. If you change one, check it again: `sim real` follows such rides.

| Limit | Real rides | Elsewhere |
| --- | --- | --- |
| Off the route: 35 m | Two recordings of one road are within 12 m of each other for 95 % of the time, and within 30 m for 99 %. With 50 m, a wrong turn is noticed three seconds later. | 30 to 60 m |
| Wrong way: 60 m. Arrived: 40 m | | 50 m. 15 to 40 m |
| A way back that begins with turning round counts 250 m more, and 500 m more again for each way that the rider did not take | On 251 rides in the Alps whose riders left the route and came back, 27 % of all ways now begin with turning round, and not 50 %. The riders rode the first 120 m of 58 % of them, and not of 39 %. | |
| Climbing: 2 m with the barometer, 10 m with the satellites | With sensor errors added, they find 105 and 101 % of the true climbing. With 6 m, the satellites found 114 %. | 2 and 10 m |
| A climb: 500 m at 3 % | | 400 to 500 m at 3 % |
| Sharp bends: 3 m/s² to the side | With a radius of 10 to 15 m, the card says 22 km/h, and half of the riders were faster than 20. | 1.7 to 2.9 m/s² |
| Braking: 1.8 m/s², after three seconds to think | Half of the time less than 1.1, nine times out of ten less than 2.6. The seconds to think make up for it. | 1.1 to 2.5 m/s² |
| Lower light: after two minutes | 82 % of the stops are shorter, but 70 % of the time spent standing comes after that. | Traffic lights take up to two minutes. |

## Changing something

1. Find the place under [Where to look](#where-to-look), and read the comment at the top of the file.
2. Write a test that fails. For something that a rider does, that is a [rider test](#simulating-rides).
3. Look at the screens, by day and with `--night`.
4. Run the tests and Clippy.
5. If riders notice the change, say so in the [manual](MANUAL.md) and the [version history](HISTORY.md).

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
| `--page NAME` | A page of the menu, such as `settings`, `maps` or `sensors`. The names are in [shot.rs](../crates/sim/src/shot.rs). |
| `--idea N` | A riding page: 0 figures, 1 map, 2 map with figures, 3 climb, 4 route profile, 5 laps, 6 heart and power, 7 graphs, 8 music |
| `--grid 2:Speed/4:Map` | A riding page of your own: the rows from the top, each with its height |
| `--press left,right,hold-left` | Presses the buttons |
| `--tap "120,200;60,150"` | Taps the screen. Four numbers, `120,200,90,150`, drag a finger from one place to the other. |
| `--night`, `--control` | Dark colours, the control centre. With `--pulled` it fills the screen. |
| `--body`, `--radar` | Sensors for heart rate, power and cadence, or a radar and gears |
| `--phone` | A paired iPhone. With it: `--call NAME`, `--message "NAME\|TEXT"`, `--music "TITLE\|ARTIST"` |
| `--set AutoLap=1` | Changes a setting |
| `--storage FOLDER` | A folder that stands for the storage chip. For letters that the program does not have, `FOLDER/VELO/LETTERS` holds the fonts of [letters.rs](../crates/velo-core/src/letters.rs). |

### Testing it

```sh
cargo test --locked --profile strict --workspace
cargo test --locked --profile strict -p velo-core -p library -p web-page --no-default-features
cargo test --locked --profile strict -p sim --no-default-features --test riders
cargo clippy --locked --workspace --all-targets
```

The first line runs all tests with the developer build. The next two run the standard build and its rider simulations. The profile `strict` is as fast as a release, but stops at every overflow and every wrong assumption.

[manual.rs](../crates/velo-core/src/manual.rs) reads the [manual](MANUAL.md) and tries what it says: its tables, its paths through the menus, its presses, times and numbers. If one of these tests fails, look first which of the two is right, and change the other one.

[cuts.rs](../crates/library/src/cuts.rs) cuts the power after every single step of writing a file, and fills the storage. Whoever adds something that is written there adds it to these tests.

Clippy has nothing to say, and should keep it that way. Four of its lints are a matter of taste, and are turned off in [Cargo.toml](../Cargo.toml).

The code is laid out by hand. Do not run `cargo fmt`.

### Simulating rides

The [rider tests](../crates/sim/tests/riders) follow a task from Home with the same buttons and touches as on the unit. Some of them are whole rides: through an unfamiliar town, down a pass with calls and cars, a long day with a restart, and home to the web page. They draw the screens and check the files in a temporary folder. GPS, sensors, Wi-Fi and phone replies are simulated. The same tests then run once more in each of the other languages. With `VELO_LANGUAGE=1`, for example, they run in German only. To see the inputs in order, run

```sh
cargo test --locked --profile strict -p sim --test riders -- --nocapture --test-threads 1
```

To look at the screens too, set `PICTURES` to a folder for them.

The longer simulation runs rides, loops, repeated rides, searches, turns, imprecise maps, lost satellites, random users, damaged files and a ride of 72 hours side by side.

```sh
tools/simulate.sh out/test/test.vpak out/simulated      # with the map from Getting started; a number at the end: so many times more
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
| `sim stops RIDES MAPS` | The same rides, with two to six places along each of them, some beside the road and some close together. One rider follows the unit, rests, skips a stop and has a restart on the way; the other one rides as it was really ridden. Does each stop count once, and is nobody sent back? |
| `sim there RIDES MAPS` | The same rides, as navigation to places: points 2 to 50 km farther along each ride are the destination. Is there a way, how long is it beside the one that was ridden, and does the unit say so when the rider is there? `SHOW=1` tells about each place. |
| `sim ridden RIDES FOLDER` | The roads of recorded rides, made from FIT files as on the unit: how long it takes, and how large the files are. `--roads FOLDER` shows them in `sim shot`. |
| `sim effort FOLDER` | Zones, weighted power, best minutes and climbs of recorded rides, to compare with another program. Each ride is a file with `seconds metres height heart cadence watts` on every line, and `-` for what is missing. |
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

`sim real` needs rides of people who took the same way twice. In the folder RIDES, a file `pairs.tsv` names two of them on each line, and each ride is a file with `seconds latitude longitude metres` on every line. MAPS is a folder with `VELO/MAPS` in it. Where somebody rode is private: keep such files out of the repository, also if they are public. On rides that pass the same road several times, it compares the lap with the one that fits the whole ride best.

### Drawing the pictures

[tools/screens.sh](../tools/screens.sh) draws all pictures in `docs/images` from the simulator. If a change alters one of them, draw them again. A picture is a plain screenshot, unless a button is to be pressed: then the unit is drawn around it, from [tools/unit.svg](../tools/unit.svg).

```sh
tools/screens.sh                        # needs only the demo map
tools/screens.sh STORAGE GEO            # the pictures around Annecy: needs a storage folder with that map, and the region files
ALL=1 tools/screens.sh STORAGE GEO      # out/screens-all.png: every screen there is on one sheet, to look at after a change
```

### Changing a text or adding a language

The English texts stand in the code, where they are used. The other languages are files in [crates/velo-core/lang](../crates/velo-core/lang), with one text on each line: `Free space = Freier Platz`. The build packs them, and the unit unpacks only the language that it speaks. One that was spoken stays in memory until the next start, about 30 KB. The build stops if a text is missing in one of the languages, is there twice, or has another number of values.

- **Rows, titles, buttons and messages** look up what they are given. Anything else needs `tr("Free space")`, or `say!("{} free", size)` if there are values in it. On the web page, it is `T('…')`.
- **A word with two meanings** gets a hint: `sense("Finish", "place")` looks for `Finish (place)`, and then for `Finish`.
- **Errors** stay English until they are shown, because some code compares them.
- **What programs read** is always English: the log, files, and the answers to the tools on a computer.

[tests/languages.rs](../crates/velo-core/tests/languages.rs) reads the sources and lists every text that is in no language file, and every line there that nothing uses. What has to stay English, such as names, goes into [tests/english.txt](../crates/velo-core/tests/english.txt). Other tests open every page in every language, and fail if a name or a message is cut off. Many places have little room: 48 pixels for a name in the control centre, 72 above a figure.

For another language, add a file with all the texts, its code at the end of `LANGUAGES` in `lang.rs`, its line in `build.rs`, and its own name at the end of the choices of `Opt::Language` in `setup.rs`. The letters on the unit cover the languages of western and central Europe.

Chinese characters are not in the firmware: it runs from memory, so they would take 370 KB of it from everybody. The unit draws them from the font that messages use, once it is downloaded, in the three sizes of the texts ([hanzi.rs](../crates/velo-core/src/hanzi.rs)). It keeps them in `VELO/LETTERS/Chinese.font`. The build lists which ones `zh.txt` needs, so a new text needs nothing else: after an update the unit sees that the list has changed, and draws them again. Until they are there, it speaks the language it had before, or English after a start. The tests have no font and use boxes of the same width.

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
| `LIBRARIES.txt` | Every library that is in this firmware, with its authors and its licence. [tools/licenses.py](../tools/licenses.py) writes it, and stops the build if a licence is missing. |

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

This starts the real firmware in Espressif's emulator, without a unit and without anything from one. It needs the programs and the map from [Getting started](#getting-started).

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

The emulator test signs its updates with a key that is made for it and thrown away. For the update from the internet, [tools/fake_github.py](../tools/fake_github.py) plays GitHub.

### Making a release

1. Set the same version in [Cargo.toml](../Cargo.toml) and [firmware/Cargo.toml](../firmware/Cargo.toml), and add a section for it at the top of the [version history](HISTORY.md). List the changes under **Added**, **Changed**, **Removed**, **Fixed** and **Security**, in this order, and leave out the groups that are empty. Write impersonally, without "you".
2. Push a tag with that version, such as `v1.2.3`.

If all jobs pass, GitHub signs both builds, and publishes a ZIP file for each and `SHA256SUMS`. Each ZIP file has the three files from [Building the firmware](#building-the-firmware), the signatures `velo-fw.sig` and `velo-page.sig`, the README and the folder `licenses` with `LIBRARIES.txt` and the licences of the fonts and icons. With the signatures, everybody can [send a release to a unit](MANUAL.md#updating-vélo-rs) that has one already.

Beside the ZIP files are those that a unit [fetches by itself](#the-newest-release): `velo-standard.list`, `velo-fw-standard.bin` and `velo-page-standard.bin`, and the same for the developer build. A unit looks at the release that GitHub marks as the latest. A draft or a pre-release reaches nobody.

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

### The newest release

A release also has a list for each build ([release.rs](../crates/velo-core/src/release.rs)). `ota sign` writes and signs it:

```text
velo-rs release 1
standard 1.2.3
firmware 3480112 SIGNATURE_OF_THE_FIRMWARE
page 209871
signature SIGNATURE_OF_THE_LINES_ABOVE
```

1. When somebody opens **Check for update**, the unit reads `releases/latest/download/velo-standard.list`. That needs no account and no API of GitHub. GitHub sends the unit on twice, the second time to an address of almost 1,000 characters.
2. If the version is higher than its own, the unit offers it. The question comes before the download, and as always only the screen and the buttons can answer it.
3. The unit fetches both files by their version, not from the latest release: there could be a newer one by then. If the connection breaks, it goes on where it was.
4. The web page waits as `VELO/PROGRAM/next-page.vprt`. The new firmware puts it in its place when it starts, and the old one deletes it. So the page always belongs to the firmware that runs.
5. The firmware is checked and written like every other update.

The list may get more lines later: a unit passes over those it does not know. If a future release cannot be installed from every older version, change the number in the first line. Then older units say that they need another version first.

A firmware that was built with your own key does not offer releases, because it could not install them.

### The web page

The web page is not part of the firmware, because the firmware runs from the memory that it shares with the maps. It is a signed file on the storage chip, `VELO/PROGRAM/page.vprt`, and is in memory only while somebody uses it. If it is missing, the address shows how to send it.

The connection is encrypted with TLS 1.2 ([tls.rs](../firmware/src/tls.rs)). No authority signs certificates for addresses in a home network, so the unit signs its own. It makes the key and the certificate from `wifi.key` and its address, so they are the same after each start, and the browser asks only once for each address. Port 80 only leads to the encrypted page.

This keeps out those who listen. Somebody who can answer in place of the unit could still pretend to be it. Updates are safe from both, because the unit checks their signatures.

`ota`, `maps` and `profile.py` accept the certificate of any unit. Without `https://` before the address, the first two also find a unit whose page is not encrypted yet. The simulator serves the page without encryption, and only to the computer it runs on.

### The Wi-Fi password

The name and the password of the network are encrypted with ChaCha20-Poly1305 ([credentials.rs](../firmware/src/credentials.rs)). The key, 256 random bits, is on the storage chip, apart from the settings in the flash. It has nothing to do with the key for updates, and is never part of a firmware. Without it, the unit stays offline and saves no new password.

This protects a backup of the flash alone. Somebody with both chips, or with a program of their own on the unit, can still read the password.

### After a crash

If a new version crashes three times in a row, it starts without the storage, so that you can send another update. The key of the saved Wi-Fi is on the storage: enter the password once more. After a minute without a crash, the next start is a normal one. After six times, it makes its own slot invalid, and the stock firmware starts.
