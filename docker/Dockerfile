# Build environment for the firmware: Espressif's ESP-IDF v5.5.6 (the version already proven to boot on
# this unit) plus the Xtensa Rust toolchain. Nothing in here can reach the unit: no device is passed in.
FROM espressif/idf:v5.5.6

ENV RUSTUP_HOME=/opt/rust/rustup CARGO_HOME=/opt/rust/cargo
ENV PATH=/opt/rust/cargo/bin:$PATH

RUN apt-get update && apt-get install -y --no-install-recommends curl gcc g++ libudev-dev pkg-config \
 && rm -rf /var/lib/apt/lists/*
# All in one step: a later chmod would store everything a second time. The versions are fixed, so that a build
# does not change by itself. espup need not look the version up either: GitHub answers only so many of these requests, and
# its own build machines often have none left.
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.100.1 \
 && curl -sSfL -o /usr/local/bin/espup \
      https://github.com/esp-rs/espup/releases/download/v0.19.0/espup-x86_64-unknown-linux-gnu \
 && chmod +x /usr/local/bin/espup \
 && espup install --std --targets esp32s3 --toolchain-version 1.100.0.0 --skip-version-parse --export-file /opt/rust/export-esp.sh \
 && cargo install ldproxy --version 0.3.5 --locked --root /usr/local \
 && rm -rf /opt/rust/cargo/registry \
 && mkdir /opt/rust/cargo/registry \
 && chmod -R a+rwX /opt/rust \
 && rustup toolchain list
