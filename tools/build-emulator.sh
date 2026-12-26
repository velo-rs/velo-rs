#!/bin/sh
# Builds out/velo-emu.bin, for tools/emulate.sh only; with "bluetooth" out/velo-blue.bin, for tools/test_bluetooth.py. Never
# install either on a unit.
set -e
cd "$(dirname "$0")/.."
WHAT=${1:-emulator}
VARIANT=${2:-developer}
case "$WHAT" in emulator|bluetooth) ;; *) echo "usage: $0 [emulator|bluetooth] [standard|developer]" >&2; exit 2 ;; esac
case "$VARIANT" in
  standard) FEATURES=$WHAT ;;
  developer) FEATURES="$WHAT,developer" ;;
  *) echo "usage: $0 [emulator|bluetooth] [standard|developer]" >&2; exit 2 ;;
esac
NAME=velo-emu
if [ "$WHAT" = bluetooth ]; then
  NAME=velo-blue
  MORE=";/work/firmware/sdkconfig.bluetooth"
  # Without a radio of its own the stack does not say where these headers are, but the bindings want them.
  BT=/opt/esp/idf/components/bt
  export BINDGEN_EXTRA_CLANG_ARGS="-I$BT/include/esp32c3/include -I$BT/host/nimble/esp-hci/include"
fi
EMULATOR=velo-rs-emulator:9.2.2-20261109
docker image inspect $EMULATOR >/dev/null 2>&1 || docker build -t $EMULATOR docker/emulator
docker run --rm -v "$PWD":/work -v velo-rs-registry:/opt/rust/cargo/registry -w /work/firmware -e BINDGEN_EXTRA_CLANG_ARGS \
  -e ESP_IDF_SDKCONFIG_DEFAULTS="/work/firmware/sdkconfig.defaults;/work/firmware/sdkconfig.emulator$MORE" velo-rs-build:idf5.5.6 sh -c "
  . /opt/rust/export-esp.sh
  cargo build --locked --release --features $FEATURES --target-dir target/$WHAT &&
  esptool.py --chip esp32s3 elf2image --flash_mode dio --flash_freq 80m --flash_size 16MB \
    --min-rev-full 0 --max-rev-full 99 -o /work/out/$NAME.bin target/$WHAT/xtensa-esp32s3-espidf/release/velo-fw"
