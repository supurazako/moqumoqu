#!/usr/bin/env bash
# Build the M5Stack Basic and Tab5 Rust static archives and copy them into
# the Arduino library. Requires the esp-rs toolchain and ESP-IDF tools
# installed by embuild on first run.
set -euo pipefail
cd "$(dirname "$0")"
(cd basic && cargo build --release --locked --lib)
(cd tab5 && cargo build --release --locked --lib --features tab5,arduino)
cp basic/target/xtensa-esp32-espidf/release/libmoqumoqu_ffi_basic.a \
    ../../arduino/Moqumoqu/src/esp32/libmoqumoqu.a
cp tab5/target/riscv32imafc-esp-espidf/release/libmoqumoqu_ffi_tab5.a \
    ../../arduino/Moqumoqu/src/esp32p4/libmoqumoqu.a
