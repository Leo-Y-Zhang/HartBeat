# HartBeat

An RV32IM interpreter in Rust, and — the part that is actually the point — four
independent ways of checking that it is right.

A hart is what RISC-V calls a hardware thread. Writing one that runs a compiled
program is a weekend; being able to say why you believe it is correct is the
work, because an emulator that is subtly wrong runs almost everything perfectly
and then quietly produces a wrong answer.

48 instructions: the RV32I base integer set and the M extension. No dependencies
outside the standard library.

## How it is checked

**1. Hand-written cases from the specification.** 30 of them, chosen because they
are where a plausible implementation differs from the specified one: arithmetic
versus logical shift, signed versus unsigned comparison, shift amounts masked to
five bits, `jalr` clearing the low bit of its target, division by zero returning
all ones rather than trapping, `i32::MIN / -1` staying at the minimum. Code that
runs correctly on ordinary programs can be wrong about every one of these,
because ordinary programs rarely divide by zero.

**2. Lockstep against a second interpreter.** `hartbeat-ref` is a second RV32IM
implementation written to be *unlike* the first: no decode step at all, fields
pulled out of the word at the point of use, immediates derived by arithmetic
shift rather than mask-and-extend, and its own byte-map memory instead of a page
table. The two run generated programs one instruction at a time and the whole
architectural state — 32 registers, the pc and trap cause — is compared after
every step, including trapping steps, with the data page compared afterwards as
well. A divergence is reported at the instruction that caused it:

```
step 2: pc 0x80000008 word 0x41535133: x2 diverged, primary 0xffffffff reference 0x001fffff
```

**400 generated programs**, a second campaign on a different seed, and **200,000
random words** on which both must agree about what is not an instruction.

**3. Real programs compiled by LLVM.** Five freestanding Rust programs are
compiled for `riscv32im-unknown-none-elf`, loaded from ELF, and run. The expected
answers for `arith`, `sort` and `control` come from compiling *the same source
file* for the host and running it on real hardware. `guests/src/algorithms.rs` is
`include!`d into those three guest images and the test. `memops` uses hand-derived
expectations for access widths and sign extension; `muldiv` uses host arithmetic
with explicit specification cases for division by zero and signed overflow.

This third gate exists because the first two share an author. The decoder, the
reference interpreter and the test encoder were all written by the same person
from the same document, so a misreading of the specification appears in all three
and they agree with each other perfectly. Here nobody involved has an opinion
about RISC-V instruction encoding: LLVM chose the instructions and encoded them;
for the three shared-source guests, the host answer comes from a different
machine entirely.

**4. The official RISC-V tests.** The rv32ui and rv32um suites from
[riscv-tests](https://github.com/riscv-software-src/riscv-tests), the RISC-V
project's own ISA tests, pinned to one commit and built with the GNU toolchain:
**49 programs, every one passing**, each checking an instruction case by case and
reporting through `tohost` in the standard way. Neither the programs, nor their
expected values, nor their encodings come from this repository. Two of the 51 are
left out on purpose, because they test behaviour HartBeat declines: `fence_i`
(it rejects `fence.i` rather than pretend to support it) and `ma_data` (it traps on
misaligned loads and stores, which the base ISA allows). The suite's usual start-up
code needs machine-mode CSRs this hart does not have, so the tests run in a
minimal environment of their own, `conformance/env/`;
`fixtures/riscv-tests/PROVENANCE.md` records exactly what differs.

## Does any of it work?

`MUTATIONS.md` records twelve deliberate breakages, the four gates run separately,
and which of them noticed. **Eleven of twelve killed.** The gates overlap on
purpose, and the table is the argument for keeping all of them, because each one
misses something another catches:

| Mutation | spec vectors | lockstep | programs | riscv-tests |
| --- | :---: | :---: | :---: | :---: |
| `jalr` stops clearing the low bit of its target | **caught** | - | - | - |
| Half-word stores write four bytes | - | **caught** | **caught** | **caught** |
| Both interpreters *and* the test encoder misread the S-type immediate | - | - | **caught** | **caught** |

The third row is the one worth staring at. Making the decoder, the second
interpreter and the test encoder misread a store's offset in the same way — a
misreading, not a typo — passed the original 28 specification cases and a quarter
of a million lockstep instructions without a murmur. The compiled programs catch it
immediately, because LLVM did not make the same mistake, and so do the official
tests, which the GNU assembler encoded. The first row is the opposite lesson: the
official suite never jumps to an odd address, so only one hand-written case notices
when `jalr` stops clearing the low bit.

The survivor is recorded too: widening `srai`'s shift amount to six bits, an RV64
habit, makes both interpreters accept encodings the specification reserves. It
changes nothing about any valid program, so no amount of running valid programs
can see it, and the two interpreters agree because both were changed. The official
tests do not catch it either: they check what defined instructions do, not that
reserved encodings are refused. Catching it needs tests of refusal, which this
repository does not have yet.

## Running it

```
cargo test --release              # 44 tests
```

The generated programs and the mutation campaign are reproducible from their
seeds and re-run in CI on hardware that is not mine.

The official tests are committed as built images, like the guests.
`tools/build-riscv-tests.sh` rebuilds them from riscv-tests at the pinned commit
with the GNU toolchain (the `gcc-riscv64-unknown-elf` package), and CI rebuilds
them and runs the suites again on every push.

The CLI is `hartbeat <program.elf> [--steps N] [--dump-regs]`, and it runs an
image that carries every page it touches. The committed guests are not that:
their input, output and stack pages come from the test harness rather than from
the image, so `hartbeat fixtures/sort.elf` faults five instructions in, on the
first push to a stack the linker script names and never reserves. They are run
by `cargo test`.

## What it does not do

- **Privileged anything.** No CSRs, no traps to a handler, no interrupts, no
  virtual memory. A trap stops the hart and tells the caller why.
- **Compressed or floating point.** No C extension, no F or D. Encodings outside
  RV32IM are rejected rather than approximated, including `fence.i` and the CSR
  instructions, because accepting them as no-ops would let a program that depends
  on them appear to work.
- **Tests of refusal.** The official suite checks what defined instructions do.
  Nothing here checks that every reserved encoding is refused, which is why the
  mutation above survives, and that is the next thing to add. The privileged
  suites (rv32mi, rv32si) are not run, because there is nothing privileged for
  them to test.
- **Speed.** A plain match interpreter with a `BTreeMap` page table. It is written
  to be read and compared against, not to be fast.
- **Verified anything.** These are tests, not proofs. For the other approach —
  a machine-checked proof rather than a test campaign — see
  [Ratified](https://github.com/Leo-Y-Zhang/Ratified).

## Layout

| Path | What is in it |
| --- | --- |
| `crates/hartbeat/src/` | The interpreter: decode, execute, memory, traps, ELF loader, CLI |
| `crates/hartbeat-ref/` | The second interpreter, written differently on purpose |
| `crates/hartbeat/tests/spec_vectors.rs` | The hand-written specification cases |
| `crates/hartbeat/tests/lockstep.rs` | Generated programs, compared instruction by instruction |
| `crates/hartbeat/tests/programs.rs` | The compiled guests, checked against the host or specification |
| `crates/hartbeat/tests/elf_loader.rs` | What the loader refuses |
| `crates/hartbeat/tests/riscv_tests.rs` | The official rv32ui and rv32um suites, run to their `tohost` verdict |
| `guests/` | The freestanding Rust programs and their shared algorithms |
| `fixtures/` | The compiled guest images, with provenance |
| `fixtures/riscv-tests/` | The built official test images, with provenance and riscv-tests' licence |
| `conformance/env/` | The minimal environment the official tests are built against |
| `tools/build-riscv-tests.sh` | Rebuilds those images from riscv-tests at the pinned commit |
| `tools/mutations.py` | Breaks the emulator twelve ways and records which gates noticed |

1,354 lines of implementation, 1,355 lines of tests.

## Licence

Proprietary source-available — see [LICENSE](LICENSE). You may read it, run it, and publish what you find, including a refutation. No reuse, modification, redistribution, or use as machine-learning training data.

The images in `fixtures/riscv-tests/` are built from riscv-tests and remain under its BSD licence, reproduced in `fixtures/riscv-tests/LICENSE`.
