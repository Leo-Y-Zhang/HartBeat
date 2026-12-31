# HartBeat

HartBeat runs programs compiled for a 32-bit RISC-V processor (RV32IMC), in Rust. The point is
less the emulator than the four ways of checking that it is right.

A hart is what RISC-V calls a hardware thread. Writing one that runs a compiled
program is a weekend; being able to say why you believe it is correct is the
work, because an emulator that is subtly wrong runs almost everything perfectly
and then quietly produces a wrong answer.

The RV32I base integer set and the M extension, 48 instructions, and the 27
compressed 16-bit instructions of the C extension that RV32 has without floating
point. No dependencies outside the standard library.

## How it is checked

**1. Hand-written cases from the specification.** 54 of them, chosen because they
are where a plausible implementation differs from the specified one: arithmetic
versus logical shift, signed versus unsigned comparison, shift amounts masked to
five bits, `jalr` clearing the low bit of its target, division by zero returning
all ones rather than trapping, `i32::MIN / -1` staying at the minimum. Code that
runs correctly on ordinary programs can be wrong about every one of these,
because ordinary programs rarely divide by zero.

For the C extension the parcels are not encoded by anything in this repository.
Each one for a defined instruction is a constant that LLVM's assembler produced
from its mnemonic, so an expansion that misreads a format cannot be matched by a
test encoder that misreads it the same way. These cases pin the scaling and sign
extension of every compressed immediate, jumps and branches at both ends of their
range and with a single offset bit set, `c.jal` and `c.jalr` linking pc + 2, a
32-bit instruction at a two-byte boundary, straddling a page and faulting on its
second half, and the refusal of 23 reserved compressed encodings and of the RV32
shifts with bit 5 of the amount set. The reserved encodings and the hints, which
no assembler emits, are worked out by hand from the specification's tables.

**2. Lockstep against a second interpreter.** `hartbeat-ref` is a second RV32IMC
implementation written to be *unlike* the first: no decode step at all, fields
pulled out of the word at the point of use, immediates derived by arithmetic
shift rather than mask-and-extend, and its own byte-map memory instead of a page
table. Where the first expands each compressed parcel into the 32-bit
instruction it stands for, the second executes the parcel itself, gathering each
scattered immediate bit by bit from tables copied out of the specification's
format diagrams. The two run generated programs one instruction at a time and the
whole architectural state — 32 registers, the pc and trap cause — is compared
after every step, including trapping steps, with every byte of the data page and
the code page compared afterwards as well. A divergence is reported at the instruction that caused it:

```
step 2: pc 0x80000008 word 0x41535133: x2 diverged, primary 0xffffffff reference 0x001fffff
```

**400 generated programs**, mixing compressed and 32-bit instructions so that
32-bit ones also start at two-byte boundaries, a second campaign on a different
seed, and **200,000 random words** on which both must agree about what is not an
instruction. The compressed encodings need no sampling: **all 49,152** are put to
both interpreters, which must agree on every one, execute every legal one
identically, and accept exactly **28,823**, the number counted from the
specification's opcode tables (`lockstep.rs` derives it). That number comes
from the specification rather than from the other interpreter, so two
interpreters that share a misreading cannot pass it together.

The 32-bit words get the same treatment as far as it matters: every opcode, funct3
and upper twelve bits, a million words with `rd` and `rs1` zero, of which the
specification makes **189,090** legal. Only `ecall` and `ebreak` care about the
other ten bits, and those two are tried with every value of them.

**3. Real programs compiled by LLVM.** Five freestanding Rust programs are
compiled for `riscv32im-unknown-none-elf`, loaded from ELF, and run. Each is also
compiled for `riscv32imc-unknown-none-elf`, where LLVM chooses which instructions
to compress (38% to 67% of those retired on the test inputs) and encodes them,
and that build must produce the same output. The expected answers for `arith`,
`sort` and `control` come from compiling *the same source file* for the host and
running it on real hardware. `guests/src/algorithms.rs` is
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

**4. The official RISC-V tests.** The rv32ui, rv32um and rv32uc suites from
[riscv-tests](https://github.com/riscv-software-src/riscv-tests), the RISC-V
project's own ISA tests, pinned to one commit and built with the GNU toolchain:
**50 programs, every one passing**, each checking an instruction case by case and
reporting through `tohost` in the standard way. rv32uc is a single program,
`rvc`, which runs the compressed instructions case by case and fetches a 32-bit
instruction across a page boundary. Neither the programs, nor their expected
values, nor their encodings come from this repository. Two of the 52 are
left out on purpose, because they test behaviour HartBeat declines: `fence_i`
(it rejects `fence.i` rather than pretend to support it) and `ma_data` (it traps on
misaligned loads and stores, which the base ISA allows). The suite's usual start-up
code needs machine-mode CSRs this hart does not have, so the tests run in a
minimal environment of their own, `conformance/env/`;
`fixtures/riscv-tests/PROVENANCE.md` records exactly what differs.

## Does any of it work?

`MUTATIONS.md` records seventeen deliberate breakages, the four gates run
separately, and which of them noticed. **All seventeen are killed.** The gates
overlap on purpose, and the table is the argument for keeping all of them, because
each one misses something another catches:

| Mutation | spec vectors | lockstep | programs | riscv-tests |
| --- | :---: | :---: | :---: | :---: |
| Half-word stores write four bytes | - | **caught** | **caught** | **caught** |
| Both interpreters *and* the test encoder misread the S-type immediate | - | - | **caught** | **caught** |
| Both interpreters *and* the test encoder swap bits 6 and 7 of the `c.j` offset | **caught** | - | - | - |
| Both interpreters accept `c.addi4spn` with a zero immediate | **caught** | **caught** | - | - |
| `jalr` stops clearing the low bit of its target | **caught** | **caught** | - | - |

The second row is the one worth staring at. Making the decoder, the second
interpreter and the test encoder misread a store's offset in the same way — a
misreading, not a typo — passed the original 28 specification cases and a quarter
of a million lockstep instructions without a murmur. The compiled programs catch it
immediately, because LLVM did not make the same mistake, and so do the official
tests, which the GNU assembler encoded.

The third row is the same kind of mistake in the C extension, with the opposite
result. The specification lays the `c.j` offset out as
`imm[11|4|9:8|10|6|7|3:1|5]`, and reading bits 6 and 7 in order is the natural
slip. Neither the compiled programs nor the official tests notice it. Two spec
vectors do, `c.j 64` and `c.j 128`, because each sets a single offset bit and
LLVM's assembler, not this repository, encoded them. The vectors at the two ends
of the jump range cannot see it: every offset bit in them is equal.

The fourth row is a test of refusal. The all-zero parcel is a reserved
`c.addi4spn`, so that running into zeroed memory traps at once. Accepting it
changes nothing about any valid program, and the two interpreters agree because
both were changed. The reserved-encoding vectors catch it, and so does the pass
over every compressed encoding, which then counts eight more legal encodings than
the specification has.

The last row used to be caught by one hand-written case alone, because the
official suite never jumps to an odd address. The lockstep gate now catches it
too: the pass over every compressed encoding executes `c.jr` and `c.jalr` through
every register, some of them holding odd values.

The first version's one survivor is now killed: widening `srai`'s shift amount to
six bits, an RV64 habit, makes both interpreters accept encodings the
specification reserves, which changes nothing about any valid program. The spec
vectors now check that those encodings are refused, and the count of legal 32-bit
words notices as well.

## Running it

```
cargo test --release              # 83 tests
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
- **Floating point.** No F or D, so the compressed floating-point loads and
  stores are refused too. Encodings outside RV32IMC are rejected rather than
  approximated, including `fence.i` and the CSR instructions, because accepting
  them as no-ops would let a program that depends on them appear to work.
- **Privileged tests.** The official suite is run for what RV32IMC defines. Its
  privileged suites (rv32mi, rv32si) are not run, because there is nothing
  privileged for them to test.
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
| `crates/hartbeat/tests/lockstep.rs` | Generated programs, compared instruction by instruction, and every compressed encoding |
| `crates/hartbeat/tests/programs.rs` | The compiled guests, checked against the host or specification |
| `crates/hartbeat/tests/elf_loader.rs` | What the loader refuses |
| `crates/hartbeat/tests/riscv_tests.rs` | The official rv32ui, rv32um and rv32uc suites, run to their `tohost` verdict |
| `guests/` | The freestanding Rust programs and their shared algorithms |
| `fixtures/` | The compiled guest images, with provenance |
| `fixtures/rv32imc/` | The same guests compiled with the C extension |
| `fixtures/riscv-tests/` | The built official test images, with provenance and riscv-tests' licence |
| `conformance/env/` | The minimal environment the official tests are built against |
| `tools/build-riscv-tests.sh` | Rebuilds those images from riscv-tests at the pinned commit |
| `tools/mutations.py` | Breaks the emulator seventeen ways and records which gates noticed |
| `PRINCIPLES.md` | What it promises, and how it could be wrong without anybody noticing |

1,822 lines of implementation, 2,189 lines of tests.

## Licence

Proprietary source-available — see [LICENSE](LICENSE). You may read it, run it, and publish what you find, including a refutation. No reuse, modification, redistribution, or use as machine-learning training data.

The images in `fixtures/riscv-tests/` are built from riscv-tests and remain under its BSD licence, reproduced in `fixtures/riscv-tests/LICENSE`.
