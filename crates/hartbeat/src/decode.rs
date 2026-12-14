//! Instruction decoding: a 32-bit word to a typed instruction.
//!
//! This half of the emulator exists as a separate step on purpose. The reference
//! implementation in `hartbeat-ref` has no decode step at all -- it pulls fields
//! straight out of the word at the point of use -- so a mistake in the shape of
//! this enum cannot be mirrored there and cancel out in the lockstep comparison.

/// Register-register and register-immediate arithmetic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AluOp {
    Add,
    Sub,
    Sll,
    Slt,
    Sltu,
    Xor,
    Srl,
    Sra,
    Or,
    And,
}

/// The M extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MulOp {
    Mul,
    Mulh,
    Mulhsu,
    Mulhu,
    Div,
    Divu,
    Rem,
    Remu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchOp {
    Eq,
    Ne,
    Lt,
    Ge,
    Ltu,
    Geu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadOp {
    B,
    H,
    W,
    Bu,
    Hu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreOp {
    B,
    H,
    W,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instr {
    Lui {
        rd: u8,
        imm: u32,
    },
    Auipc {
        rd: u8,
        imm: u32,
    },
    Jal {
        rd: u8,
        imm: i32,
    },
    Jalr {
        rd: u8,
        rs1: u8,
        imm: i32,
    },
    Branch {
        op: BranchOp,
        rs1: u8,
        rs2: u8,
        imm: i32,
    },
    Load {
        op: LoadOp,
        rd: u8,
        rs1: u8,
        imm: i32,
    },
    Store {
        op: StoreOp,
        rs1: u8,
        rs2: u8,
        imm: i32,
    },
    /// Shifts arrive here with `imm` holding the shift amount.
    OpImm {
        op: AluOp,
        rd: u8,
        rs1: u8,
        imm: i32,
    },
    Op {
        op: AluOp,
        rd: u8,
        rs1: u8,
        rs2: u8,
    },
    Mul {
        op: MulOp,
        rd: u8,
        rs1: u8,
        rs2: u8,
    },
    Fence,
    Ecall,
    Ebreak,
}

/// Sign-extend the low `bits` bits of `value`.
#[inline]
fn sext(value: u32, bits: u32) -> i32 {
    let shift = 32 - bits;
    ((value << shift) as i32) >> shift
}

#[inline]
fn rd(word: u32) -> u8 {
    ((word >> 7) & 0x1f) as u8
}
#[inline]
fn rs1(word: u32) -> u8 {
    ((word >> 15) & 0x1f) as u8
}
#[inline]
fn rs2(word: u32) -> u8 {
    ((word >> 20) & 0x1f) as u8
}
#[inline]
fn funct3(word: u32) -> u32 {
    (word >> 12) & 0x7
}
#[inline]
fn funct7(word: u32) -> u32 {
    word >> 25
}

#[inline]
fn imm_i(word: u32) -> i32 {
    sext(word >> 20, 12)
}

#[inline]
fn imm_s(word: u32) -> i32 {
    sext(((word >> 25) << 5) | ((word >> 7) & 0x1f), 12)
}

/// `imm[12|10:5]` from 31..25 and `imm[4:1|11]` from 11..7, with bit 0 zero.
#[inline]
fn imm_b(word: u32) -> i32 {
    let bits = (((word >> 31) & 1) << 12)
        | (((word >> 7) & 1) << 11)
        | (((word >> 25) & 0x3f) << 5)
        | (((word >> 8) & 0xf) << 1);
    sext(bits, 13)
}

/// `imm[20|10:1|11|19:12]` from 31..12, with bit 0 zero.
#[inline]
fn imm_j(word: u32) -> i32 {
    let bits = (((word >> 31) & 1) << 20)
        | (((word >> 12) & 0xff) << 12)
        | (((word >> 20) & 1) << 11)
        | (((word >> 21) & 0x3ff) << 1);
    sext(bits, 21)
}

/// Decode one word. `None` means no RV32IM instruction has this encoding.
///
/// Anything not in RV32IM is rejected rather than approximated. That includes
/// the CSR instructions and `fence.i`, which belong to extensions this hart does
/// not implement: accepting them as no-ops would let a program that depends on
/// them appear to work.
pub fn decode(word: u32) -> Option<Instr> {
    let opcode = word & 0x7f;
    match opcode {
        0b0110111 => Some(Instr::Lui {
            rd: rd(word),
            imm: word & 0xffff_f000,
        }),
        0b0010111 => Some(Instr::Auipc {
            rd: rd(word),
            imm: word & 0xffff_f000,
        }),
        0b1101111 => Some(Instr::Jal {
            rd: rd(word),
            imm: imm_j(word),
        }),
        0b1100111 if funct3(word) == 0 => Some(Instr::Jalr {
            rd: rd(word),
            rs1: rs1(word),
            imm: imm_i(word),
        }),
        0b1100011 => {
            let op = match funct3(word) {
                0b000 => BranchOp::Eq,
                0b001 => BranchOp::Ne,
                0b100 => BranchOp::Lt,
                0b101 => BranchOp::Ge,
                0b110 => BranchOp::Ltu,
                0b111 => BranchOp::Geu,
                _ => return None,
            };
            Some(Instr::Branch {
                op,
                rs1: rs1(word),
                rs2: rs2(word),
                imm: imm_b(word),
            })
        }
        0b0000011 => {
            let op = match funct3(word) {
                0b000 => LoadOp::B,
                0b001 => LoadOp::H,
                0b010 => LoadOp::W,
                0b100 => LoadOp::Bu,
                0b101 => LoadOp::Hu,
                _ => return None,
            };
            Some(Instr::Load {
                op,
                rd: rd(word),
                rs1: rs1(word),
                imm: imm_i(word),
            })
        }
        0b0100011 => {
            let op = match funct3(word) {
                0b000 => StoreOp::B,
                0b001 => StoreOp::H,
                0b010 => StoreOp::W,
                _ => return None,
            };
            Some(Instr::Store {
                op,
                rs1: rs1(word),
                rs2: rs2(word),
                imm: imm_s(word),
            })
        }
        0b0010011 => {
            let (op, imm) = match funct3(word) {
                0b000 => (AluOp::Add, imm_i(word)),
                0b010 => (AluOp::Slt, imm_i(word)),
                0b011 => (AluOp::Sltu, imm_i(word)),
                0b100 => (AluOp::Xor, imm_i(word)),
                0b110 => (AluOp::Or, imm_i(word)),
                0b111 => (AluOp::And, imm_i(word)),
                // The shift amount is five bits on RV32; the seven bits above it
                // select the variant and nothing else is legal.
                0b001 if funct7(word) == 0b0000000 => (AluOp::Sll, (rs2(word) as i32)),
                0b101 if funct7(word) == 0b0000000 => (AluOp::Srl, (rs2(word) as i32)),
                0b101 if funct7(word) == 0b0100000 => (AluOp::Sra, (rs2(word) as i32)),
                _ => return None,
            };
            Some(Instr::OpImm {
                op,
                rd: rd(word),
                rs1: rs1(word),
                imm,
            })
        }
        0b0110011 => match funct7(word) {
            0b0000000 => {
                let op = match funct3(word) {
                    0b000 => AluOp::Add,
                    0b001 => AluOp::Sll,
                    0b010 => AluOp::Slt,
                    0b011 => AluOp::Sltu,
                    0b100 => AluOp::Xor,
                    0b101 => AluOp::Srl,
                    0b110 => AluOp::Or,
                    _ => AluOp::And, // funct3 is masked to three bits.
                };
                Some(Instr::Op {
                    op,
                    rd: rd(word),
                    rs1: rs1(word),
                    rs2: rs2(word),
                })
            }
            0b0100000 => {
                let op = match funct3(word) {
                    0b000 => AluOp::Sub,
                    0b101 => AluOp::Sra,
                    _ => return None,
                };
                Some(Instr::Op {
                    op,
                    rd: rd(word),
                    rs1: rs1(word),
                    rs2: rs2(word),
                })
            }
            0b0000001 => {
                let op = match funct3(word) {
                    0b000 => MulOp::Mul,
                    0b001 => MulOp::Mulh,
                    0b010 => MulOp::Mulhsu,
                    0b011 => MulOp::Mulhu,
                    0b100 => MulOp::Div,
                    0b101 => MulOp::Divu,
                    0b110 => MulOp::Rem,
                    _ => MulOp::Remu, // funct3 is masked to three bits.
                };
                Some(Instr::Mul {
                    op,
                    rd: rd(word),
                    rs1: rs1(word),
                    rs2: rs2(word),
                })
            }
            _ => None,
        },
        0b0001111 if funct3(word) == 0b000 => Some(Instr::Fence),
        0b1110011 => match word {
            0x0000_0073 => Some(Instr::Ecall),
            0x0010_0073 => Some(Instr::Ebreak),
            _ => None,
        },
        _ => None,
    }
}

// ---------------------------------------------------------------- compressed (C)
//
// A 16-bit parcel whose low two bits are not `11` is a compressed instruction.
// Each one is defined as an expansion to a 32-bit instruction, and that is how
// it is decoded here: to the same `Instr` the expansion would decode to, so the
// executor has no compressed cases of its own. The reference interpreter does
// the opposite -- it executes compressed parcels directly, with its immediates
// gathered bit by bit from tables -- so a mistake in an expansion here has
// nothing to correspond to there.

/// `rd'`, `rs1'` and `rs2'`: three-bit fields naming x8 to x15.
#[inline]
fn creg(half: u32, at: u32) -> u8 {
    (8 + ((half >> at) & 0x7)) as u8
}

/// `rd`/`rs1` in bits 11..7 and `rs2` in bits 6..2: full register fields.
#[inline]
fn c_rd(half: u32) -> u8 {
    ((half >> 7) & 0x1f) as u8
}
#[inline]
fn c_rs2(half: u32) -> u8 {
    ((half >> 2) & 0x1f) as u8
}

/// CI-format six-bit immediate: `imm[5]` from bit 12, `imm[4:0]` from 6..2.
#[inline]
fn c_imm6(half: u32) -> u32 {
    ((half >> 7) & 0x20) | ((half >> 2) & 0x1f)
}

/// `c.addi4spn`: `nzuimm[5:4|9:6|2|3]` from 12..5.
#[inline]
fn c_addi4spn_imm(half: u32) -> u32 {
    ((half >> 7) & 0x30) | ((half >> 1) & 0x3c0) | ((half >> 4) & 0x4) | ((half >> 2) & 0x8)
}

/// `c.lw`/`c.sw`: `offset[5:3]` from 12..10, `offset[2|6]` from 6..5.
#[inline]
fn c_lw_offset(half: u32) -> i32 {
    (((half >> 7) & 0x38) | ((half >> 4) & 0x4) | ((half << 1) & 0x40)) as i32
}

/// `c.addi16sp`: `nzimm[9]` from 12, `nzimm[4|6|8:7|5]` from 6..2.
#[inline]
fn c_addi16sp_imm(half: u32) -> u32 {
    ((half >> 3) & 0x200)
        | ((half >> 2) & 0x10)
        | ((half << 1) & 0x40)
        | ((half << 4) & 0x180)
        | ((half << 3) & 0x20)
}

/// `c.j`/`c.jal`: `offset[11|4|9:8|10|6|7|3:1|5]` from 12..2.
#[inline]
fn c_j_offset(half: u32) -> i32 {
    let bits = ((half >> 1) & 0x800)
        | ((half >> 7) & 0x10)
        | ((half >> 1) & 0x300)
        | ((half << 2) & 0x400)
        | ((half >> 1) & 0x40)
        | ((half << 1) & 0x80)
        | ((half >> 2) & 0xe)
        | ((half << 3) & 0x20);
    sext(bits, 12)
}

/// `c.beqz`/`c.bnez`: `offset[8|4:3]` from 12..10, `offset[7:6|2:1|5]` from 6..2.
#[inline]
fn c_b_offset(half: u32) -> i32 {
    let bits = ((half >> 4) & 0x100)
        | ((half >> 7) & 0x18)
        | ((half << 1) & 0xc0)
        | ((half >> 2) & 0x6)
        | ((half << 3) & 0x20);
    sext(bits, 9)
}

/// `c.lwsp`: `offset[5]` from 12, `offset[4:2|7:6]` from 6..2.
#[inline]
fn c_lwsp_offset(half: u32) -> i32 {
    (((half >> 7) & 0x20) | ((half >> 2) & 0x1c) | ((half << 4) & 0xc0)) as i32
}

/// `c.swsp`: `offset[5:2|7:6]` from 12..7.
#[inline]
fn c_swsp_offset(half: u32) -> i32 {
    (((half >> 7) & 0x3c) | ((half >> 1) & 0xc0)) as i32
}

/// Decode one compressed parcel to the instruction it expands to. `None` means
/// the encoding is reserved, belongs to an extension this hart does not have
/// (F, D, the RV64-only forms, Zcb), or is the all-zero parcel, which the
/// specification defines as illegal.
///
/// HINT encodings -- `c.li x0, imm`, `c.addi rd, 0`, a shift by zero and the
/// like -- are not refused: the specification makes them no-ops, and their
/// expansions are exactly that.
pub fn decode_compressed(half: u16) -> Option<Instr> {
    let h = half as u32;
    let funct3 = h >> 13;
    let bit12 = (h >> 12) & 1;
    match (h & 0b11, funct3) {
        // Quadrant 0.
        (0b00, 0b000) => {
            let imm = c_addi4spn_imm(h);
            if imm == 0 {
                return None; // includes the all-zero parcel
            }
            Some(Instr::OpImm {
                op: AluOp::Add,
                rd: creg(h, 2),
                rs1: 2,
                imm: imm as i32,
            })
        }
        (0b00, 0b010) => Some(Instr::Load {
            op: LoadOp::W,
            rd: creg(h, 2),
            rs1: creg(h, 7),
            imm: c_lw_offset(h),
        }),
        (0b00, 0b110) => Some(Instr::Store {
            op: StoreOp::W,
            rs1: creg(h, 7),
            rs2: creg(h, 2),
            imm: c_lw_offset(h),
        }),

        // Quadrant 1.
        (0b01, 0b000) => Some(Instr::OpImm {
            op: AluOp::Add,
            rd: c_rd(h),
            rs1: c_rd(h),
            imm: sext(c_imm6(h), 6),
        }),
        (0b01, 0b001) => Some(Instr::Jal {
            rd: 1,
            imm: c_j_offset(h),
        }),
        (0b01, 0b010) => Some(Instr::OpImm {
            op: AluOp::Add,
            rd: c_rd(h),
            rs1: 0,
            imm: sext(c_imm6(h), 6),
        }),
        (0b01, 0b011) if c_rd(h) == 2 => {
            let imm = c_addi16sp_imm(h);
            if imm == 0 {
                return None;
            }
            Some(Instr::OpImm {
                op: AluOp::Add,
                rd: 2,
                rs1: 2,
                imm: sext(imm, 10),
            })
        }
        (0b01, 0b011) => {
            let imm6 = c_imm6(h);
            if imm6 == 0 {
                return None;
            }
            Some(Instr::Lui {
                rd: c_rd(h),
                imm: (sext(imm6, 6) as u32) << 12,
            })
        }
        (0b01, 0b100) => {
            let rd = creg(h, 7);
            match (h >> 10) & 0b11 {
                // On RV32 a shift amount with bit 5 set is reserved for custom
                // extensions; this hart has none.
                0b00 if bit12 == 0 => Some(Instr::OpImm {
                    op: AluOp::Srl,
                    rd,
                    rs1: rd,
                    imm: c_imm6(h) as i32,
                }),
                0b01 if bit12 == 0 => Some(Instr::OpImm {
                    op: AluOp::Sra,
                    rd,
                    rs1: rd,
                    imm: c_imm6(h) as i32,
                }),
                0b10 => Some(Instr::OpImm {
                    op: AluOp::And,
                    rd,
                    rs1: rd,
                    imm: sext(c_imm6(h), 6),
                }),
                // bit 12 set: c.subw and c.addw (RV64 only), then reserved.
                0b11 if bit12 == 0 => {
                    let op = match (h >> 5) & 0b11 {
                        0b00 => AluOp::Sub,
                        0b01 => AluOp::Xor,
                        0b10 => AluOp::Or,
                        _ => AluOp::And,
                    };
                    Some(Instr::Op {
                        op,
                        rd,
                        rs1: rd,
                        rs2: creg(h, 2),
                    })
                }
                _ => None,
            }
        }
        (0b01, 0b101) => Some(Instr::Jal {
            rd: 0,
            imm: c_j_offset(h),
        }),
        (0b01, 0b110) => Some(Instr::Branch {
            op: BranchOp::Eq,
            rs1: creg(h, 7),
            rs2: 0,
            imm: c_b_offset(h),
        }),
        (0b01, 0b111) => Some(Instr::Branch {
            op: BranchOp::Ne,
            rs1: creg(h, 7),
            rs2: 0,
            imm: c_b_offset(h),
        }),

        // Quadrant 2.
        (0b10, 0b000) if bit12 == 0 => Some(Instr::OpImm {
            op: AluOp::Sll,
            rd: c_rd(h),
            rs1: c_rd(h),
            imm: c_imm6(h) as i32,
        }),
        (0b10, 0b010) if c_rd(h) != 0 => Some(Instr::Load {
            op: LoadOp::W,
            rd: c_rd(h),
            rs1: 2,
            imm: c_lwsp_offset(h),
        }),
        (0b10, 0b100) => match (bit12, c_rd(h), c_rs2(h)) {
            (0, 0, 0) => None, // c.jr x0
            (0, rs1, 0) => Some(Instr::Jalr { rd: 0, rs1, imm: 0 }),
            (0, rd, rs2) => Some(Instr::Op {
                op: AluOp::Add,
                rd,
                rs1: 0,
                rs2,
            }),
            (_, 0, 0) => Some(Instr::Ebreak),
            (_, rs1, 0) => Some(Instr::Jalr { rd: 1, rs1, imm: 0 }),
            (_, rd, rs2) => Some(Instr::Op {
                op: AluOp::Add,
                rd,
                rs1: rd,
                rs2,
            }),
        },
        (0b10, 0b110) => Some(Instr::Store {
            op: StoreOp::W,
            rs1: 2,
            rs2: c_rs2(h),
            imm: c_swsp_offset(h),
        }),

        _ => None,
    }
}
