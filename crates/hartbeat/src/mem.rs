//! Sparse memory.
//!
//! A 32-bit address space is four gigabytes and a guest touches a few pages of
//! it, so only the pages the loader or the harness creates exist (the program,
//! its inputs and outputs, the stack). A guest read or write of any other page is
//! an access fault, not a zero and not a new page. That choice is deliberate: a
//! guest that touches memory it was never given has a bug, and silently returning
//! zero or allocating would hide it behind plausible-looking output.

use crate::trap::Trap;

/// Page size. Nothing depends on the value beyond allocation granularity.
pub const PAGE_BITS: u32 = 12;
pub const PAGE_SIZE: usize = 1 << PAGE_BITS;

type Page = [u8; PAGE_SIZE];
/// Entries in one level of the table: ten bits of the address each.
const FAN_OUT: usize = 1 << 10;

/// Memory as a two-level table, ten bits, ten bits and a page offset: the
/// shape RISC-V's own Sv32 has. A page exists once something was loaded into
/// it, and an access to any other address is a fault.
#[derive(Clone, Default)]
pub struct Memory {
    tables: Vec<Option<Box<[Option<Box<Page>>]>>>,
}

impl Memory {
    pub fn new() -> Self {
        Self::default()
    }

    /// The index into each level, and the offset in the page.
    #[inline]
    fn split(addr: u32) -> (usize, usize, usize) {
        let page = (addr >> PAGE_BITS) as usize;
        let offset = addr as usize & (PAGE_SIZE - 1);
        (page / FAN_OUT, page % FAN_OUT, offset)
    }

    #[inline]
    fn page(&self, addr: u32) -> Option<&Page> {
        let (high, low, _) = Self::split(addr);
        self.tables.get(high)?.as_ref()?[low].as_deref()
    }

    #[inline]
    fn page_mut(&mut self, addr: u32) -> Option<&mut Page> {
        let (high, low, _) = Self::split(addr);
        self.tables.get_mut(high)?.as_mut()?[low].as_deref_mut()
    }

    /// Make sure the page holding `addr` exists, zeroed if it is new.
    pub fn touch(&mut self, addr: u32) {
        let (high, low, _) = Self::split(addr);
        if self.tables.len() <= high {
            self.tables.resize_with(high + 1, || None);
        }
        let table = self.tables[high].get_or_insert_with(|| vec![None; FAN_OUT].into());
        table[low].get_or_insert_with(|| Box::new([0; PAGE_SIZE]));
    }

    /// Map `len` bytes from `addr` and hand each page's part of them to `each`,
    /// with the number of bytes that came before it.
    fn map(&mut self, addr: u32, len: usize, mut each: impl FnMut(&mut [u8], usize)) {
        let mut done = 0;
        while done < len {
            let at = addr.wrapping_add(done as u32);
            let (_, _, offset) = Self::split(at);
            let part = (PAGE_SIZE - offset).min(len - done);
            self.touch(at);
            let page = self.page_mut(at).expect("just touched");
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
    #[inline]
    pub fn read(&self, addr: u32, width: u32, pc: u32) -> Result<u32, Trap> {
        if addr % width != 0 {
            return Err(Trap::MisalignedAccess { pc, addr, width });
        }
        let page = self.page(addr).ok_or(Trap::AccessFault { pc, addr })?;
        let at = Self::split(addr).2;
        Ok(match width {
            1 => page[at] as u32,
            2 => u16::from_le_bytes([page[at], page[at + 1]]) as u32,
            _ => u32::from_le_bytes([page[at], page[at + 1], page[at + 2], page[at + 3]]),
        })
    }

    /// Little-endian write of the low 1, 2 or 4 bytes of `value`.
    #[inline]
    pub fn write(&mut self, addr: u32, value: u32, width: u32, pc: u32) -> Result<(), Trap> {
        if addr % width != 0 {
            return Err(Trap::MisalignedAccess { pc, addr, width });
        }
        let page = self.page_mut(addr).ok_or(Trap::AccessFault { pc, addr })?;
        let at = Self::split(addr).2;
        let width = width as usize;
        page[at..at + width].copy_from_slice(&value.to_le_bytes()[..width]);
        Ok(())
    }

    /// How many pages exist.
    pub fn mapped_pages(&self) -> usize {
        let tables = self.tables.iter().flatten();
        tables.map(|table| table.iter().flatten().count()).sum()
    }
}
