//! The command line: what it prints and the exit code a script sees.

use std::path::Path;
use std::process::Command;

fn hartbeat(args: &[&str]) -> (Option<i32>, String, String) {
    let run = Command::new(env!("CARGO_BIN_EXE_hartbeat"))
        .args(args)
        .output()
        .expect("the binary runs");
    let text = |bytes| String::from_utf8(bytes).expect("UTF-8");
    (run.status.code(), text(run.stdout), text(run.stderr))
}

/// Run a program of one instruction: a header, one segment, one word.
fn run_word(word: u32, args: &[&str]) -> (Option<i32>, String, String) {
    const START: u32 = 0x8000_0000;
    let mut image = vec![0u8; 52];
    image[..7].copy_from_slice(b"\x7fELF\x01\x01\x01"); // 32-bit, little-endian
    image[16] = 2; // ET_EXEC
    image[18] = 0xf3; // EM_RISCV
    image[24..28].copy_from_slice(&START.to_le_bytes());
    image[28] = 52; // the program headers follow this one
    image[42] = 32;
    image[44] = 1;
    for field in [1, 84, START, START, 4, 4, 5, 4, word] {
        image.extend_from_slice(&field.to_le_bytes());
    }
    let name = format!("{word:08x}-{}.elf", args.len());
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, image).expect("a temporary file");
    let mut all = vec![path.to_str().expect("a UTF-8 path")];
    all.extend(args);
    hartbeat(&all)
}

fn stdout(text: &str) -> (Option<i32>, String, String) {
    (Some(0), text.to_owned(), String::new())
}

/// `ebreak` is how a guest here says it is done and `ecall` is how an official
/// test does. Both are exit code 0, so the output says which one it was.
#[test]
fn a_halt_is_exit_code_0_and_names_the_instruction() {
    let ecall = run_word(0x0000_0073, &[]);
    assert_eq!(ecall, stdout("halted at ecall after 0 instructions\n"));
    let ebreak = run_word(0x0010_0073, &[]);
    assert_eq!(ebreak, stdout("halted at ebreak after 0 instructions\n"));
}

#[test]
fn a_program_that_traps_is_exit_code_1() {
    let (code, out, err) = run_word(0, &[]);
    assert_eq!((code, out.as_str()), (Some(1), ""));
    assert!(err.starts_with("trapped after 0 instructions: "), "{err}");
}

#[test]
fn a_program_that_does_not_halt_is_exit_code_2() {
    let (code, out, err) = run_word(0x0000_006f, &["--steps", "1000"]); // j .
    assert_eq!((code, out.as_str()), (Some(2), ""));
    assert_eq!(err, "step budget of 1000 exhausted\n");
}

#[test]
fn what_cannot_be_run_is_exit_code_2_and_never_0() {
    let text = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    for args in [
        &[][..],
        &["--help"],
        &["no-such-file.elf"],
        &[text],
        &[text, "--steps"],
        &[text, "--steps", "many"],
        &[text, "another"],
    ] {
        assert_eq!(hartbeat(args).0, Some(2), "{args:?}");
    }
}
