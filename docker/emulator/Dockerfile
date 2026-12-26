# Espressif's emulator for the tests. The one that comes with ESP-IDF v5.5.6 can lose interrupts, and go wrong when the computer
# is busy: https://github.com/espressif/qemu/issues/184 and 175. Once, a unit stood still in it for minutes.
FROM velo-rs-build:idf5.5.6
RUN curl -sSfL -o /tmp/qemu.tar.xz \
      https://github.com/espressif/qemu/releases/download/esp-develop-9.2.2-20261109/qemu-xtensa-softmmu-esp_develop_9.2.2_20261109-x86_64-linux-gnu.tar.xz \
 && echo "fbc3bffa9fa71192847969a627a584aabe2e86d85bed4902a096ff06c2b8a815  /tmp/qemu.tar.xz" | sha256sum -c \
 && tar xJf /tmp/qemu.tar.xz -C /opt \
 && rm /tmp/qemu.tar.xz
