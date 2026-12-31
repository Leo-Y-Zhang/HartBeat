//! What the loader refuses.
//!
//! Every other test here hands the loader an image the toolchain produced, so
//! the only path with coverage is the one where everything is right. The
//! refusals are the interesting half: the loader decides what bytes become the
//! program, and a file it accepts without loading anything from is a program the
//! emulator will then blame for faulting at its own entry point.

use hartbeat::{elf, Memory};

/// A 52-byte ELF32 header the loader accepts, with the program header table
/// described by the caller. Written by hand rather than compiled, because the
/// point is a file the toolchain would never emit.
fn header(e_type: u16, entry: u32, phoff: u32, phentsize: u16, phnum: u16) -> Vec<u8> {
    let mut b = vec![0u8; 52];
    b[0..4].copy_from_slice(b"\x7fELF");
    b[4] = 1; // ELFCLASS32
    b[5] = 1; // little-endian
    b[6] = 1; // EV_CURRENT
    b[16..18].copy_from_slice(&e_type.to_le_bytes());
    b[18..20].copy_from_slice(&0xf3u16.to_le_bytes()); // EM_RISCV
    b[24..28].copy_from_slice(&entry.to_le_bytes());
    b[28..32].copy_from_slice(&phoff.to_le_bytes());
    b[42..44].copy_from_slice(&phentsize.to_le_bytes());
    b[44..46].copy_from_slice(&phnum.to_le_bytes());
    b
}

/// An object file is an ELF32 RISC-V file with no program headers at all, and a
/// linked image can carry headers that are not `PT_LOAD`. Neither is a program.
/// Accepting one leaves the hart at an entry point nothing was loaded at, and
/// the fault that follows reads as the program's fault rather than the loader's.
#[test]
fn an_image_that_loads_nothing_is_refused() {
    // ET_REL, no program header table: what `rustc --emit obj` leaves behind.
    let object = header(1, 0, 0, 0, 0);
    let mut mem = Memory::new();
    assert_eq!(
        elf::load(&object, &mut mem),
        Err(elf::ElfError::NothingToLoad),
        "an object file is not a program"
    );
    assert_eq!(mem.mapped_pages(), 0, "nothing should have been mapped");

    // One program header, and it is PT_NOTE rather than PT_LOAD.
    let mut note = header(2, 0x8000_0000, 52, 32, 1);
    note.extend_from_slice(&4u32.to_le_bytes()); // p_type = PT_NOTE
    note.extend_from_slice(&[0u8; 28]);
    let mut mem = Memory::new();
    assert_eq!(
        elf::load(&note, &mut mem),
        Err(elf::ElfError::NothingToLoad),
        "a file whose only segment is not loadable is not a program"
    );
}

/// One `PT_LOAD` program header.
fn load_segment(offset: u32, vaddr: u32, filesz: u32, memsz: u32) -> Vec<u8> {
    [1, offset, vaddr, vaddr, filesz, memsz, 5, 4]
        .iter()
        .flat_map(|field: &u32| field.to_le_bytes())
        .collect()
}

/// A file with one segment holding a single `ecall`, which runs if it is loaded.
fn one_segment(e_type: u16, entry: u32, filesz: u32, memsz: u32) -> Vec<u8> {
    let mut image = header(e_type, entry, 52, 32, 1);
    image.extend(load_segment(84, 0x8000_0000, filesz, memsz));
    image.extend_from_slice(&0x0000_0073u32.to_le_bytes());
    image
}

/// The images below differ from this one in a single field each.
#[test]
fn a_well_formed_image_loads() {
    let mut mem = Memory::new();
    let image = one_segment(2, 0x8000_0000, 4, 4);
    assert_eq!(elf::load(&image, &mut mem), Ok(0x8000_0000));
}

/// A position-independent image expects its loader to apply relocations, and
/// this one applies none. Loaded as it stands, the program runs and every
/// absolute address stored in it is wrong.
#[test]
fn a_position_independent_image_is_refused() {
    let mut mem = Memory::new();
    let image = one_segment(3, 0x8000_0000, 4, 4); // ET_DYN
    assert_eq!(
        elf::load(&image, &mut mem),
        Err(elf::ElfError::NeedsRelocation)
    );
    assert_eq!(mem.mapped_pages(), 0, "nothing should have been mapped");
}

/// A segment cannot hold more bytes in the file than it has in memory.
#[test]
fn a_segment_larger_in_the_file_than_in_memory_is_refused() {
    let mut mem = Memory::new();
    let image = one_segment(2, 0x8000_0000, 4, 2);
    assert_eq!(elf::load(&image, &mut mem), Err(elf::ElfError::BadSegment));
    assert_eq!(mem.mapped_pages(), 0, "nothing should have been mapped");
}

/// The other way to reach an entry point nothing was loaded at: there is a
/// segment, and the entry is not in it.
#[test]
fn an_entry_point_outside_every_segment_is_refused() {
    for entry in [0u32, 0x7fff_fffc, 0x8000_0004] {
        let mut mem = Memory::new();
        let image = one_segment(2, entry, 4, 4);
        assert_eq!(
            elf::load(&image, &mut mem),
            Err(elf::ElfError::EntryNotLoaded),
            "entry {entry:#010x}"
        );
    }
}

/// The size of a segment in memory is a number in its header. 88 bytes used to
/// be enough to have four gigabytes zeroed, page by page.
#[test]
fn an_image_that_asks_for_more_memory_than_the_limit_is_refused() {
    let limit = elf::MAX_LOADED as u32;
    for memsz in [limit + 1, 0x7fff_ffff, u32::MAX] {
        let mut mem = Memory::new();
        assert_eq!(
            elf::load(&one_segment(2, 0, 4, memsz), &mut mem),
            Err(elf::ElfError::TooLarge),
            "{memsz:#x} bytes"
        );
        assert_eq!(mem.mapped_pages(), 0, "nothing should have been mapped");
    }

    // One header of 16 MB, read 65,535 times because the table's stride is 0.
    let mut image = one_segment(2, 0, 4, 16 << 20);
    image[42..44].copy_from_slice(&0u16.to_le_bytes());
    image[44..46].copy_from_slice(&u16::MAX.to_le_bytes());
    let refused = elf::load(&image, &mut Memory::new());
    assert_eq!(refused, Err(elf::ElfError::TooLarge));
}

/// A segment that runs past the last address does not come back in at zero.
#[test]
fn a_segment_past_the_end_of_the_address_space_is_refused() {
    let last_page = |memsz: u32| {
        let mut image = header(2, 0xffff_f000, 52, 32, 1);
        image.extend(load_segment(84, 0xffff_f000, 4, memsz));
        image.extend_from_slice(&0x0000_0073u32.to_le_bytes());
        image
    };
    let mut mem = Memory::new();
    assert_eq!(elf::load(&last_page(0x1000), &mut mem), Ok(0xffff_f000));
    assert_eq!(mem.mapped_pages(), 1);

    let mut mem = Memory::new();
    let past = elf::load(&last_page(0x1001), &mut mem);
    assert_eq!(past, Err(elf::ElfError::TooLarge));
    assert_eq!(mem.mapped_pages(), 0, "nothing should have been mapped");
}
