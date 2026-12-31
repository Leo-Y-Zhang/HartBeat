//! A minimal ELF32 loader: enough to load what the Rust toolchain emits for
//! `riscv32im-unknown-none-elf`, and nothing more.
//!
//! Unverified in the same sense as any parser: it decides what bytes become the
//! program, so a bug here changes what is executed. It refuses anything it does
//! not fully understand rather than guessing.

use crate::mem::Memory;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElfError {
    NotElf,
    Not32Bit,
    NotLittleEndian,
    NotRiscV,
    NeedsRelocation,
    Truncated,
    BadSegment,
    NothingToLoad,
    EntryNotLoaded,
    /// The segments together ask for more memory than [`MAX_LOADED`], or one of
    /// them runs past the end of the address space.
    TooLarge,
}

/// The most memory one image may ask for, all segments together: 256 MB.
///
/// The size of a segment in memory is a number in a header, not something the
/// file has to contain, so 88 bytes can ask for all four gigabytes. The largest
/// image in this repository needs 16 KB.
pub const MAX_LOADED: usize = 256 << 20;

impl std::fmt::Display for ElfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            ElfError::NotElf => "not an ELF file",
            ElfError::Not32Bit => "not a 32-bit ELF",
            ElfError::NotLittleEndian => "not little-endian",
            ElfError::NotRiscV => "not a RISC-V ELF",
            ElfError::NeedsRelocation => "position-independent, and nothing here relocates",
            ElfError::Truncated => "truncated",
            ElfError::BadSegment => "a segment larger in the file than in memory",
            ElfError::NothingToLoad => "no loadable segments",
            ElfError::EntryNotLoaded => "the entry point is outside every loaded segment",
            ElfError::TooLarge => "more memory than a program here may have (256 MB)",
        };
        f.write_str(text)
    }
}

const ET_DYN: u16 = 3;
const EM_RISCV: u16 = 0xf3;
const PT_LOAD: u32 = 1;

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, ElfError> {
    bytes
        .get(offset..offset + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or(ElfError::Truncated)
}

fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, ElfError> {
    bytes
        .get(offset..offset + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or(ElfError::Truncated)
}

/// Load every `PT_LOAD` segment into `mem` and return the entry point.
///
/// A segment whose `memsz` exceeds its `filesz` has the remainder zeroed, which
/// is how `.bss` arrives.
///
/// A file that parses but places no bytes anywhere is refused rather than
/// returned as a program. An object file is a well-formed ELF32 RISC-V file with
/// no program headers at all, so the loop below simply never runs and every
/// check passes; the caller would then start a hart at an entry point nothing
/// was loaded at, and the access fault that follows reads as the program's fault
/// rather than as the loader having been handed something that is not a program.
/// An entry point outside every segment ends the same way and is refused too.
pub fn load(bytes: &[u8], mem: &mut Memory) -> Result<u32, ElfError> {
    if bytes.len() < 52 || &bytes[0..4] != b"\x7fELF" {
        return Err(ElfError::NotElf);
    }
    if bytes[4] != 1 {
        return Err(ElfError::Not32Bit);
    }
    if bytes[5] != 1 {
        return Err(ElfError::NotLittleEndian);
    }
    if u16_at(bytes, 18)? != EM_RISCV {
        return Err(ElfError::NotRiscV);
    }
    // A position-independent image is right only once its relocations have been
    // applied, and nothing here applies them.
    if u16_at(bytes, 16)? == ET_DYN {
        return Err(ElfError::NeedsRelocation);
    }

    let entry = u32_at(bytes, 24)?;
    let phoff = u32_at(bytes, 28)? as usize;
    let phentsize = u16_at(bytes, 42)? as usize;
    let phnum = u16_at(bytes, 44)? as usize;

    let mut loaded = 0usize;
    let mut wanted = 0usize;
    let mut entry_loaded = false;
    for i in 0..phnum {
        let base = phoff + i * phentsize;
        if u32_at(bytes, base)? != PT_LOAD {
            continue;
        }
        let offset = u32_at(bytes, base + 4)? as usize;
        let vaddr = u32_at(bytes, base + 8)?;
        let filesz = u32_at(bytes, base + 16)? as usize;
        let memsz = u32_at(bytes, base + 20)? as usize;
        if filesz > memsz {
            return Err(ElfError::BadSegment);
        }
        wanted = wanted.saturating_add(memsz);
        if wanted > MAX_LOADED || vaddr as u64 + memsz as u64 > 1 << 32 {
            return Err(ElfError::TooLarge);
        }
        entry_loaded |= (entry.wrapping_sub(vaddr) as usize) < memsz;

        let data = bytes
            .get(offset..offset + filesz)
            .ok_or(ElfError::Truncated)?;
        mem.write_slice(vaddr, data);

        // Zero-fill to memsz, and make sure every page of the segment exists
        // even when it is entirely .bss.
        mem.zero(vaddr.wrapping_add(filesz as u32), memsz - filesz);
        if filesz > 0 || memsz > 0 {
            loaded += 1;
        }
    }

    if loaded == 0 {
        return Err(ElfError::NothingToLoad);
    }
    if !entry_loaded {
        return Err(ElfError::EntryNotLoaded);
    }

    Ok(entry)
}
