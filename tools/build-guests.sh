#!/bin/sh
# Build the freestanding guest programs and copy the ELF images into fixtures/.
#
#   tools/build-guests.sh
#
# Needs the riscv32im-unknown-none-elf and riscv32imc-unknown-none-elf targets:
#
#   rustup target add riscv32im-unknown-none-elf riscv32imc-unknown-none-elf
#
# Each guest is built twice: for RV32IM into fixtures/, and for RV32IMC, where
# LLVM chooses and encodes compressed instructions, into fixtures/rv32imc/.
#
# The images are committed, so this is only needed when a guest changes. CI runs
# the committed images rather than rebuilding, because a different rustc emits
# different instruction selections and the point of the fixtures is that they are
# a fixed, known workload.

set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root/guests"

built=0
for target in riscv32im riscv32imc; do
  cargo build --release --target "$target-unknown-none-elf"
  if [ "$target" = riscv32im ]; then out="$root/fixtures"; else out="$root/fixtures/rv32imc"; fi
  mkdir -p "$out"
  for bin in arith muldiv memops sort control; do
    src="target/$target-unknown-none-elf/release/$bin"
    if [ ! -f "$src" ]; then
      echo "missing $src" >&2
      exit 1
    fi
    cp "$src" "$out/$bin.elf"
    built=$((built + 1))
    printf '%-24s %8s bytes\n' "${out#"$root"/}/$bin.elf" "$(wc -c < "$out/$bin.elf")"
  done
done

echo "$built guest images written to fixtures/"
