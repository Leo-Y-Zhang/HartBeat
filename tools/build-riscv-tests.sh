#!/bin/sh
# Build the official RISC-V ISA tests (riscv-software-src/riscv-tests) for
# HartBeat and copy the ELF images into fixtures/riscv-tests/.
#
#   tools/build-riscv-tests.sh                 # clones riscv-tests at the pinned commit
#   tools/build-riscv-tests.sh path/to/checkout   # uses a checkout at that commit
#
# Needs a RISC-V GNU toolchain: riscv64-unknown-elf-gcc (the Debian and Ubuntu
# package gcc-riscv64-unknown-elf), which builds 32-bit code with -march/-mabi.
#
# The tests are built against conformance/env/ rather than riscv-tests' own
# env/p, because HartBeat has no privileged architecture for env/p's setup to
# run on. conformance/env/riscv_test.h explains what it keeps: the standard
# result convention, with 1 in tohost for a pass and (n << 1) | 1 when case n
# failed. The images are committed, like the guest images, so the tests run
# without a cross-toolchain; CI rebuilds them from source and runs them again.

set -eu

RISCV_TESTS_REPO=https://github.com/riscv-software-src/riscv-tests.git
RISCV_TESTS_COMMIT=61d7d4863db26c864aeeb84c8381b614b762085e

# Every rv32ui, rv32um and rv32uc test except fence_i and ma_data, which test
# behaviour HartBeat leaves out on purpose (fixtures/riscv-tests/PROVENANCE.md
# says why).
RV32UI="simple add addi and andi auipc beq bge bgeu blt bltu bne fence jal jalr
lb lbu lh lhu lw ld_st lui or ori sb sh sw st_ld sll slli slt slti sltiu sltu
sra srai srl srli sub xor xori"
RV32UM="div divu mul mulh mulhsu mulhu rem remu"
RV32UC="rvc"

CC=${RISCV_GCC:-riscv64-unknown-elf-gcc}
root=$(cd "$(dirname "$0")/.." && pwd)

src=${1:-}
if [ -z "$src" ]; then
  src="$(mktemp -d)/riscv-tests"
  git clone --quiet --filter=blob:none "$RISCV_TESTS_REPO" "$src"
  git -C "$src" checkout --quiet "$RISCV_TESTS_COMMIT"
fi
head=$(git -C "$src" rev-parse HEAD)
if [ "$head" != "$RISCV_TESTS_COMMIT" ]; then
  echo "riscv-tests checkout is at $head, expected $RISCV_TESTS_COMMIT" >&2
  exit 1
fi

out="$root/fixtures/riscv-tests"
mkdir -p "$out"
rm -f "$out"/*.elf

built=0
build() {
  suite=$1 march=$2 name=$3
  # --discard-all drops local symbols, among them a file symbol named after the
  # compiler's temporary object, so the same toolchain gives the same bytes.
  "$CC" -march="$march" -mabi=ilp32 -static -mcmodel=medany -nostdlib -nostartfiles \
    -Wl,--discard-all \
    -I"$root/conformance/env" -I"$src/isa/macros/scalar" \
    -T"$root/conformance/env/link.ld" \
    "$src/isa/$suite/$name.S" -o "$out/$suite-$name.elf"
  built=$((built + 1))
}
for name in $RV32UI; do build rv32ui rv32i "$name"; done
for name in $RV32UM; do build rv32um rv32im "$name"; done
# rvc.S turns compressed encoding on itself (.option rvc) around each case and
# keeps it off elsewhere, as riscv-tests' own build does with -march=rv32g.
for name in $RV32UC; do build rv32uc rv32i "$name"; done

echo "$built images written to fixtures/riscv-tests/ with $("$CC" --version | head -n 1)"
