# The official RISC-V ISA tests

50 images from [riscv-software-src/riscv-tests](https://github.com/riscv-software-src/riscv-tests)
at commit `61d7d4863db26c864aeeb84c8381b614b762085e` (10 December 2026), the commit
pinned in `tools/build-riscv-tests.sh`: 41 of the 43 rv32ui tests, all 8 rv32um
tests, and `rvc`, the one rv32uc test. Rebuild them with:

```
tools/build-riscv-tests.sh
```

which clones riscv-tests at that commit (or pass the path of a checkout at it).
The toolchain is the Debian and Ubuntu package `gcc-riscv64-unknown-elf`; the
rv32ui and rv32um images were built with `riscv64-unknown-elf-gcc` 12.2.0 (Debian 12)
using `-march=rv32i` for rv32ui and `-march=rv32im` for rv32um, `-mabi=ilp32 -static
-mcmodel=medany -nostdlib -nostartfiles`, and `-Wl,--discard-all`, which drops a
symbol named after the compiler's temporary file so that a rebuild with the same
toolchain is byte-identical. CI rebuilds them from source with the runner's own
toolchain and runs the tests against the fresh images; identical bytes across
toolchains are not required.

`rv32uc-rvc.elf` was added later and built by that CI job: the GitHub-hosted
runner's `riscv64-unknown-elf-gcc` 14.2.0, the same script and flags, and
`-march=rv32i`. `rvc.S` switches compressed encoding on itself (`.option rvc`)
around each case and leaves it off everywhere else, which is also how
riscv-tests' own build, with `-march=rv32g`, produces it. The committed bytes
have SHA-256 `e1ff8d54b3f87d6b8427052c56439f3cc61558c8c238a2f723d6ad74209e5dff`.
The CI toolchain does not reproduce its own bytes from one run to the next, so
the hash identifies what is committed rather than what a rebuild gives; as for
the other images, only the verdicts have to match.

## What differs from riscv-tests' own build

The test programs and `isa/macros/scalar/test_macros.h` are used unchanged. The
environment is not. riscv-tests' `env/p` starts every test in machine mode (CSR
writes, a trap vector, `mret`) and reports through its trap handler, and HartBeat
has no privileged architecture for any of that to run on. `conformance/env/riscv_test.h`
starts the test at `_start`, keeps the case number in `gp`, and at the end stores
the standard verdict in `tohost` - 1 if every case passed, `(n << 1) | 1` if case
n failed - and executes `ecall`, which stops the hart. `conformance/env/link.ld`
lays the image out as `env/p/link.ld` does. `crates/hartbeat/tests/riscv_tests.rs`
requires each run to stop at `ecall` with the same verdict in `tohost` and `gp`.

## Left out on purpose

| Test | Why |
| --- | --- |
| `fence_i` | Zifencei. HartBeat rejects `fence.i` rather than accept it as a no-op, so the test stops at its first `fence.i` with an illegal-instruction trap. |
| `ma_data` | Misaligned loads and stores. The base ISA lets a hart either perform them or trap, and HartBeat traps (`Trap::MisalignedAccess`); the test expects them to complete, so it stops at its first misaligned access. |

Not run at all: the privileged suites (rv32mi, rv32si) and the virtual-memory
environment (`v`), because HartBeat implements neither.

## Licence

riscv-tests is distributed under the BSD 3-clause licence; its notice is in
`LICENSE` beside these images.
