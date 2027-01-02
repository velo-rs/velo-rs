# vélo-rs manual

For the GEOID CC700 Pro with vélo-rs. The [README](../README.md#install) explains how to install vélo-rs and how to go back to the stock firmware, the one the unit was sold with.

**How to read this manual**

- **Select** means tap it on the screen, or move to it with the left button and press the right button.
- **Settings > Pages** means: open the home screen, select **Settings**, then select **Pages**. During a ride, hold the left button to open the home screen.
- The buttons do what is described here until you [change them](#changing-the-buttons).
- In the pictures, red numbers name the steps or the parts, and blue marks what to tap or press.

## Contents

- **[Getting started](#getting-started)**: [Your first ride](#your-first-ride)
- **[Introduction](#introduction)**: [Buttons](#buttons) · [Home screen](#home-screen) · [Riding pages](#riding-pages) · [Control centre](#control-centre) · [Using the touchscreen](#using-the-touchscreen) · [Locking the touchscreen](#locking-the-touchscreen) · [Using the three buttons](#using-the-three-buttons) · [Typing](#typing) · [Acquiring satellite signals](#acquiring-satellite-signals)
- **[Riding](#riding)**: [Going for a ride](#going-for-a-ride) · [Pausing a ride](#pausing-a-ride) · [Using auto-pause](#using-auto-pause) · [Marking laps](#marking-laps) · [Getting reminders to eat and drink](#getting-reminders-to-eat-and-drink) · [Viewing the ride so far](#viewing-the-ride-so-far) · [Reading the map](#reading-the-map) · [Moving and zooming the map](#moving-and-zooming-the-map) · [Riding in the dark](#riding-in-the-dark)
- **[Navigation](#navigation)**: [Navigating to a place](#navigating-to-a-place) · [Choosing a way](#choosing-a-way) · [Saving a place](#saving-a-place) · [Finding something nearby](#finding-something-nearby) · [Choosing a point on the map](#choosing-a-point-on-the-map) · [Following a saved route](#following-a-saved-route) · [Adding routes](#adding-routes) · [Reading turn prompts](#reading-turn-prompts) · [Going off course](#going-off-course) · [Avoiding a closed road](#avoiding-a-closed-road) · [Riding a loop](#riding-a-loop) · [Riding back](#riding-back) · [Previewing a route](#previewing-a-route) · [Stopping navigation](#stopping-navigation) · [Riding climbs](#riding-climbs) · [Slowing down for sharp bends](#slowing-down-for-sharp-bends) · [Riding without satellites](#riding-without-satellites) · [Planning a long ride](#planning-a-long-ride)
- **[Maps](#maps)**: [Three ways to get maps](#three-ways-to-get-maps) · [Downloading maps over Wi-Fi](#downloading-maps-over-wi-fi) · [Sending maps from a computer](#sending-maps-from-a-computer) · [Copying maps by USB cable](#copying-maps-by-usb-cable) · [Updating maps](#updating-maps) · [Deleting maps](#deleting-maps) · [Choosing what the map shows](#choosing-what-the-map-shows)
- **[Connected features](#connected-features)**: [Connecting to Wi-Fi](#connecting-to-wi-fi) · [Using the web page](#using-the-web-page) · [Pairing your iPhone](#pairing-your-iphone) · [Calls and messages](#calls-and-messages) · [Do not disturb](#do-not-disturb) · [Chinese, Japanese, Korean and emoji](#chinese-japanese-korean-and-emoji) · [Music](#music)
- **[Sensors](#sensors)**: [Pairing a sensor](#pairing-a-sensor) · [Choosing ANT+ or Bluetooth](#choosing-ant-or-bluetooth) · [Setting the wheel size](#setting-the-wheel-size) · [Setting your zones](#setting-your-zones) · [Using a radar](#using-a-radar) · [Removing a sensor](#removing-a-sensor)
- **[History](#history)**: [Viewing a ride](#viewing-a-ride) · [Seeing your totals and records](#seeing-your-totals-and-records) · [Riding a ride again](#riding-a-ride-again) · [Saving rides on a computer](#saving-rides-on-a-computer) · [Deleting a ride](#deleting-a-ride) · [Copying the rides of the stock firmware](#copying-the-rides-of-the-stock-firmware)
- **[Customizing](#customizing)**: [Profiles](#profiles) · [Changing the pages](#changing-the-pages) · [Arranging the fields of a page](#arranging-the-fields-of-a-page) · [Changing the buttons](#changing-the-buttons) · [Ride settings](#ride-settings) · [Preferences](#preferences) · [Changing the language](#changing-the-language) · [Saving your setup](#saving-your-setup) · [Starting over](#starting-over)
- **[About the unit](#about-the-unit)**: [Turning the unit on and off](#turning-the-unit-on-and-off) · [Charging the unit](#charging-the-unit) · [Making the battery last longer](#making-the-battery-last-longer) · [Using the battery saver](#using-the-battery-saver) · [Updating vélo-rs](#updating-vélo-rs) · [Connecting the unit as a USB drive](#connecting-the-unit-as-a-usb-drive) · [What vélo-rs changes on the unit](#what-vélo-rs-changes-on-the-unit) · [Network and privacy](#network-and-privacy) · [Specifications](#specifications)
- **[Troubleshooting](#troubleshooting)**: [The unit does not respond](#the-unit-does-not-respond) · [The unit starts with the stock firmware](#the-unit-starts-with-the-stock-firmware) · ["Safe start after crashes" appears](#safe-start-after-crashes-appears) · [There is no position](#there-is-no-position) · [The map is grey](#the-map-is-grey) · [A place is not found](#a-place-is-not-found) · [No way is found](#no-way-is-found) · [A sensor does not connect](#a-sensor-does-not-connect) · [The iPhone does not connect](#the-iphone-does-not-connect) · [The web page does not open](#the-web-page-does-not-open) · [An upload is refused](#an-upload-is-refused) · [The clock is wrong](#the-clock-is-wrong) · [Going back to the stock firmware](#going-back-to-the-stock-firmware)
- **[Appendix](#appendix)**: [Data fields](#data-fields) · [Climb categories](#climb-categories) · [Tones](#tones) · [Symbols in the status bar](#symbols-in-the-status-bar) · [Button functions](#button-functions) · [Developer build](#developer-build)

## Getting started

Complete these tasks when you use the unit with vélo-rs for the first time.

1. Charge the unit ([Charging the unit](#charging-the-unit)).
2. Hold the power button to turn on the unit. The home screen opens.
3. Connect the unit to Wi-Fi ([Connecting to Wi-Fi](#connecting-to-wi-fi)).
4. Download the maps of the area where you ride ([Downloading maps over Wi-Fi](#downloading-maps-over-wi-fi)). Without them the unit still records rides, but it cannot show roads or find a way.
5. Go outdoors and wait for a position ([Acquiring satellite signals](#acquiring-satellite-signals)). The clock and the time zone set themselves.
6. *Optional:* Pair your sensors ([Pairing a sensor](#pairing-a-sensor)).
7. *Optional:* Pair your iPhone ([Pairing your iPhone](#pairing-your-iphone)).
8. Go for a ride.

### Your first ride

![1: Start on the home screen. 2: a riding page. 3: Pause in the control centre. 4: Finish beside it. 5: Save ride](images/start-finish.png)

1. On the home screen, select **Start**.
2. Ride. To see the next page, swipe sideways or press the right button.
3. At the end, swipe up from the bottom of the screen and tap **Pause**.
4. Tap **Finish** beside it.
5. Select **Save ride**.

To be guided somewhere, select **Where to?** on the home screen, before or after you start ([Navigating to a place](#navigating-to-a-place)).

## Introduction

> **WARNING**
>
> Watch the road, not the screen. Routes, turn prompts, bend warnings and radar alerts are only aids. They can be late, wrong or missing, because maps, satellite positions and sensors can be wrong. Always follow the road signs, and judge the traffic, the surface and your speed yourself. Set destinations and change settings while you are standing still. vélo-rs is an independent project and comes without any warranty.

### Buttons

<p><img src="images/unit.png" width="350" alt="The unit from the front, with its buttons and its screen numbered from 1 to 4"></p>

The power button (1) is on the far edge, at the left. The left button (3) and the right button (4) are on the near edge, below the touchscreen (2).

| | Left button | Right button | Power button |
| --- | --- | --- | --- |
| **On a riding page** | Press: zoom in. After the closest view comes the widest. On a page of figures: change how many there are.<br>Hold: open the home screen. | Press: next page.<br>Hold: lock or unlock the touchscreen. | Press: open the control centre.<br>Hold: turn off. |
| **In a menu** | Press: next item.<br>Hold: previous item. | Press: select the item.<br>Hold: lock or unlock the touchscreen. | Press: go back.<br>Hold: turn off. |
| **In the control centre** | Press: next item.<br>Hold: previous item. | Press: select the item.<br>Hold: lock or unlock the touchscreen. | Press: fill the screen, then close it.<br>Hold: turn off. |
| **When the unit asks something** | No | Yes | No |
| **When somebody calls** | Decline | Answer | Close the message |

Press the left and the right button together for a short press of the power button. On a riding page, this opens the control centre.

### Home screen

After you turn on the unit, the home screen opens by itself. It closes when you ride off. To open it during a ride, hold the left button or tap the bar at the top of the page.

<p><img src="images/home.png" width="400" alt="The home screen, with its parts numbered from 1 to 10"></p>

| No. | Part | Description |
| --- | --- | --- |
| 1 | Clock | The time. While you have paused the ride, it says **PAUSED** beside it. |
| 2 | Symbols | The connected sensors, the position, and the battery in percent. **No GPS** means that there is no position yet. See [Symbols in the status bar](#symbols-in-the-status-bar). |
| 3 | Close | Returns to the riding pages. While the touchscreen is locked, a lock is here instead. |
| 4 | Start | Starts the ride. Afterwards it says **Pause** or **Resume**. While you have paused the ride, **Finish** is beside it. |
| 5 | Profile | Your profile. Select it to use another one. During a ride, this tile shows time and distance, and opens the figures of the ride so far. |
| 6 | Where to? | Finds a place or a route. While you navigate, it shows the destination with the distance left and the time of arrival. |
| 7 | Rides | Your saved rides. |
| 8 | Maps | Downloads and manages maps. It says **No map** if there is none for where you are, and shows the progress of a download. |
| 9 | Sensors | Your sensors, and how many of them are connected. |
| 10 | Settings | Everything else. |

### Riding pages

While you ride, you see one of your riding pages. Every profile has its own ([Changing the pages](#changing-the-pages)). This is the first page of the profile Road.

<p><img src="images/riding.png" width="400" alt="A riding page with a map, with its parts numbered from 1 to 12"></p>

| No. | Part | Description |
| --- | --- | --- |
| 1 | Menu | Tap the bar at the top to open the home screen. |
| 2 | Pages | The dash is the page you see, the dots are the others. |
| 3 | Clock | A red dot means that the ride is being recorded. Two amber bars mean that auto-pause has stopped it. |
| 4 | Position | A black arrow means a good position. See [Symbols in the status bar](#symbols-in-the-status-bar). |
| 5 | Battery | The charge in percent. |
| 6 | Data fields | Each has its unit above the number. **TURN M** is the distance to the next turn in metres. To show something else, hold the field. |
| 7 | Turn prompt | Direction, distance and street of the next turn. Tap it to see all turns. Swipe it up to dismiss it. |
| 8, 9 | **+**, **−** | Zoom in and out. |
| 10 | Your position | The arrow points where you are heading. The coloured line ahead is the route. |
| 11 | Map layers | Chooses what the map shows. |
| 12 | Heights ahead | The next 5 km of the route, and the metres to climb. Tap it to see 2 km, 10 km or all of the route. |

### Control centre

The control centre has what you need while you ride. To open it, swipe up from the bottom of a riding page, press the power button, or press the left and the right button together.

<p><img src="images/controls.png" width="720" alt="The control centre below a riding page with its parts numbered from 1 to 6, the same with the ride paused, where 7 is Finish, and on the full screen, with the other parts numbered from 8 to 14"></p>

| No. | Part | Description |
| --- | --- | --- |
| 1 | Pause | Pauses the ride until you tap **Resume** in the same place. Before a ride, it is **Start**. |
| 2 | New lap | Marks a lap, and the ride goes on. |
| 3 | Dark | Dark or light colours. |
| 4 | DND | Do not disturb: keeps the calls and messages of your iPhone away. |
| 5 | Auto-brightness | Tap the sun to let the unit adjust the brightness to the light around you. The sun is then red, with an **A**. Turned off, the screen stays as bright as it is. |
| 6 | Brightness | Shows how bright the screen is now, also with auto-brightness. Slide to change it. |
| 7 | Finish | Ends the ride. It takes the place of **New lap** once you have paused the ride. |

Swipe up again, and the control centre fills the screen. It then has two more rows:

| No. | Part | Description |
| --- | --- | --- |
| 8 | Browse map | Move and zoom the map with the buttons, too ([Using the three buttons](#using-the-three-buttons)). |
| 9 | Route | Shows the whole route. |
| 10 | Sound | The tones of the unit. |
| 11 | Music | Opens the player for your iPhone. |
| 12 | Mark | Marks where you are. |
| 13 | Tools | More for the ride, the map and the page, such as **North up**, **Map layers** and larger fields. |
| 14 | Menu | Opens the home screen. |

A red line at the bottom of a button means that it is on. Auto-brightness shows it with the red sun instead.

| To do this | With a finger | With the buttons |
| --- | --- | --- |
| Open it | Swipe up from the bottom | **power** |
| Fill the screen | Swipe up again | **power** again, or **left** after the brightness |
| Make it small again | Swipe down | **power** twice: it closes and opens again |
| Close it | Swipe down, or tap the page above it | **power** once more |

Opening the control centre changes nothing: the ride is recorded as before. It also closes by itself after 20 seconds.

Everything else is on the home screen and its pages, for when you stand still.

### Using the touchscreen

- Tap something to select it. **‹** goes back, **✕** closes the menu.
- On a riding page, swipe sideways for the next or the previous page.
- On a riding page, swipe up from the bottom of the screen to open the control centre.
- Hold a data field to change it.
- On the map, drag to move, pinch or double-tap to zoom, and hold a point to go there.

### Locking the touchscreen

Lock the touchscreen in rain, or when a sleeve touches it. The buttons keep working.

1. Hold the right button. A lock appears at the top.
2. To unlock, hold the right button again.

This works on the riding pages, in menus and in the control centre.

### Using the three buttons

You can use the whole unit with its three buttons, with thick gloves or with the touchscreen locked. The left button moves to the next item, the right button selects the highlighted item, and the power button goes back. A page that you open with a button has its first item highlighted. **Hold** the left button to move back up. This starts a ride from the home screen:

<p><img src="images/buttons-start.png" width="82%" alt="1: the home screen with Start highlighted, press right. 2: the ride has started"></p>

| To do this | Press |
| --- | --- |
| Start a ride from the home screen | **right** |
| Pause a ride | **power**, then **right** |
| Go on with a paused ride | **power**, then **right** |
| Finish and save a ride | **power**, **right**, **right**, then **right**. If it is paused already: **power**, **left**, **right**, then **right**. |
| Mark a lap | **power**, **left**, then **right** |
| Browse the map | **power**, **power**, then **right** |
| Open the home screen | Hold **left**. |

**Browsing the map.** The map stays where you move it until you leave it. Press left to choose what the right button does: zoom, move, choose the point under the cross, or download the map there. Press right to do it, as often as you like. The power button leaves the map.

**Changing the brightness.** In the control centre, move to the bar with the sun. Every press of the right button makes the screen brighter. After 100 % it starts again at 5 %.

**Editing a page.** Select **Settings > Pages**, a page, and **Edit fields**. Press left to move to a field and right to change it. **Field layout** splits, removes, resizes and swaps fields.

**Downloading a map.** On the squares of a region, left moves from square to square, and right opens the one with the outline.

### Typing

To enter a name, a password or a place, tap the keys. The key under your finger is shown large. If it is the wrong one, slide to the right one before you lift your finger.

With the buttons, choose the row first and then the key:

<p><img src="images/buttons-typing.png" width="54%" alt="1: a row of the keyboard is highlighted, press right. 2: one key is highlighted, press right"></p>

1. Press left until the row with your key is highlighted, and press right.
2. Press left until the key is highlighted, and press right to type it. The row is then highlighted again.

If you are in the wrong row, press the power button to leave it.

**123** shows numbers and signs. The key at the bottom right finishes: **Find**, **Save** or **Join**.

### Acquiring satellite signals

1. Turn on the unit and go outdoors, away from high buildings and trees.
2. Wait until the map shows where you are. Until then it says **Searching for GPS** with the number of satellites. A tone tells you when the position is there.

**NOTE:** The satellites also set the clock. Until the very first position, the unit does not know your time zone and shows UTC.

## Riding

### Going for a ride

**Before the ride**

1. Turn on the unit, go outdoors and wait for the position.
2. Check the profile on the home screen. To use another one, select it.
3. *Optional:* Select **Where to?** and choose where to go ([Navigation](#navigation)).
4. Select **Start**.

**During the ride**

- To see the next page, swipe sideways or press the right button.
- To pause, open the control centre and tap **Pause**.
- To show something else in a field, hold the field.

**After the ride**

1. Open the control centre and tap **Pause**.
2. Tap **Finish** beside it.
3. Select an option:
   - **Save ride** saves the ride under **Rides**. It must be at least 50 metres long.
   - **Cancel** goes back. The ride stays paused.
   - **Discard ride** asks once more and then deletes the ride.

Navigation ends with the ride ([Stopping navigation](#stopping-navigation)).

**NOTE:** The unit writes the ride to its storage every five seconds. If it turns off on the way, the ride goes on when you turn it on again, until you finish it. If the storage has no room for a finished ride, the unit says **The ride is saved later**. Delete something, and it saves the ride by itself.

**TIP:** If you forget to start, the unit asks you once, after about a minute of riding: **Start ride?** Press the right button for yes. To record without asking, set **Settings > Preferences > Ride start** to **Automatic**. The ride then begins when you move, and a new one begins after a break of more than six hours.

### Pausing a ride

1. Open the control centre and tap **Pause**. At the top it says **PAUSED**.
2. To go on, tap **Resume**.

You can also select **Pause**, **Resume** and **Finish** on the home screen.

Your own pause is not the same as [auto-pause](#using-auto-pause):

| | Your own pause | Auto-pause |
| --- | --- | --- |
| **Begins** | When you tap **Pause** | When you stand still |
| **Ends** | When you select **Resume** | By itself, when you ride off |
| **At the top of a riding page** | **PAUSED** | Two amber bars. While the control centre is open: **AUTO-PAUSE** |
| **In the control centre** | **Resume** and **Finish** | **Pause** and **New lap**, as during the ride |

Closing the control centre ends neither of them. If you ride on without ending your own pause, the unit asks once after 20 seconds: **Resume?**

### Using auto-pause

Auto-pause stops the time while you stand still, for example at traffic lights. Two amber bars appear beside the clock. The ride goes on by itself one or two seconds after you ride off.

1. Select **Settings > Ride settings > Auto-pause**.
2. Select an option:
   - **Off**
   - **Below 2 km/h**, if you climb very steep roads.
   - **Below 3 km/h**, which is set at first.
   - **Below 4 km/h** or **Below 5 km/h**, if the time runs on while you stand still or push the bike.

### Marking laps

To mark a lap yourself, open the control centre and tap **New lap**. The lap needs at least 10 metres.

To let the unit mark them:

1. Select **Settings > Ride settings > Auto lap**.
2. Select **Every km**, **Every 5 km**, **Every 10 km** or **At each climb**. The last one begins a lap at the foot and at the top of each climb of your route.

After each lap, its time, distance and average speed appear for six seconds at the bottom of the page.

**TIP:** If you mark laps often, put **New lap** on a button. The button preset **Laps** does that ([Changing the buttons](#changing-the-buttons)).

### Getting reminders to eat and drink

1. Select **Settings > Ride settings > Fuel reminder**.
2. Select **Every 15 min**, **Every 20 min** or **Every 30 min**.

**Time to refuel** then appears after each such time in motion. Breaks do not count.

### Viewing the ride so far

On the home screen, select the tile with time and distance. You see distance, time, speeds, climbing, laps, and the values of your sensors. From here you can also ride back ([Riding back](#riding-back)).

### Reading the map

| On the map | It means |
| --- | --- |
| Blue arrow | You. The arrow is hollow while the position is only estimated. |
| Coloured line with arrows | The route. Its colour shows how steep it is ([Climb categories](#climb-categories)). It is purple where it is flat or goes down. |
| Yellow arrow | The next turn. |
| Grey lines | Roads. The larger the road, the darker the line. |
| Green lines | Cycleways. |
| Sand-coloured, dashed lines | Unpaved roads, tracks and paths. |
| Dull red lines | Motorways. Not for bikes. |
| Plain grey ground | There is no map here yet. |

The farther you zoom out, the less the map shows. Small lanes and names go first. Long lanes, connected cycleways and roads over passes stay.

### Moving and zooming the map

<p><img src="images/map.png" width="400" alt="A page with a map that was moved, with its keys numbered from 1 to 5"></p>

| No. | Key | Description |
| --- | --- | --- |
| 1 | Compass | Turns the map with you, or keeps north up. **N** means that north is up. |
| 2 | Red target | Returns to your position. It appears after you moved the map. |
| 3 | Stacked sheets | Chooses what the map shows. |
| 4, 5 | **+**, **−** | Zoom in and out. |

- On a small map, the arrows pointing outwards fill the screen with the map. The arrows pointing inwards bring the page back.
- The map zooms by itself, with your speed and before turns. After you zoom, your zoom stays for one minute.
- After you move the map, it returns to you by itself after 15 seconds. While you stand still, it stays where it is.
- To see all of your route, swipe up twice from the bottom of the screen and tap **Route**.

**Maps of rides and routes.** The map of a saved ride, a saved route or the way to a place can be moved and zoomed as well. Tap the map on its page. For the route you follow, select its name on the home screen, and then **Whole route**. The arrows pointing outwards show all of it again, and **‹** goes back to the page. With the buttons, press left to choose what the right button does, as in **Browse map**.

### Riding in the dark

1. Select **Settings > Preferences > Theme**.
2. Select an option:
   - **Light**
   - **Dark**
   - **Sunset to sunrise** changes by itself. The unit knows the sunset from your position.

To change at once, tap **Dark** in the control centre. Warnings, climbs and the radar keep their colours.

## Navigation

The unit finds places and ways on the maps in its storage. It needs no network, and nobody learns where you are or where you want to go. For this you need the maps of the area ([Maps](#maps)).

### Navigating to a place

![1: Find a place. 2: typing the name. 3: the list of results. 4: three ways to get there](images/whereto.png)

1. Select **Where to? > Find a place**.
2. Enter a name and select **Find**. You can look for a town, a street, a pass, a peak or a station.
3. Select the place in the list. The list also shows the distance.
4. Select one of the three ways, then select **Go**.

**TIPS for finding a place**

- Part of a name is enough, from the beginning of a word. Accents and capital letters do not matter, and one letter may be wrong.
- For a street, add the town: **gare annecy** finds Rue de la Gare in Annecy.
- Leave out the house number. The maps have none.
- The last six places are under **Where to? > Recent**.

### Choosing a way

For each place, the unit looks for three ways.

| Way | Description |
| --- | --- |
| **Balanced** | A good mix. It avoids large roads where that costs little. |
| **Quiet** | Prefers cycleways and quiet streets, even if it takes longer. |
| **Direct** | The shortest way that makes sense, also along larger roads. |

The bar under each way shows what you ride on: cycleways (dark green), quiet streets (light green), roads (yellow), busy roads (red), and paths and unpaved roads (brown). Farther down you see the climbing, the way on the map from the green to the red dot, and the length of each kind of road. Tap the map to move and zoom it.

- You can select **Go** as soon as your way is there. You do not have to wait for the others.
- The times are for flat roads.
- The way may go against a one-way street where the map data says that bicycles may do so. Follow the signs on the street.
- To avoid unpaved roads, turn on **Settings > Ride settings > Prefer paved**. A short unpaved piece can remain if the way around is much longer.

### Saving a place

![1: the page of a point on the map, with Save place. 2: typing its name. 3: the saved places at the top of Where to?](images/saved.png)

Save your home, your work or a favourite café under a name. Saved places are at the top of **Where to?**, so you need three taps to be on your way: **Where to?**, the place and **Go**.

**To save a place:**

1. Find the place as in [Navigating to a place](#navigating-to-a-place), or hold it on the map.
2. Select **Save place**. If you see the ways to the place, it is below them, at the end of the page.
3. Enter a name and select **Save**.

**TIP:** To save where you are, hold your own position on the map.

**To rename or delete a saved place:**

1. Select **Where to?** and the place.
2. Select **Saved place** at the end of the page.
3. Select **Rename** or **Delete place**.

- You can save eight places. Each has its own name, and they are at least 30 metres apart.
- The places are in the file `VELO/places.csv`, one on each line: latitude, longitude, name. You can edit it on a computer, or copy it to another unit ([Connecting the unit as a USB drive](#connecting-the-unit-as-a-usb-drive)).

### Finding something nearby

1. Select **Where to? > Nearby**.
2. Select **Water**, **Food and drink**, **Bike shop**, **Toilets** or **Train station**.
3. Select a place. The nearest comes first, and the list goes up to about 25 km.
4. Select **Go**.

### Choosing a point on the map

1. Hold the point on the map. With the buttons, use **Browse map > Choose point** in the control centre.
2. Select an option:
   - **Navigate here** offers the three ways to it.
   - **Mark location** keeps the point as **Marked place** under **Where to?**. There is one marked place at a time.
   - **Save place** keeps it under a name of its own ([Saving a place](#saving-a-place)).
   - **Map here** shows whether the unit has this map, and downloads it.

### Following a saved route

1. Select **Where to? > Routes**.
2. Select a route. You see it on the map, with its length and its climbs. Tap the map to move and zoom it.
3. Select an option:
   - **Start route**
   - **Ride in reverse**
   - **Rename** or **Delete route**
4. Ride off. If you are not on the route yet, the unit leads you to it.

At the end of the route, navigation ends by itself ([Stopping navigation](#stopping-navigation)).

While you follow the route, select its name on the home screen to see **Turns**, the length, the climbing and more.

**TIP:** Get the maps for a route before the ride: select the route's name on the home screen and then **Route maps**. If it says **Downloaded**, you have everything.

### Adding routes

You can use the GPX and FIT files of other planners and bike computers.

- **In a browser:** Open the web page of the unit, select **Routes**, and drop the files there ([Using the web page](#using-the-web-page)).
- **By cable:** Copy the files into the folder `VELO/ROUTES` ([Connecting the unit as a USB drive](#connecting-the-unit-as-a-usb-drive)).

**NOTE:** If a file has no turns, the unit works them out when you start the route. A recorded line often runs some metres beside the road, so the unit looks for the roads on its maps that fit the line best. Where a map is missing, there are no turns: get the map, and start the route again. If the file has no heights, they come from the elevation data of the maps.

### Reading turn prompts

The prompt appears in good time before each turn, with its direction, distance and street.

| Prompt | It means |
| --- | --- |
| <img src="images/prompt-turn.png" width="240" alt="An arrow to the left, 110 m, La Rue-d'en-Haut"> | In 110 metres, turn left into La Rue-d'en-Haut. |
| <img src="images/prompt-roundabout.png" width="240" alt="A 2 in a circle, 180 m, Route de l'Alpe d'Huez"> | In 180 metres, take the second exit of the roundabout. |

A small arrow at the right of the prompt shows a turn that follows at once.

- One tone means that a turn is near. Two tones mean turn now.
- Tap the prompt to see all turns. Select a turn to see it on the map.
- To dismiss the prompt, swipe it up or sideways.

A road that only bends is not announced.

### Riding to several places

![1: a plan with three stops, and Add stop below them. 2: the map with the numbers of the stops. 3: Stop reached](images/stops.png)

One ride can lead to up to six places, one after the other: the baker, the lake and back home.

1. Choose the first place as in [Navigating to a place](#navigating-to-a-place), but do not select **Go** yet.
2. Select **Add stop** below it.
3. Choose the next place. You can pick a saved or recent one, look for one, or select **Point on the map**. **Back here** leads back to where you are now.
4. Add more in the same way, then select **Go**.

The distance and the times at the top of the plan are for the whole ride. During the ride, the distance left and the time of arrival are for the next stop.

**To change the order or remove a stop,** select it in the list, and then **Ride to it earlier** or **Remove stop**.

On the way:

- At each stop, the unit shows **Stop reached** with its name. The way to the next one is there at once, so you can ride on or rest as long as you like.
- A stop counts when you come past it, even on another road up to 50 metres away. The unit does not send you back.
- **To add a stop,** select the name of the place on the home screen and then **Add stop**. It becomes the next one, and all others follow.
- **To leave one out,** select **Skip stop** on the same page or under **Tools** in the control centre. If you ride somewhere else for a while, the unit asks once: **Skip stop?** Press the right button for yes.
- If the unit restarts, the stops that are left are still there.

### Going off course

When you leave the route, a red prompt shows the distance and the direction back to it, and a tone sounds. Here, the route is 90 metres behind you:

<p><img src="images/prompt-off-course.png" width="240" alt="Red: an arrow pointing back, 90 m, Off the route"></p>

If you ride on, the unit looks for a new way after eight seconds: back to your route, or to your place. If you do not follow it, the next one is more likely to go on ahead than to send you back.

Maps and satellite positions can be some metres off, so the line on the map may run beside the road. As long as you ride along it, up to about 50 metres away, the unit takes it for your road. A wrong road that runs so close beside the right one is noticed only when it leads away from it.

If you leave a route on purpose, you can turn this off:

1. Select **Settings > Ride settings > Off course**.
2. Select **Alert only**. You still see the prompt, but the route stays as it is.

To ask for a new way yourself, select the route or the place on the home screen, and then **Rejoin route** or **Recalculate**.

### Avoiding a closed road

1. On the home screen, select the name of your route.
2. Select **Avoid closed road**. The unit looks for a way around the next 600 metres of the route.
3. To go back to the route at any time, select **End detour**.

If there is no way around, the unit says so.

### Riding a loop

A loop is a route that ends where it begins. The two ends of a ride you recorded may be up to 150 metres apart. A loop needs no special setting.

- The unit leads you to the start of the loop. There you can wait as long as you like: it begins when you ride off. To begin somewhere else, select the route's name on the home screen and then **Join nearest point**, or just ride along the loop for 400 metres.
- A loop that you begin somewhere else also ends there. To end it at its own start, select the route's name and then **End at route start**.
- If you ride it the other way round, the unit asks once: **Reverse?** Press the right button for yes.
- At its end, the unit shows **Arrived**. The loop stays for another round, and the unit counts the rounds. To end it, ride away or rest there for three minutes.

### Riding back

| To ride back | Select |
| --- | --- |
| To where the ride began, on the way that suits you best | Home screen > time and distance > **Back to start**, or **Where to? > Back to start** |
| The way you came | Home screen > time and distance > **Retrace ride** |
| Along your saved route, in the other direction | Home screen > the route's name > **Reverse route** |

### Previewing a route

While you stand still, you can watch the ride on the screen at four times its speed. Nothing is recorded.

1. Start the route, and select its name on the home screen.
2. Select **Preview route**.
3. To end it, select **Stop preview**, or ride off.

### Stopping navigation

Navigation ends by itself:

- **When you are there.** The unit shows **Arrived** with the name of the place or route, and a tone sounds. The ride is still recorded. If you left a route for the place, the route goes on.
- **When you finish the ride**, whether you save or discard it. Only a ride of less than 50 metres does not count.

The end on the map is seldom exactly where you want to go. About 40 metres before it is near enough. If you stop within about 80 metres, for example at a car park, the unit waits for a minute, and then you have arrived too.

To stop navigation earlier:

1. On the home screen, select the name of the route or place.
2. Select **Stop navigation**.

The ride is still recorded.

### Riding climbs

At the foot of each climb of your route, the climb page opens by itself. At the top, the page from before comes back.

<p><img src="images/climb.png" width="400" alt="The climb page, with its parts numbered from 1 to 6"></p>

| No. | Part | Description |
| --- | --- | --- |
| 1 | **KM TO TOP** | The distance to the top. |
| 2 | **M TO TOP** | The metres still to climb. |
| 3 | **GRADE %** | How steep it is now. |
| 4 | **% TO TOP** | How steep it is on average from here to the top. |
| 5 | The climb | Which one it is, and its [category](#climb-categories). |
| 6 | You | Your position on the climb. The colours show how steep each part is. |

To look at the climbs before and after, tap the left or right half of the climb. Yours is back after 15 seconds.

**NOTE:** Climbs need a route or a destination with heights. The pages **Climb** and **Route profile** appear only then.

### Slowing down for sharp bends

On a route, the unit warns you if you are too fast for a sharp bend ahead. The prompt shows the bend and a speed for it, and disappears when you are slow enough.

| Prompt | It means |
| --- | --- |
| <img src="images/prompt-bend.png" width="240" alt="Yellow: a bend to the left, 80 m, Slow to 20 km/h"> | There is time to slow down. |
| <img src="images/prompt-bend-urgent.png" width="240" alt="Red: a bend to the left, 30 m, Slow to 20 km/h"> | It is urgent: slowing down now takes strong braking. |

To turn this off, use **Settings > Ride settings > Sharp bends**.

> **WARNING**
>
> The speed comes only from the shape and the slope of the route. The unit cannot see gravel, water, ice or traffic. No warning does not mean that a bend is safe.

### Riding without satellites

In a tunnel or under dense trees, the unit estimates where you are, for up to a few minutes. The map says **GPS weak: estimated**, and your arrow turns hollow. On a route, it follows the route. An estimated position is never written into the ride.

### Planning a long ride

A destination can be up to 100 km away in a straight line. For longer rides, choose a stop in between.

- Get the maps of the whole way before you leave. In the mountains, add the neighbouring valleys: the best road is often not in a straight line.
- If you see **Long detour**, look at the preview before you go. Often a map is missing. **Check missing map** opens the square that may help.
- If one of the three ways cannot be found, try **Direct**.

**NOTE:** On a route, the time of arrival takes the heights ahead and your own effort into account, not only your speed of the last minutes.

## Maps

### Three ways to get maps

| | Good for | How long it takes |
| --- | --- | --- |
| **Internet**, with the unit alone | The area around you, a route, a region | 35 to 53 seconds for a square of 55 km, in four regions that were measured. A country like France takes hours. |
| **Computer and Wi-Fi** | Whole countries | The computer prepares the maps and sends them. It shows the time left. |
| **Computer and USB cable** | Whole countries, without Wi-Fi | The computer prepares the same maps. Copying depends on the cable. |

You can stop each of them and go on later. What the unit has already is not sent again, so you can also mix them. A square of 55 km takes 5 to 40 MB.

### Downloading maps over Wi-Fi

![1: Add maps. 2: Country or region. 3: the squares of a region. 4: a download](images/maps.png)

1. Select **Maps > Add maps**.
2. If a line **Wi-Fi** is shown, select it and connect the unit first ([Connecting to Wi-Fi](#connecting-to-wi-fi)).
3. Select an option:
   - **Around here** is the square where you are.
   - **Route maps** are what your route still needs. **Download corridor** covers 2 km on each side and is quick. **Full maps** are better for detours.
   - **Country or region** lets you choose a continent, a country and a region. Then select one square, or **Download region**.
4. Select **Download**, **Resume download** or **Download region**.

In the picture of a region, green squares are on the unit, blue ones are being downloaded or waiting, and yellow ones are begun. The red dot is you.

- You can leave the page and ride while the maps arrive. Bluetooth sensors pause meanwhile, ANT+ sensors do not.
- If the connection is lost or the unit restarts, the download of a region goes on by itself.
- Heights for climbs and relief come with the maps.
- If you see **Some map details are missing** or **Downloaded, some details missing**, a server was busy. The map works, but it lacks names of peaks, or one-way streets that are open to bicycles. For a region, select **Check for updates** later ([Updating maps](#updating-maps)). A single map gets them when you delete it and download it again.

**TIP:** For a large region, connect the charger.

### Sending maps from a computer

You need the folder of this project and [Rust](https://rustup.rs) on the computer. The computer and the unit must be on the same network.

1. On the unit, select **Maps > Add maps > By Wi-Fi**, and turn on **Web page**. The address appears below the QR code, such as `https://192.168.1.50/123456`.
2. On the computer, look up the name of the region:

   ```sh
   tools/maps.sh list alps
   ```

3. Send the maps:

   ```sh
   tools/maps.sh send https://192.168.1.50/123456 france switzerland italy
   ```

The computer downloads and converts what it does not have yet, and then sends it. France, Switzerland and Italy together take about 2.6 GB on the unit, so connect the charger. The next time, `tools/maps.sh send` alone is enough. It sends every map that the unit does not have.

| Command | What it does |
| --- | --- |
| `tools/maps.sh get REGION…` | Only prepares the maps. With `--update`, it gets newer ones. |
| `tools/maps.sh show` | Shows which maps are ready on the computer. |

**TIP:** You can also open the web page of the unit, select **Maps**, and drop the folder with the maps there.

### Copying maps by USB cable

1. On the unit, select **Maps > Add maps > By USB cable**.
2. Turn on **Allow changes**, and select **Connect**. The unit restarts as a USB drive.
3. Connect the unit to the computer with the cable.
4. Copy the maps. Use the folder where the drive appears:

   ```sh
   tools/maps.sh copy /run/media/you/UNIT france
   ```

5. Eject the drive on the computer, and then pull the cable. The unit restarts.

### Updating maps

1. Select **Maps**.
2. Select **Check for updates**. The unit asks for newer maps of every region and downloads them.

If older maps have no heights yet, **Add elevation** gets them.

### Deleting maps

1. Select **Maps > Delete maps**.
2. Select the countries or regions, or **All maps**.
3. Select the red button, and confirm.

Your routes and rides stay. A map that another region on your list needs stays, too.

**NOTE:** The country maps of the stock firmware use much storage, and vélo-rs does not need them. You can delete them one by one under **Maps > Storage > Stock maps**. The stock firmware then has no map of that country until its app sends it again.

### Choosing what the map shows

1. Select **Settings > Map layers**, or the stacked sheets on the map.
2. Select an option:
   - **Layer preset** changes all layers at once.
   - **North up** keeps north at the top.
   - **Auto-zoom** lets the map zoom by itself.
   - The switches below turn single layers on or off.

| Layer preset | It shows |
| --- | --- |
| **Simple** | Roads, cycleways, road names, water, passes. |
| **Road** | The same, with food and drink, bike shops, stations, woods and fields. |
| **Everything** | The same, with paths, tracks, relief and contour lines. |

Every profile has its own layers. Signs for places appear when you zoom in.

#### Showing the roads you have ridden

Turn on **Ridden roads** under **Settings > Map layers**. The map then has a thin line on every road of your saved rides, black by day and white at night, also when you zoom out.

- The first time, the unit reads all your rides, the latest first. You can use it meanwhile, and the lines appear bit by bit.
- A new ride is added when you save it. If you delete a ride, its roads go too, unless you rode them another time.
- The lines are the same for all profiles and are off at first. They stay on the unit. Whoever looks at the map can see where you ride, and perhaps where you live.

## Connected features

### Connecting to Wi-Fi

1. Select **Settings > Wi-Fi**.
2. Turn on **Wi-Fi**.
3. Select your network.
4. Enter the password, and select **Join**.

The unit remembers one network and joins it when it needs it: for maps and for the web page. It turns Wi-Fi off after three minutes without use, or after one minute if you have paired Bluetooth devices. To forget the network, select **Forget network** on the same page.

**NOTE:** Wi-Fi and Bluetooth share one radio. While Wi-Fi is on, Bluetooth sensors and the iPhone pause. ANT+ sensors go on. During a ride with a connected Bluetooth sensor, the unit asks before it turns on Wi-Fi.

### Using the web page

The unit has its own web page. In a browser on the same network, you can use the unit like on its screen, arrange its pages with the mouse, and manage maps, routes, rides and settings.

![The web page in a browser: the live screen at the left, and the pages of the profile Road at the right](images/web.png)

1. On the unit, select **Settings > Web page**.
2. Turn on **Web page**.
3. Make sure that the phone or computer is in the same network. With a phone, scan the QR code on the unit. On a computer, enter the address below the code, such as `https://192.168.1.50/123456`.
4. The first time, the browser warns that the connection is not private. Check that the address is the one on the unit, and continue. In most browsers, this is under **Advanced** or **Show details**.

The browser warns because the unit signs its certificate itself: nobody can confirm an address in a home network. The connection is encrypted nevertheless. The browser can ask again when your network gives the unit another address.

| Tab | What you can do there |
| --- | --- |
| **Maps** | Download maps of a region or single squares, update them, and delete them. |
| **Routes** | Add GPX and FIT files, start a route, save it as a GPX file, rename or delete it. |
| **Rides** | See the details of a ride, save it as a FIT file or as a route, and add rides from other bike computers. |
| **Pages** | Arrange the pages of each profile. |
| **Settings** | All settings, the buttons, the battery curve, and your setup as a file. |

The web page turns off with Wi-Fi and when the unit restarts.

> **NOTICE**
>
> Everybody with the address or its QR code can see your screen, so also where you are. Use the page only in a network you trust. The unit tells you once about every device that opens the page and lists it. To shut everybody out, select **Change code**.

If the browser shows only a short text with two commands, the web page is not on the unit yet. See [Updating vélo-rs](#updating-vélo-rs).

### Pairing your iPhone

With a paired iPhone, the unit shows calls and messages and controls the music. Android phones are not supported.

<p><img src="images/iphone-pair.png" width="50%" alt="1: Pair iPhone. 2: the unit asks whether both screens show the same number"></p>

1. On the unit, select **Settings > Phone > Pair iPhone**. Keep this page open.
2. On the iPhone, open **Settings > Bluetooth**, and tap **velo-rs**.
3. Compare the six digits on both screens. If they are the same, confirm on the iPhone, and select **Yes** on the unit.
4. If the iPhone asks, allow it to share system notifications.

**TIP:** If **velo-rs** is not in the list, get the free app nRF Connect on the iPhone, scan, and connect there. The unit can also appear under its old name, which begins with **CC700P_**.

### Calls and messages

<p><img src="images/calls.png" width="50%" alt="A message at the bottom of the map, and a call with Decline and Answer"></p>

- A message appears at the bottom of the page for eight seconds. Tap it or press a button to close it earlier.
- For a call, select **Answer** (right button) or **Decline** (left button). You speak on the iPhone or its headset. The power button only closes the message.
- Close to a turn, the turn comes first.

To choose what may appear, select **Settings > Phone**, and use the switches under **Show**. An app is added to the list with its first message. **Sound** turns off the tones of the phone only.

The unit does not save messages, names or titles.

### Do not disturb

Tap **DND** in the control centre. Calls and messages stay away until you turn it off again. Music is not affected.

### Chinese, Japanese, Korean and emoji

The unit itself has Latin letters only. For calls, messages and music, you can add the others once:

1. Select **Settings > Phone > More letters**.
2. Select **Download**. This needs Wi-Fi and 27 MB.

To remove them, select **Delete letters** on the same page. This is not possible while the unit is in Chinese, because its screens use them, too.

### Music

The unit controls the music on your iPhone, with every app.

<p><img src="images/music.png" width="50%" alt="The music player, and a riding page with the player below four fields"></p>

To open the player, swipe up twice from the bottom of the screen and tap the note. Tap the round key to play or pause, and the keys beside it to skip. The bar at the bottom changes the volume: left is quieter, right is louder.

To have the music on a riding page, select **Settings > Pages > Add page > Music**. You can also put the field **Music** on any page.

To control the music with gloves, put **Play / pause music** or **Next track** on a button ([Changing the buttons](#changing-the-buttons)).

## Sensors

The unit works with these sensors:

| | ANT+ | Bluetooth |
| --- | --- | --- |
| Heart rate, power, cadence, speed | Yes | Yes |
| Radar | Yes | No |
| Electronic gears | Yes | No |

### Pairing a sensor

![1: Pair sensor. 2: the sensors found. 3: your sensors. 4: one sensor](images/sensors.png)

1. Wake the sensor: put on the heart rate strap, or turn the crank or the wheel.
2. Select **Sensors > Pair sensor**. The unit searches for one minute.
3. Select the sensor under **Tap to pair**.
4. To see its reading, its battery or its radio, select it in the list.

From now on, the sensor connects by itself. Its readings get a place on your pages. You can move or remove them like any other field.

**NOTE:** The unit remembers eight sensors, and connects to up to four over Bluetooth at a time. ANT+ sensors are ready about ten seconds after you turn on the unit.

### Choosing ANT+ or Bluetooth

If a sensor appears twice in the list, choose **ANT+**. It has its own radio and works while Wi-Fi is on. Of each kind of ANT+ sensor, the unit uses one.

A Bluetooth sensor often talks to only one device at a time. If yours is missing, disconnect it from your phone or watch.

### Setting the wheel size

A speed sensor needs the size of your wheel. The unit measures it with GPS over the first 500 metres. Until then it says **Calibrating** under **Wheel size**. Ride these metres outdoors with a clear sky.

### Setting your zones

With a heart rate strap or a power meter, the unit can show how hard you ride: in a zone from 1, very easy, upwards. It needs one number from you for each. Without the numbers, everything else still works.

1. Select **Settings > Preferences**, and **Highest heart rate** or **Threshold power**.
2. Select **Enter number**, type it, and select **Save**.

- **Highest heart rate:** The most beats a minute your heart reaches. A hard climb with a sprint at its end shows it. 208 minus 0.7 times your age is a rough guess, and can be wrong by 10 beats or more.
- **Threshold power:** The watts you can just hold for an hour, also called FTP. Ride as hard as you can for 20 minutes, and take 95% of the average.

The page now lists your zones. To change the number, select **Change**. To go without zones again, select **Turn off**.

| Heart rate zone | Of your highest heart rate |
| --- | --- |
| 1 Very easy | Below 60% |
| 2 Easy | From 60% |
| 3 Moderate | From 70% |
| 4 Hard | From 80% |
| 5 Very hard | From 90% |

| Power zone | Of your threshold power |
| --- | --- |
| 1 Recovery | Up to 55% |
| 2 Endurance | Up to 75% |
| 3 Tempo | Up to 90% |
| 4 Threshold | Up to 105% |
| 5 VO2 max | Up to 120% |
| 6 Anaerobic | Up to 150% |
| 7 Sprint | Above 150% |

To see the zone while you ride, add the field **Heart rate zone** or **Power zone** to a page ([Changing the pages](#changing-the-pages)). The small digit behind the point shows how far you are in the zone. After the ride, see how long you were in each zone ([Viewing a ride](#viewing-a-ride)).

> **CAUTION**
>
> Ask a doctor before you ride as hard as you can, if you have a heart condition or have not trained for a long time.

### Using a radar

When the radar is connected, a strip at the right edge shows the 150 metres behind you.

<p><img src="images/radar.png" width="360" alt="A riding page with the strip of the radar, and three marks on it numbered from 1 to 3"></p>

| No. | Sign | Description |
| --- | --- | --- |
| 1 | Arrow | You. |
| 2 | Yellow circle | A vehicle. Two short tones. |
| 3 | Red diamond | A fast vehicle. Three short tones. |

If the edge is green, the radar sees nothing. Several vehicles close together sound only once. If the connection is lost, the unit says **Radar lost**.

> **WARNING**
>
> A radar can miss vehicles. Always look back before you turn or change your line.

### Removing a sensor

Select **Sensors**, the sensor, and **Forget sensor**.

## History

### Viewing a ride

1. Select **Rides**.
2. Select a ride.

<p><img src="images/ride.png" width="50%" alt="1: a ride with its map and its figures. 2: the same map over the whole screen, zoomed in"></p>

The page begins with the map and the four main figures. Farther down are the heights, all other figures with the values of your sensors, and a table of the laps. Tap the map to move and zoom it ([Moving and zooming the map](#moving-and-zooming-the-map)).

With sensors, the page shows more:

- **Heart rate zones** and **Power zones:** how long you were in each zone, if you have set your numbers ([Setting your zones](#setting-your-zones)).
- **Weighted power:** the even power that would have been as hard as this ride. Climbs and sprints count more than in the average.
- **Best 5 min** and **Best 20 min:** your highest average power over that time.
- **Work** and **Energy:** what you did at the pedals, and about how much your body used for it. For energy you need a power meter.
- **Laps: heart and power:** the averages of each lap.

Without a power meter, long climbs still say something about your power. After a climb of five minutes or more, **Estimated from the climbs** shows the watts for each kilogram of you and your bike together. The estimate leaves out wind, and it is too high if you rode behind others. For a threshold power in watts, multiply the last figure by the weight of you, your bike and your luggage in kilograms.

### Seeing your totals and records

Select **Rides**, and **Totals**. The table shows the distance, the time, the metres climbed and the number of rides of this week, this month, this year, and of all rides on the unit. A week begins on Monday. Below are your longest ride, the one with the most climbing, and the one that took longest. Select one to open it.

Rides that you copied from the stock firmware or added on the web page count too. Rides that you delete no longer count.

### Riding a ride again

Select **Rides**, the ride, and **Repeat ride**. The unit leads you along the same way, with the turns from its maps ([Adding routes](#adding-routes)). If the ride ended where it began, see [Riding a loop](#riding-a-loop).

### Saving rides on a computer

Every ride is a FIT file, which other programs and training sites can read.

- **In a browser:** Open the web page of the unit, select **Rides**, and save the ride ([Using the web page](#using-the-web-page)).
- **By cable:** Copy the files from the folder `VELO/RIDES` ([Connecting the unit as a USB drive](#connecting-the-unit-as-a-usb-drive)).

### Deleting a ride

Select **Rides**, the ride, and **Delete ride**, and confirm.

### Copying the rides of the stock firmware

The stock firmware keeps its rides in a form that other programs cannot read. vélo-rs can make FIT files of them.

1. Select **Rides**.
2. Select **Copy … stock rides**.

The originals stay as they are.

## Customizing

### Profiles

A profile holds the pages, the map layers and the ride settings for one kind of riding. The unit has three at first, and room for six.

| Profile | What it shows |
| --- | --- |
| **Road** | A map, five figures, climbs and the route profile. |
| **Gravel** | The same, with paths and tracks on the map. |
| **Commute** | A map with time and arrival, and a page with a large clock. It prefers paved roads. |
| **Training** | Lap times first, with a lap every 5 km. Add it yourself. |

**To change the profile,** select it on the home screen, and choose another one.

**To add a profile:**

1. Select **Settings > Profile > Add profile**.
2. Select **Copy …** to begin with your present profile, or one of the four above.
3. Select **Name** to give it a name.

### Changing the pages

A profile can have up to eight pages. The first one opens when you turn on the unit.

1. Select **Settings > Pages**.
2. Select an option:
   - To add a page, select **Add page** and what it should show.
   - To change a page, select the page.
3. For a page, select an option:
   - **Edit fields** arranges it.
   - **Show this page** hides it or shows it again.
   - **Preview** shows how it looks.
   - **Move up** and **Move down** change the order.
   - **Remove page** deletes it.

One page with a map always stays.

### Arranging the fields of a page

A page can have up to twelve fields. This example shows the average speed instead of the distance.

![1: the list of pages. 2: one page. 3: its fields. 4: the list of data fields](images/pages.png)

1. Select **Settings > Pages**, and the page.
2. Select **Edit fields**.
3. Tap the field, and tap it again. Select what it should show. See [Data fields](#data-fields) for the list.
4. Change the layout if you like:
   - Drag the red marks between the fields to change their size.
   - Drag a field onto another one to swap them.
   - Tap a field, and select **Split** or **Remove**.
5. Select **Done**.

**TIP:** During a ride, hold a field to change it. The same list has **Arrange this page**.

**NOTE:** A field without a value shows something useful instead. Without a route, for example, **Next turn** becomes the distance.

### Changing the buttons

1. Select **Settings > Buttons**.
2. To change all buttons, select **Button preset**, and an option:
   - **Standard:** Left zooms, right changes the page, power opens the control centre.
   - **Pages:** Left and right change the page, power marks a lap.
   - **Laps:** Left marks a lap, right changes the page, power starts and pauses.
3. To change one button, select it, and then what it should do ([Button functions](#button-functions)).

In menus the buttons always work as described in [Buttons](#buttons). Holding the power button always asks whether to turn off. If no button opens the home screen or the control centre, holding the left button opens the home screen.

### Ride settings

Select **Settings > Ride settings**. These settings belong to the profile you use.

| Setting | What it does |
| --- | --- |
| **Auto-pause** | Stops the time while you stand still ([Using auto-pause](#using-auto-pause)). |
| **Auto lap** | Marks laps by distance or at climbs ([Marking laps](#marking-laps)). |
| **Off course** | **Automatic** looks for a new way when you leave the route. **Alert only** just tells you. |
| **Prefer paved** | Avoids unpaved roads when it looks for a way. |
| **Sharp bends** | Warns you before sharp bends. |
| **Fuel reminder** | Reminds you to eat and drink. |

### Preferences

Select **Settings > Preferences**. These settings are the same for all profiles.

| Setting | What it does |
| --- | --- |
| **Theme** | Light or dark colours, or dark from sunset to sunrise. |
| **Auto-brightness** | Adjusts the screen to the light around you. |
| **Sound** | Turns the tones on or off. |
| **Language** | English, German, French, Italian or Chinese (simplified), on the unit and on the web page. The names of places, routes and profiles stay as they are. |
| **Units** | Kilometres and metres, or miles and feet. |
| **Clock** | 24 or 12 hours. |
| **Time zone** | **Where I am** follows your position and summer time. You can also choose a city. |
| **Ride start** | **Manual** waits for **Start**. **Automatic** records when you move. |
| **Auto power-off** | Turns the unit off after 30 minutes or one hour without use. It stays on while charging, and while you pedal on a trainer. |
| **Highest heart rate** | For your heart rate zones ([Setting your zones](#setting-your-zones)). |
| **Threshold power** | For your power zones. |

### Changing the language

1. Select **Settings > Preferences > Language**.
2. Select **English**, **Deutsch**, **Français**, **Italiano** or **Chinese**.

The screens and the web page change at once. For Chinese, the unit first asks you to download its characters: this needs Wi-Fi and 16 MB, and only once. If you have [more letters](#chinese-japanese-korean-and-emoji) for your messages already, nothing is downloaded. The unit stays in its language until the characters are ready, and then changes by itself. In German, French and Italian, numbers get a decimal comma. Names stay as they are: places, streets, routes, map regions, and what you have named yourself. The pages for developers, the log and the tools on a computer are always in English.

If the unit is in Chinese, its screens are in English while it is a USB drive: the characters are on the storage that the computer uses then.

The keyboard of the unit has Latin letters. Use them also for routes, profiles and places that you name on the web page or in a file: the unit shows **?** for every Chinese character that is not on its own screens. [More letters](#chinese-japanese-korean-and-emoji) are only for calls, messages and music.

This manual uses the English names. If the unit is in a language that you cannot read, select the gear on the home screen, scroll down to the symbol with the three sliders, and then select the fourth item. It has the symbol with two letters. The languages are listed under their own names, except Chinese, which is the last one.

### Saving your setup

The setup file holds your profiles, pages, buttons, colours, units, clock format, ride start, auto power-off, and your numbers for the zones. Save it before you start over, or to bring your setup to another unit. Each unit keeps its own saved places, and its own settings for sound, auto-brightness, battery saver and time zone.

1. Open the web page of the unit, and select **Settings**.
2. Select **Save setup file**. The browser saves the file `velo-setup.vset`.
3. To use the file later, select **Load setup file**.

### Starting over

1. Select **Settings > About > Start over**.
2. Select **Start over** to confirm.

This resets profiles, pages, buttons and preferences, and removes your numbers for the zones. Sound and auto-brightness come back on, and the time zone returns to **Where I am**. Maps, routes, rides, saved places and the Wi-Fi password stay.

## About the unit

### Turning the unit on and off

- **To turn it on,** hold the power button.
- **To turn it off,** hold the power button, and select **Turn off** or press the right button. You can also just keep holding. The left button cancels.

A ride that is not finished goes on when you turn the unit on again.

### Charging the unit

1. Connect the unit to a USB charger or a computer with the cable.
2. Charge it until the battery is full.

You can use the unit while it charges. If it is off, the charge appears for ten seconds. Tap the screen or press a button to see it again.

### Making the battery last longer

**Settings > Battery** shows how much the unit uses, how long it will last, and what takes how much. It needs about an hour to know.

- Lower the brightness, or leave **Auto** on.
- Leave the unit alone during a break. After two minutes the light goes down to a third. It comes back when you ride on, touch the screen or press a button.
- Keep Wi-Fi off while you ride.
- Set **Auto power-off** if you tend to forget the unit.
- For the longest rides, use the battery saver.

### Using the battery saver

The light of the screen uses the most battery. With the battery saver, the screen stays dark until there is something to see. The unit goes on recording and navigating, and it stays connected to your sensors and your iPhone.

Turn it on with **Settings > Battery > Battery saver**. When the battery is down to 20 % on a ride, the unit offers it once.

The screen lights up:

- before each turn and each sharp bend, when you leave the route, and at the foot of a climb,
- when a car comes from behind, if you have a radar,
- for a message, a call and everything else that the unit has a tone for, also with the sound off,
- for 30 seconds when you tap it or press a button. In the dark, a tap or a short press only turns on the light.

With the battery saver on, Wi-Fi turns off ten seconds after the last download. When the unit is charged to 80 %, the battery saver turns itself off.

### Updating vélo-rs

A new version comes over Wi-Fi: the unit gets the newest release by itself, or a computer in the same network sends one. The unit accepts only files that are signed with the key that belongs to the firmware on it: a release accepts releases, and your own build accepts what you signed. To change from one to the other, install it by cable, as described in the [README](../README.md#install).

**To update to the newest release:**

1. Finish your ride, and charge the unit to at least 15 %.
2. Select **Settings > About > Check for update**. The unit turns Wi-Fi on if it knows a network, and asks GitHub for the newest release.
3. If there is a newer one, select **Install**, and **Install** once more to confirm.
4. Wait until the unit has restarted. The download is about 4 MB. The web page comes with it.

> **NOTICE**
>
> Do not turn off the unit while it shows **Installing…**

The unit never looks for updates by itself. If you built vélo-rs yourself, **About** shows **From your computer** instead.

**To send a release from a computer,** for example to go back to an older one:

1. Download the file that ends in `standard.zip` from the [releases](../../../releases), and unpack it. Open a terminal in its folder.
2. On the unit, select **Settings > Web page**, and turn it on. Use the address that it shows in the commands below. If it shows one without `https://`, write `http://` before it. On Windows, write `curl.exe` instead of `curl`.
3. Send the firmware:

   ```sh
   curl -k -H "@velo-fw.sig" --expect100-timeout 120 --data-binary "@velo-fw.bin" https://192.168.1.50/123456/update
   ```

4. The unit asks **Allow upload?** Check that it is your own request, and select **Allow**.
5. The unit checks the file, and asks **Install update?** Select **Install**. The unit restarts.
6. Send the matching web page, with the address that the unit shows now, and select **Allow** once more:

   ```sh
   curl -k -H "@velo-page.sig" --expect100-timeout 120 --data-binary "@velo-page.bin" https://192.168.1.50/123456/part
   ```

**If you built vélo-rs yourself,** one command in the folder of this project does steps 3 to 6:

```sh
target/release/ota push 192.168.1.50/123456
```

`-k` lets `curl` accept the certificate that the unit signed itself. What the unit installs is protected by the signatures.

After an installation by cable, the web page is still missing. Send it once, as in step 6, or with `target/release/ota page` and the address if you built vélo-rs yourself.

Each question waits for 45 seconds, and only the screen and the buttons of the unit can answer it. The unit refuses an upload during a ride, during a map download, and below 15 % battery without a charger.

### Connecting the unit as a USB drive

As a drive, the unit shows its folder `VELO` with rides, routes, maps and logs.

1. Finish your ride.
2. Select **Settings > USB**.
3. *Optional:* To copy something onto the unit, turn on **Allow changes**. Otherwise the drive can only be read.
4. Select **Connect**. The unit restarts and shows that it is a drive.
5. Connect the cable to the computer.
6. When you are done, eject the drive on the computer. The unit restarts.

> **NOTICE**
>
> Eject the drive before you pull the cable. Otherwise files can be damaged. The unit shows **Do not pull the cable** while something is being written.

To leave without a computer, press the left or right button.

### What vélo-rs changes on the unit

The unit has room for two firmwares. The stock firmware stays in the first slot, and vélo-rs uses the second one. It writes only to two places:

- its own slot, for itself and its settings,
- the folder `VELO` on the storage, for maps, routes, rides and logs.

The stock firmware, its settings and its rides stay as they are. Its country maps go only if you delete them yourself. Maps and routes leave 200 MB of the storage free, so that there is always room for your rides.

If the power fails during an update, the stock firmware starts. Install vélo-rs again by cable. If vélo-rs crashes three times in a row, it starts without map and route. After six times, the stock firmware starts.

### Network and privacy

**What the unit sends**

The unit connects to the internet only for maps, letters and updates, and only after you ask for them. It has no account and sends no statistics.

| For | It asks | They learn |
| --- | --- | --- |
| Single maps | OpenFreeMap | Which area you want |
| Regions | Geofabrik | Which region you want |
| Peaks, passes, and one-way roads open to bicycles | An Overpass server | Which area you want |
| Heights | Terrain Tiles on AWS | Which area you want |
| Letters and emoji | jsDelivr | That you want them |
| Updates | GitHub | That your network looks for a new vélo-rs, and for which of the two builds |

These connections are encrypted, and the unit checks who answers.

**What the unit keeps**

- The Wi-Fi name and password are encrypted. The key is on the storage in `VELO/PROGRAM/wifi.key`. It also protects the connection to the web page. Do not give this file away, also not with a backup.
- Of your iPhone, it keeps the pairing and the list of apps. It keeps no messages, names or titles.
- Rides, ridden roads, recent places and saved places are not encrypted. Whoever has the unit can see them.
- The log has no positions, network names or passwords.
- Old backups and the stock firmware can hold their own copy of your Wi-Fi password.

**Who can reach the unit**

- The web page is off until you turn it on. Its address has a code of six digits. After 20 different wrong codes, the page turns itself off.
- Nobody can install anything without your **Allow** on the unit.
- The Bluetooth address changes, so that others cannot recognise the unit. Only your iPhone can.

### Specifications

| Property | Value |
| --- | --- |
| Screen | 240 × 320 pixels, touch |
| Buttons | Three |
| Radios | GPS, Wi-Fi, Bluetooth, ANT+ |
| Connector | USB-C |
| Profiles | 6, with up to 8 pages each and 12 fields on a page |
| Sensors | 8 remembered, 4 at a time over Bluetooth |
| Longest way to a place | 100 km in a straight line |
| Files | Routes from GPX and FIT, rides as FIT |
| Needed to save a ride | 50 metres |

The version, the free memory and the credits are under **Settings > About**.

## Troubleshooting

### The unit does not respond

Hold all three buttons for some seconds. The unit restarts, and the ride goes on.

### The unit starts with the stock firmware

An update was interrupted, or vélo-rs crashed six times in a row. Install vélo-rs again by cable ([README](../README.md#install)).

### "Safe start after crashes" appears

vélo-rs crashed three times in a row, and now starts without anything from its storage: no map, no route, no saved Wi-Fi, and it records no ride. Your files are still there. After a minute, turn the unit off and on again. It then starts as usual, and an unfinished ride goes on.

If it happens again, install a newer version, or save the files in `VELO/LOG` and report the problem.

### There is no position

- Go outdoors, and wait for one or two minutes with a clear view of the sky.
- Mount the unit with the screen facing the sky.
- If the status bar says **DEMO** or **PREVIEW**, end that first.

### The map is grey

There is no map for this area, or you zoomed far out. Tap **No map here: tap to get it**, or see [Downloading maps over Wi-Fi](#downloading-maps-over-wi-fi).

### A place is not found

- Enter less: the beginning of one word is enough.
- The unit searches only its own maps. Select **Add maps**.
- If it says that there was too little memory, wait until no download is running, and select **Try again**.

### No way is found

| Message | What to do |
| --- | --- |
| **There is no map for a part of the way**, or **There is no map of this area** | Download the maps here, there and in between. |
| **There is no road here**, or **There is no road there** | Move to a road, or choose a point on a road. |
| **… is too far to find a way** | Choose a stop in between. |
| **Not enough memory to find a way**, or **There are too many roads in between** | Wait until no download is running, try **Direct**, or choose a stop in between. |
| **No road on the map leads there**, or **No way was found** | Check whether a neighbouring map is missing. If not, the road there may be closed to bicycles. Choose another point. |

### A sensor does not connect

- Wake it: wear the strap, or turn the crank or the wheel.
- Turn off Wi-Fi. It pauses Bluetooth sensors.
- Disconnect the sensor from your phone or watch.
- Change its battery. The sensor's page shows the charge if the sensor tells it.
- Remove it, and pair it again.

### The iPhone does not connect

- Turn off Wi-Fi on the unit.
- If the unit was paired before, remove the old pairing on both: on the unit with **Forget iPhone**, and on the iPhone under **Settings > Bluetooth**, the **(i)** beside **velo-rs**, **Forget This Device**. Then pair again.
- If the iPhone is connected but no calls or messages appear, open the same **(i)**, and turn on **Share System Notifications**.

### The web page does not open

- Check that the unit still shows the address. The page turns off with Wi-Fi.
- Use a device in the same network. Some guest networks keep devices apart.
- Enter the whole address, with the code behind the slash.
- If too many wrong codes were tried, turn **Web page** on again.

### An upload is refused

Finish the ride, wait for the map download, or connect the charger. If the answer is **the signature is wrong**, the file was signed with another key than the one that belongs to the firmware on the unit ([Updating vélo-rs](#updating-vélo-rs)).

### The clock is wrong

Wait for a position. Then check **Settings > Preferences > Time zone**. **Where I am** is right for most people.

### Going back to the stock firmware

The [README](../README.md#go-back-to-the-stock-firmware) describes it. You need the backup you made before the installation.

## Appendix

### Data fields

The label is what stands above the number, here with metric units.

**Map and views**

| Name | Description |
| --- | --- |
| Map | The map with your route. |
| Climb | The climb from the side, with your position. |
| Route profile | The whole route from the side, and the climbs to come. |
| Laps | The list of your laps. |
| Music | The music player. |

**Speed and distance**

| Name | Label | Description |
| --- | --- | --- |
| Speed | KM/H | Your speed. ▲ or ▼ means faster or slower than your average. |
| Distance | KM | The distance of this ride. |
| Average speed | AVG KM/H | The average of this ride, without pauses. |
| Max speed | MAX KM/H | The highest speed of this ride. |

**Time**

| Name | Label | Description |
| --- | --- | --- |
| Riding time | RIDING | The time of this ride, without pauses. |
| Time of day | CLOCK | The time where you are. |
| Elapsed time | ELAPSED | The time since the start, with all pauses. |
| Sunset | SUNSET | When the sun sets where you are. |
| Daylight left | DAYLIGHT | Hours and minutes until sunset. |

**Altitude**

| Name | Label | Description |
| --- | --- | --- |
| Gradient | GRADE % | How steep it is now. |
| Climbed | CLIMBED M | The metres climbed on this ride. |
| Altitude | ALT. M | Your height above sea level. |
| Climbing speed | CLIMB M/H | Metres of height in an hour, from the last minute. |

**Climb**

| Name | Label | Description |
| --- | --- | --- |
| Distance to top | KM TO TOP | Before the climb: **FOOT KM**, the distance to its foot. |
| Climbing to top | M TO TOP | The metres still to climb. |
| Gradient to top | % TO TOP | The average from here. Before the climb: **CLIMB %**, the average of the climb. |

**Route and turns**

| Name | Label | Description |
| --- | --- | --- |
| Distance left | KM LEFT | To the end of the route, or to the place. |
| Arrival | ARRIVAL | The time when you will be there. |
| Climbing left | TO CLIMB | The metres still to climb on the route. |
| Next turn | TURN KM, TURN M | The distance to the next turn. |
| Direction | NORTH, NE … | Where you are heading, also in degrees. |
| Time left | TIME LEFT | Hours and minutes until you are there. |
| Next street | STREET | The street after the next turn. |

**Laps**

| Name | Label | Description |
| --- | --- | --- |
| Lap: time | LAP TIME | The time of this lap. |
| Lap: distance | LAP KM | The distance of this lap. |
| Lap: average speed | LAP KM/H | The average of this lap. |
| Lap: climbed | LAP UP M | The metres climbed in this lap. |
| Last lap: time | LAST LAP | The time of the lap before. |
| Lap: heart rate | LAP HEART | The average of this lap. |
| Lap: power | LAP W | The average of this lap. |
| Lap: cadence | LAP RPM | The average of this lap. |

**Heart and power**

| Name | Label | Description |
| --- | --- | --- |
| Heart rate | HEART | Beats per minute. |
| Average heart rate | AVG HEART | The average of this ride. |
| Cadence | CADENCE | Turns of the crank per minute. |
| Power | WATTS | The mean of the last three seconds. |
| Average power | AVG W | The average of this ride. |
| Gear | GEAR | The gear in use, from electronic gears. |
| Heart rate zone | HR ZONE | 3.5 is the middle of zone 3 ([Setting your zones](#setting-your-zones)). |
| Power zone | PWR ZONE | 3.5 is the middle of zone 3. |
| Max heart rate | MAX HEART | The highest of this ride. |
| Max power | MAX W | The highest of this ride. |
| Weighted power | WEIGHTED | The even power that would have been as hard as this ride. |
| Work | WORK KJ | What you did at the pedals, from the power meter. |
| Energy | KCAL | About what your body used for that work. |

**Graphs**

| Name | Description |
| --- | --- |
| Graph: speed | The last 20 minutes. |
| Graph: altitude | The last 20 minutes. |
| Graph: route ahead | The heights ahead, coloured by how steep they are. |
| Graph: heart rate | The last 20 minutes. |
| Graph: power | The last 20 minutes. |

**Other**

| Name | Label | Description |
| --- | --- | --- |
| Temperature | DEGREES C | Measured in the unit. In the sun, it is warmer than the air. |
| Battery | BATTERY % | The charge of the unit. |
| Battery: hours left | BATT LEFT | Known after about an hour of use. |

### Climb categories

A climb is at least 500 metres long and at least 3 % steep on average. Its category comes from its length in metres, multiplied by its average gradient in percent.

| Category | Length × gradient | For example |
| --- | --- | --- |
| HC | 80,000 or more | 10 km at 8 % |
| 1 | 64,000 or more | 9 km at 7.5 % |
| 2 | 32,000 or more | 5 km at 7 % |
| 3 | 16,000 or more | 3 km at 6 % |
| 4 | 8,000 or more | 2 km at 5 % |

The colours of climbs and of the route show how steep each part is:

| Gradient | Colour |
| --- | --- |
| Below 2 % | Grey, or purple on the map |
| 2 to 4 % | Green |
| 4 to 7 % | Yellow |
| 7 to 10 % | Orange |
| 10 to 15 % | Red |
| 15 % and more | Dark purple-red |

### Tones

| When | Tone |
| --- | --- |
| You pause or go on | A click |
| A lap, a reminder, a question or a message | One quiet tone |
| A turn is near | One tone |
| Turn now | The same tone twice |
| A sharp bend ahead | Two quick beeps |
| Too fast for the bend | Three quick beeps |
| Off the route, or in the wrong direction | One tone of its own |
| A vehicle behind you (radar) | Two beeps |
| A fast vehicle behind you (radar) | Three beeps |
| The position is found, a way is found, the ride begins, the ride is saved, you have arrived, a call, turning off | Each has its own tone |

### Symbols in the status bar

| Symbol | Meaning |
| --- | --- |
| Red dot beside the clock | The ride is being recorded. |
| Two amber bars beside the clock | Auto-pause has stopped the time. |
| **AUTO-PAUSE** | The same, while the control centre is open. |
| **PAUSED** | You have paused the ride. |
| **Map 43%** | A map is being downloaded. |
| **PREVIEW** | You are watching a preview. |
| Black arrow | A good position. |
| Amber arrow | The position is old or estimated. |
| Dim arrow | No position. |
| Heart with a number | So many of your sensors are connected. Without any there is no heart. |
| Red heart | A sensor that took part in this ride has dropped out. |
| Lock | The touchscreen is locked. |
| Circle with a bar | Do not disturb is on. |
| Waves | Wi-Fi is on. |
| Red battery | 20 % or less. |
| Green battery | Charging. |

With **Ride start** on **Automatic**, the unit always records, so there is no red dot and there are no amber bars.

### Button functions

You can put these functions on the left button, the left button held, the right button, the right button held, and the power button.

| Function | What it does |
| --- | --- |
| **Nothing** | The button does nothing. |
| **Next page**, **Previous page** | Changes the riding page. |
| **Zoom in**, **Zoom out** | On a page of figures: fewer and larger, or more and smaller fields. |
| **Menu** | Opens the home screen. |
| **Control centre** | Opens the control centre. |
| **New lap** | Marks a lap. |
| **Start / pause** | Starts the ride, pauses it, or goes on. |
| **Finish and save** | Ends the ride and saves it. |
| **Touch lock** | Locks or unlocks the touchscreen. |
| **Toggle theme** | Light or dark. |
| **Map orientation** | North up, or turning with you. |
| **Toggle map** | To the page with the map, and back. |
| **Whole route** | Shows all of the route. |
| **Mark location** | Marks where you are. |
| **Back to start** | Leads you back to where the ride began. |
| **Toggle Wi-Fi** | Turns Wi-Fi on or off. |
| **Do not disturb** | Keeps calls and messages away, or lets them appear again. |
| **Music** | Opens the player. |
| **Play / pause music**, **Next track** | Controls the music on your iPhone. |

### Developer build

The developer build is the same firmware with tools for testing. It has everything from this manual, and in addition:

- **Settings > Developer** with the frame rate, what the map and the GPS are doing, a log of everything, and a demo.
- A tab **Developer** and a switch for the demo on the web page.

The demo is a made-up ride up to Alpe d'Huez. Your own ride pauses meanwhile, and nothing of the demo is recorded. It needs a map of its own ([demo/README.md](../demo/README.md)).
