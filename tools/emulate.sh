#!/bin/sh
# Boots a firmware image in Espressif's emulator, on a copy of a flash backup with the install applied.
# REBOOT=" " lets it restart, as an update needs.
# NRF=7000 offers the serial port of the co-processor at that port of this computer, for a program that pretends to be one.
# PLAIN=8280 offers the port that the web page had before it was encrypted, which leads to the one it has now.
# MON=7100 offers the emulator's own console there: "info registers -a" says where both processors are.
# GDB=7200 is the port for a debugger, after "gdbserver tcp:0.0.0.0:7002" in that console.
# If WORK_DIR has a folder github, tools/fake_github.py offers it to the unit as the newest release.
# An update to a version with the same page layout ends in "Panic handler entered multiple times": the emulator goes on with
# its translation of the old program. The unit has no such thing. Say "one-insn-per-tb on" in the console, and it starts.
# usage: tools/emulate.sh BACKUP.bin OTADATA.bin FIRMWARE.bin WORK_DIR [SECONDS]
[ $# -ge 4 ] || { sed -n '/^# usage/s/^# //p' "$0" >&2; exit 2; }
set -e
W=$(realpath "$4")
if [ -z "$KEEP" ]; then # KEEP=1 restarts with the flash as the last run left it
  cp "$1" "$W/flash.bin" && chmod u+w "$W/flash.bin"
  dd if="$3" of="$W/flash.bin" bs=4096 seek=$((0x7f0000 / 4096)) conv=notrunc status=none
  dd if="$2" of="$W/flash.bin" bs=4096 seek=$((0xd000 / 4096)) conv=notrunc status=none
fi
[ ! -d "$W/github" ] || cp "$(dirname "$0")/fake_github.py" "$W/"
docker run --rm --name velo-rs-emulator-${PORT:-8180} -p 127.0.0.1:${PORT:-8180}:8080 ${PLAIN:+-p 127.0.0.1:$PLAIN:8081} ${NRF:+-p 127.0.0.1:$NRF:7000} ${MON:+-p 127.0.0.1:$MON:7001} ${GDB:+-p 127.0.0.1:$GDB:7002} -v "$W":/emu velo-rs-emulator:9.2.2-20261109 sh -c "
  $([ ! -d "$W/github" ] || echo "python3 -I /emu/fake_github.py /emu/github &")
  timeout ${5:-20} /opt/qemu/bin/qemu-system-xtensa -nographic ${REBOOT:--no-reboot} \
    ${MON:+-chardev socket,id=look,host=0.0.0.0,port=7001,server=on,wait=off -mon chardev=look,mode=readline} \\
    $([ -z "$NRF$MON" ] || echo "-serial mon:stdio") ${NRF:+-serial tcp:0.0.0.0:7000,server=on,wait=off} \\
    -machine esp32s3 -m 8M -global driver=ssi_psram,property=is_octal,value=true \
    -nic user,model=open_eth,hostfwd=tcp:0.0.0.0:8080-:443,hostfwd=tcp:0.0.0.0:8081-:80 \
    $([ -f "$W/chip.img" ] && echo "-drive file=/emu/chip.img,if=sd,format=raw") \\
    -drive file=/emu/flash.bin,if=mtd,format=raw -global driver=timer.esp32s3.timg,property=wdt_disable,value=true" 2>&1 | sed -u -n '/ESP-ROM/,$p'
