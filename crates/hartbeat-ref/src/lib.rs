//! A second RV32IMC interpreter, written differently on purpose.
//!
//! This crate exists to disagree with `hartbeat`. Two implementations only catch
//! anything if their mistakes are uncorrelated, so the differences here are
//! deliberate rather than stylistic:
//!
//! * **No decode step.** `hartbeat` turns a word into a typed `Instr` and then
//!   executes it. This one pulls fields out of the word at the point of use and
//!   matches on `(opcode, funct3, funct7)` in one flat table. A mistake in the
//!   shape of the other crate's enum has nothing to correspond to here.
//! * **Immediates derived differently.** `hartbeat` masks the bits out and then
//!   sign-extends with a shift pair. This one lets an arithmetic shift of the
//!   whole word do the sign extension, and assembles the scattered branch and
//!   jump immediates in a different order.
//! * **Its own memory.** A byte map rather than a page table. Sharing the memory
//!   implementation would have made every memory bug invisible to the
//!   comparison.
//! * **Compressed instructions executed, not expanded.** `hartbeat` turns each
//!   16-bit parcel into the 32-bit instruction it stands for. This one executes
//!   the parcel directly, and gathers its scattered immediates bit by bit from
//!   tables copied out of the specification's format diagrams, where the other
//!   crate masks and shifts. A wrong expansion there and a wrong table entry here
//!   would have to be the same mistake to cancel out.
//!
//! What it is *not* is independent of the author. Both were written by the same
//! person from the same specification, so a misreading of the specification will
//! appear in both and the comparison will be silent about it. That is the gap
//! `tests/programs.rs` in the other crate is aimed at, where the instructions
//! were chosen and encoded by a compiler instead.

use std::collections::HashMap;

/// Why the reference hart stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefTrap {
    Illegal,
    Misaligned,
    Fault,
    Ecall,
    Ebreak,
}

/// The reference hart.
#[derive(Clone)]
pub struct RefHart {
    pub x: [u32; 32],
    pub pc: u32,
    mem: HashMap<u32, u8>,
}

impl RefHart {
    pub fn new(pc: u32) -> Self {
        Self {
            x: [0; 32],
            pc,
            mem: HashMap::new(),
        }
    }

    pub fn write_bytes(&mut self, addr: u32, data: &[u8]) {
        for (i, b) in data.iter().enumerate() {
            self.mem.insert(addr.wrapping_add(i as u32), *b);
        }
    }

    /// Read a byte without trapping. For comparing memory after a run.
    pub fn peek(&self, addr: u32) -> Option<u8> {
        self.mem.get(&addr).copied()
    }

    pub fn get(&self, i: u8) -> u32 {
        if i == 0 {
            0
        } else {
            self.x[i as usize]
        }
    }

    pub fn set(&mut self, i: u8, v: u32) {
        if i != 0 {
            self.x[i as usize] = v;
        }
    }

    /// Registers with `x0` forced to zero, for comparison.
    pub fn regs(&self) -> [u32; 32] {
        let mut out = self.x;
        out[0] = 0;
        out
    }

    fn load(&self, addr: u32, width: u32) -> Result<u32, RefTrap> {
        if addr % width != 0 {
            return Err(RefTrap::Misaligned);
        }
        let mut acc = 0u32;
        let mut i = 0;
        while i < width {
            let byte = *self.mem.get(&addr.wrapping_add(i)).ok_or(RefTrap::Fault)?;
            acc += (byte as u32) << (i * 8);
            i += 1;
        }
        Ok(acc)
    }

    fn store(&mut self, addr: u32, value: u32, width: u32) -> Result<(), RefTrap> {
        if addr % width != 0 {
            return Err(RefTrap::Misaligned);
        }
        // Check every byte is mapped before writing any of them, so a partial
        // store cannot happen. The other implementation gets this from its page
        // table; here it has to be explicit.
        let mut i = 0;
        while i < width {
            if !self.mem.contains_key(&addr.wrapping_add(i)) {
                return Err(RefTrap::Fault);
            }
            i += 1;
        }
        let mut i = 0;
        while i < width {
            self.mem
                .insert(addr.wrapping_add(i), (value >> (i * 8)) as u8);
            i += 1;
        }
        Ok(())
    }

    /// One instruction.
    pub fn step(&mut self) -> Result<(), RefTrap> {
        let pc = self.pc;
        if pc & 1 != 0 {
            return Err(RefTrap::Misaligned);
        }
        let first = self.load(pc, 2)?;
        if first & 3 != 3 {
            return self.step_c(first, pc);
        }
        let w = first | (self.load(pc.wrapping_add(2), 2)? << 16);

        let opcode = w & 0x7f;
        let rd = ((w >> 7) & 0x1f) as u8;
        let f3 = (w >> 12) & 0x7;
        let a = ((w >> 15) & 0x1f) as u8;
        let b = ((w >> 20) & 0x1f) as u8;
        let f7 = w >> 25;

        // Sign extension by arithmetic shift of the whole word.
        let imm_i = (w as i32) >> 20;
        let imm_s = (((w & 0xfe00_0000) as i32) >> 20) | ((w >> 7) & 0x1f) as i32;
        let imm_b = (((w as i32) >> 31) << 12)
            | ((((w >> 7) & 1) as i32) << 11)
            | ((((w >> 25) & 0x3f) as i32) << 5)
            | ((((w >> 8) & 0xf) as i32) << 1);
        let imm_u = w & 0xffff_f000;
        let imm_j = (((w as i32) >> 31) << 20)
            | ((((w >> 12) & 0xff) as i32) << 12)
            | ((((w >> 20) & 1) as i32) << 11)
            | ((((w >> 21) & 0x3ff) as i32) << 1);

        let va = self.get(a);
        let vb = self.get(b);
        let step4 = pc.wrapping_add(4);

        match opcode {
            0b0110111 => {
                self.set(rd, imm_u);
                self.pc = step4;
            }
            0b0010111 => {
                self.set(rd, pc.wrapping_add(imm_u));
                self.pc = step4;
            }
            0b1101111 => {
                let target = (pc as i32).wrapping_add(imm_j) as u32;
                self.set(rd, step4);
                self.pc = target;
            }
            0b1100111 => {
                if f3 != 0 {
                    return Err(RefTrap::Illegal);
                }
                let target = ((va as i32).wrapping_add(imm_i) as u32) & 0xffff_fffe;
                self.set(rd, step4);
                self.pc = target;
            }
            0b1100011 => {
                let take = match f3 {
                    0b000 => va == vb,
                    0b001 => va != vb,
                    0b100 => (va as i32) < (vb as i32),
                    0b101 => !((va as i32) < (vb as i32)),
                    0b110 => va < vb,
                    0b111 => !(va < vb),
                    _ => return Err(RefTrap::Illegal),
                };
                self.pc = if take {
                    (pc as i32).wrapping_add(imm_b) as u32
                } else {
                    step4
                };
            }
            0b0000011 => {
                let addr = (va as i32).wrapping_add(imm_i) as u32;
                let v = match f3 {
                    0b000 => {
                        let r = self.load(addr, 1)?;
                        (((r << 24) as i32) >> 24) as u32
                    }
                    0b001 => {
                        let r = self.load(addr, 2)?;
                        (((r << 16) as i32) >> 16) as u32
                    }
                    0b010 => self.load(addr, 4)?,
                    0b100 => self.load(addr, 1)?,
                    0b101 => self.load(addr, 2)?,
                    _ => return Err(RefTrap::Illegal),
                };
                self.set(rd, v);
                self.pc = step4;
            }
            0b0100011 => {
                let addr = (va as i32).wrapping_add(imm_s) as u32;
                let width = match f3 {
                    0b000 => 1,
                    0b001 => 2,
                    0b010 => 4,
                    _ => return Err(RefTrap::Illegal),
                };
                self.store(addr, vb, width)?;
                self.pc = step4;
            }
            0b0010011 => {
                let i = imm_i as u32;
                let sh = (w >> 20) & 0x1f;
                let v = match (f3, f7) {
                    (0b000, _) => va.wrapping_add(i),
                    (0b010, _) => {
                        if (va as i32) < (i as i32) {
                            1
                        } else {
                            0
                        }
                    }
                    (0b011, _) => {
                        if va < i {
                            1
                        } else {
                            0
                        }
                    }
                    (0b100, _) => va ^ i,
                    (0b110, _) => va | i,
                    (0b111, _) => va & i,
                    (0b001, 0b0000000) => va.wrapping_shl(sh),
                    (0b101, 0b0000000) => va.wrapping_shr(sh),
                    (0b101, 0b0100000) => ((va as i32) >> sh) as u32,
                    _ => return Err(RefTrap::Illegal),
                };
                self.set(rd, v);
                self.pc = step4;
            }
            0b0110011 => {
                let sh = vb & 0x1f;
                let v = match (f7, f3) {
                    (0b0000000, 0b000) => va.wrapping_add(vb),
                    (0b0100000, 0b000) => va.wrapping_sub(vb),
                    (0b0000000, 0b001) => va.wrapping_shl(sh),
                    (0b0000000, 0b010) => {
                        if (va as i32) < (vb as i32) {
                            1
                        } else {
                            0
                        }
                    }
                    (0b0000000, 0b011) => {
                        if va < vb {
                            1
                        } else {
                            0
                        }
                    }
                    (0b0000000, 0b100) => va ^ vb,
                    (0b0000000, 0b101) => va.wrapping_shr(sh),
                    (0b0100000, 0b101) => ((va as i32) >> sh) as u32,
                    (0b0000000, 0b110) => va | vb,
                    (0b0000000, 0b111) => va & vb,
                    (0b0000001, f) => mul_div(f, va, vb)?,
                    _ => return Err(RefTrap::Illegal),
                };
                self.set(rd, v);
                self.pc = step4;
            }
            0b0001111 if f3 == 0 => {
                self.pc = step4;
            }
            0b1110011 => match w {
                0x0000_0073 => return Err(RefTrap::Ecall),
                0x0010_0073 => return Err(RefTrap::Ebreak),
                _ => return Err(RefTrap::Illegal),
            },
            _ => return Err(RefTrap::Illegal),
        }
        Ok(())
    }
}

impl RefHart {
    /// One compressed instruction, executed as itself. `h` is the 16-bit parcel.
    fn step_c(&mut self, h: u32, pc: u32) -> Result<(), RefTrap> {
        let quadrant = h & 3;
        let f3 = h >> 13;
        let b12 = h & 0x1000 != 0;
        // Full register fields, and the three-bit ones that name x8 to x15.
        let r_hi = ((h >> 7) & 0x1f) as u8;
        let r_lo = ((h >> 2) & 0x1f) as u8;
        let p_hi = 8 + ((h >> 7) & 7) as u8;
        let p_lo = 8 + ((h >> 2) & 7) as u8;
        let step2 = pc.wrapping_add(2);
        let mut next = step2;

        match (quadrant, f3) {
            (0, 0) => {
                let imm = gather(h, ADDI4SPN);
                if imm == 0 {
                    return Err(RefTrap::Illegal);
                }
                self.set(p_lo, self.get(2).wrapping_add(imm));
            }
            (0, 2) => {
                let v = self.load(self.get(p_hi).wrapping_add(gather(h, LW_SW)), 4)?;
                self.set(p_lo, v);
            }
            (0, 6) => {
                let addr = self.get(p_hi).wrapping_add(gather(h, LW_SW));
                self.store(addr, self.get(p_lo), 4)?;
            }
            (1, 0) => {
                let v = self.get(r_hi).wrapping_add(signed(gather(h, CI), 5));
                self.set(r_hi, v);
            }
            (1, 1) => {
                self.set(1, step2);
                next = pc.wrapping_add(signed(gather(h, CJ), 11));
            }
            (1, 2) => self.set(r_hi, signed(gather(h, CI), 5)),
            (1, 3) if r_hi == 2 => {
                let raw = gather(h, ADDI16SP);
                if raw == 0 {
                    return Err(RefTrap::Illegal);
                }
                self.set(2, self.get(2).wrapping_add(signed(raw, 9)));
            }
            (1, 3) => {
                let raw = gather(h, LUI);
                if raw == 0 {
                    return Err(RefTrap::Illegal);
                }
                self.set(r_hi, signed(raw, 17));
            }
            (1, 4) => {
                let a = self.get(p_hi);
                let v = match ((h >> 10) & 3, b12) {
                    (0, false) => a >> gather(h, CI),
                    (1, false) => ((a as i32) >> gather(h, CI)) as u32,
                    (2, _) => a & signed(gather(h, CI), 5),
                    (3, false) => {
                        let b = self.get(p_lo);
                        match (h >> 5) & 3 {
                            0 => a.wrapping_sub(b),
                            1 => a ^ b,
                            2 => a | b,
                            _ => a & b,
                        }
                    }
                    _ => return Err(RefTrap::Illegal),
                };
                self.set(p_hi, v);
            }
            (1, 5) => next = pc.wrapping_add(signed(gather(h, CJ), 11)),
            (1, 6) | (1, 7) => {
                let zero = self.get(p_hi) == 0;
                if zero == (f3 == 6) {
                    next = pc.wrapping_add(signed(gather(h, CB), 8));
                }
            }
            (2, 0) if !b12 => self.set(r_hi, self.get(r_hi) << gather(h, CI)),
            (2, 2) if r_hi != 0 => {
                let v = self.load(self.get(2).wrapping_add(gather(h, LWSP)), 4)?;
                self.set(r_hi, v);
            }
            (2, 4) => match (b12, r_hi, r_lo) {
                (false, 0, 0) => return Err(RefTrap::Illegal),
                (false, rs1, 0) => next = self.get(rs1) & !1,
                (false, rd, rs2) => self.set(rd, self.get(rs2)),
                (true, 0, 0) => return Err(RefTrap::Ebreak),
                (true, rs1, 0) => {
                    next = self.get(rs1) & !1;
                    self.set(1, step2);
                }
                (true, rd, rs2) => self.set(rd, self.get(rd).wrapping_add(self.get(rs2))),
            },
            (2, 6) => {
                let addr = self.get(2).wrapping_add(gather(h, SWSP));
                self.store(addr, self.get(r_lo), 4)?;
            }
            _ => return Err(RefTrap::Illegal),
        }
        self.pc = next;
        Ok(())
    }
}

// Immediate layouts of the compressed formats, as (bit of the parcel, bit of the
// immediate) pairs, read off the specification's format diagrams.
const CI: &[(u32, u32)] = &[(12, 5), (6, 4), (5, 3), (4, 2), (3, 1), (2, 0)];
const ADDI4SPN: &[(u32, u32)] = &[
    (12, 5),
    (11, 4),
    (10, 9),
    (9, 8),
    (8, 7),
    (7, 6),
    (6, 2),
    (5, 3),
];
const LW_SW: &[(u32, u32)] = &[(12, 5), (11, 4), (10, 3), (6, 2), (5, 6)];
const ADDI16SP: &[(u32, u32)] = &[(12, 9), (6, 4), (5, 6), (4, 8), (3, 7), (2, 5)];
const LUI: &[(u32, u32)] = &[(12, 17), (6, 16), (5, 15), (4, 14), (3, 13), (2, 12)];
const CJ: &[(u32, u32)] = &[
    (12, 11),
    (11, 4),
    (10, 9),
    (9, 8),
    (8, 10),
    (7, 6),
    (6, 7),
    (5, 3),
    (4, 2),
    (3, 1),
    (2, 5),
];
const CB: &[(u32, u32)] = &[
    (12, 8),
    (11, 4),
    (10, 3),
    (6, 7),
    (5, 6),
    (4, 2),
    (3, 1),
    (2, 5),
];
const LWSP: &[(u32, u32)] = &[(12, 5), (6, 4), (5, 3), (4, 2), (3, 7), (2, 6)];
const SWSP: &[(u32, u32)] = &[(12, 5), (11, 4), (10, 3), (9, 2), (8, 7), (7, 6)];

/// Collect the immediate's bits from wherever the format scattered them.
fn gather(h: u32, layout: &[(u32, u32)]) -> u32 {
    layout
        .iter()
        .fold(0, |acc, &(from, to)| acc | (((h >> from) & 1) << to))
}

/// Sign-extend from `top`, the immediate's highest bit, by filling every bit
/// above it when it is set.
fn signed(v: u32, top: u32) -> u32 {
    if v & (1 << top) != 0 {
        v | (u32::MAX << top)
    } else {
        v
    }
}

/// The M extension, computed through 64-bit intermediates throughout so that the
/// high multiplies fall out of one expression each.
fn mul_div(f3: u32, a: u32, b: u32) -> Result<u32, RefTrap> {
    let sa = a as i32 as i64;
    let sb = b as i32 as i64;
    let ua = a as u64;
    let ub = b as u64;
    Ok(match f3 {
        0b000 => (sa.wrapping_mul(sb) as u64 & 0xffff_ffff) as u32,
        0b001 => ((sa * sb) >> 32) as u32,
        0b010 => ((sa * (b as i64)) >> 32) as u32,
        0b011 => ((ua * ub) >> 32) as u32,
        0b100 => {
            if b == 0 {
                u32::MAX
            } else if a == 0x8000_0000 && b == u32::MAX {
                0x8000_0000
            } else {
                ((a as i32) / (b as i32)) as u32
            }
        }
        0b101 => {
            if b == 0 {
                u32::MAX
            } else {
                ((ua / ub) & 0xffff_ffff) as u32
            }
        }
        0b110 => {
            if b == 0 {
                a
            } else if a == 0x8000_0000 && b == u32::MAX {
                0
            } else {
                ((a as i32) % (b as i32)) as u32
            }
        }
        0b111 => {
            if b == 0 {
                a
            } else {
                ((ua % ub) & 0xffff_ffff) as u32
            }
        }
        _ => return Err(RefTrap::Illegal),
    })
}
