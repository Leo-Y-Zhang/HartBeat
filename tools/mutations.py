"""Break the emulator on purpose, and record which gate notices.

A test that has never been observed failing is decoration. This applies each
mutation to a green tree, runs the four gates separately, records which of them
caught it, and reverts.

The interesting column is which gate fired. The mutations named BOTH are
applied to both interpreters at once, which is what a misreading of the
specification would look like -- the lockstep comparison is blind to those by
construction, and only checks that hold something from outside the
interpreters can see them. MUTATIONS.md says which.

    python tools/mutations.py
"""

import os
import subprocess
import sys

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

ENV = dict(os.environ)
_cargo = os.path.join(os.path.expanduser("~"), ".cargo", "bin")
if os.path.isdir(_cargo):
    ENV["PATH"] = _cargo + os.pathsep + ENV.get("PATH", "")

EXEC = "crates/hartbeat/src/exec.rs"
HART = "crates/hartbeat/src/hart.rs"
DECODE = "crates/hartbeat/src/decode.rs"
REF = "crates/hartbeat-ref/src/lib.rs"
COMMON = "crates/hartbeat/tests/common/mod.rs"
LOCKSTEP = "crates/hartbeat/tests/lockstep.rs"

GATES = ["spec_vectors", "lockstep", "programs", "riscv_tests"]

MUTATIONS = [
    dict(
        name="Arithmetic right shift becomes logical",
        edits=[(EXEC, "AluOp::Sra => ((a as i32) >> (b & 0x1f)) as u32,",
                      "AluOp::Sra => a >> (b & 0x1f),")],
        why="The difference only shows on negative values, which is most of the "
            "interesting ones.",
    ),
    dict(
        name="A shift of 32 or more produces zero instead of wrapping",
        edits=[(EXEC, "AluOp::Sll => a << (b & 0x1f),",
                      "AluOp::Sll => a.checked_shl(b).unwrap_or(0),")],
        why="Shifting by 33 must shift by one. Note that the obvious mutation -- "
            "replacing the mask with `wrapping_shl` -- is not a mutation at all, "
            "because Rust's `wrapping_shl` masks to the width itself. That one "
            "was tried first and survived, for that reason and not because "
            "anything was untested.",
    ),
    dict(
        name="JALR stops clearing the low bit of its target",
        edits=[(EXEC, "let target = hart.reg(rs1).wrapping_add(imm as u32) & !1;",
                      "let target = hart.reg(rs1).wrapping_add(imm as u32);")],
        why="Every indirect call goes through this, and the bit is only ever set "
            "when the offset is odd -- which a compiler does emit. The compiled "
            "guests and the official riscv-tests never form an odd target, so "
            "neither sees this one.",
    ),
    dict(
        name="Unsigned comparison becomes signed",
        edits=[(EXEC, "AluOp::Sltu => (a < b) as u32,",
                      "AluOp::Sltu => ((a as i32) < (b as i32)) as u32,")],
        why="SLTU is how unsigned comparisons and carry detection are built.",
    ),
    dict(
        name="Byte loads stop sign-extending",
        edits=[(EXEC, "((raw as u8) as i8) as i32 as u32", "raw")],
        why="LB and LBU differ in exactly this and nothing else.",
    ),
    dict(
        name="Division by zero returns zero instead of all ones",
        edits=[(EXEC, "            if b == 0 {\n                NEG_ONE\n            } else if a == MIN && b == NEG_ONE {",
                      "            if b == 0 {\n                0\n            } else if a == MIN && b == NEG_ONE {")],
        why="The specification fixes this, and it is the case a guest written in "
            "safe Rust can never reach.",
    ),
    dict(
        name="x0 becomes an ordinary register",
        edits=[
            (HART, "        if index == 0 {\n            0\n        } else {\n            self.regs[index]\n        }",
                   "        self.regs[index]"),
            (HART, "        if index != 0 {\n            self.regs[index] = value;\n        }",
                   "        self.regs[index] = value;"),
            (HART, "        let mut out = self.regs;\n        out[0] = 0;\n        out",
                   "        self.regs"),
        ],
        why="x0 reading as zero is the invariant every other instruction assumes. "
            "It is enforced in three places here -- the reader, the writer and the "
            "state dump -- and removing any one of them changes nothing "
            "observable, which is why all three go at once. That redundancy is "
            "real and worth knowing about: no test in this repository pins the "
            "guard in `set_reg` on its own.",
    ),
    dict(
        name="BGE becomes a strict comparison",
        edits=[(EXEC, "BranchOp::Ge => (a as i32) >= (b as i32),",
                      "BranchOp::Ge => (a as i32) > (b as i32),")],
        why="Off by one on the equal case, which is the case loops end on.",
    ),
    dict(
        name="Half-word stores write four bytes",
        edits=[(EXEC, "                StoreOp::H => 2,", "                StoreOp::H => 4,")],
        why="A store that writes more than it should corrupts a neighbour, which "
            "is invisible until something reads it.",
    ),
    dict(
        name="C.SRAI expands to a logical shift",
        edits=[(DECODE,
                "                0b01 if bit12 == 0 => Some(Instr::OpImm {\n                    op: AluOp::Sra,",
                "                0b01 if bit12 == 0 => Some(Instr::OpImm {\n                    op: AluOp::Srl,")],
        why="The compressed form of the first mutation, in the expansion rather "
            "than the shifter: C.SRAI and C.SRLI differ in one bit of the parcel "
            "and in nothing else.",
    ),
    dict(
        name="JALR links pc + 4 even when it was compressed",
        edits=[(EXEC,
                "            let target = hart.reg(rs1).wrapping_add(imm as u32) & !1;\n            hart.set_reg(rd, next);",
                "            let target = hart.reg(rs1).wrapping_add(imm as u32) & !1;\n            hart.set_reg(rd, pc.wrapping_add(4));")],
        why="C.JALR expands to JALR, and the expansion is right; the return "
            "address depends on the length of the encoding it came from, which an "
            "interpreter that only ever had four-byte instructions never had to "
            "carry. Every call through a function pointer then returns two "
            "bytes late.",
    ),
    # --- shared-misreading mutations: applied to both interpreters at once ---
    dict(
        name="BOTH interpreters and the test encoder misread the S-type immediate",
        edits=[
            (DECODE,
             "    sext(((word >> 25) << 5) | ((word >> 7) & 0x1f), 12)",
             "    sext((word >> 25) | (((word >> 7) & 0x1f) << 7), 12)"),
            (REF,
             "        let imm_s = (((w & 0xfe00_0000) as i32) >> 20) | ((w >> 7) & 0x1f) as i32;",
             "        let imm_s = ((((w >> 25) | (((w >> 7) & 0x1f) << 7)) << 20) as i32) >> 20;"),
            (COMMON,
             "    let hi = (imm >> 5) & 0x7f;\n    let lo = imm & 0x1f;",
             "    let hi = imm & 0x7f;\n    let lo = (imm >> 7) & 0x1f;"),
        ],
        why="The two halves of a store's offset swapped. This is what a misreading "
            "of the specification actually looks like: the decoder, the second "
            "interpreter and the test encoder all agree with each other and all "
            "disagree with the assembler. Only a program encoded outside this "
            "repository can see it, which is the whole argument for the "
            "compiled-program gate.",
    ),
    dict(
        name="BOTH interpreters treat SRAI's shift amount as six bits",
        edits=[
            (DECODE,
             "                0b101 if funct7(word) == 0b0100000 => (AluOp::Sra, (rs2(word) as i32)),",
             "                0b101 if funct7(word) >> 1 == 0b010000 => (AluOp::Sra, ((word >> 20) & 0x3f) as i32),"),
            (REF,
             "                    (0b101, 0b0100000) => ((va as i32) >> sh) as u32,",
             "                    (0b101, f) if f >> 1 == 0b010000 => ((va as i32) >> (((w >> 20) & 0x3f) & 0x1f)) as u32,"),
        ],
        why="An RV64 habit carried into an RV32 decoder. Both interpreters then "
            "accept encodings the specification reserves. It changes nothing about "
            "any valid program, so no amount of running valid programs can see it, "
            "and the two interpreters agree because both were changed. The "
            "official riscv-tests do not catch it either: they check what defined "
            "instructions do, not that reserved encodings are refused. It "
            "survived every gate until the spec vectors began checking that the "
            "shift encodings with bit 5 of the amount set are refused.",
    ),
    dict(
        name="BOTH interpreters compute AUIPC from the following instruction",
        edits=[
            (EXEC, "            hart.set_reg(rd, pc.wrapping_add(imm));",
                   "            hart.set_reg(rd, next.wrapping_add(imm));"),
            (REF, "                self.set(rd, pc.wrapping_add(imm_u));",
                  "                self.set(rd, step4.wrapping_add(imm_u));"),
        ],
        why="Off by one instruction in the base of every pc-relative address a "
            "compiler emits.",
    ),
    dict(
        name="BOTH interpreters and the test encoder swap bits 6 and 7 of the C.J offset",
        edits=[
            (DECODE,
             "        | ((half >> 1) & 0x40)\n        | ((half << 1) & 0x80)",
             "        | (half & 0x40)\n        | (half & 0x80)"),
            (REF,
             "    (7, 6),\n    (6, 7),\n",
             "    (7, 7),\n    (6, 6),\n"),
            (LOCKSTEP,
             "        | ((off >> 6) & 1) << 7\n        | ((off >> 7) & 1) << 6",
             "        | ((off >> 6) & 1) << 6\n        | ((off >> 7) & 1) << 7"),
        ],
        why="The specification lays the C.J offset out as "
            "`imm[11|4|9:8|10|6|7|3:1|5]`, with bits 6 and 7 the other way round "
            "from their neighbours. Reading them in order is the natural "
            "misreading, and here it is the same mistake in all three places, so "
            "the lockstep comparison and the encoding census agree throughout. "
            "The jump vectors with a single offset bit set see it, because LLVM "
            "encoded them; the ones at the ends of the range, with every bit "
            "equal, cannot.",
    ),
    dict(
        name="BOTH interpreters accept C.ADDI4SPN with a zero immediate",
        edits=[
            (DECODE,
             "            let imm = c_addi4spn_imm(h);\n            if imm == 0 {\n                return None; // includes the all-zero parcel\n            }\n",
             "            let imm = c_addi4spn_imm(h);\n"),
            (REF,
             "                let imm = gather(h, ADDI4SPN);\n                if imm == 0 {\n                    return Err(RefTrap::Illegal);\n                }\n",
             "                let imm = gather(h, ADDI4SPN);\n"),
        ],
        why="The all-zero parcel is a C.ADDI4SPN with a zero immediate, and the "
            "specification reserves it so that running into zeroed memory traps "
            "at once instead of executing. Accepting it changes nothing about any "
            "valid program, so the compiled programs and the official tests "
            "cannot see it, and the two interpreters agree because both were "
            "changed. The refusal vectors catch it, and so does the census of "
            "legal compressed encodings, which then counts eight more than the "
            "specification allows.",
    ),
    dict(
        name="BOTH interpreters require 32-bit instructions to be four-byte aligned",
        edits=[
            (HART,
             "        if low & 0b11 == 0b11 {\n            let high",
             "        if low & 0b11 == 0b11 {\n            if pc % 4 != 0 {\n                return Err(Trap::MisalignedAccess { pc, addr: pc, width: 4 });\n            }\n            let high"),
            (REF,
             "        let w = first | (self.load(pc.wrapping_add(2), 2)? << 16);",
             "        if pc & 3 != 0 {\n            return Err(RefTrap::Misaligned);\n        }\n        let w = first | (self.load(pc.wrapping_add(2), 2)? << 16);"),
        ],
        why="The RV32IM rule carried over. With the C extension a 32-bit "
            "instruction may start at any even address, and one that follows an "
            "odd number of compressed instructions does. The lockstep gate "
            "notices only through its checks on the generated programs "
            "themselves, not through the comparison: the two interpreters agree, "
            "trapping at the same place, but the programs now run about 34 "
            "instructions each instead of about 200, and the campaign requires "
            "more than 100.",
    ),
]


def run_gate(gate):
    proc = subprocess.run(
        ["cargo", "test", "--release", "--test", gate],
        cwd=REPO,
        env=ENV,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        shell=(os.name == "nt"),
    )
    return proc.returncode == 0


def build_ok():
    proc = subprocess.run(
        ["cargo", "build", "--release", "--tests"],
        cwd=REPO,
        env=ENV,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        shell=(os.name == "nt"),
    )
    return proc.returncode == 0


def apply_edits(mutation):
    """Apply every edit, returning (path, original_bytes) pairs for reverting.

    Originals are captured once per file before anything is written, because a
    mutation may edit the same file more than once and saving the file again
    between edits would capture a half-mutated version as the thing to restore.
    """
    saved = {}
    for rel, _old, _new in mutation["edits"]:
        path = os.path.join(REPO, rel.replace("/", os.sep))
        if path not in saved:
            with open(path, "rb") as handle:
                saved[path] = handle.read()

    try:
        for rel, old, new in mutation["edits"]:
            path = os.path.join(REPO, rel.replace("/", os.sep))
            with open(path, "rb") as handle:
                current = handle.read()
            old_b = old.encode("utf-8")
            if current.count(old_b) != 1:
                raise SystemExit(
                    "anchor matched {} times in {} for {!r}".format(
                        current.count(old_b), rel, mutation["name"]
                    )
                )
            with open(path, "wb") as handle:
                handle.write(current.replace(old_b, new.encode("utf-8")))
    except BaseException:
        revert(list(saved.items()))
        raise

    return list(saved.items())


def revert(saved):
    for path, original in saved:
        with open(path, "wb") as handle:
            handle.write(original)


def main():
    print("checking the baseline")
    baseline = {gate: run_gate(gate) for gate in GATES}
    if not all(baseline.values()):
        print("baseline is not green: {}".format(baseline), file=sys.stderr)
        return 1
    print("baseline green on all {} gates".format(len(GATES)))

    results = []
    for mutation in MUTATIONS:
        saved = apply_edits(mutation)
        try:
            if not build_ok():
                caught = {gate: True for gate in GATES}
                compiles = False
            else:
                compiles = True
                caught = {gate: not run_gate(gate) for gate in GATES}
        finally:
            revert(saved)
        killed = any(caught.values())
        results.append((mutation, killed, caught, compiles))
        marker = "KILLED  " if killed else "SURVIVED"
        by = ", ".join(g for g in GATES if caught[g]) or "nothing"
        print("{}  {}  [{}]".format(marker, mutation["name"], by))

    print("re-checking the tree")
    if not all(run_gate(gate) for gate in GATES):
        print("restore failed, the tree is not green again", file=sys.stderr)
        return 1
    print("restored, green")

    killed_count = sum(1 for _, k, _, _ in results if k)
    lines = [
        "# Mutation evidence",
        "",
        "A test that has never been observed failing is decoration. Each mutation",
        "below was applied to a green tree, the four gates were run separately, and",
        "the tree was reverted and rebuilt green afterwards.",
        "",
        "Regenerate with `python tools/mutations.py`, which does exactly that and",
        "rewrites this file.",
        "",
        "**{} of {} mutations killed.**".format(killed_count, len(results)),
        "",
        "The mutations named BOTH are applied to both interpreters at once. That is",
        "what a misreading of the specification looks like rather than a typo, and the",
        "lockstep comparison is blind to it by construction: two implementations that",
        "are wrong in the same way agree perfectly. Only checks that hold something",
        "from outside the interpreters can see them: the compiled programs, selected",
        "and encoded by LLVM and checked against the same source running on the host;",
        "the official riscv-tests, written by the RISC-V project and encoded by the",
        "GNU assembler; the spec vectors, whose expected values are worked out by hand",
        "from the specification and whose compressed encodings are LLVM's; and the",
        "lockstep gate's checks that are not comparisons, the count of legal",
        "compressed encodings taken from the specification's tables and the check",
        "that generated programs run long enough to mean something. The table is the",
        "argument for keeping every gate: each one misses something another catches.",
        "",
        "| Mutation | " + " | ".join(GATES) + " |",
        "| --- | " + " | ".join(":---:" for _ in GATES) + " |",
    ]
    for mutation, killed, caught, compiles in results:
        cells = " | ".join("caught" if caught[g] else "-" for g in GATES)
        note = "" if compiles else " *(did not compile)*"
        lines.append("| {}{} | {} |".format(mutation["name"], note, cells))
    lines.append("")
    for mutation, killed, caught, compiles in results:
        lines.append("## " + mutation["name"])
        lines.append("")
        lines.append("- **Why it matters:** " + mutation["why"])
        lines.append(
            "- **Verdict:** "
            + ("KILLED" if killed else "SURVIVED, NOT PINNED")
            + (
                ""
                if compiles
                else " (the mutated tree does not compile, so every gate reports it)"
            )
        )
        caught_by = ", ".join("`" + g + "`" for g in GATES if caught[g])
        if killed:
            lines.append("- **Caught by:** " + (caught_by or "the build"))
        lines.append("")
        for rel, old, new in mutation["edits"]:
            lines.append("`{}`".format(rel))
            lines.append("")
            lines.append("```diff")
            for line in old.splitlines():
                lines.append("-" + line)
            for line in new.splitlines():
                lines.append("+" + line)
            lines.append("```")
            lines.append("")

    with open(os.path.join(REPO, "MUTATIONS.md"), "w", encoding="utf-8", newline="\n") as handle:
        handle.write("\n".join(lines))
    print("wrote MUTATIONS.md")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
