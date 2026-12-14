//! Cases taken from the unprivileged specification, chosen because they are the
//! ones an implementation gets wrong.
//!
//! Every one of these is a place where a plausible implementation differs from
//! the specified one: a shift that should be arithmetic, a comparison that
//! should be unsigned, a division that should not trap. An emulator that runs
//! ordinary compiled code correctly can still be wrong about all of them,
//! because ordinary compiled code rarely divides by zero.

mod common;

use common::*;
use hartbeat::{Hart, Trap};
use hartbeat_ref::{RefHart, RefTrap};

fn reg_after(program: &[u32], setup: &[(u8, u32)], reg: u8) -> u32 {
    step_one(program, setup).reg(reg)
}

/// Run one instruction on both interpreters from identical state -- the code
/// page at `ENTRY` and a whole data page at `DATA` -- and require that neither
/// traps and that they agree about every register and `pc`. Returns both, for
/// the caller's own checks.
fn pair(code: &[u8], setup: &[(u8, u32)]) -> (Hart, RefHart) {
    let mut page = vec![0u8; 4096];
    page[..code.len()].copy_from_slice(code);
    let data = vec![0u8; 4096];

    let mut hart = Hart::new(ENTRY);
    hart.mem.write_slice(ENTRY, &page);
    hart.mem.write_slice(DATA, &data);
    let mut reference = RefHart::new(ENTRY);
    reference.write_bytes(ENTRY, &page);
    reference.write_bytes(DATA, &data);
    for (reg, value) in setup {
        hart.set_reg(*reg, *value);
        reference.set(*reg, *value);
    }

    let first = code
        .get(..4)
        .map(|b| format!("{b:02x?}"))
        .unwrap_or_default();
    assert_eq!(hart.step(), Ok(()), "primary trapped on {first}");
    assert_eq!(reference.step(), Ok(()), "reference trapped on {first}");
    assert_eq!(hart.pc, reference.pc, "pc diverged on {first}");
    assert_eq!(
        hart.regs(),
        reference.regs(),
        "registers diverged on {first}"
    );
    (hart, reference)
}

/// One compressed instruction, run on both interpreters.
fn c1(half: u16, setup: &[(u8, u32)]) -> Hart {
    pair(&half.to_le_bytes(), setup).0
}

// Register numbers, for readability where the ABI name is what the
// specification's examples use.
const RA: u8 = 1;
const SP: u8 = 2;
const T0: u8 = 5;
const S0: u8 = 8;
const S1: u8 = 9;
const A0: u8 = 10;
const A1: u8 = 11;
const A2: u8 = 12;
const A5: u8 = 15;

// ---------------------------------------------------------------- x0

#[test]
fn x0_stays_zero_when_written() {
    // addi x0, x0, 42
    let hart = step_one(&[i_type(42, 0, 0b000, 0, OP_IMM)], &[]);
    assert_eq!(hart.reg(0), 0, "x0 must read as zero after being written");
}

// ---------------------------------------------------------------- immediates

#[test]
fn addi_sign_extends_its_immediate() {
    // addi x1, x0, -1
    assert_eq!(
        reg_after(&[i_type(-1, 0, 0b000, 1, OP_IMM)], &[], 1),
        0xffff_ffff
    );
}

#[test]
fn andi_sign_extends_before_masking() {
    // andi x1, x2, -256  ->  x2 & 0xffffff00
    let got = reg_after(&[i_type(-256, 2, 0b111, 1, OP_IMM)], &[(2, 0xdead_beef)], 1);
    assert_eq!(got, 0xdead_be00);
}

#[test]
fn sltiu_compares_the_sign_extended_immediate_as_unsigned() {
    // sltiu x1, x2, -1  ->  x2 < 0xffffffff unsigned
    let got = reg_after(&[i_type(-1, 2, 0b011, 1, OP_IMM)], &[(2, 1)], 1);
    assert_eq!(got, 1, "1 < 0xffffffff unsigned");
    let got = reg_after(&[i_type(-1, 2, 0b011, 1, OP_IMM)], &[(2, 0xffff_ffff)], 1);
    assert_eq!(got, 0, "0xffffffff is not less than itself");
}

// ---------------------------------------------------------------- shifts

/// The literal is grouped as the instruction is: seven bits of `funct7` then
/// five of shift amount, which is what makes it readable.
#[allow(clippy::unusual_byte_groupings)]
#[test]
fn srai_is_arithmetic_and_srli_is_logical() {
    let srai = i_type(0b0100000_00100, 2, 0b101, 1, OP_IMM); // srai x1, x2, 4
    let srli = i_type(4, 2, 0b101, 1, OP_IMM); // srli x1, x2, 4
    assert_eq!(reg_after(&[srai], &[(2, 0x8000_0000)], 1), 0xf800_0000);
    assert_eq!(reg_after(&[srli], &[(2, 0x8000_0000)], 1), 0x0800_0000);
}

#[test]
fn shifts_use_only_the_low_five_bits_of_the_amount() {
    // sll x1, x2, x3 with x3 = 33 must shift by 1, not by 33.
    let sll = r_type(0, 3, 2, 0b001, 1, OP_REG);
    assert_eq!(reg_after(&[sll], &[(2, 1), (3, 33)], 1), 2);
    let sra = r_type(0b0100000, 3, 2, 0b101, 1, OP_REG);
    assert_eq!(
        reg_after(&[sra], &[(2, 0x8000_0000), (3, 32 + 4)], 1),
        0xf800_0000
    );
}

// ---------------------------------------------------------------- comparisons

#[test]
fn slt_is_signed_and_sltu_is_not() {
    let slt = r_type(0, 3, 2, 0b010, 1, OP_REG);
    let sltu = r_type(0, 3, 2, 0b011, 1, OP_REG);
    // -1 < 1 signed, but 0xffffffff > 1 unsigned.
    assert_eq!(reg_after(&[slt], &[(2, 0xffff_ffff), (3, 1)], 1), 1);
    assert_eq!(reg_after(&[sltu], &[(2, 0xffff_ffff), (3, 1)], 1), 0);
}

// ---------------------------------------------------------------- jumps

#[test]
fn jal_links_the_next_instruction_and_jumps_by_a_signed_offset() {
    let hart = step_one(&[j_type(-8, 1, OP_JAL)], &[]);
    assert_eq!(hart.reg(1), ENTRY + 4, "rd gets the address after the jump");
    assert_eq!(hart.pc, ENTRY.wrapping_sub(8));
}

#[test]
fn jalr_clears_the_low_bit_of_the_target() {
    // jalr x1, x2, 1 with x2 = ENTRY + 8 -> target (ENTRY + 9) & !1
    let hart = step_one(&[i_type(1, 2, 0b000, 1, OP_JALR)], &[(2, ENTRY + 8)]);
    assert_eq!(hart.reg(1), ENTRY + 4);
    assert_eq!(hart.pc, (ENTRY + 9) & !1, "bit 0 of the target is cleared");
}

/// With the C extension IALIGN is 16: every jump and branch target is even (the
/// immediates have no bit 0 and `jalr` clears it), so no control transfer can
/// raise a misaligned-target exception. A target two bytes past a word boundary
/// is an ordinary target. Before compressed instructions were added these same
/// four words trapped.
#[test]
fn control_transfers_to_a_two_byte_boundary_are_legal() {
    for (word, target, link_reg) in [
        (j_type(2, 1, OP_JAL), ENTRY + 2, 1u8),
        (i_type(3, 2, 0b000, 1, OP_JALR), ENTRY + 10, 1),
        (i_type(3, 2, 0b000, 2, OP_JALR), ENTRY + 10, 2), // rd == rs1
        (b_type(2, 0, 0, 0b000, OP_BRANCH), ENTRY + 2, 0),
    ] {
        let (hart, reference) = pair(&word.to_le_bytes(), &[(1, 0xdead_beef), (2, ENTRY + 8)]);
        assert_eq!(hart.pc, target, "word {word:#010x}");
        assert_eq!(reference.pc, target, "word {word:#010x}");
        if link_reg != 0 {
            assert_eq!(hart.reg(link_reg), ENTRY + 4, "a 32-bit jump links pc + 4");
        }
    }
}

#[test]
fn an_odd_pc_is_refused_at_fetch() {
    let mut hart = hart_with_bytes(&parcels(&[0x0001, 0x0001]), &[]);
    hart.pc = ENTRY + 1;
    assert_eq!(
        hart.step(),
        Err(Trap::MisalignedAccess {
            pc: ENTRY + 1,
            addr: ENTRY + 1,
            width: 2,
        })
    );
    let mut reference = RefHart::new(ENTRY + 1);
    reference.write_bytes(ENTRY, &parcels(&[0x0001, 0x0001]));
    assert_eq!(reference.step(), Err(RefTrap::Misaligned));
}

#[test]
fn jalr_computes_its_target_from_rs1_not_from_pc() {
    let hart = step_one(&[i_type(0, 2, 0b000, 0, OP_JALR)], &[(2, 0x8000_1000)]);
    assert_eq!(hart.pc, 0x8000_1000);
}

// ---------------------------------------------------------------- branches

#[test]
fn branches_take_signed_comparisons() {
    // blt x2, x3, +8
    let blt = b_type(8, 3, 2, 0b100, OP_BRANCH);
    let taken = step_one(&[blt], &[(2, 0xffff_ffff), (3, 1)]);
    assert_eq!(taken.pc, ENTRY + 8, "-1 < 1 signed, so the branch is taken");

    // bltu x2, x3, +8 on the same values must not be taken.
    let bltu = b_type(8, 3, 2, 0b110, OP_BRANCH);
    let not_taken = step_one(&[bltu], &[(2, 0xffff_ffff), (3, 1)]);
    assert_eq!(not_taken.pc, ENTRY + 4);

    // A misaligned target must not trap when the branch is not taken.
    let bne = b_type(2, 0, 0, 0b001, OP_BRANCH);
    assert_eq!(step_one(&[bne], &[]).pc, ENTRY + 4);
    let mut reference = RefHart::new(ENTRY);
    reference.write_bytes(ENTRY, &bne.to_le_bytes());
    assert_eq!(reference.step(), Ok(()));
    assert_eq!(reference.pc, ENTRY + 4);
}

#[test]
fn branch_offsets_are_sign_extended() {
    let beq = b_type(-16, 0, 0, 0b000, OP_BRANCH); // beq x0, x0, -16
    let hart = step_one(&[beq], &[]);
    assert_eq!(hart.pc, ENTRY.wrapping_sub(16));
}

#[test]
fn bge_is_true_on_equal() {
    let bge = b_type(8, 3, 2, 0b101, OP_BRANCH);
    let hart = step_one(&[bge], &[(2, 7), (3, 7)]);
    assert_eq!(hart.pc, ENTRY + 8);
}

// ---------------------------------------------------------------- upper immediates

#[test]
fn lui_places_the_immediate_in_the_high_twenty_bits() {
    assert_eq!(
        reg_after(&[u_type(0xabcd_e000, 1, OP_LUI)], &[], 1),
        0xabcd_e000
    );
}

#[test]
fn auipc_adds_the_immediate_to_the_address_of_the_instruction() {
    assert_eq!(
        reg_after(&[u_type(0x0000_1000, 1, OP_AUIPC)], &[], 1),
        ENTRY.wrapping_add(0x1000)
    );
}

// ---------------------------------------------------------------- memory

#[test]
fn loads_sign_extend_or_zero_extend_by_width() {
    let mut hart = hart_with(&[], &[]);
    hart.mem.write_slice(DATA, &[0x80, 0x90, 0xa0, 0xb0]);

    for (funct3, expected) in [(0b000u32, 0xffff_ff80u32), (0b100, 0x0000_0080)] {
        let mut h = hart.clone();
        h.mem
            .write_slice(ENTRY, &i_type(0, 2, funct3, 1, OP_LOAD).to_le_bytes());
        h.set_reg(2, DATA);
        h.step().unwrap();
        assert_eq!(h.reg(1), expected, "funct3 {funct3:#05b}");
    }

    for (funct3, expected) in [(0b001u32, 0xffff_9080u32), (0b101, 0x0000_9080)] {
        let mut h = hart.clone();
        h.mem
            .write_slice(ENTRY, &i_type(0, 2, funct3, 1, OP_LOAD).to_le_bytes());
        h.set_reg(2, DATA);
        h.step().unwrap();
        assert_eq!(h.reg(1), expected, "funct3 {funct3:#05b}");
    }
}

#[test]
fn stores_write_only_their_width() {
    let program = [s_type(0, 3, 2, 0b000, OP_STORE)]; // sb x3, 0(x2)
    let mut hart = hart_with(&program, &[(2, DATA), (3, 0xdead_beef)]);
    hart.mem.write_slice(DATA, &[0x11, 0x22, 0x33, 0x44]);
    hart.step().unwrap();
    assert_eq!(hart.mem.read(DATA, 4, 0).unwrap(), 0x4433_22ef);
}

#[test]
fn a_misaligned_word_load_traps() {
    let program = [i_type(1, 2, 0b010, 1, OP_LOAD)]; // lw x1, 1(x2)
    let mut hart = hart_with(&program, &[(2, DATA)]);
    let err = hart.step().unwrap_err();
    assert!(matches!(err, Trap::MisalignedAccess { .. }), "got {err:?}");
}

#[test]
fn a_load_from_unmapped_memory_faults() {
    let program = [i_type(0, 2, 0b010, 1, OP_LOAD)];
    let mut hart = hart_with(&program, &[(2, 0x4000_0000)]);
    let err = hart.step().unwrap_err();
    assert!(matches!(err, Trap::AccessFault { .. }), "got {err:?}");
}

// ---------------------------------------------------------------- M extension

/// The specification fixes these; they do not trap and they do not follow the
/// host's rules for division.
#[test]
fn division_by_zero_is_defined() {
    let div = r_type(1, 3, 2, 0b100, 1, OP_REG);
    let divu = r_type(1, 3, 2, 0b101, 1, OP_REG);
    let rem = r_type(1, 3, 2, 0b110, 1, OP_REG);
    let remu = r_type(1, 3, 2, 0b111, 1, OP_REG);

    assert_eq!(
        reg_after(&[div], &[(2, 17), (3, 0)], 1),
        0xffff_ffff,
        "div by zero is -1"
    );
    assert_eq!(reg_after(&[divu], &[(2, 17), (3, 0)], 1), 0xffff_ffff);
    assert_eq!(
        reg_after(&[rem], &[(2, 17), (3, 0)], 1),
        17,
        "rem by zero is the dividend"
    );
    assert_eq!(reg_after(&[remu], &[(2, 17), (3, 0)], 1), 17);
}

#[test]
fn signed_division_overflow_is_defined() {
    let div = r_type(1, 3, 2, 0b100, 1, OP_REG);
    let rem = r_type(1, 3, 2, 0b110, 1, OP_REG);
    let min = 0x8000_0000u32;
    assert_eq!(reg_after(&[div], &[(2, min), (3, 0xffff_ffff)], 1), min);
    assert_eq!(reg_after(&[rem], &[(2, min), (3, 0xffff_ffff)], 1), 0);
}

#[test]
fn remainder_takes_the_sign_of_the_dividend() {
    let rem = r_type(1, 3, 2, 0b110, 1, OP_REG);
    // -7 % 2 == -1
    assert_eq!(
        reg_after(&[rem], &[(2, (-7i32) as u32), (3, 2)], 1),
        (-1i32) as u32
    );
    // 7 % -2 == 1
    assert_eq!(reg_after(&[rem], &[(2, 7), (3, (-2i32) as u32)], 1), 1);
}

#[test]
fn the_three_high_multiplies_differ() {
    let mulh = r_type(1, 3, 2, 0b001, 1, OP_REG);
    let mulhsu = r_type(1, 3, 2, 0b010, 1, OP_REG);
    let mulhu = r_type(1, 3, 2, 0b011, 1, OP_REG);
    let a = 0xffff_ffffu32; // -1 signed
    let b = 0x0000_0002u32;

    assert_eq!(
        reg_after(&[mulh], &[(2, a), (3, b)], 1),
        0xffff_ffff,
        "-1 * 2 high word"
    );
    assert_eq!(reg_after(&[mulhsu], &[(2, a), (3, b)], 1), 0xffff_ffff);
    assert_eq!(
        reg_after(&[mulhu], &[(2, a), (3, b)], 1),
        1,
        "0xffffffff * 2 unsigned"
    );
}

#[test]
fn mul_returns_the_low_word_and_wraps() {
    let mul = r_type(1, 3, 2, 0b000, 1, OP_REG);
    assert_eq!(
        reg_after(&[mul], &[(2, 0xffff_ffff), (3, 0xffff_ffff)], 1),
        1
    );
}

// ---------------------------------------------------------------- system

#[test]
fn ecall_and_ebreak_stop_the_hart() {
    let ecall = i_type(0, 0, 0b000, 0, OP_SYSTEM);
    let ebreak = i_type(1, 0, 0b000, 0, OP_SYSTEM);
    let mut hart = hart_with(&[ecall], &[]);
    assert!(matches!(hart.step(), Err(Trap::EnvironmentCall { .. })));
    let mut hart = hart_with(&[ebreak], &[]);
    assert!(matches!(hart.step(), Err(Trap::Breakpoint { .. })));
}

#[test]
fn malformed_system_words_are_illegal() {
    // ECALL with nonzero rd; EBREAK with nonzero rs1.
    for word in [0x0000_00f3u32, 0x0010_8073] {
        let mut hart = hart_with(&[word], &[]);
        assert_eq!(
            hart.step(),
            Err(Trap::IllegalInstruction { pc: ENTRY, word })
        );
        assert_eq!(hart.pc, ENTRY);

        let mut reference = RefHart::new(ENTRY);
        reference.write_bytes(ENTRY, &word.to_le_bytes());
        assert_eq!(reference.step(), Err(RefTrap::Illegal));
        assert_eq!(reference.pc, ENTRY);
    }
}

#[test]
fn an_unknown_encoding_is_an_illegal_instruction() {
    let mut hart = hart_with(&[0xffff_ffff], &[]);
    let err = hart.step().unwrap_err();
    assert!(
        matches!(err, Trap::IllegalInstruction { .. }),
        "got {err:?}"
    );
}

#[test]
fn fence_is_a_no_op_that_advances_pc() {
    let fence = i_type(0, 0, 0b000, 0, OP_FENCE);
    let hart = step_one(&[fence], &[]);
    assert_eq!(hart.pc, ENTRY + 4);
}

// ---------------------------------------------------------------- sanity

#[test]
fn a_straight_line_advances_pc_by_four_each_time() {
    let program = [
        i_type(1, 0, 0b000, 1, OP_IMM),
        i_type(2, 0, 0b000, 2, OP_IMM),
        i_type(3, 0, 0b000, 3, OP_IMM),
    ];
    let mut hart: Hart = hart_with(&program, &[]);
    for _ in 0..3 {
        hart.step().unwrap();
    }
    assert_eq!(hart.pc, ENTRY + 12);
    assert_eq!((hart.reg(1), hart.reg(2), hart.reg(3)), (1, 2, 3));
}

// ---------------------------------------------------------------- refusal

/// On RV32 a shift amount is five bits, and the bit above it (bit 25 of the
/// word, the low bit of `funct7`) is reserved: `slli`, `srli` and `srai` with it
/// set are not RV32I instructions. An RV64 decoder accepts them as shifts by 32
/// to 63, which is the mistake this pins. Nothing that runs valid programs can
/// see it, which is why it survived every gate until this test existed.
#[test]
fn rv32_shifts_with_shamt_bit_five_set_are_illegal() {
    for word in [0x0201_1093u32, 0x0201_5093, 0x4201_5093] {
        let mut hart = hart_with(&[word], &[]);
        assert_eq!(
            hart.step(),
            Err(Trap::IllegalInstruction { pc: ENTRY, word }),
            "word {word:#010x}"
        );
        let mut reference = RefHart::new(ENTRY);
        reference.write_bytes(ENTRY, &word.to_le_bytes());
        assert_eq!(reference.step(), Err(RefTrap::Illegal), "word {word:#010x}");
    }
}

// ---------------------------------------------------------------- compressed (C)
//
// Every encoding below that is an instruction was produced by LLVM's assembler
// (`.option rvc` with the explicit `c.` mnemonic), not by an encoder in this
// repository, so the decoder and these constants did not come from the same
// reading of the specification. The reserved encodings, which no assembler will
// produce, are derived from the RVC opcode map and say so.

#[test]
fn c_addi4spn_scales_its_immediate_by_four() {
    // c.addi4spn a0, sp, 1020: every immediate bit set, scattered over 12..5.
    assert_eq!(c1(0x1fe8, &[(SP, 0x1234)]).reg(A0), 0x1234 + 1020);
    // c.addi4spn a5, sp, 4: the smallest nonzero immediate, in bit 6.
    assert_eq!(c1(0x005c, &[(SP, 0x1234)]).reg(A5), 0x1234 + 4);
}

#[test]
fn c_lw_and_c_sw_scale_the_offset_and_name_x8_to_x15() {
    // c.sw a2, 124(a1) then c.lw a2, 124(a1): the largest offset, bit 6 from
    // instruction bit 5.
    let (hart, _) = pair(&parcels(&[0xddf0]), &[(A1, DATA), (A2, 0xdead_beef)]);
    assert_eq!(hart.mem.read(DATA + 124, 4, 0), Ok(0xdead_beef));
    let mut hart = hart_with_bytes(
        &parcels(&[0xddf0, 0x5df0]),
        &[(A1, DATA), (A2, 0xfeed_f00d)],
    );
    hart.step().unwrap();
    hart.set_reg(A2, 0);
    hart.step().unwrap();
    assert_eq!(
        hart.reg(A2),
        0xfeed_f00d,
        "the word stored is the word loaded"
    );
    // c.lw s0, 64(s1): rd' = 0 and rs1' = 1 are x8 and x9.
    let (hart, _) = pair(&parcels(&[0x40a0]), &[(S1, DATA), (S0, 7)]);
    assert_eq!(hart.reg(S0), 0);
    assert_eq!(hart.pc, ENTRY + 2);
}

#[test]
fn c_nop_advances_pc_by_two_and_nothing_else() {
    let (hart, _) = pair(&parcels(&[0x0001]), &[(A0, 7)]);
    assert_eq!(hart.pc, ENTRY + 2);
    assert_eq!(hart.reg(A0), 7);
}

#[test]
fn c_addi_and_c_li_sign_extend_six_bits() {
    assert_eq!(
        c1(0x1501, &[(A0, 0)]).reg(A0),
        (-32i32) as u32,
        "c.addi a0, -32"
    );
    assert_eq!(c1(0x057d, &[(A0, 1)]).reg(A0), 32, "c.addi a0, 31");
    assert_eq!(
        c1(0x5781, &[(A5, 9)]).reg(A5),
        (-32i32) as u32,
        "c.li a5, -32"
    );
    assert_eq!(c1(0x47fd, &[(A5, 9)]).reg(A5), 31, "c.li a5, 31");
}

#[test]
fn c_addi16sp_scales_by_sixteen_and_is_signed() {
    assert_eq!(
        c1(0x7101, &[(SP, 0x1234)]).reg(SP),
        0x1234 - 512,
        "c.addi16sp sp, -512"
    );
    assert_eq!(
        c1(0x617d, &[(SP, 0x1234)]).reg(SP),
        0x1234 + 496,
        "c.addi16sp sp, 496"
    );
}

#[test]
fn c_lui_sign_extends_from_bit_seventeen() {
    assert_eq!(c1(0x7405, &[]).reg(S0), 0xfffe_1000, "c.lui s0, 0xfffe1");
    assert_eq!(c1(0x6505, &[]).reg(A0), 0x0000_1000, "c.lui a0, 1");
    assert_eq!(c1(0x657d, &[]).reg(A0), 0x0001_f000, "c.lui a0, 31");
}

#[test]
fn c_srai_is_arithmetic_and_c_srli_is_logical() {
    let s = &[(S0, 0xfffe_1000)];
    assert_eq!(c1(0x8031, s).reg(S0), 0x000f_ffe1, "c.srli s0, 12");
    assert_eq!(c1(0x8431, s).reg(S0), 0xffff_ffe1, "c.srai s0, 12");
    assert_eq!(c1(0x807d, s).reg(S0), 1, "c.srli s0, 31");
    assert_eq!(c1(0x847d, s).reg(S0), 0xffff_ffff, "c.srai s0, 31");
}

#[test]
fn c_andi_sign_extends_its_immediate() {
    let s = &[(S0, 0xffff_ffff)];
    assert_eq!(c1(0x983d, s).reg(S0), 0xffff_ffef, "c.andi s0, -17");
    assert_eq!(c1(0x887d, s).reg(S0), 0x0000_001f, "c.andi s0, 31");
}

#[test]
fn c_sub_xor_or_and() {
    let s = &[(S1, 20), (A0, 6)];
    assert_eq!(c1(0x8c89, s).reg(S1), 14, "c.sub s1, a0");
    assert_eq!(c1(0x8ca9, s).reg(S1), 18, "c.xor s1, a0");
    assert_eq!(c1(0x8cc9, s).reg(S1), 22, "c.or s1, a0");
    assert_eq!(c1(0x8ce9, s).reg(S1), 4, "c.and s1, a0");
}

// The ends of a jump's range have every offset bit equal, so they cannot tell
// two offset bits apart; the one-bit offsets below can. The C formats scatter
// their offsets more than any other, bits 6 and 7 of C.J crossing over.

#[test]
fn c_j_reaches_both_ends_of_its_range_and_links_nothing() {
    for (half, target) in [
        (0xb001u16, ENTRY.wrapping_sub(2048)), // c.j -2048
        (0xaffd, ENTRY + 2046),                // c.j 2046
        (0xbffd, ENTRY - 2),                   // c.j -2
        (0xa081, ENTRY + 64),                  // c.j 64
        (0xa041, ENTRY + 128),                 // c.j 128
    ] {
        let hart = c1(half, &[(RA, 0x1111)]);
        assert_eq!(hart.pc, target, "{half:#06x}");
        assert_eq!(hart.reg(RA), 0x1111, "c.j writes no register");
    }
}

#[test]
fn c_jal_links_pc_plus_two() {
    let hart = c1(0x3001, &[]); // c.jal -2048
    assert_eq!(hart.pc, ENTRY.wrapping_sub(2048));
    assert_eq!(
        hart.reg(RA),
        ENTRY + 2,
        "the next instruction is two bytes on"
    );
    assert_eq!(c1(0x2ffd, &[]).pc, ENTRY + 2046); // c.jal 2046
    assert_eq!(c1(0x37c1, &[]).pc, ENTRY - 64); // c.jal -64
}

#[test]
fn c_beqz_and_c_bnez_reach_both_ends_and_fall_through_by_two() {
    let back = ENTRY.wrapping_sub(256);
    assert_eq!(c1(0xd101, &[(A0, 0)]).pc, back, "c.beqz a0, -256 taken");
    assert_eq!(c1(0xd101, &[(A0, 1)]).pc, ENTRY + 2, "c.beqz not taken");
    assert_eq!(c1(0xcd7d, &[(A0, 0)]).pc, ENTRY + 254, "c.beqz a0, 254");
    assert_eq!(c1(0xf101, &[(A0, 1)]).pc, back, "c.bnez a0, -256 taken");
    assert_eq!(c1(0xf101, &[(A0, 0)]).pc, ENTRY + 2, "c.bnez not taken");
    assert_eq!(c1(0xed7d, &[(A0, 5)]).pc, ENTRY + 254, "c.bnez a0, 254");
    assert_eq!(c1(0xc121, &[(A0, 0)]).pc, ENTRY + 64, "c.beqz a0, 64");
    assert_eq!(c1(0xc141, &[(A0, 0)]).pc, ENTRY + 128, "c.beqz a0, 128");
    assert_eq!(c1(0xf161, &[(A0, 1)]).pc, ENTRY - 64, "c.bnez a0, -64");
}

#[test]
fn c_slli_shifts_by_up_to_thirty_one() {
    assert_eq!(c1(0x057e, &[(A0, 1)]).reg(A0), 0x8000_0000, "c.slli a0, 31");
    assert_eq!(
        c1(0x0506, &[(A0, 0x4000_0001)]).reg(A0),
        0x8000_0002,
        "c.slli a0, 1"
    );
}

#[test]
fn c_lwsp_and_c_swsp_scale_the_offset_from_sp() {
    // c.swsp a0, 252(sp) then c.lwsp a0, 252(sp): the largest offsets.
    let (hart, _) = pair(&parcels(&[0xdfaa]), &[(SP, DATA), (A0, 0xcafe_f00d)]);
    assert_eq!(hart.mem.read(DATA + 252, 4, 0), Ok(0xcafe_f00d));
    let mut hart = hart_with_bytes(
        &parcels(&[0xdfaa, 0x557e]),
        &[(SP, DATA), (A0, 0x1234_5678)],
    );
    hart.step().unwrap();
    hart.set_reg(A0, 0);
    hart.step().unwrap();
    assert_eq!(hart.reg(A0), 0x1234_5678);
    // c.swsp a0, 4(sp) and c.lwsp a0, 4(sp).
    let (hart, _) = pair(&parcels(&[0xc22a]), &[(SP, DATA), (A0, 0xabcd)]);
    assert_eq!(hart.mem.read(DATA + 4, 4, 0), Ok(0xabcd));
    let (hart, _) = pair(&parcels(&[0x4512]), &[(SP, DATA), (A0, 3)]);
    assert_eq!(hart.reg(A0), 0);
}

#[test]
fn c_jr_and_c_jalr() {
    // c.jr ra: jumps, links nothing.
    let hart = c1(0x8082, &[(RA, ENTRY + 0x100)]);
    assert_eq!((hart.pc, hart.reg(RA)), (ENTRY + 0x100, ENTRY + 0x100));
    // c.jalr t0: links pc + 2 in ra, and clears bit 0 of the target.
    let hart = c1(0x9282, &[(T0, ENTRY + 0x41)]);
    assert_eq!(hart.pc, ENTRY + 0x40);
    assert_eq!(hart.reg(RA), ENTRY + 2);
    // c.jalr ra: the target is read before ra is overwritten with the link.
    let hart = c1(0x9082, &[(RA, ENTRY + 0x80)]);
    assert_eq!(hart.pc, ENTRY + 0x80);
    assert_eq!(hart.reg(RA), ENTRY + 2);
    // c.jr t0.
    assert_eq!(c1(0x8282, &[(T0, ENTRY + 0x20)]).pc, ENTRY + 0x20);
}

#[test]
fn c_mv_and_c_add() {
    assert_eq!(
        c1(0x82aa, &[(A0, 0x123), (T0, 9)]).reg(T0),
        0x123,
        "c.mv t0, a0"
    );
    assert_eq!(
        c1(0x92aa, &[(A0, 0x123), (T0, 1)]).reg(T0),
        0x124,
        "c.add t0, a0"
    );
}

#[test]
fn c_ebreak_stops_the_hart() {
    let mut hart = hart_with_bytes(&parcels(&[0x9002]), &[]);
    assert_eq!(hart.step(), Err(Trap::Breakpoint { pc: ENTRY }));
    let mut reference = RefHart::new(ENTRY);
    reference.write_bytes(ENTRY, &parcels(&[0x9002, 0]));
    assert_eq!(reference.step(), Err(RefTrap::Ebreak));
}

/// Encodings the RVC opcode map reserves, or gives to extensions this hart does
/// not have. Each must stop the hart with the 16-bit parcel as the word.
#[test]
fn reserved_compressed_encodings_are_illegal() {
    for (half, why) in [
        (0x0000u16, "all zeros: defined illegal"),
        (0x0004, "c.addi4spn with a zero immediate"),
        (0x6501, "c.lui a0 with a zero immediate"),
        (0x6001, "c.lui x0 with a zero immediate"),
        (0x6101, "c.addi16sp with a zero immediate"),
        (0x8002, "c.jr x0"),
        (0x4002, "c.lwsp into x0"),
        (0x9001, "c.srli with shamt[5] set (RV32: custom space)"),
        (0x9401, "c.srai with shamt[5] set"),
        (0x1502, "c.slli with shamt[5] set"),
        (0x9c89, "c.subw: RV64 only"),
        (0x9ca9, "c.addw: RV64 only"),
        (0x9cc9, "quadrant 1, 100 1 11 .. 10: reserved"),
        (0x9ce9, "quadrant 1, 100 1 11 .. 11: Zcb, not implemented"),
        (0x2004, "c.fld: no D"),
        (0x6004, "c.flw: no F"),
        (0xa004, "c.fsd: no D"),
        (0xe004, "c.fsw: no F"),
        (0x8004, "quadrant 0, 100: reserved (Zcb)"),
        (0x2502, "c.fldsp: no D"),
        (0x6502, "c.flwsp: no F"),
        (0xa002, "c.fsdsp: no D"),
        (0xe002, "c.fswsp: no F"),
    ] {
        let mut hart = hart_with_bytes(&parcels(&[half, 0]), &[]);
        assert_eq!(
            hart.step(),
            Err(Trap::IllegalInstruction {
                pc: ENTRY,
                word: half as u32
            }),
            "{half:#06x}: {why}"
        );
        assert_eq!(hart.pc, ENTRY);
        let mut reference = RefHart::new(ENTRY);
        reference.write_bytes(ENTRY, &parcels(&[half, 0]));
        assert_eq!(
            reference.step(),
            Err(RefTrap::Illegal),
            "{half:#06x}: {why}"
        );
    }
}

/// HINTs: encodings the specification leaves as no-ops so that future
/// extensions can give them meaning. They must run and change nothing but `pc`.
#[test]
fn compressed_hints_are_no_ops() {
    let setup: Vec<(u8, u32)> = (1..32u8).map(|r| (r, 0x0101_0101 * r as u32)).collect();
    for (half, what) in [
        (0x0005u16, "c.nop with a nonzero immediate"),
        (0x0501, "c.addi a0, 0"),
        (0x4015, "c.li x0, 5"),
        (0x6005, "c.lui x0, 1"),
        (0x802a, "c.mv x0, a0"),
        (0x902a, "c.add x0, a0"),
        (0x0006, "c.slli x0, 1"),
        (0x0502, "c.slli a0, 0"),
        (0x8001, "c.srli s0, 0"),
        (0x8401, "c.srai s0, 0"),
    ] {
        let before = hart_with_bytes(&[], &setup).regs();
        let hart = c1(half, &setup);
        assert_eq!(hart.pc, ENTRY + 2, "{what}");
        assert_eq!(hart.regs(), before, "{what} changed a register");
    }
}

#[test]
fn a_32_bit_instruction_at_a_two_byte_boundary_runs() {
    // c.nop, then addi x1, x0, 5 starting two bytes into the word.
    let addi = i_type(5, 0, 0b000, 1, OP_IMM);
    let code = parcels(&[0x0001, addi as u16, (addi >> 16) as u16]);
    let mut hart = hart_with_bytes(&code, &[]);
    hart.step().unwrap();
    hart.step().unwrap();
    assert_eq!((hart.reg(1), hart.pc), (5, ENTRY + 6));
}

#[test]
fn a_32_bit_instruction_may_straddle_two_pages() {
    // addi x1, x0, 5 with its first half in the last two bytes of one page and
    // its second half in the first two bytes of the next. riscv-tests' rvc test
    // checks the same thing.
    let addi = i_type(5, 0, 0b000, 1, OP_IMM);
    let at = ENTRY + 4094;
    let mut hart = Hart::new(at);
    hart.mem.write_slice(ENTRY, &vec![0u8; 8192]);
    hart.mem.write_slice(at, &addi.to_le_bytes());
    hart.step().unwrap();
    assert_eq!((hart.reg(1), hart.pc), (5, at + 4));

    let mut reference = RefHart::new(at);
    reference.write_bytes(ENTRY, &vec![0u8; 8192]);
    reference.write_bytes(at, &addi.to_le_bytes());
    reference.step().unwrap();
    assert_eq!((reference.get(1), reference.pc), (5, at + 4));
}

#[test]
fn the_second_half_of_a_32_bit_instruction_can_fault() {
    // The first half is the last parcel of the only mapped page.
    let addi = i_type(5, 0, 0b000, 1, OP_IMM);
    let at = ENTRY + 4094;
    let mut hart = Hart::new(at);
    hart.mem.write_slice(ENTRY, &vec![0u8; 4096]);
    hart.mem.write_slice(at, &(addi as u16).to_le_bytes());
    assert_eq!(
        hart.step(),
        Err(Trap::AccessFault {
            pc: at,
            addr: at + 2
        })
    );
    let mut reference = RefHart::new(at);
    reference.write_bytes(ENTRY, &vec![0u8; 4096]);
    reference.write_bytes(at, &(addi as u16).to_le_bytes());
    assert_eq!(reference.step(), Err(RefTrap::Fault));
}
