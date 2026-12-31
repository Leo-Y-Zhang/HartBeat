# Principles
Checked: 2026-12-31

One page for the next person who changes this code, and for anyone asked to explain it.

## Product principles
- It runs programs compiled for RV32IMC, one instruction at a time, and stops with a named reason when it cannot go on.
- It never guesses. A word outside RV32IMC, `fence.i` and CSR access included, stops the hart. It is not skipped.
- What it promises is the evidence: four gates that can each be run alone, and a table of which gate notices which fault.
- These are tests, not a proof. The README names what is only sampled.
- Speed, privileged mode, interrupts and floating point are left out.

## Design principles
- The two interpreters share no code and are built differently: one decodes into a type, `crates/hartbeat/src/decode.rs`,
  the other pulls the fields out where it needs them, `crates/hartbeat-ref/src/lib.rs`.
- Every gate but lockstep holds something this repository did not make up: encodings from LLVM or the GNU assembler,
  answers from the host machine, values from the specification, `crates/hartbeat/tests/`.
- A step that traps changes no register and does not move the pc. The caller learns the address and the word,
  `crates/hartbeat/src/hart.rs`, `crates/hartbeat/src/trap.rs`.
- Memory exists only where something was loaded. A stray access is a fault and never a silent zero,
  `crates/hartbeat/src/mem.rs`.
- The images are committed, and CI builds them again from source and runs them again, `.github/workflows/ci.yml`.

## Threat model
Worth protecting: the claim that a program gives the same answer here as on a real RV32IMC processor. An emulator that is
a little wrong runs nearly everything well, so nobody would notice. Second: whoever runs an ELF file from somebody else.
The guest cannot reach files or the network, because there are no system calls. Left out on purpose: timing.

| What could go wrong | What stops it | Proof |
| :-- | :-- | :-- |
| Both interpreters and the test encoder misread the specification in the same way, so they agree and are wrong | Programs that LLVM encoded, checked against the same source on the host, and the official RISC-V tests | `crates/hartbeat/tests/programs.rs::sort_matches_the_host`, `crates/hartbeat/tests/riscv_tests.rs::rv32ui` |
| One interpreter executes an instruction wrongly | The other one runs beside it, and registers, pc and trap are compared after each step | `crates/hartbeat/tests/lockstep.rs::generated_programs_agree` |
| The comparison itself is blind on a step that traps | A register and a pc are changed on purpose before such a step, and the comparison must see both | `crates/hartbeat/tests/lockstep.rs::trapping_steps_still_compare_registers_and_pc` |
| A reserved 16-bit encoding is accepted by both interpreters | All 49,152 are tried, and the number of legal ones must be the one counted from the specification | `crates/hartbeat/tests/lockstep.rs::every_compressed_encoding_agrees_and_the_count_is_the_specifications` |
| An official test drops out of the run, and the rest still passes | The list in the test must equal the images on disk | `crates/hartbeat/tests/riscv_tests.rs::every_image_is_run` |
| A file that is no finished program is started, and the loader's fault looks like the program's | Images that load nothing, need relocation or start outside every segment are refused | `crates/hartbeat/tests/elf_loader.rs::an_entry_point_outside_every_segment_is_refused`, `crates/hartbeat/tests/elf_loader.rs::a_position_independent_image_is_refused` |
| Both interpreters accept a 32-bit word that RV32IMC does not have. When both were changed to accept `fence.i`, every gate stayed green | The legal words are counted over every opcode, funct3 and upper twelve bits, and the count must be the one taken from the specification | `crates/hartbeat/tests/lockstep.rs::the_number_of_legal_32_bit_words_is_the_specifications` |
| A store outside the data page goes wrong in one interpreter | The code page is compared after each run too | `crates/hartbeat/tests/lockstep.rs::a_different_seed_agrees_too`, `crates/hartbeat/tests/lockstep.rs::a_byte_that_differs_in_either_page_is_seen` |
| An ELF file of 88 bytes asks for 4 GB of zeroed memory, and the process is killed for want of memory | All segments together may ask for 256 MB, and none may run past the last address | `crates/hartbeat/tests/elf_loader.rs::an_image_that_asks_for_more_memory_than_the_limit_is_refused`, `crates/hartbeat/tests/elf_loader.rs::a_segment_past_the_end_of_the_address_space_is_refused` |
| A program that stops at `ebreak` cannot be told from one that stops at `ecall`. The guests here finish with the first and the official tests with the second, so both are exit code 0 | The output names the instruction, and every exit code is tested | `crates/hartbeat/tests/cli.rs::a_halt_is_exit_code_0_and_names_the_instruction`, `crates/hartbeat/tests/cli.rs::a_program_that_traps_is_exit_code_1` |
