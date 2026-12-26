#!/bin/sh
# Makes the maps of whole countries on this computer and brings them to the unit, over Wi-Fi or by USB.
# Without anything behind it, it tells what it can do.
MAPS_HOME=$(cd "$(dirname "$0")/.." && pwd) || exit 1
export MAPS_HOME
if command -v cargo > /dev/null; then
    cargo build --release -q -p maps --manifest-path "$MAPS_HOME/Cargo.toml" || exit 1
elif [ ! -x "$MAPS_HOME/target/release/maps" ]; then
    echo "This needs Rust (cargo) to be built once: https://rustup.rs" >&2
    exit 1
fi
exec "$MAPS_HOME/target/release/maps" "$@"
