// Copyright Mark Hayter.
// Licensed under the Apache License, Version 2.0, see LICENSE for details.
// SPDX-License-Identifier: Apache-2.0

// Runs one Zcmp instruction with an interrupt somewhere around it. See
// rv_core_ibex_zcmp_irq_test.c, whose `zcmp_run_t` has the offsets below.

  .equ RUN_IN, 0          // s0 to s11, a0, a1, sp, ra before the instruction
  .equ RUN_OUT, 64        // the same after it
  .equ RUN_IRQ, 128       // the same when the trap handler starts
  .equ RUN_MEPC, 192
  .equ RUN_MCAUSE, 196
  .equ RUN_BELOW_SP, 200  // the word just below the stack pointer, then
  .equ RUN_TRAPS, 204
  .equ RUN_START, 208     // up to 64 c.nop before the instruction
  .equ RUN_TIMER, 212     // the timer's control register, or a dummy word
  .equ RUN_MINSTRET, 216  // instructions from the start to `zcmp_done`
  .equ RUN_HOST_SP, 220
  .equ RUN_HOST_MTVEC, 224
  .equ RUN_HOST_MSCRATCH, 228

  .equ MSTATUS_MIE, 1 << 3
  .equ MIE_MTIE, 1 << 7
  .equ MCAUSE_TIMER, (1 << 31) | 7

  // The assembler may not know Zcmp, so the instructions are given as numbers.
  .equ CM_PUSH_RA_S0_S1_16, 0xb862
  .equ CM_POP_RA_S0_S1_16, 0xba62

.macro STORE_REGS base, offset
  .irp n, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11
  sw   s\n, (\offset + 4 * \n)(\base)
  .endr
  sw   a0, (\offset + 48)(\base)
  sw   a1, (\offset + 52)(\base)
  sw   sp, (\offset + 56)(\base)
  sw   ra, (\offset + 60)(\base)
.endm

  .text

  /**
   * void zcmp_run(zcmp_run_t *run)
   *
   * Loads the registers from `in`, starts the timer, runs the instruction and
   * stores the registers in `out`.
   */
  .balign 4
  .global zcmp_run
  .type zcmp_run, @function
zcmp_run:
  addi sp, sp, -64
  STORE_REGS sp, 0
  sw   sp, RUN_HOST_SP(a0)
  la   t0, zcmp_vectors
  ori  t0, t0, 1
  csrrw t0, mtvec, t0
  sw   t0, RUN_HOST_MTVEC(a0)
  csrrw t0, mscratch, a0
  sw   t0, RUN_HOST_MSCRATCH(a0)

  mv   t6, a0
  .irp n, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11
  lw   s\n, (RUN_IN + 4 * \n)(t6)
  .endr
  lw   a0, (RUN_IN + 48)(t6)
  lw   a1, (RUN_IN + 52)(t6)
  lw   sp, (RUN_IN + 56)(t6)
  lw   ra, (RUN_IN + 60)(t6)
  lw   t4, RUN_START(t6)
  lw   t3, RUN_TIMER(t6)
  li   t2, 1
  csrsi mstatus, MSTATUS_MIE
  csrr t5, minstret
  sw   t2, 0(t3)
  jr   t4
  .size zcmp_run, .-zcmp_run

  /**
   * Every run ends here, also after an exception.
   */
  .balign 4
  .global zcmp_done
  .type zcmp_done, @function
zcmp_done:
  csrr t4, minstret
  csrci mstatus, MSTATUS_MIE
  csrr t6, mscratch
  STORE_REGS t6, RUN_OUT
  sub  t4, t4, t5
  sw   t4, RUN_MINSTRET(t6)
  lw   t0, RUN_HOST_MTVEC(t6)
  csrw mtvec, t0
  lw   t0, RUN_HOST_MSCRATCH(t6)
  csrw mscratch, t0
  lw   sp, RUN_HOST_SP(t6)
  .irp n, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11
  lw   s\n, (4 * \n)(sp)
  .endr
  lw   ra, 60(sp)
  addi sp, sp, 64
  ret
  .size zcmp_done, .-zcmp_done

  /**
   * Trap handler. It only changes t0, t1 and t6, which nothing before
   * `zcmp_done` uses once interrupts are on.
   *
   * It uses the stack below the interrupted stack pointer, with Zcmp
   * instructions, as a compiled handler would. After an exception the run is
   * over.
   */
  .balign 4
  .type zcmp_trap, @function
zcmp_trap:
  csrr t6, mscratch
  STORE_REGS t6, RUN_IRQ
  csrr t0, mepc
  sw   t0, RUN_MEPC(t6)
  csrr t1, mcause
  sw   t1, RUN_MCAUSE(t6)
  lw   t0, RUN_TRAPS(t6)
  addi t0, t0, 1
  sw   t0, RUN_TRAPS(t6)
  li   t0, MIE_MTIE
  csrc mie, t0

  li   t0, MCAUSE_TIMER
  bne  t0, t1, .L_exception
  lw   t0, -4(sp)
  sw   t0, RUN_BELOW_SP(t6)
  .2byte CM_PUSH_RA_S0_S1_16
  li   s0, -1
  li   s1, -1
  li   ra, -1
  .2byte CM_POP_RA_S0_S1_16
  mret
.L_exception:
  la   t0, zcmp_done
  csrw mepc, t0
  mret
  .size zcmp_trap, .-zcmp_trap

  /**
   * Ibex only has vectored interrupts, and the table has to be aligned.
   */
  .balign 256
  .type zcmp_vectors, @object
zcmp_vectors:
  .option push
  .option norvc
  .rept 32
  j    zcmp_trap
  .endr
  .option pop
  .size zcmp_vectors, .-zcmp_vectors

  /**
   * The instructions, each after 64 c.nop. cm.popret and cm.popretz return to
   * the label after them.
   */
.macro ZCMP_CASE name, encoding
  .balign 4
  .option push
  .option rvc
  .type zcmp_\name, @function
zcmp_\name:
  .rept 64
  c.nop
  .endr
  .global zcmp_\name\()_insn
zcmp_\name\()_insn:
  .2byte \encoding
  .global zcmp_\name\()_next
zcmp_\name\()_next:
  j    zcmp_done
  .size zcmp_\name, .-zcmp_\name
  .option pop
.endm

  ZCMP_CASE nop, 0x0001           // c.nop, to compare `minstret` with
  ZCMP_CASE push, 0xb8f2          // cm.push {ra, s0-s11}, -64
  ZCMP_CASE pop, 0xbaf2           // cm.pop {ra, s0-s11}, 64
  ZCMP_CASE popret, 0xbef2        // cm.popret {ra, s0-s11}, 64
  ZCMP_CASE popretz, 0xbcf2       // cm.popretz {ra, s0-s11}, 64
  ZCMP_CASE mva01s, 0xac66        // cm.mva01s s0, s1
  ZCMP_CASE mvsa01, 0xad2e        // cm.mvsa01 s2, s3
  ZCMP_CASE reserved_mvsa01, 0xac22  // cm.mvsa01 s0, s0
  ZCMP_CASE reserved_push, 0xb832    // cm.push with register list 3
