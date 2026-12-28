#!/bin/sh
# Builds firmware in Docker. Usage: ./build-firmware.sh [standard|developer]
set -e
cd "$(dirname "$0")"
VARIANT=${1:-standard}
case "$VARIANT" in
  standard) DEST=out; TARGET=target; FEATURE= ;;
  developer) DEST=out/developer; TARGET=target/developer; FEATURE=--features=developer ;;
  *) echo "usage: $0 [standard|developer]" >&2; exit 2 ;;
esac
IMAGE=velo-rs-build:idf5.5.6
docker image inspect $IMAGE >/dev/null 2>&1 || docker build -t $IMAGE docker
mkdir -p "$DEST"
# If a release was unpacked here, its signatures do not belong to what comes now.
rm -f "$DEST/velo-fw.sig" "$DEST/velo-page.sig"
export TARGET DEST FEATURE
docker run --rm -v "$PWD":/work -v velo-rs-registry:/opt/rust/cargo/registry -w /work/firmware -e TARGET -e DEST -e FEATURE $IMAGE sh -c '
  . /opt/rust/export-esp.sh
  cargo build --locked --release --target-dir "$TARGET" $FEATURE &&
  APP="$TARGET/xtensa-esp32s3-espidf/release/velo-fw" &&
  esptool.py --chip esp32s3 elf2image --flash_mode dio --flash_freq 80m --flash_size 16MB \
    --min-rev-full 0 --max-rev-full 99 -o /work/$DEST/velo-fw.bin "$APP" &&
  xtensa-esp32s3-elf-nm --defined-only -j "$APP" | sort -u > /work/$DEST/velo-fw.symbols &&
  python3 -I /work/tools/atomics.py "$APP" >> /work/$DEST/velo-fw.symbols &&
  python3 -I /work/tools/licenses.py "$APP" /work/$DEST/LIBRARIES.txt &&
  : kept to read crash reports of this version with &&
  cp "$APP" "/work/$DEST/velo-fw-$(sed -n "0,/^version = /s/^version = \"\(.*\)\"/\1/p" Cargo.toml).elf"'
python3 -I tools/pack_page.py crates/web-page/src/page.html firmware/Cargo.toml "$DEST/velo-page.bin"
python3 -I tools/check_image.py "$DEST/velo-fw.bin" firmware "$DEST/velo-fw.symbols" "$VARIANT" "firmware/$TARGET"
