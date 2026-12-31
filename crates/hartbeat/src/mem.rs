//! Sparse memory.
//!
//! A 32-bit address space is four gigabytes and a guest touches a few pages of
//! it, so only the pages the loader or the harness creates exist (the program,
//! its inputs and outputs, the stack). A guest read or write of any other page is
//! an access fault, not a zero and not a new page. That choice is deliberate: a
//! guest that touches memory it was never given has a bug, and silently returning
//! zero or allocating would hide it behind plausible-looking output.

use std::collections::BTreeMap;

use crate::trap::Trap;

/// Page size. Nothing depends on the value beyond allocation granularity.
pub const PAGE_BITS: u32 = 12;
pub const PAGE_SIZE: usize = 1 << PAGE_BITS;

/// Byte-addressed memory, allocated a page at a time.
#[derive(Clone, Default)]
pub struct Memory {
    pages: BTreeMap<u32, Box<[u8; PAGE_SIZE]>>,
}

impl Memory {
    pub fn new() -> Self {
        Self::default()
    }

    fn page_of(addr: u32) -> u32 {
        addr >> PAGE_BITS
    }

    fn offset_of(addr: u32) -> usize {
        (addr & (PAGE_SIZE as u32 - 1)) as usize
    }

    /// Make the page containing `addr` exist.
    pub fn touch(&mut self, addr: u32) {
        self.pages
            .entry(Self::page_of(addr))
            .or_insert_with(|| Box::new([0u8; PAGE_SIZE]));
    }

    /// Map `len` bytes from `addr` and hand each page's part of them to `each`,
    /// with the number of bytes that came before it.
    fn map(&mut self, addr: u32, len: usize, mut each: impl FnMut(&mut [u8], usize)) {
        let mut done = 0;
        while done < len {
            let at = addr.wrapping_add(done as u32);
            let offset = Self::offset_of(at);
            let part = (PAGE_SIZE - offset).min(len - done);
            self.touch(at);
            let page = self
                .pages
                .get_mut(&Self::page_of(at))
                .expect("just touched");
            each(&mut page[offset..offset + part], done);
            done += part;
        }
    }

    /// Copy `data` in, mapping the pages it needs.
    pub fn write_slice(&mut self, addr: u32, data: &[u8]) {
        self.map(addr, data.len(), |part, done| {
            part.copy_from_slice(&data[done..done + part.len()]);
        });
    }

    /// Write `len` zeros, mapping the pages they need.
    pub fn zero(&mut self, addr: u32, len: usize) {
        self.map(addr, len, |part, _| part.fill(0));
    }

    /// Little-endian read of 1, 2 or 4 bytes. An aligned access of at most four
    /// bytes never leaves its page, so one lookup answers it.
    pub fn read(&self, addr: u32, width: u32, pc: u32) -> Result<u32, Trap> {
        if addr % width != 0 {
            return Err(Trap::MisalignedAccess { pc, addr, width });
        }
        let page = self
            .pages
            .get(&Self::page_of(addr))
            .ok_or(Trap::AccessFault { pc, addr })?;
        let at = Self::offset_of(addr);
        let mut bytes = [0; 4];
        bytes[..width as usize].copy_from_slice(&page[at..at + width as usize]);
        Ok(u32::from_le_bytes(bytes))
    }

    /// Little-endian write of the low 1, 2 or 4 bytes of `value`.
    pub fn write(&mut self, addr: u32, value: u32, width: u32, pc: u32) -> Result<(), Trap> {
        if addr % width != 0 {
            return Err(Trap::MisalignedAccess { pc, addr, width });
        }
        let page = self
            .pages
            .get_mut(&Self::page_of(addr))
            .ok_or(Trap::AccessFault { pc, addr })?;
        let at = Self::offset_of(addr);
        page[at..at + width as usize].copy_from_slice(&value.to_le_bytes()[..width as usize]);
        Ok(())
    }

    /// Number of allocated pages. Reported by the CLI, and a cheap way for a
    /// test to notice an unintended allocation.
    pub fn mapped_pages(&self) -> usize {
        self.pages.len()
    }
}
