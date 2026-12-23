// Copyright lowRISC contributors (OpenTitan project).
// Copyright Mark Hayter.
// Licensed under the Apache License, Version 2.0, see LICENSE for details.
// SPDX-License-Identifier: Apache-2.0

#include "sw/device/lib/coverage/api_asm.h"

/**
 * OTTF Interrupt Vector.
 */

  .section .vectors, "ax"
  .option push

  // Disable RISC-V instruction compression: we need all instructions to
  // be exactly word wide in the interrupt vector.
  .option norvc

  // Disable RISC-V linker relaxation, as it can compress instructions at
  // link-time, which we also really don't want.
  .option norelax

  /**
   * `_ottf_interrupt_vector` is an ibex-compatible interrupt vector.
   *
   * Interrupt vectors in Ibex have 32 4-byte entries for 32 possible interrupts.
   * The vector must be 256-byte aligned, as Ibex's vectoring mechanism requires
   * that.
   *
   * Only the following will be used by Ibex:
   * - Exception Handler (Entry 0)
   * - Machine Software Interrupt Handler (Entry 3)
   * - Machine Timer Interrupt Handler (Entry 7)
   * - Machine External Interrupt Handler (Entry 11)
   * - Vendor Interrupt Handlers (Entries 16-31)
   *
   * More information about Ibex's interrupts can be found here:
   *   https://ibex-core.readthedocs.io/en/latest/03_reference/exception_interrupts.html
   */
  .balign 256
  .global _ottf_interrupt_vector
  .type _ottf_interrupt_vector, @function
_ottf_interrupt_vector:
  // RISC-V Standard (Vectored) Interrupt Handlers:

  // Exception and User Software Interrupt Handler.
  j handler_exception
  // Supervisor Software Interrupt Handler.
  unimp
  // Reserved.
  unimp
  // Machine Software Interrupt Handler.
  j handler_irq_software

  // User Timer Interrupt Handler.
  unimp
  // Supervisor Timer Interrupt Handler.
  unimp
  // Reserved.
  unimp
  // Machine Timer Interrupt Handler.
  j handler_irq_timer

  // User External Interrupt Handler.
  unimp
  // Supervisor External Interrupt Handler.
  unimp
  // Reserved.
  unimp
  // Machine External Interrupt Handler.
  j handler_irq_external

  // Reserved.
  unimp
  unimp
  unimp
  unimp

  // Vendor Interrupt Handlers:

  // On Ibex, interrupt IDs 16-30 are for "fast" interrupts.
  .rept 15
  unimp
  .endr

  // On Ibex, interrupt ID 31 is for non-maskable interrupts
  j handler_irq_internal

  // Set size so vector can be disassembled.
  .size _ottf_interrupt_vector, .-_ottf_interrupt_vector

  .option pop

  /**
   * The single trap entry (direct mode) for a core without vectored mode.
   *
   * `_ottf_start` finds out if the core needs it; Ibex doesn't. Goes to the same
   * handlers as the vectors above. The handlers save every register they use, so
   * t0 is restored before the jump.
   */
  .balign 128
  .global _ottf_directmode_entry
  .type _ottf_directmode_entry, @function
_ottf_directmode_entry:
  csrw mscratch, t0
  csrr t0, mcause
  bgez t0, .L_exception
  // An interrupt: drop the interrupt bit, leaving twice the ID.
  slli t0, t0, 1
  addi t0, t0, -(2 * 3)
  beqz t0, .L_irq_software
  addi t0, t0, -(2 * (7 - 3))
  beqz t0, .L_irq_timer
  addi t0, t0, -(2 * (11 - 7))
  beqz t0, .L_irq_external
  // Any other interrupt, as in the vectors above.
  unimp
.L_exception:
  csrr t0, mscratch
  j handler_exception
.L_irq_software:
  csrr t0, mscratch
  j handler_irq_software
.L_irq_timer:
  csrr t0, mscratch
  j handler_irq_timer
.L_irq_external:
  csrr t0, mscratch
  j handler_irq_external
  .size _ottf_directmode_entry, .-_ottf_directmode_entry

// -----------------------------------------------------------------------------

/**
 * OTTF runtime initialization code.
 */

  /**
   * NOTE: The "ax" flag below is necessary to ensure that this section
   * is allocated executable space in ROM by the linker.
   */
  .section .crt, "ax"

  /**
   * Entry point.
   *
   * This symbol is jumped to from the test ROM or ROM using the
   * `entry_point` field of the manifest.
   */
  .balign 4
  .global _ottf_start
  .type _ottf_start, @function
_ottf_start:
  /**
   * Set up the global pointer `gp`.
   *
   * Linker relaxations are disabled until the global pointer is setup below,
   * because otherwise some sequences may be turned into `gp`-relative
   * sequences, which is incorrect when `gp` is not initialized.
   */
  .option push
  .option norelax
  la gp, __global_pointer$
  .option pop

  /**
   * Set up the stack pointer.
   *
   * In RISC-V, the stack grows downwards, so we load the address of the highest
   * word in the stack into sp.
   *
   * If an exception fires, the handler is conventionaly only allowed to clobber
   * memory at addresses below `sp`.
   */
  la   sp, _stack_end

  /**
   * Set well-defined interrupt/exception handlers.
   *
   * The lowest two bits should be `0b01` to ensure we use vectored interrupts.
   * `mtvec` only ever reads back a mode that the core has, so if the lowest bit
   * doesn't stay set, use the entry for direct mode.
   */
  la   t0, (_ottf_interrupt_vector + 1)
  csrw mtvec, t0
  csrr t0, mtvec
  andi t0, t0, 1
  bnez t0, .L_mtvec_done
  la   t0, _ottf_directmode_entry
  csrw mtvec, t0
.L_mtvec_done:

  /**
   * Setup C Runtime
   */

  /**
   * Initialize the `.data` section in RAM from Flash.
   */
  la   a0, _data_start
  la   a1, _data_end
  la   a2, _data_init_start
  call crt_section_copy

  /**
   * Initialize the `.bss` section.
   *
   * We do this despite zeroing all of SRAM above, so that we still zero `.bss`
   * once we've enabled SRAM scrambling.
   */
  la   a0, _bss_start
  la   a1, _bss_end
  call crt_section_clear

  COVERAGE_ASM_INIT()

 /**
  * Jump into the OTTF C entry point.
  */
  tail _ottf_main
  .size _ottf_start, .-_ottf_start
