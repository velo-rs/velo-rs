# Data for the tests and pictures

`liechtenstein-260101.osm.pbf` is Liechtenstein in OpenStreetMap on 1 January 2026, as [published by Geofabrik](https://download.geofabrik.de/europe/liechtenstein-260101.osm.pbf). The file is unchanged.

[test_map.py](../test_map.py) makes the map for the simulated rides and for the emulator from it. So these tests need no network, and get the same map every time.

`loop.vrte` is a loop of 20 km that the simulator once planned from the middle of Annecy. [screens.sh](../screens.sh) draws the pictures of loops with it.

The data is © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright), under the [Open Database License](https://opendatacommons.org/licenses/odbl/1-0/).
