# Version history

This document lists the notable changes in each version, with the most recent version first. Version 1.0.0 is the first release. Versions 0.1 to 0.12 preceded it, and each of their entries covers all patch versions: 0.9 stands for 0.9.0 to 0.9.10.

## 1.1.2

### Added

- Simplified Chinese as a language of the unit and the web page (**Settings > Preferences > Language**). The characters are downloaded once, as for messages, and are not part of the firmware.

### Changed

- If the rider continues after leaving a route, the unit no longer suggests turning round repeatedly, but leads to a point farther ahead on the route.
- Only the selected language is unpacked in memory, which leaves more memory for maps and searches.
- While the unit is a USB drive, its screens appear in the selected language, except in Chinese.
- Downloaded characters are slightly bolder, to match the other letters.

### Fixed

- **Arrived** no longer appears too early where a route makes a zigzag just before its end.
- In German, French and Italian, the menu of a paused ride shows the time and **PAUSED** instead of a black strip.
- In German, French and Italian, rain on the locked touchscreen no longer lights the screen while the battery saver is on.
- German quotation marks are no longer shown as a question mark.
- Two entries in the German settings no longer have the same name.

## 1.1.1

### Added

- Zones for heart rate and power, based on the highest heart rate or the threshold power of the rider, with the time in each zone after the ride.
- Weighted power, work, energy, the best 5 and 20 minutes, and the averages of each lap, including for rides recorded earlier.
- An estimate of the power on long climbs without a power meter.
- Ten fields for the riding pages.
- **Totals**, with the sums of all rides of the current week, month and year and of all time, and the longest rides.
- Display of ridden roads on the map, as thin lines.
- Rides to up to six places in succession. **Add stop** adds a place to the plan, including during the ride.
- German, French and Italian as languages of the unit and the web page (**Settings > Preferences > Language**).
- Updates without a computer: **Settings > About > Check for update** obtains the firmware and its web page from GitHub. This applies to all releases after this version.

### Changed

- Ways to a place use one-way streets that bicycles may ride in both directions. The maps must be downloaded again for this.
- Places deep in a forest are reached over tracks, and roads that are closed to cars but open to bicycles are used.
- The unit also reports the arrival when the rider passes the place on a road beside it.
- If the rider takes another road from the start, the unit looks for a new way sooner, but not at every crossing.

### Fixed

- Ways follow roads across the edge of a map tile and off a bridge, where they were cut before. Far fewer places remain without a way.
- Long ways over passes no longer make a detour where the overview had a gap.
- Searches in the centre of large cities no longer fail for lack of memory.
- The cadence no longer falls to a few turns a minute for a moment when pedalling resumes after rolling. This had also lowered the average.

## 1.1.0

### Added

- Saved places, such as home and work, at the top of **Where to?**.
- A battery saver, which keeps the screen dark until a turn, a car behind, a message, a tap or a button requires it.
- The number of connected sensors at the top of the screen, beside a heart. It turns red when a sensor drops out during the ride.
- **Finish** on the home screen while a ride is paused. The top of the screen then shows **PAUSED**.

### Changed

- The control centre has been redesigned for use during the ride:
  - It opens from the bottom of the screen, so that the speed and the next turn remain visible.
  - It has four large buttons with their names, for pause, a new lap, dark colours and **Do not disturb**, and a bar for the brightness. With auto-brightness, the bar shows the actual brightness.
  - Pulled up again, it fills the screen and adds the map, the whole route, sound, music, marking a place, tools and the menu.
  - The power button goes through the same steps.
  - Opening it no longer pauses the ride.
- A pause started by the rider lasts until the rider ends it, and **Finish** appears only then. Auto-pause still ends when the rider continues. The top of the screen shows which of the two applies.
- In menus and in the control centre, holding the left button goes back one item, and holding the right button locks or unlocks the touchscreen, as on the riding pages.
- **Start** is on the left of the home screen.
- Wi-Fi and the sensors are on the home screen only.
- The top of the screen shows the same symbols everywhere.

### Fixed

- On a repeated ride with many laps of the same circuit, the unit keeps count of the laps, including after a break beside the circuit. The distance and the time left are correct, and **Arrived** no longer appears too early.

## 1.0.4

### Added

- A list of all included software and its licences with each release.
- An explanation in the developer notes of how the code works.

### Changed

- The light is reduced to a third after two minutes of a break. It returns when the rider continues, touches the screen or presses a button.
- The Bluetooth radio, the processor and the touch panel rest more often, to save battery.
- During a ride on a trainer, the unit stays on and bright.
- The arrival time allows for the harder effort uphill and is more accurate on hilly routes.
- The code has been tidied up.

### Fixed

- Climbing is counted from each valley to the next peak, so that an unsteady sensor no longer adds to it.

## 1.0.3

### Added

- Moving and zooming of the maps of rides, saved routes and planned ways, by touch and with the buttons.
- **Back to start** under **Where to?**.
- Speeds of 4 and 5 km/h for auto-pause.
- A QR code under **Settings > Web page**, which opens the web page on a phone.

### Changed

- The unit, the web page and the manual share one design and the same words: black, white and one red, square corners and thin lines. Red marks the main action, what is on, and what deletes.
- The control centre shows Resume and Finish first, then **Ride tools** and **Menu**, then everything that can be turned on or off.
- A page opened with a button has its first item marked. Saving a ride, marking a lap, finding water and riding back require fewer presses.
- The summary of a ride begins with its map and its four main figures, and ends with a table of the laps.
- Long routes are saved in smaller pieces of memory.

### Security

- The connection to the web page is encrypted (`https`). The browser asks once whether to trust it.

## 1.0.2

### Added

- Turns for routes from GPX and FIT files and for repeated rides, taken from the roads on the map. Nearly all of them are correct even where the recording or the position is some metres off, and in the other direction.
- Opening the control centre by pressing the left and right buttons together.

### Fixed

- A loop no longer counts as finished before it has begun.
- A ride that cannot be saved because the storage is full is kept and saved later. It is no longer mixed up with the next ride.
- A ride started by hand is recorded even if the unit has been on for weeks.
- A power cut while a file is replaced leaves the old file in place.
- More long ways are found when memory is short.

## 1.0.1

### Added

- Installation of new firmware and a new web page over Wi-Fi from the signed files of a release, without a key of one's own.
- Automatic end of the navigation on arrival and when the ride is finished.

### Changed

- A ride can be saved from 50 m, even with fewer than ten GPS fixes.
- The navigation allows for maps and positions that are some metres off. There are fewer false alarms beside the line, and the end is found even if it is not exactly where the map has it.
- Map downloads show what is already on the unit, and wait for the last tile before they report that the map is ready.
- Damaged map packages are recognised sooner.
- The web page reports when the unit is out of reach, shows what has arrived on the unit, and opens every tab at its top.

### Fixed

- Arrival times and ride names account for the clocks changing during a ride.
- **Start over** also resets sound, auto-brightness and the time zone.
- Loops keep to the right part where they pass their own start or run beside themselves.

## 1.0.0

### Added

- A standard and a developer build.
- A new manual with new pictures.
- The paired iPhone in the battery record.

### Changed

- The code is in the public domain.

### Removed

- Everything that served only older versions.

### Fixed

- Two hints name the right place for **New lap**.

## 0.12

### Added

- Calls, messages, music and **Do not disturb** with an iPhone.
- Chinese, Japanese and Korean letters, and emoji.
- A charging screen.

### Changed

- Rides are saved every five seconds, and even very long rides continue after a restart.

## 0.11

### Changed

- The interface is simpler, in black, white and red, with larger readings and new icons.
- Three buttons are enough for every screen.

## 0.10

### Changed

- The map is clearer, with calm colours, smooth lines, far fewer broken roads, and layers in groups.
- Long routes are better, and respect one-way streets and closed roads.

### Security

- The unit asks before it receives an update.
- The Wi-Fi password is encrypted.

## 0.9

### Added

- Relief, contour lines and elevation.
- An estimated position in tunnels.
- Radar and electronic gears.
- Maps from a computer, over Wi-Fi or by USB cable.

### Changed

- The control centre is new.
- The way to a place counts as a route, with its climbs and the arrival time.

## 0.8

### Added

- **Where to?**, which finds places on the maps of the unit and offers three ways.
- ANT+ sensors.
- All maps of a region in one download.

### Changed

- Loops can begin anywhere.

## 0.7

### Added

- Pages made of fields, with the map as one of them.
- Bluetooth sensors.
- Start, pause and finish by hand.
- Ways of up to 100 km, and an arrival time that takes the hills into account.
- Ferris on the start screen.

## 0.6

### Added

- Profiles, and custom pages and buttons.
- Recording of rides as FIT files.

## 0.5

### Added

- Maps by country and region.
- A climb page, and a route coloured by its gradient.
- A new way after leaving the route.

## 0.4

### Added

- Several maps on the storage, managed on the unit or in a browser.

## 0.3

### Added

- Signed updates over Wi-Fi.

### Changed

- The map is much faster.

## 0.2

The first version on a real unit.

### Added

- Map downloads over Wi-Fi.
- A menu, the control centre and the web page.

## 0.1

The beginning of the development, not yet on a real unit.

### Added

- A map from OpenStreetMap.
- Turn prompts along a GPX route.
