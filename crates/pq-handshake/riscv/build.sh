#!/bin/sh
# Builds the static library for riscv32imc at opt-level s and 3 and links the
# steps in steps.c. Prints code size. Needs riscv32-esp-elf-gcc from ESP-IDF.
#
#   riscv/build.sh <work directory>
set -eu
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1"
work=$(cd "$1" && pwd)
target=riscv32imc-unknown-none-elf
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$work/target}"

# One Keccak state at a time instead of four saves 3 KB of stack.
export CC_riscv32imc_unknown_none_elf=riscv32-esp-elf-gcc
export AR_riscv32imc_unknown_none_elf=riscv32-esp-elf-ar
export CFLAGS_riscv32imc_unknown_none_elf="-ffreestanding"

for level in s 3; do
    CARGO_PROFILE_RELEASE_OPT_LEVEL=$level RUSTFLAGS="--cfg mlkem_native_serial_fips202" \
        cargo rustc --locked --release --quiet --manifest-path "$here/../Cargo.toml" \
        --lib --crate-type staticlib --features panic-abort --target $target
    cp "$CARGO_TARGET_DIR/$target/release/libpq_handshake.a" "$work/pq-$level.a"
    # shellcheck disable=SC2046 # one linker option per step
    riscv32-esp-elf-gcc -march=rv32imc -mabi=ilp32 -Os -Wall -Wextra -Werror \
        -ffreestanding -nostdlib -Wl,--gc-sections -ffunction-sections \
        -Wl,-Ttext=0x10000 $(sed -n 's/^int32_t \(step_[a-z_]*\)(.*/-Wl,-u,\1/p' "$here/steps.c") \
        -Wl,-e,step_none -Wl,--no-warn-rwx-segments \
        -I "$here/../include" "$here/steps.c" "$work/pq-$level.a" -lgcc -o "$work/pq-$level.elf"
    echo "opt-level $level"
    riscv32-esp-elf-size "$work/pq-$level.elf"
done
