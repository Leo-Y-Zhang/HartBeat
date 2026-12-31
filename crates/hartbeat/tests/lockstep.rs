//! Lockstep differential execution.
//!
//! Both implementations run the same program one instruction at a time, and the
//! whole architectural state is compared after every step. A divergence is
//! reported at the instruction that caused it rather than at the end of the run,
//! which is the difference between a bug report and a puzzle.
//!
//! The programs are generated, not written. A generated program does things a
//! person writing tests does not think to do -- shifting by a register that
//! holds 37, jumping to an address that is also a data pointer, dividing by a
//! value that happens to be zero -- and it does them thousands of times.

mod common;

use common::*;
use hartbeat::{Hart, Trap};
use hartbeat_ref::{RefHart, RefTrap};

const CODE_WORDS: usize = 1024;
const PAGE: usize = 4096;

/// `sp`, which the compressed loads and stores address through. It is held back
/// as a data pointer, like the three below, so that `c.lwsp`, `c.swsp` and the
/// pointers `c.addi4spn` derives from it land in the data page.
const SP: u32 = 2;

/// The two crates report traps in their own vocabularies. This is the only
/// place they are related, and it is deliberately coarse: what matters is that
/// both stopped for the same *reason*, not that they formatted it alike.
fn same_trap(primary: Trap, reference: RefTrap) -> bool {
    matches!(
        (primary, reference),
        (Trap::IllegalInstruction { .. }, RefTrap::Illegal)
            | (Trap::MisalignedAccess { .. }, RefTrap::Misaligned)
            | (Trap::AccessFault { .. }, RefTrap::Fault)
            | (Trap::EnvironmentCall { .. }, RefTrap::Ecall)
            | (Trap::Breakpoint { .. }, RefTrap::Ebreak)
    )
}

/// A tiny xorshift, so that a failing case is reproducible from its seed and the
/// crate keeps its zero dependencies.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed | 1)
    }
    fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next_u32() % n
    }
}

/// Registers held back from being written, so that they keep pointing where they
/// were initialised.
///
/// Without these the campaign is worthless and looks fine. A first version let
/// every instruction write every register and took its base addresses from
/// whatever happened to be there: the average program trapped after **5.7
/// instructions**, so 400 programs exercised almost nothing while every test
/// passed. Reserving three pointers took the same campaign to hundreds of
/// instructions per program. The lesson is the assertion at the bottom of this
/// file, which now fails if the average run is short.
const CODE_PTR: u32 = 29;
const DATA_PTR_A: u32 = 30;
const DATA_PTR_B: u32 = 31;

/// One random but mostly-legal instruction.
///
/// Mostly, not entirely: one word in sixty-four is fully random, so the two
/// implementations also have to agree about what is *not* an instruction. The
/// dedicated 200,000-word legality test carries most of that weight; here a
/// higher rate would just end runs early.
fn random_instruction(rng: &mut Rng) -> u32 {
    if rng.below(64) == 0 {
        // Fully random, but still a 32-bit encoding: a parcel ending in 11.
        return rng.next_u32() | 0b11;
    }
    // Never a destination, so the pointer registers survive the whole run.
    let rd = match rng.below(CODE_PTR) {
        2 => 0,
        r => r,
    };
    let rs1 = rng.below(32);
    let rs2 = rng.below(32);
    match rng.below(9) {
        0 => u_type(rng.next_u32(), rd, OP_LUI),
        1 => u_type(rng.next_u32(), rd, OP_AUIPC),
        // Jumps and branches stay inside the code page so that runs are long
        // enough to be interesting. Leaving it is legal and both agree on the
        // fault, but the run ends there.
        2 => j_type(((rng.below(128) as i32) - 64) * 4, rd, OP_JAL),
        // Through the code pointer, so the target is an instruction rather than
        // wherever an arithmetic result happened to land.
        3 => i_type(
            ((rng.below(128) as i32) - 64) * 4,
            CODE_PTR,
            0b000,
            rd,
            OP_JALR,
        ),
        4 => {
            let f3 = [0b000u32, 0b001, 0b100, 0b101, 0b110, 0b111][rng.below(6) as usize];
            b_type(((rng.below(64) as i32) - 32) * 4, rs2, rs1, f3, OP_BRANCH)
        }
        5 => {
            let f3 = [0b000u32, 0b001, 0b010, 0b100, 0b101][rng.below(5) as usize];
            let (base, offset) = memory_operand(rng, rs1);
            i_type(offset, base, f3, rd, OP_LOAD)
        }
        6 => {
            let f3 = [0b000u32, 0b001, 0b010][rng.below(3) as usize];
            let (base, offset) = memory_operand(rng, rs1);
            s_type(offset, rs2, base, f3, OP_STORE)
        }
        7 => match rng.below(8) {
            0 => i_type((rng.next_u32() as i32) >> 20, rs1, 0b000, rd, OP_IMM),
            1 => i_type((rng.next_u32() as i32) >> 20, rs1, 0b010, rd, OP_IMM),
            2 => i_type((rng.next_u32() as i32) >> 20, rs1, 0b011, rd, OP_IMM),
            3 => i_type((rng.next_u32() as i32) >> 20, rs1, 0b100, rd, OP_IMM),
            4 => i_type((rng.next_u32() as i32) >> 20, rs1, 0b110, rd, OP_IMM),
            5 => i_type((rng.next_u32() as i32) >> 20, rs1, 0b111, rd, OP_IMM),
            6 => i_type(rng.below(32) as i32, rs1, 0b001, rd, OP_IMM),
            _ => {
                let arith = rng.below(2) == 1;
                let imm = ((if arith { 0b0100000u32 } else { 0 }) << 5) | rng.below(32);
                i_type(imm as i32, rs1, 0b101, rd, OP_IMM)
            }
        },
        _ => match rng.below(3) {
            0 => {
                let f3 = rng.below(8);
                r_type(0b0000000, rs2, rs1, f3, rd, OP_REG)
            }
            1 => {
                let f3 = if rng.below(2) == 0 { 0b000 } else { 0b101 };
                r_type(0b0100000, rs2, rs1, f3, rd, OP_REG)
            }
            _ => r_type(0b0000001, rs2, rs1, rng.below(8), rd, OP_REG),
        },
    }
}

/// One random but mostly-legal compressed instruction, from the C extension's
/// formats, with the same care as the 32-bit generator: the pointer registers and
/// `sp` are never written (except by `c.addi16sp`, rarely), loads and stores go
/// through `sp` or through x8-x15, which `c.addi4spn` points into the data page,
/// and jumps stay inside the code page. One parcel in sixty-four is noise.
fn random_compressed(rng: &mut Rng) -> u16 {
    if rng.below(64) == 0 {
        // Fully random, but still a compressed parcel: low bits not 11.
        let noise = rng.next_u32() & 0xffff;
        return (if noise & 3 == 3 { noise & !1 } else { noise }) as u16;
    }
    let rd = match rng.below(CODE_PTR) {
        2 => 1,
        r => r,
    };
    let p = rng.below(8); // x8 + p
    let q = rng.below(8);
    let imm6 = rng.below(64);
    let ci = |f3: u32, r: u32, imm: u32, op: u32| {
        (f3 << 13) | (((imm >> 5) & 1) << 12) | (r << 7) | ((imm & 0x1f) << 2) | op
    };
    let enc = match rng.below(16) {
        // c.addi4spn: x8 + p = sp + a multiple of four, at most 1020.
        0 => {
            let imm = (1 + rng.below(255)) << 2;
            ((imm >> 4) & 3) << 11
                | ((imm >> 6) & 0xf) << 7
                | ((imm >> 2) & 1) << 6
                | ((imm >> 3) & 1) << 5
                | p << 2
        }
        // c.lw / c.sw through x8 + p, offset 0..124.
        1 | 2 => {
            let off = rng.below(32);
            let f3 = if rng.below(2) == 0 { 0b010 } else { 0b110 };
            (f3 << 13)
                | ((off >> 1) & 7) << 10
                | (p << 7)
                | (off & 1) << 6
                | ((off >> 4) & 1) << 5
                | q << 2
        }
        3 => ci(0b000, rd, imm6, 0b01), // c.addi (rd 0: c.nop or a HINT)
        4 => ci(0b010, rd, imm6, 0b01), // c.li
        5 => ci(0b011, if rd == 2 { 1 } else { rd }, imm6.max(1), 0b01), // c.lui
        6 => {
            // c.srli, c.srai, c.andi on x8 + p
            let sub = rng.below(3);
            let b12 = if sub == 2 { (imm6 >> 5) << 12 } else { 0 };
            (0b100 << 13) | b12 | sub << 10 | p << 7 | (imm6 & 0x1f) << 2 | 0b01
        }
        7 => (0b100 << 13) | 0b011 << 10 | p << 7 | rng.below(4) << 5 | q << 2 | 0b01, // c.sub/xor/or/and
        8 => ci(0b000, rd, imm6 & 0x1f, 0b10),                                         // c.slli
        // c.lwsp / c.swsp through sp, offset 0..252.
        9 => {
            let off = rng.below(64);
            let r = rd.max(1);
            (0b010 << 13)
                | ((off >> 3) & 1) << 12
                | r << 7
                | (off & 7) << 4
                | ((off >> 4) & 3) << 2
                | 0b10
        }
        10 => {
            let off = rng.below(64);
            (0b110 << 13) | (off & 0xf) << 9 | ((off >> 4) & 3) << 7 | rng.below(32) << 2 | 0b10
        }
        11 => (0b100 << 13) | rd.max(1) << 7 | rng.below(31).wrapping_add(1) << 2 | 0b10, // c.mv
        12 => (0b100 << 13) | 1 << 12 | rd.max(1) << 7 | rng.below(31).wrapping_add(1) << 2 | 0b10, // c.add
        // Jumps and branches, staying inside the code page; jr/jalr through the
        // code pointer.
        13 => {
            let off = ((rng.below(128) as i32) - 64) * 2;
            let f3 = [0b001u32, 0b101][rng.below(2) as usize]; // c.jal, c.j
            (f3 << 13) | cj_bits(off as u32) | 0b01
        }
        14 => {
            let off = ((rng.below(64) as i32) - 32) * 2;
            let f3 = [0b110u32, 0b111][rng.below(2) as usize]; // c.beqz, c.bnez
            (f3 << 13) | cb_bits(off as u32) | p << 7 | 0b01
        }
        _ => {
            if rng.below(8) == 0 {
                // c.addi16sp by at most 32 either way, so sp drifts slowly.
                let n = [1u32, 2, 0x3f, 0x3e][rng.below(4) as usize]; // 16, 32, -16, -32
                let imm = n << 4;
                (0b011 << 13)
                    | ((imm >> 9) & 1) << 12
                    | 2 << 7
                    | ((imm >> 4) & 1) << 6
                    | ((imm >> 6) & 1) << 5
                    | ((imm >> 7) & 3) << 3
                    | ((imm >> 5) & 1) << 2
                    | 0b01
            } else {
                let link = rng.below(2);
                (0b100 << 13) | link << 12 | CODE_PTR << 7 | 0b10 // c.jr / c.jalr x29
            }
        }
    };
    enc as u16
}

/// The CJ immediate layout, written out here only to generate offsets; the
/// constants in `tests/spec_vectors.rs` come from LLVM.
fn cj_bits(off: u32) -> u32 {
    ((off >> 11) & 1) << 12
        | ((off >> 4) & 1) << 11
        | ((off >> 8) & 3) << 9
        | ((off >> 10) & 1) << 8
        | ((off >> 6) & 1) << 7
        | ((off >> 7) & 1) << 6
        | ((off >> 1) & 7) << 3
        | ((off >> 5) & 1) << 2
}

/// The CB (branch) immediate layout, likewise only for generating offsets.
fn cb_bits(off: u32) -> u32 {
    ((off >> 8) & 1) << 12
        | ((off >> 3) & 3) << 10
        | ((off >> 6) & 3) << 5
        | ((off >> 1) & 3) << 3
        | ((off >> 5) & 1) << 2
}

/// A code page of mixed 16- and 32-bit instructions. A 32-bit instruction may
/// start two bytes into a word, as it may in a real RV32IMC program.
fn random_code(rng: &mut Rng) -> Vec<u8> {
    let mut code = Vec::with_capacity(PAGE);
    while code.len() + 4 <= PAGE {
        if rng.below(2) == 0 {
            code.extend_from_slice(&random_compressed(rng).to_le_bytes());
        } else {
            code.extend_from_slice(&random_instruction(rng).to_le_bytes());
        }
    }
    code.resize(PAGE, 0);
    code
}

/// Where a load or store points.
///
/// Usually one of the two data pointers with a word-aligned offset, so the
/// access lands in the data page and the run continues. One in twelve uses an
/// arbitrary register and an arbitrary offset, which mostly faults or
/// misaligns -- both implementations still have to agree about that, and this
/// keeps the trap paths in the campaign without ending every run in three
/// instructions.
fn memory_operand(rng: &mut Rng, wild: u32) -> (u32, i32) {
    if rng.below(12) == 0 {
        return (wild, (rng.below(64) as i32) - 32);
    }
    let base = if rng.below(2) == 0 {
        DATA_PTR_A
    } else {
        DATA_PTR_B
    };
    (base, ((rng.below(64) as i32) - 32) * 4)
}

/// Initial register values. The three pointer registers are aimed at the middle
/// of the pages they address, so an offset in either direction stays inside.
fn random_regs(rng: &mut Rng) -> [u32; 32] {
    let mut regs = [0u32; 32];
    for (i, slot) in regs.iter_mut().enumerate() {
        if i == 0 {
            continue;
        }
        *slot = match rng.below(4) {
            0 => DATA.wrapping_add(rng.below(PAGE as u32 - 64) & !3),
            1 => rng.below(64),
            2 => rng.next_u32(),
            _ => (rng.next_u32() as i32 >> 24) as u32,
        };
    }
    regs[CODE_PTR as usize] = ENTRY + (CODE_WORDS as u32 / 2) * 4;
    regs[DATA_PTR_A as usize] = DATA + PAGE as u32 / 4;
    regs[DATA_PTR_B as usize] = DATA + PAGE as u32 / 2;
    // Low enough that sp + 1020 + 124 (c.addi4spn's largest offset plus c.lw's)
    // and sp + 252 (c.swsp's) stay inside the page.
    regs[SP as usize] = DATA + PAGE as u32 / 4;
    // x8 to x15, the registers the other compressed loads and stores name, start
    // out as data pointers too. Unlike sp they are ordinary destinations.
    for slot in regs.iter_mut().skip(8).take(8) {
        *slot = DATA + rng.below(512) * 4;
    }
    regs
}

struct Pair {
    primary: Hart,
    reference: RefHart,
}

/// Build both harts over identical memory.
///
/// Both pages are written in full and both are page-aligned, so the two
/// implementations end up with exactly the same set of mapped bytes despite one
/// allocating pages and the other individual bytes. Without that, a load just
/// past the program would fault in one and not the other, and the harness would
/// report a divergence that is really a difference in allocation granularity.
fn build(program: &[u8], regs: [u32; 32], data: &[u8]) -> Pair {
    let mut code = vec![0u8; PAGE];
    code[..program.len()].copy_from_slice(program);

    let mut primary = Hart::new(ENTRY);
    primary.mem.write_slice(ENTRY, &code);
    primary.mem.write_slice(DATA, data);

    let mut reference = RefHart::new(ENTRY);
    reference.write_bytes(ENTRY, &code);
    reference.write_bytes(DATA, data);

    for i in 1..32u8 {
        primary.set_reg(i, regs[i as usize]);
        reference.set(i, regs[i as usize]);
    }

    Pair { primary, reference }
}

/// Run both, comparing after every instruction. `Err` describes the first
/// divergence.
fn lockstep(pair: &mut Pair, budget: usize) -> Result<usize, String> {
    for step in 0..budget {
        let pc = pair.primary.pc;
        // For the report only: the parcel at pc, and the one after it when the
        // first says the instruction is 32 bits long.
        let low = pair.primary.mem.read(pc, 2, pc).unwrap_or(0);
        let word = if low & 3 == 3 {
            low | (pair
                .primary
                .mem
                .read(pc.wrapping_add(2), 2, pc)
                .unwrap_or(0)
                << 16)
        } else {
            low
        };

        let a = pair.primary.step();
        let b = pair.reference.step();

        match (a, b) {
            (Err(pa), Err(rb)) => {
                if !same_trap(pa, rb) {
                    return Err(format!(
                        "step {step}: pc {pc:#010x} word {word:#010x}: \
                         primary trapped {pa:?} but reference trapped {rb:?}"
                    ));
                }
            }
            (Err(pa), Ok(())) => {
                return Err(format!(
                    "step {step}: pc {pc:#010x} word {word:#010x}: \
                     primary trapped {pa:?} but reference continued"
                ))
            }
            (Ok(()), Err(rb)) => {
                return Err(format!(
                    "step {step}: pc {pc:#010x} word {word:#010x}: \
                     reference trapped {rb:?} but primary continued"
                ))
            }
            (Ok(()), Ok(())) => {}
        }

        if pair.primary.pc != pair.reference.pc {
            return Err(format!(
                "step {step}: pc {pc:#010x} word {word:#010x}: pc diverged, \
                 primary {:#010x} reference {:#010x}",
                pair.primary.pc, pair.reference.pc
            ));
        }
        let pr = pair.primary.regs();
        let rr = pair.reference.regs();
        for i in 0..32 {
            if pr[i] != rr[i] {
                return Err(format!(
                    "step {step}: pc {pc:#010x} word {word:#010x}: x{i} diverged, \
                     primary {:#010x} reference {:#010x}",
                    pr[i], rr[i]
                ));
            }
        }
        if a.is_err() {
            return Ok(step);
        }
    }
    Ok(budget)
}

/// Compare every byte of the data page and of the code page after the run, so a
/// store that is never read back is still checked, wherever it went.
fn compare_memory(pair: &Pair) -> Result<(), String> {
    for start in [DATA, ENTRY] {
        for addr in start..start + PAGE as u32 {
            let a = pair.primary.mem.read(addr, 1, 0).ok();
            let b = pair.reference.peek(addr).map(u32::from);
            if a != b {
                return Err(format!("byte {addr:#010x} diverged: {a:?} vs {b:?}"));
            }
        }
    }
    Ok(())
}

/// One byte changed in the reference only, first in one page and then in the
/// other.
#[test]
fn a_byte_that_differs_in_either_page_is_seen() {
    let mut pair = build(&[0; 4], [0; 32], &[0; PAGE]);
    assert_eq!(compare_memory(&pair), Ok(()));
    for addr in [DATA + 5, ENTRY + PAGE as u32 - 1] {
        pair.reference.write_bytes(addr, &[0xa5]);
        assert!(compare_memory(&pair).unwrap_err().contains("diverged"));
        pair.primary.mem.write_slice(addr, &[0xa5]);
        assert_eq!(compare_memory(&pair), Ok(()));
    }
}

#[test]
fn trapping_steps_still_compare_registers_and_pc() {
    let mut pair = build(&[0; 4], [0; 32], &[0; PAGE]);
    pair.reference.set(1, 1);
    assert!(lockstep(&mut pair, 1).unwrap_err().contains("x1 diverged"));

    let mut pair = build(&[0; 4], [0; 32], &[0; PAGE]);
    pair.reference.pc += 4;
    assert!(lockstep(&mut pair, 1).unwrap_err().contains("pc diverged"));
}

fn run_campaign(seed_base: u64, programs: usize, budget: usize) -> (usize, usize) {
    let mut executed = 0usize;
    for case in 0..programs {
        let seed = seed_base
            .wrapping_add(case as u64)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut rng = Rng::new(seed);
        let program = random_code(&mut rng);
        let regs = random_regs(&mut rng);
        let mut data = vec![0u8; PAGE];
        for byte in data.iter_mut() {
            *byte = rng.next_u32() as u8;
        }

        let mut pair = build(&program, regs, &data);
        match lockstep(&mut pair, budget) {
            Ok(steps) => executed += steps,
            Err(why) => panic!("case {case} (seed {seed:#x}) diverged: {why}"),
        }
        if let Err(why) = compare_memory(&pair) {
            panic!("case {case} (seed {seed:#x}) diverged after the run: {why}");
        }
    }
    (programs, executed)
}

#[test]
fn generated_programs_agree() {
    let (programs, executed) = run_campaign(0x5eed_0001, 400, 2000);
    // A campaign of programs that trap immediately agrees about everything and
    // proves nothing. This bound is the guard against that, and it is set high
    // enough that the original 5.7-instructions-per-program generator would fail
    // it rather than squeak past.
    assert!(
        executed > programs * 100,
        "campaign executed {executed} instructions over {programs} programs, \
         an average of {:.1} each -- the generator is producing programs that stop \
         almost immediately, so this test is not testing anything",
        executed as f64 / programs as f64
    );
    println!(
        "{programs} programs, {executed} instructions executed in lockstep \
         ({:.0} per program)",
        executed as f64 / programs as f64
    );
}

#[test]
fn a_different_seed_agrees_too() {
    let (programs, executed) = run_campaign(0xa5a5_1234, 200, 2000);
    assert!(executed > programs * 100);
}

/// Nothing but noise: neither implementation may accept an encoding the other
/// rejects.
#[test]
fn fully_random_words_agree_on_legality() {
    let mut rng = Rng::new(0xdead_beef);
    let mut illegal = 0usize;
    let mut legal = 0usize;
    for _ in 0..200_000 {
        let word = rng.next_u32();
        // A word whose low two bits are not 11 is a compressed parcel followed by
        // another; the hart only ever looks at the first.
        let primary = if word & 3 == 3 {
            hartbeat::decode(word).is_some()
        } else {
            hartbeat::decode_compressed(word as u16).is_some()
        };
        // The reference has no decoder to ask, so it is asked the only way it
        // can be: put the word in front of it and see whether it refuses.
        let mut hart = RefHart::new(ENTRY);
        hart.write_bytes(ENTRY, &word.to_le_bytes());
        let reference = !matches!(hart.step(), Err(RefTrap::Illegal));
        assert_eq!(
            primary, reference,
            "word {word:#010x}: primary says legal={primary}, reference says legal={reference}"
        );
        if primary {
            legal += 1
        } else {
            illegal += 1
        }
    }
    println!("{legal} legal, {illegal} illegal encodings agreed on");
    assert!(legal > 1000, "the sample found almost no legal encodings");
}

/// Legal 32-bit words of RV32IM with `rd` and `rs1` zero, counted from the
/// specification's opcode tables rather than from either interpreter. The other
/// 22 bits are counted in full:
///
/// | opcode | legal | why |
/// | --- | ---: | --- |
/// | lui, auipc, jal | 3 x 32,768 | the bits left are all immediate |
/// | jalr | 4,096 | funct3 0 and a 12-bit immediate |
/// | branches | 6 x 4,096 | funct3 2 and 3 are reserved |
/// | loads | 5 x 4,096 | lb, lh, lw, lbu, lhu |
/// | stores | 3 x 4,096 | sb, sh, sw |
/// | immediate arithmetic | 6 x 4,096 + 3 x 32 | a shift fixes its upper seven bits |
/// | register arithmetic | 18 x 32 | ten of RV32I, eight of M |
/// | fence | 4,096 | funct3 0. `fence.i`, funct3 1, is an extension of its own |
/// | ecall, ebreak | 2 | two words, and no other system instruction |
const RV32IM_LEGAL: usize = 98_304 + 4_096 * (1 + 6 + 5 + 3 + 6 + 1) + 32 * (3 + 18) + 2;

/// The refusal of 32-bit words, against a number from the specification.
///
/// Two interpreters that agree can be wrong together: with `fence.i` accepted by
/// both, everything else stayed green. All of `rd` and `rs1` are not needed for
/// this, because the only instructions whose legality depends on them are the
/// two system words; those are tried with every value of both.
#[test]
fn the_number_of_legal_32_bit_words_is_the_specifications() {
    let mut reference = RefHart::new(ENTRY);
    let mut legal = |word: u32| {
        reference.write_bytes(ENTRY, &word.to_le_bytes());
        reference.pc = ENTRY;
        let theirs = !matches!(reference.step(), Err(RefTrap::Illegal));
        let ours = hartbeat::decode(word).is_some();
        assert_eq!(ours, theirs, "word {word:#010x}");
        ours
    };

    let mut found = 0;
    for upper in 0..1u32 << 12 {
        for middle in 0..8u32 {
            for opcode in (3..128u32).step_by(4) {
                found += usize::from(legal(upper << 20 | middle << 12 | opcode));
            }
        }
    }
    assert_eq!(found, RV32IM_LEGAL);

    let system = |word: u32| {
        (1..1u32 << 10).filter(|at| {
            let (rd, rs1) = (at & 31, at >> 5);
            hartbeat::decode(word | rd << 7 | rs1 << 15).is_some()
        })
    };
    assert_eq!(system(0x0000_0073).count(), 0, "ecall with a register");
    assert_eq!(system(0x0010_0073).count(), 0, "ebreak with a register");
    assert!(!legal(0x0000_100f), "fence.i");
}

/// Legal compressed encodings in RV32C, counted from the RVC opcode map rather
/// than from either decoder. Per (quadrant, funct3):
///
/// | row | legal | why |
/// | --- | ---: | --- |
/// | 0 000 c.addi4spn | 2,040 | 8 registers x 255 nonzero immediates |
/// | 0 010 c.lw, 0 110 c.sw | 2 x 2,048 | every field value |
/// | 0 001, 011, 100, 101, 111 | 0 | FP loads/stores, reserved |
/// | 1 000 c.addi/c.nop, 001 c.jal, 010 c.li | 3 x 2,048 | HINTs included |
/// | 1 011 c.addi16sp, c.lui | 63 + 31 x 63 | a zero immediate is reserved |
/// | 1 100 shifts | 256 + 256 | shamt[5] set is custom space on RV32 |
/// | 1 100 c.andi | 512 | |
/// | 1 100 c.sub/xor/or/and | 256 | bit 12 set: RV64 and reserved |
/// | 1 101 c.j, 110 c.beqz, 111 c.bnez | 3 x 2,048 | |
/// | 2 000 c.slli | 1,024 | shamt[5] clear |
/// | 2 010 c.lwsp | 31 x 64 | rd = x0 reserved |
/// | 2 100 c.jr, c.mv | 31 + 32 x 31 | c.jr x0 reserved |
/// | 2 100 c.ebreak, c.jalr, c.add | 1 + 31 + 32 x 31 | |
/// | 2 110 c.swsp | 2,048 | |
/// | 2 001, 011, 101, 111 | 0 | FP |
const RV32C_LEGAL: usize = 6_136 + 15_584 + 7_103;

/// Every one of the 49,152 compressed encodings, not a sample. Both interpreters
/// must agree on which are legal; the count must match the opcode map's; and
/// every legal one is executed on both, from the same state, with registers,
/// `pc`, any trap and any stored bytes compared. This is the test of refusal the
/// 32-bit side cannot have (four billion encodings), done exhaustively where it
/// can be.
#[test]
fn every_compressed_encoding_agrees_and_the_count_is_the_specifications() {
    let mut rng = Rng::new(0xc0de_c0de);
    let mut regs = random_regs(&mut rng);
    // Every register a compressed load or store can address through points into
    // the data page, so the memory forms run rather than fault.
    regs[SP as usize] = DATA + 512;
    for (i, slot) in regs.iter_mut().enumerate().skip(8).take(8) {
        *slot = DATA + 64 * i as u32;
    }
    let mut data = vec![0u8; PAGE];
    for byte in data.iter_mut() {
        *byte = rng.next_u32() as u8;
    }
    let template = build(&[], regs, &data);

    let mut legal = 0usize;
    for half in 0..=0xffffu32 {
        if half & 3 == 3 {
            continue;
        }
        let is_legal = hartbeat::decode_compressed(half as u16).is_some();
        // The reference has no decoder: it is asked by stepping a bare hart, where
        // a legal load can only fault, never be illegal.
        let ref_legal = {
            let mut probe = RefHart::new(ENTRY);
            probe.write_bytes(ENTRY, &(half as u16).to_le_bytes());
            !matches!(probe.step(), Err(RefTrap::Illegal))
        };
        assert_eq!(
            is_legal, ref_legal,
            "parcel {half:#06x}: primary says legal={is_legal}, reference says legal={ref_legal}"
        );
        if !is_legal {
            continue;
        }
        legal += 1;
        let mut pair = Pair {
            primary: template.primary.clone(),
            reference: template.reference.clone(),
        };
        pair.primary
            .mem
            .write_slice(ENTRY, &(half as u16).to_le_bytes());
        pair.reference
            .write_bytes(ENTRY, &(half as u16).to_le_bytes());
        if let Err(why) = lockstep(&mut pair, 1) {
            panic!("parcel {half:#06x}: {why}");
        }
        let (q, f3) = (half & 3, half >> 13);
        if (q, f3) == (0, 0b110) || (q, f3) == (2, 0b110) {
            if let Err(why) = compare_memory(&pair) {
                panic!("parcel {half:#06x}: {why}");
            }
        }
    }
    assert_eq!(
        legal, RV32C_LEGAL,
        "the decoders accept {legal} compressed encodings; the RVC opcode map has {RV32C_LEGAL}"
    );
}

/// The generated programs really do mix the two lengths. Without this a
/// generator bug could quietly turn the campaign back into a 32-bit one.
#[test]
fn generated_programs_execute_both_lengths() {
    let (mut steps, mut compressed) = (0u64, 0u64);
    for case in 0..50u64 {
        let mut rng = Rng::new(0x1e57_0000 + case);
        let program = random_code(&mut rng);
        let regs = random_regs(&mut rng);
        let mut pair = build(&program, regs, &[0u8; PAGE]);
        lockstep(&mut pair, 2000).expect("the two agree");
        steps += pair.primary.steps();
        compressed += pair.primary.compressed_steps();
    }
    let share = compressed as f64 / steps.max(1) as f64;
    assert!(
        (0.2..0.8).contains(&share),
        "{compressed} of {steps} executed instructions were compressed ({:.0}%)",
        share * 100.0
    );
}
