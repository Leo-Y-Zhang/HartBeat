//! The official RISC-V ISA tests, run on the emulator.
//!
//! These are the rv32ui, rv32um and rv32uc suites from riscv-software-src/riscv-tests,
//! built by `tools/build-riscv-tests.sh` against `conformance/env/` (see
//! `fixtures/riscv-tests/PROVENANCE.md`). Nothing in them was written for this
//! project: the test programs and their expected values are the RISC-V
//! project's, and the encodings are the GNU assembler's. A test passes when it
//! stops at `ecall` with 1 in `tohost`; when case n fails it writes
//! `(n << 1) | 1` there instead.

use hartbeat::{elf, Hart, Stop, Trap};

/// The longest of these runs a few thousand instructions.
const BUDGET: u64 = 1_000_000;

/// `gp`, which the tests use as TESTNUM: the case being checked, then the result.
const GP: u8 = 3;

const RV32UI: &[&str] = &[
    "simple", "add", "addi", "and", "andi", "auipc", "beq", "bge", "bgeu", "blt", "bltu", "bne",
    "fence", "jal", "jalr", "lb", "lbu", "lh", "lhu", "lw", "ld_st", "lui", "or", "ori", "sb",
    "sh", "sw", "st_ld", "sll", "slli", "slt", "slti", "sltiu", "sltu", "sra", "srai", "srl",
    "srli", "sub", "xor", "xori",
];

const RV32UM: &[&str] = &[
    "div", "divu", "mul", "mulh", "mulhsu", "mulhu", "rem", "remu",
];

/// One program, `rvc`, but it is the suite: every RV32C instruction's corner
/// cases, and a 32-bit instruction fetched across a page boundary from a
/// two-byte-aligned address.
const RV32UC: &[&str] = &["rvc"];

fn dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/riscv-tests")
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let s = bytes.get(at..at + 2)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let s = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// The value of a symbol, from the image's ELF32 symbol table. The loader has
/// no reason to read symbols, so the test does it here.
fn symbol(bytes: &[u8], wanted: &str) -> Option<u32> {
    const SHT_SYMTAB: u32 = 2;
    let shoff = u32_at(bytes, 32)? as usize;
    let shentsize = u16_at(bytes, 46)? as usize;
    let shnum = u16_at(bytes, 48)? as usize;
    let section = |i: usize| shoff + i * shentsize;
    for i in 0..shnum {
        if u32_at(bytes, section(i) + 4)? != SHT_SYMTAB {
            continue;
        }
        let symoff = u32_at(bytes, section(i) + 16)? as usize;
        let symsize = u32_at(bytes, section(i) + 20)? as usize;
        let strtab = section(u32_at(bytes, section(i) + 24)? as usize);
        let stroff = u32_at(bytes, strtab + 16)? as usize;
        for sym in (symoff..symoff + symsize).step_by(16) {
            let name = stroff + u32_at(bytes, sym)? as usize;
            let len = bytes.get(name..)?.iter().position(|&b| b == 0)?;
            if &bytes[name..name + len] == wanted.as_bytes() {
                return u32_at(bytes, sym + 4);
            }
        }
    }
    None
}

/// Run one image to its `ecall` and read the verdict from `tohost`.
fn run(suite: &str, name: &str) -> Result<(), String> {
    let path = dir().join(format!("{suite}-{name}.elf"));
    let bytes = std::fs::read(&path)
        .map_err(|e| format!("{}: {e} (run tools/build-riscv-tests.sh)", path.display()))?;
    let tohost = symbol(&bytes, "tohost").ok_or("no tohost symbol in the image")?;

    let mut hart = Hart::new(0);
    hart.pc = elf::load(&bytes, &mut hart.mem).map_err(|e| format!("does not load: {e}"))?;

    match hart.run(BUDGET) {
        Stop::Halted(Trap::EnvironmentCall { .. }) => {}
        Stop::Halted(trap) => {
            return Err(format!("stopped in case {}: {trap}", hart.reg(GP)));
        }
        Stop::StepLimit => {
            return Err(format!(
                "still running after {BUDGET} instructions, in case {}",
                hart.reg(GP)
            ));
        }
    }

    let verdict = hart
        .mem
        .read(tohost, 4, hart.pc)
        .map_err(|t| format!("tohost is unreadable: {t}"))?;
    if verdict != hart.reg(GP) {
        return Err(format!(
            "tohost holds {verdict:#x} but gp holds {:#x}",
            hart.reg(GP)
        ));
    }
    match verdict {
        1 => Ok(()),
        v if v & 1 == 1 => Err(format!("case {} failed", v >> 1)),
        v => Err(format!("tohost holds {v:#x}, which is not a verdict")),
    }
}

fn run_suite(suite: &str, names: &[&str]) {
    let failures: Vec<String> = names
        .iter()
        .filter_map(|name| {
            run(suite, name)
                .err()
                .map(|e| format!("{suite}-{name}: {e}"))
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {} {suite} tests failed:\n{}",
        failures.len(),
        names.len(),
        failures.join("\n")
    );
}

#[test]
fn rv32ui() {
    run_suite("rv32ui", RV32UI);
}

#[test]
fn rv32um() {
    run_suite("rv32um", RV32UM);
}

#[test]
fn rv32uc() {
    run_suite("rv32uc", RV32UC);
}

/// The lists above and the images on disk must match, so that a test cannot
/// drop out of the run by being missing from either.
#[test]
fn every_image_is_run() {
    let mut on_disk: Vec<String> = std::fs::read_dir(dir())
        .expect("fixtures/riscv-tests exists")
        .map(|entry| {
            entry
                .expect("readable entry")
                .file_name()
                .into_string()
                .expect("utf-8")
        })
        .filter(|name| name.ends_with(".elf"))
        .collect();
    on_disk.sort();
    let mut listed: Vec<String> = RV32UI
        .iter()
        .map(|n| format!("rv32ui-{n}.elf"))
        .chain(RV32UM.iter().map(|n| format!("rv32um-{n}.elf")))
        .chain(RV32UC.iter().map(|n| format!("rv32uc-{n}.elf")))
        .collect();
    listed.sort();
    assert_eq!(on_disk, listed);
}
