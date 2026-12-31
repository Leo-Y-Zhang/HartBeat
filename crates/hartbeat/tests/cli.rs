//! The command line: what it prints and the exit code a script sees.

use std::path::PathBuf;
use std::process::Command;

fn fixture(name: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let path = root.join("../../fixtures").join(name);
    path.to_str().expect("a UTF-8 path").to_owned()
}

fn hartbeat(args: &[&str]) -> (Option<i32>, String, String) {
    let run = Command::new(env!("CARGO_BIN_EXE_hartbeat"))
        .args(args)
        .output()
        .expect("the binary runs");
    let text = |bytes| String::from_utf8(bytes).expect("UTF-8");
    (run.status.code(), text(run.stdout), text(run.stderr))
}

/// `ebreak` is how a guest here says it is done and `ecall` is how an official
/// test does. Both are exit code 0, so the output says which one it was.
#[test]
fn a_halt_is_exit_code_0_and_names_the_instruction() {
    for (image, by) in [
        ("arith.elf", "halted at ebreak after "),
        ("riscv-tests/rv32ui-add.elf", "halted at ecall after "),
    ] {
        let (code, out, err) = hartbeat(&[&fixture(image)]);
        assert_eq!((code, err.as_str()), (Some(0), ""), "{image}");
        assert!(out.starts_with(by), "{image}: {out}");
    }
}

#[test]
fn a_program_that_does_not_halt_is_exit_code_2() {
    let (code, out, err) = hartbeat(&[&fixture("arith.elf"), "--steps", "3"]);
    assert_eq!((code, out.as_str()), (Some(2), ""));
    assert_eq!(err, "step budget of 3 exhausted\n");
}

#[test]
fn a_program_that_traps_is_exit_code_1() {
    // The image of `add` with its first instruction replaced by zeros.
    let mut image = std::fs::read(fixture("riscv-tests/rv32ui-add.elf")).expect("the image");
    let word = |at: usize| u32::from_le_bytes(image[at..at + 4].try_into().expect("4 bytes"));
    let table = word(28) as usize;
    let count = usize::from(image[44]);
    let start = (0..count)
        .map(|i| table + 32 * i)
        .find(|&at| word(at) == 1 && word(at + 8) == word(24))
        .map(|at| word(at + 4) as usize)
        .expect("the entry starts a segment");
    image[start..start + 4].fill(0);
    let path = std::env::temp_dir().join(format!("hartbeat-trap-{}.elf", std::process::id()));
    std::fs::write(&path, &image).expect("a temporary file");
    let (code, out, err) = hartbeat(&[path.to_str().expect("a UTF-8 path")]);
    std::fs::remove_file(&path).expect("the file is ours");
    assert_eq!((code, out.as_str()), (Some(1), ""));
    assert!(err.starts_with("trapped after 0 instructions: "), "{err}");
}

#[test]
fn what_cannot_be_run_is_exit_code_2_and_never_0() {
    let readme = format!("{}/../../README.md", env!("CARGO_MANIFEST_DIR"));
    for args in [
        &[][..],
        &["--help"],
        &["no-such-file.elf"],
        &[&readme],
        &[&readme, "--steps"],
        &[&readme, "--steps", "many"],
        &[&readme, "another"],
    ] {
        assert_eq!(hartbeat(args).0, Some(2), "{args:?}");
    }
}
