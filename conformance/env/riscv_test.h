// The test environment HartBeat runs the official RISC-V ISA tests
// (riscv-software-src/riscv-tests) in, in place of riscv-tests' own env/p.
//
// env/p starts every test in machine mode: it writes CSRs, installs a trap
// vector and drops privilege with mret, and a test reports its result through
// that trap handler. HartBeat has no privileged architecture (no CSRs, no trap
// handler; a trap stops the hart), so none of that can run. This environment
// keeps only what the tests themselves rely on, and keeps the standard result
// convention:
//
//   - a test starts at _start with every register zero;
//   - TESTNUM (gp) holds the number of the case being checked;
//   - at the end, tohost holds 1 if every case passed, or (n << 1) | 1 if
//     case n failed, gp holds the same value, and the test executes ecall,
//     which stops the hart.

#ifndef _ENV_HARTBEAT_H
#define _ENV_HARTBEAT_H

#define RVTEST_RV32U .macro init; .endm
#define RVTEST_RV64U .macro init; .endm
#define RVTEST_RV32M .macro init; .endm

#define TESTNUM gp

#define RVTEST_CODE_BEGIN                                               \
        .section .text.init;                                            \
        .align  6;                                                      \
        .globl _start;                                                  \
_start:                                                                 \
        init;

#define RVTEST_CODE_END                                                 \
        unimp

#define RVTEST_PASS                                                     \
        fence;                                                          \
        li TESTNUM, 1;                                                  \
        la t0, tohost;                                                  \
        sw TESTNUM, 0(t0);                                              \
        ecall

#define RVTEST_FAIL                                                     \
        fence;                                                          \
1:      beqz TESTNUM, 1b;                                               \
        sll TESTNUM, TESTNUM, 1;                                        \
        or TESTNUM, TESTNUM, 1;                                         \
        la t0, tohost;                                                  \
        sw TESTNUM, 0(t0);                                              \
        ecall

#define EXTRA_DATA

#define RVTEST_DATA_BEGIN                                               \
        EXTRA_DATA                                                      \
        .pushsection .tohost,"aw",@progbits;                            \
        .align 6; .global tohost; tohost: .dword 0; .size tohost, 8;    \
        .align 6; .global fromhost; fromhost: .dword 0; .size fromhost, 8; \
        .popsection;                                                    \
        .align 4; .global begin_signature; begin_signature:

#define RVTEST_DATA_END .align 4; .global end_signature; end_signature:

#endif
