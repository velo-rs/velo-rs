#!/usr/bin/env bash
# Draws the pictures of the documents: screens from the simulator with made-up data, with numbers and marks. The unit around
# a screen, tools/unit.svg, is only there where a button is to be pressed. They show the standard build, as the manual does.
# Needs ImageMagick with librsvg, and the font Inter.
#
#   tools/screens.sh                       into docs/images/, all that the demo map is enough for. web.png also needs Chromium,
#                                          or another browser of that family in BROWSER
#   tools/screens.sh STORAGE GEO           overview.png, whereto.png, saved.png and maps.png there, which show the country around Annecy
#   ALL=1 tools/screens.sh STORAGE GEO     out/screens-all.png: every screen there is on one sheet, to look at after a change
#
# STORAGE is a folder that stands for the storage chip, with a map of Annecy; GEO is one with the region files. RIDES
# may name a folder with rides, instead of a made-up one.
set -e
cd "$(dirname "$0")/.."
STORE=$1 GEO=$2 MAP="demo/Alpe d'Huez (demo).vpak" OUT=docs/images
[ -f "$MAP" ] || { echo "$MAP is missing: demo/README.md says how to make it"; exit 1; }
if [ $# != 0 ] && { [ ! -d "$STORE" ] || [ ! -d "$GEO" ]; }; then sed -n '2,/^set -e/{/^#/s/^# \?//p}' "$0"; exit 1; fi
if [ -n "$ALL" ]; then
  cargo build --locked --release -q -p sim
  SIM=target/release/sim
else
  cargo build --locked --release -q -p sim --no-default-features --target-dir target/standard
  SIM=target/standard/release/sim
fi
FONT=$(fc-match -f '%{file}' 'Inter:style=Regular') BOLD=$(fc-match -f '%{file}' 'Inter:style=Bold')
T=$(mktemp -d)
trap 'rm -rf "${T:?}"' EXIT
mkdir -p "$OUT" "$T/empty" "$T/raw"

# ---- drawing: everything is twice the size of the screen, with nothing behind it ----
RED='#b40f0f' BLUE='#0a6fd6' LINE='#8b939c'
shown() { # SCREEN OUT [X1,Y1,X2,Y2]   a screen alone, inside a fine line; the box is an outline around what to tap
  local box=() shape x1 y1 x2 y2
  if [ -n "$3" ]; then
    IFS=, read -r x1 y1 x2 y2 <<<"$3"
    shape="roundrectangle $((2 * x1 + 3)),$((2 * y1 + 3)) $((2 * x2 + 3)),$((2 * y2 + 3)) 14,14"
    box=(-fill none -stroke white -strokewidth 14 -draw "$shape" -stroke "$BLUE" -strokewidth 8 -draw "$shape")
  fi
  magick -size 486x646 xc:none -fill "$LINE" -draw 'roundrectangle 0,0 485,645 11,11' \
    \( "$T/$1.png" -scale 200% -alpha set \( -size 480x640 xc:none -fill white -draw 'roundrectangle 0,0 479,639 9,9' \) \
      -compose DstIn -composite \) -compose over -geometry +3+3 -composite "${box[@]}" -depth 8 "$2"
}
unit() { # SCREEN OUT BUTTON   the unit around it, with the button to press in blue. "none" is no button; without any, only the screen
  if [ -n "$3" ]; then
    sed "/id=\"$3\"/s/#key/#press/" tools/unit.svg > "$T/unit.svg"
    magick -background none "$T/unit.svg" \( "$T/$1.png" -scale 200% \) -geometry +74+180 -composite -depth 8 "$2"
  else
    shown "$1" "$2"
    magick -size 628x1032 xc:none "$2" -geometry +71+177 -composite -depth 8 "$2"
  fi
}
marked() { # PICTURE OUT SCALE ADD "SIDE X Y"...   numbers around it, each with a line to X,Y, times SCALE and plus ADD
  local from=$1 out=$2 scale=$3 add=$4 n=${FIRST:-0} w h lines=() numbers=() side x y ax ay
  read -r w h < <(identify -format '%w %h\n' "$from")
  shift 4
  for mark in "$@"; do
    read -r side x y <<<"$mark"
    n=$((n + 1)) x=$((x * scale + add + 68)) y=$((y * scale + add + 68)) ax=$x ay=$y
    case $side in
      left) ax=26 ;;
      right) ax=$((w + 110)) ;;
      above) ay=26 ;;
      below) ay=$((h + 110)) ;;
      on) ax=$x ay=$y ;;
    esac
    lines+=(-draw "line $ax,$ay $x,$y" -draw "circle $x,$y $((x + 5)),$y")
    numbers+=(-fill "$RED" -draw "circle $ax,$ay $((ax + 23)),$ay" -fill white -annotate "+$((ax - w / 2 - 68))+$((ay - h / 2 - 68))" "$n")
  done
  magick -size "$((w + 136))x$((h + 136))" xc:none "$from" -geometry +68+68 -composite \
    -stroke white -strokewidth 7 -fill white "${lines[@]}" -stroke "$RED" -strokewidth 3 -fill "$RED" "${lines[@]}" \
    -stroke none -font "$BOLD" -pointsize 27 -gravity center "${numbers[@]}" -trim +repage -strip -depth 8 "$out"
}
numbered() { # SCREEN "SIDE X Y"...   a screen with its parts numbered, X,Y in its own pixels
  shown "$1" "$T/shown.png"
  marked "$T/shown.png" "$OUT/$1.png" 2 3 "${@:2}"
}
row() { # NAME HOW "SCREEN [MARK]"...   side by side, by shown or unit; HOW ends in + for a number above each
  local name=$1 how=$2 n=0 all=() screen mark w
  shift 2
  for step in "$@"; do
    read -r screen mark <<<"$step"
    n=$((n + 1)) all+=("$T/row$n.png")
    "${how%+}" "$screen" "$T/row$n.png" "$mark"
    [ "$how" != "${how%+}" ] || continue
    w=$(identify -format %w "$T/row$n.png")
    magick -size "${w}x72" xc:none -fill "$RED" -draw "circle $((w / 2)),34 $((w / 2)),7" -fill white -font "$BOLD" -pointsize 34 \
      -gravity center -annotate +0-2 "$n" "$T/row$n.png" -append "$T/row$n.png"
  done
  montage "${all[@]}" -tile "${#all[@]}x1" -geometry +12+2 -background none -strip -depth 8 "$OUT/$name.png"
}
prompt() { # NAME SCREEN   only the strip with the next turn
  magick "$T/$2.png" -crop 240x54+0+87 +repage -scale 200% -strip -depth 8 "$OUT/$1.png"
}

if [ $# = 0 ]; then
  screen() { # NAME ARGS...   with a blank storage chip and made-up sensors
    "$SIM" shot "$MAP" "$T/$1.png" --storage "$T/empty" "${@:2}"
  }
  screen home --waiting --pos 45.09,6.065 --route /dev/null --page menu
  numbered home "above 30 7" "above 166 8" "right 232 22" "left 10 80" "right 230 80" "left 10 152" "left 10 218" "right 230 218" \
    "left 10 284" "right 230 284"
  screen riding --at 0.62 --ridden 0.4
  numbered riding "above 13 -1" "above 46 -1" "above 102 -1" "above 191 -1" "above 226 -1" "right 236 45" "right 236 116" \
    "right 238 207" "right 238 251" "left 118 224" "left 4 251" "left 34 317"
  screen controls --at 3 --ridden 2 --idea 1 --control --phone --body
  screen controls2 --at 3 --ridden 2 --idea 1 --control --act Pause --phone --body
  numbered controls "left 14 232" "above 91 206" "above 149 206" "right 226 232" "left 14 291" "right 200 291"
  FIRST=6 numbered controls2 "above 91 206"
  screen controls3 --at 3 --ridden 2 --idea 1 --control --pulled --touched --phone --body
  FIRST=7 numbered controls3 "on 12 164" "on 126 164" "on 183 164" "on 12 236" "on 69 236" "on 126 236" "on 183 236"
  magick -background none \( "$OUT/controls.png" -gravity east -splice 24x0 \) \( "$OUT/controls2.png" -gravity east -splice 24x0 \) "$OUT/controls3.png" -gravity south +append -strip -depth 8 "$OUT/controls.png"
  rm "$OUT/controls2.png" "$OUT/controls3.png"
  screen map --at 3 --ridden 2 --idea 1 --tap "120,180,128,150"
  numbered map "right 234 109" "left 6 204" "left 6 248" "right 234 204" "right 234 248"
  screen climb --at 6 --ridden 3 --idea 3
  numbered climb "left 6 48" "right 234 48" "left 6 114" "right 234 114" "right 208 168" "left 84 255"
  screen radar --at 4 --ridden 0.45 --radar --idea 1
  numbered radar "right 243 28" "right 243 188" "right 243 277"

  unit riding "$T/unit.png" none
  marked "$T/unit.png" "$OUT/unit.png" 1 0 "above 181 11" "right 544 470" "below 136 1004" "below 492 1004"

  screen finish0 --at 3 --ridden 2 --idea 1 --control
  screen finish1 --at 3 --ridden 2 --idea 1 --control --act Pause
  screen finish2 --at 3 --ridden 2 --page finish
  row start-finish shown+ "home 8,46,117,116" riding "finish0 8,200,60,264" "finish1 65,200,117,264" "finish2 8,79,232,123"
  screen home2 --waiting --pos 45.09,6.065 --route /dev/null --page menu --press left
  row buttons-start unit+ "home2 right" riding
  screen typing1 --at 3 --page name --press left
  screen typing2 --at 3 --page name --press left,right,left,left
  row buttons-typing unit+ "typing1 right" "typing2 right"

  screen turn --at 4 --ridden 3.5 --idea 1
  screen off --at 3 --ridden 2 --off 90 --idea 1
  screen bend --at 2.09 --down --ridden 0.3 --speed 48
  screen bend2 --at 2.15 --down --ridden 0.3 --speed 42
  prompt prompt-turn turn
  prompt prompt-roundabout riding
  prompt prompt-off-course off
  prompt prompt-bend bend
  prompt prompt-bend-urgent bend2

  screen pages1 --at 3 --page pages
  screen pages2 --at 3 --page datapage --n 1
  screen pages3 --at 3 --page arrange --n 1 --tap 60,150
  screen pages4 --at 3 --page arrange --n 1 --tap "60,150;60,150;120,239"
  row pages shown+ "pages1 8,93,232,136" "pages2 8,47,232,90" "pages3 2,109,118,187" "pages4 8,139,232,182"
  screen sensors1 --at 3 --page sensors
  screen sensors2 --at 3 --page sensors --tap 120,65 --search
  screen sensors3 --at 3 --ridden 2 --body --page sensors
  screen sensors4 --at 3 --ridden 2 --body --page sensor
  row sensors shown+ "sensors1 8,51,232,95" "sensors2 8,75,232,118" "sensors3 8,47,232,90" sensors4
  screen phone1 --at 3 --page phone
  screen phone2 --at 3 --pair 123456
  row iphone-pair shown+ "phone1 8,94,232,137" "phone2 124,254,227,304"
  screen phone3 --at 3 --ridden 2 --idea 1 --phone --message 'Sam|See you at the café'
  screen phone4 --at 3 --ridden 2 --idea 1 --phone --call Sam
  row calls shown phone3 phone4
  music=(--at 3 --ridden 2 --phone --music 'Morning on the pass|The Lanterns')
  screen music1 "${music[@]}" --page music
  screen music2 "${music[@]}" --idea 8
  row music shown music1 music2

  # A ride and its map, zoomed in as with the buttons. The ride is made up, along the route of the demo.
  "$SIM" rode "$MAP" "$T/rides" > /dev/null
  "$SIM" shot "$MAP" "$T/ride1.png" --storage "$T/rides" --at 3 --page ridefile
  "$SIM" shot "$MAP" "$T/ride2.png" --storage "$T/rides" --at 3 --page ridemap --tap "217,206;217,206"
  row ride shown+ "ride1 6,74,234,220" ride2

  # The page in a browser, with nothing on the storage chip but the demo, below a drawn line for the address.
  BROWSER=${BROWSER:-chromium} PORT=8197
  if command -v "$BROWSER" > /dev/null; then
    "$SIM" live "$MAP" --port $PORT --storage "$T/chip" > /dev/null &
    trap 'kill %1 2> /dev/null; wait; rm -rf "${T:?}"' EXIT
    # The unit says once who opens the page: let that be over.
    curl -s --retry 5 --retry-connrefused --retry-delay 1 -o /dev/null "http://127.0.0.1:$PORT/sim/" || { echo "the simulator does not answer"; exit 1; }
    sleep 9
    "$BROWSER" --headless=new --disable-gpu --hide-scrollbars --no-first-run --disable-background-networking --disable-sync \
      --user-data-dir="$T/browser" --window-size=1120,720 --timeout=5000 --screenshot="$T/web.png" "http://127.0.0.1:$PORT/sim/#pages" 2> /dev/null
    magick -size 1120x54 xc:'#ececec' -fill '#b4b6b8' -draw 'circle 26,27 26,20' -draw 'circle 50,27 50,20' -draw 'circle 74,27 74,20' \
      -fill white -draw 'rectangle 110,11 1096,43' -fill '#090909' -font "$FONT" -pointsize 17 -annotate +128+33 'https://192.168.1.50/123456' \
      "$T/web.png" -append -bordercolor "$LINE" -border 2 -strip -depth 8 "$OUT/web.png"
  else
    echo "$BROWSER is missing: $OUT/web.png stays as it was"
  fi
  exit
fi

ANNECY="$STORE/VELO/MAPS/Annecy 9-264-182.vpak" HERE="--pos 45.899,6.129"
if [ -z "$ALL" ]; then
  annecy() { # NAME ARGS...
    "$SIM" shot "$ANNECY" "$T/$1.png" --storage "$STORE" --geo "$GEO" $HERE --route /dev/null "${@:2}"
  }
  annecy place1 --page whereto
  annecy place2 --page find --n talloires
  annecy place3 --find talloires
  annecy place4 --find talloires --pick Talloires
  row whereto shown+ "place1 8,47,232,90" "place2 164,277,237,317" "place3 8,47,232,90" "place4 8,260,232,304"
  # The same storage, with places of a rider who does not exist, and none of their rides.
  mkdir -p "$T/kept/VELO"
  for f in "$STORE"/VELO/*; do [[ ${f##*/} = @(places.csv|RIDES) ]] || ln -s "$(realpath "$f")" "$T/kept/VELO/"; done
  printf 'latitude,longitude,name\n45.8992,6.1294,Home\n45.9160,6.1400,Work\n45.8598,6.1960,Swimming place\n' > "$T/kept/VELO/places.csv"
  annecy saved1 --page place
  annecy saved2 --page nameplace
  "$SIM" shot "$ANNECY" "$T/saved3.png" --storage "$T/kept" --geo "$GEO" $HERE --route /dev/null --page whereto
  stops() { "$SIM" shot "$ANNECY" "$T/$1.png" --storage "$T/kept" --geo "$GEO" $HERE --route /dev/null --waiting --idea 1 --page whereto --pick "Work;Add stop;Swimming place;Add stop;Back here$2" "${@:3}"; }
  stops stops1 "" --press left,left,left,left,left,left,left,left
  stops stops2 ";Go"
  stops stops3 ";Go;@ride"
  row stops shown+ stops1 stops2 stops3
  row saved shown+ "saved1 8,192,232,235" "saved2 164,277,237,317" "saved3 8,72,232,116"
  annecy maps1 --page maps
  annecy maps2 --page addmaps --online
  annecy maps3 --page region --region rhone-alpes --online
  annecy maps4 --online --progress
  row maps shown+ "maps1 8,170,232,214" "maps2 8,121,232,164" "maps3 10,280,230,314" maps4
  "$SIM" shot "$MAP" "$T/turn.png" --storage "$T/empty" --at 0.62 --ridden 0.4
  "$SIM" shot "$MAP" "$T/climb.png" --storage "$T/empty" --at 6 --ridden 3 --idea 3
  "$SIM" shot "$MAP" "$T/figures.png" --storage "$T/empty" --at 3 --ridden 2 --body --idea 0 --night
  row overview shown turn climb place4 figures
  exit
fi

# ---- every screen there is, on one sheet ----
N=100 HEIGHTS=${HEIGHTS:-$1}
# Without a folder of rides, one is made up: along the route of the demo.
[ -n "$RIDES" ] || { RIDES=$T/rides; "$SIM" rode "$MAP" "$RIDES" > /dev/null; }
section() { G=$((${G:-10} + 1)); mkdir -p "$T/$G"; echo "$1" > "$T/$G/title"; }
labelled() { # NUMBER LABEL   what the screen is, below it
  magick "$T/raw/${1#*/}.png" \( -size 240x40 -background '#20262f' -fill '#e7eaf0' -font "$FONT" -pointsize 13 -gravity north caption:"$2" -gravity north -splice 0x6 \) -append "$T/$1.png"
}
one() { # LABEL ARGS...
  local n=$N g=$G label=$1; N=$((N + 1)); shift
  { "$SIM" shot "$MAP" "$T/raw/$n.png" --storage "$STORE" --geo "$GEO" "$@" || { echo "failed: $label"; return; }; labelled "$g/$n" "$label"; } &
  [ $((N % 8)) != 0 ] || wait
}
R="--at 3 --ridden 2 --body"
one_logo() { # LABEL MILLISECONDS
  "$SIM" logo "$MAP" "$T/raw/$N.png" --ms "$2"; labelled "$G/$N" "$1"; N=$((N + 1))
}
cable() { # LABEL ARGS...
  "$SIM" cable "$MAP" "$T/raw/$N.png" "${@:2}"; labelled "$G/$N" "$1"; N=$((N + 1))
}
there() { MAP=$ANNECY one "$1" $HERE "${@:2}"; }
ride() { STORE=$RIDES one "$1" --at 3 "${@:2}"; }

section "Riding pages: swipe between them, up to eight for each profile"
one "Map, with figures above and the climb below" --at 0.3 --ridden 0.25 --body
one "Figures. The arrow says faster or slower than the average" $R --idea 0
one "Map with figures" $R --idea 2
one "Climb: opens by itself at the foot" --at 6 --ridden 3 --idea 3
one "Arrows: tap left or right to look at the other climbs" --climbs --at 2 --ridden 0.25 --idea 3
one "Another climb. After 15 seconds yours is back" --climbs --at 2 --ridden 0.25 --idea 3 --peek 2
one "Route profile and the climbs to come" $R --idea 4
one "Laps" --at 5 --ridden 4.2 --idea 5 --set AutoLap=1
one "Heart, power and cadence" $R --idea 6
one "Graphs of the last 20 minutes" $R --idea 7
one "Everything is a cell of the grid, the map too" --at 1.9 --ridden 1 --body --grid 2:Map,ClimbView/2:RouteView,LapList/1:RouteGraph,Heart/1:Speed,Clock,Grade
one "One huge figure over the map" $R --grid 3:Map/3:Speed
one "Radar: a car from behind, and the gear in use" $R --radar --grid 4:Map/2:Speed,Gear
section "Turns and warnings: one small card. Swipe it away, or tap it for all turns"
one "Next turn, with its street" --at 0.62 --ridden 0.4
one "The same on a page of figures" --at 0.62 --ridden 0.4 --idea 0
one "Off the route: way and distance back" --at 3 --off 90 --idea 1
one "Sharp bend, in time: its shape, and the speed for it" --down --at 2.09 --ridden 0.3 --speed 48
one "Sharp bend, urgent. Gone once you are slow enough" --down --at 2.15 --ridden 0.3 --speed 42
one "A lap is over: a strip over the lowest row, for six seconds" --at 5 --ridden 2.02 --set AutoLap=1 --idea 1
one "Reminder to eat and drink" --at 8 --ridden 5.9 --set Remind=1 --idea 2
one "Asked once, if you forgot to start" --at 3 --ridden 0.43 --waiting --idea 1
one "And when you ride off with the ride paused" --at 3 --ridden 0.43 --forgot 23 --idea 1
one "In a tunnel: it goes on along the route by itself" --at 2.4 --ridden 1 --tunnel 14 --idea 1
one "Paused by itself: two bars by the clock" --at 3 --ridden 0.6 --idea 0 --speed 2.6
section "Switching on and off"
one_logo "When it starts" 350
one_logo "A moment later: Ferris, the crab of Rust" 1000
one "Hold the power button: it asks first" $R --held
one "In dark colours" $R --held --night
section "Control centre: swipe up from the bottom"
one "Before a ride: start it here" --at 3 --ridden 0.2 --waiting --control
one "On a ride: pause, new lap, dark, do not disturb, brightness" $R --control
one "Paused by itself: it goes on when you ride off" --at 3 --ridden 0.6 --speed 2.6 --control
one "Touch locked: hold lower right to unlock" $R --locked
one "The menu opens all the same: hold lower left" $R --locked --menu
one "Pulled up again: the map, sound, music, this place, tools" $R --control --pulled
one "Paused by hand: go on, or finish and save" $R --control --act Pause
one "In dark colours" $R --control --night --online
one "Menu" $R --page menu
one "This ride" $R --page ride
one "Finishing by the menu" $R --page endride
one "The ride is saved" $R --act Finish --idea 1
section "Changing the pages on the unit"
one "All pages of the profile" --at 3 --page pages
one "One page" --at 3 --page datapage --n 0
one "The grid: drag lines and cells" --at 3 --page arrange --n 0
one "A cell is chosen: split it, or remove it" --at 3 --page arrange --n 1 --tap 60,150
one "What a cell shows: the groups" --at 3 --page pick
one "Figures of a group" --at 3 --page group --n 0
one "Adding a page" --at 3 --page addpage
section "Routes and finding a way"
one "The route: ride it, look at it, find a way back" --at 3 --page route
one "All turns" --at 3 --page turns
one "Routes on the unit" --at 3 --page routes
one "One route" --at 3 --page routefile
there "All of a saved route, to move and zoom" --page routemap
one "Another name for it" --at 3 --page renameroute
one "A saved place" --at 3 --page saved
one "Its name" --at 3 --page nameplace
one "Deleting it" --at 3 --page deleteplace
one "Hold a finger on the map: go there" --at 3 --page place
section "Where to? Places, found on the unit's own maps, without a network"
there "Where to?" --page whereto
there "Part of the name is enough, and a small mistake is no matter" --page find --n "talloi"
there "A street and its town" --find "gare annecy"
there "What there is nearby" --page nearby
there "Food and drink nearby, by street" --page nearby --pick "Food and drink"
there "Three ways there, and what they go on" --find talloires --pick "Talloires"
there "The quiet one, all of it on the map" --find talloires --pick "Talloires;Quiet;Go"
section "Routes that are loops"
LOOP="--route tools/fixtures/loop.vrte"
loop() { MAP=$ANNECY one "$1" $LOOP "${@:2}"; }
loop "Not begun yet: to its start, or to the nearest point" --at 3 --ridden 0 --off 1500 --page route
loop "Begun halfway round: it ends where you began" --at 6 --ridden 0.2
loop "It says so once more here, and can be told otherwise" --at 6 --ridden 2 --page route
loop "Ridden the other way round: it asks once" --at 0.18 --ridden 0.18 --against
section "Maps"
one "Maps, by region" --at 3 --page maps
one "Add maps: three ways, on one page" --at 3 --page addmaps --online
one "By Wi-Fi: the address to send them to" --at 3 --page web --online --web https://192.168.1.50/123456
one "By USB cable" --at 3 --page usb
one "Maps arriving from a computer" --at 3 --page maps --online --arriving 860000,2000000
one "Countries and regions" --at 3 --page continents
one "A region: tap the squares to download" --at 3 --page region --region rhone-alpes
one "One square" --at 3 --page square --online
one "What to do with a region" --at 3 --page regionmore --region rhone-alpes --online
one "A country: its regions are on its own page" --at 3 --page regionmore --region france --online --scroll 200
one "The maps a route needs" --route tools/fixtures/loop.vrte --page routemaps --online
one "Maps outside of any region" --at 3 --page allmaps
one "Delete maps: tick what goes" --at 3 --page pickregions --tap "120,200"
one "It asks once" --at 3 --page deleteregion --region france
one "A download on its way" --at 3 --online --progress
one "What takes the room" --at 3 --page storage
one "Maps of the stock firmware" --at 3 --page stock
section "Rides and sensors"
ride "Rides, and those of the stock firmware to copy" --page rides
ride "One ride: its way, its figures" --page ridefile
ride "Farther down: the heights, heart, cadence, power" --page ridefile --scroll 290
ride "Its laps" --page ridefile --scroll 640
ride "Its map, larger" --page ridemap
ride "Moved and zoomed" --page ridemap --tap "217,206;217,206"
one "Looking for sensors: ANT+ and Bluetooth" --at 3 --page sensors --tap 120,65 --search
one "Your sensors" $R --page sensors
one "A new sensor gets its place on the pages" --at 1.2 --ridden 1 --body
one "One sensor, with its battery" $R --page sensor
section "Settings"
one "Settings" --at 3 --page settings
one "Ride" --at 3 --page area --n 0
one "Map: its layers and view" --at 3 --page area --n 1
one "Layers in sets, for one tap" --at 3 --page layersets
one "The unit" --at 3 --page area --n 2
one "One choice: from which speed it pauses" --at 3 --page choice --n 7
one "Profiles" --at 3 --page profiles
one "A new profile" --at 3 --page newprofile
one "Buttons" --at 3 --page buttons
one "All buttons at once" --at 3 --page buttonsets
one "What a button does" --at 3 --page action
one "A name" --at 3 --page name
one "Wi-Fi" --at 3 --page wifi --online
one "Password" --at 3 --page password
one "The web page has its own switch" --at 3 --page web
one "Developer, with the demo ride" --at 3 --page developer
one "About" --at 3 --page about
section "Battery and USB"
one "Battery: how long it lasts, and what takes how much" --at 3 --page battery --used
one "Farther down" --at 3 --page battery --used --scroll 230
one "By cable: Settings, USB" --at 3 --page usb
cable "The computer reads" --mb 212
cable "Plug it in" --alone
cable "With changes allowed" --changes --mb 38
cable "Ejected: it starts again by itself" --ejected --mb 38
section "Looks"
one "Dark" --at 0.62 --ridden 0.4 --night
one "Dark figures" $R --idea 0 --night
one "Miles and feet" --at 0.62 --ridden 0.4 --set Units=1
one "A layer switched off: no passes and peaks" --at 0.62 --ridden 0.3 --set Passes=0 --mpp 5 --idea 1
one "With all paths" --at 0.62 --ridden 0.3 --set Paths=1 --mpp 5 --idea 1
one "Move the map, and the layers are one tap away" --at 0.62 --ridden 0.3 --idea 1 --tap "120,200,90,150"
one "Relief and contour lines" --at 6 --ridden 0.3 --set Relief=1 --mpp 12 --heights "$HEIGHTS" --idea 1
one "The same in dark colours" --at 6 --ridden 0.3 --set Relief=1 --mpp 12 --heights "$HEIGHTS" --idea 1 --night
one "Frame rate and other figures for developers" --at 0.62 --ridden 0.4 --dev
wait
for g in "$T"/[0-9]*/; do
  montage "$g"*.png -tile 7x -geometry +8+8 -gravity northwest -background '#20262f' "$T/body.png"
  magick -size 1792x46 xc:'#20262f' -font "$BOLD" -pointsize 21 -fill '#4db2f0' -gravity west -annotate +10+4 "$(cat "$g/title")" \( "$T/body.png" -gravity northwest -background '#20262f' -extent 1792x%[h] \) -append "$T/$(basename "$g").sheet.png"
done
magick "$T"/*.sheet.png -append +dither -colors 255 out/screens-all.png
echo "$((N - 100)) pictures, $(identify -format '%wx%h, %B bytes' out/screens-all.png)"
