# Demo maps

Maps and routes are not part of this repository. Make your own in this folder: git ignores everything here except this file.

Run all commands in the top folder of the project, and build the tools first:

```sh
cargo build --release
```

## A map for any GPX file

```sh
target/release/mapc online --gpx RIDE.gpx --out demo/ride.vpak
target/release/sim live demo/ride.vpak --gps
```

Then open <http://127.0.0.1:8123/sim/>.

The map covers the route and 2 km around it, or `--margin KM`, up to about 25 km across. For turns with street names, get the roads of your area as in step 1 below, and add `--roads demo/roads.json`.

## The demo ride up to Alpe d'Huez

The developer build has the switch **Demo ride** under **Settings > Developer**. It needs a map with exactly the name below. Most pictures in the [manual](../docs/MANUAL.md) are drawn from the same map.

1. Get the roads. The four numbers are the edges in the south, west, north and east. The server is often busy; curl then tries again for about a minute.

   ```sh
   curl -f --retry 6 -A velo-rs-demo https://overpass-api.de/api/interpreter -o demo/roads.json --data-urlencode \
     'data=[out:json];way[highway](45.045,6.02,45.105,6.085);out body;>;out skel qt;'
   ```

2. Make the climb along the D211, with heights.

   ```sh
   python3 tools/make_demo_route.py demo/roads.json "Alpe d'Huez (demo)" D211 45.0553,6.0303 45.0945,6.0715 "demo/Alpe d'Huez (demo).gpx"
   ```

3. Make the map around it, with the turns.

   ```sh
   target/release/mapc online --gpx "demo/Alpe d'Huez (demo).gpx" --roads demo/roads.json --out "demo/Alpe d'Huez (demo).vpak"
   ```

4. Open the web page of the unit, select **Maps**, and upload `Alpe d'Huez (demo).vpak` once.

## Credits

The roads and the map are © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright), under the Open Database Licence. They come through Overpass and OpenFreeMap (© OpenMapTiles). The heights are from the Copernicus DEM, through Open-Meteo. Keep these credits if you pass a map on.
