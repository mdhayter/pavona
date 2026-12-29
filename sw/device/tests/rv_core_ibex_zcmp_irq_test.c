// Copyright Mark Hayter.
// Licensed under the Apache License, Version 2.0, see LICENSE for details.
// SPDX-License-Identifier: Apache-2.0

#include <assert.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "hw/top/dt/api.h"       // Generated
#include "hw/top/dt/rv_timer.h"  // Generated
#include "sw/device/lib/base/csr.h"
#include "sw/device/lib/base/macros.h"
#include "sw/device/lib/base/memory.h"
#include "sw/device/lib/dif/dif_rv_timer.h"
#include "sw/device/lib/runtime/log.h"
#include "sw/device/lib/testing/test_framework/check.h"
#include "sw/device/lib/testing/test_framework/ottf_main.h"

#include "hw/top/rv_timer_regs.h"  // Generated

/**
 * Interrupts in the middle of Zcmp instructions.
 *
 * Ibex turns a Zcmp instruction into several simpler ones. An interrupt between
 * two of them makes the instruction start again after the handler, so it must
 * not come once the stack pointer has changed, nor may a handler see only one
 * of the two moves of `cm.mva01s` and `cm.mvsa01`.
 *
 * The timer interrupt comes a little later in each run, until it comes after
 * the instruction. All of it is done with and without dummy instructions.
 */

OTTF_DEFINE_TEST_CONFIG();

enum {
  kHart = 0,
  kComparator = 0,
  // c.nop instructions before the instruction, so that even an interrupt which
  // takes long to arrive can come before it. Dummy instructions make them take
  // much longer, so that fewer are enough.
  kNops = 64,
  kNopsWithDummies = 12,
  // How many of them each number of ticks is tried with. They move the
  // instruction against the timer, whose clock can be four times slower than
  // the core's.
  kPhases = 5,
  kMaxTicks = 200,
  // Words that a push or pop of all registers moves, and by how many words it
  // changes the stack pointer.
  kFrameRegs = 13,
  kFrameWords = 16,
  kStackWords = 64,
  // The stack pointer at the start, as an index into the stack.
  kStackStart = 32,
  // Interrupts are off after the first two instructions of `zcmp_done`.
  kDoneBytes = 8,
  kMieMtie = 1 << 7,
  kMcauseTimer = (int)0x80000007,
  kMcauseIllegal = 2,
  kCpuctrlDummyInstrEn = 1 << 2,
  kCpuctrlDummyInstrMask = 7 << 3,
  kMcountinhibitIr = 1 << 2,
};

typedef struct regs {
  uint32_t s[12];
  uint32_t a[2];
  uint32_t sp;
  uint32_t ra;
} regs_t;

// The assembly code has the same offsets.
typedef struct zcmp_run {
  regs_t in;
  regs_t out;
  regs_t irq;
  uint32_t mepc;
  uint32_t mcause;
  uint32_t below_sp;
  uint32_t traps;
  uint32_t start;
  uint32_t timer;
  uint32_t minstret;
  uint32_t host[3];
} zcmp_run_t;
static_assert(offsetof(zcmp_run_t, mepc) == 192, "Offset in assembly");
static_assert(offsetof(zcmp_run_t, minstret) == 216, "Offset in assembly");
static_assert(sizeof(zcmp_run_t) == 232, "Offset in assembly");

void zcmp_run(zcmp_run_t *run);
extern const char zcmp_done[];

typedef enum zcmp_kind {
  kZcmpKindNop,
  kZcmpKindPush,
  kZcmpKindPop,
  kZcmpKindPopret,
  kZcmpKindPopretz,
  kZcmpKindMva01s,
  kZcmpKindMvsa01,
  kZcmpKindReserved,
} zcmp_kind_t;

typedef struct zcmp_case {
  const char *name;
  zcmp_kind_t kind;
  const char *insn;
  const char *next;
} zcmp_case_t;

#define ZCMP_LABELS(name_) \
  extern const char zcmp_##name_##_insn[], zcmp_##name_##_next[]
ZCMP_LABELS(nop);
ZCMP_LABELS(push);
ZCMP_LABELS(pop);
ZCMP_LABELS(popret);
ZCMP_LABELS(popretz);
ZCMP_LABELS(mva01s);
ZCMP_LABELS(mvsa01);
ZCMP_LABELS(reserved_mvsa01);
ZCMP_LABELS(reserved_push);

#define ZCMP_CASE(name_, kind_) \
  {#name_, kind_, zcmp_##name_##_insn, zcmp_##name_##_next}
static const zcmp_case_t kNopCase = ZCMP_CASE(nop, kZcmpKindNop);
static const zcmp_case_t kCases[] = {
    ZCMP_CASE(push, kZcmpKindPush),     ZCMP_CASE(pop, kZcmpKindPop),
    ZCMP_CASE(popret, kZcmpKindPopret), ZCMP_CASE(popretz, kZcmpKindPopretz),
    ZCMP_CASE(mva01s, kZcmpKindMva01s), ZCMP_CASE(mvsa01, kZcmpKindMvsa01),
};
static const zcmp_case_t kReservedCases[] = {
    ZCMP_CASE(reserved_mvsa01, kZcmpKindReserved),
    ZCMP_CASE(reserved_push, kZcmpKindReserved),
};

static dif_rv_timer_t timer;
static uint32_t timer_ctrl;
static uint32_t no_timer;
static zcmp_run_t run;
static uint32_t stack[kStackWords] __attribute__((aligned(16)));

static bool is_pop(zcmp_kind_t kind) {
  return kind == kZcmpKindPop || kind == kZcmpKindPopret ||
         kind == kZcmpKindPopretz;
}

/**
 * Compares registers. Returns the number of the first that differs, in the
 * order of `regs_t`, or -1.
 */
static int regs_differ(const regs_t *a, const regs_t *b) {
  const uint32_t *x = (const uint32_t *)a;
  const uint32_t *y = (const uint32_t *)b;
  for (int i = 0; i < (int)(sizeof(regs_t) / sizeof(uint32_t)); ++i) {
    if (x[i] != y[i]) {
      return i;
    }
  }
  return -1;
}

/**
 * Runs the instruction `nops` c.nop after the start, with an interrupt when the
 * timer has counted to `ticks`, or without one if that is 0.
 *
 * Fills in the registers that are expected after the instruction.
 */
static void run_case(const zcmp_case_t *test, uint32_t ticks, uint32_t nops,
                     regs_t *expected) {
  run = (zcmp_run_t){0};
  for (uint32_t i = 0; i < ARRAYSIZE(run.in.s); ++i) {
    run.in.s[i] = 0x51000000 + i;
  }
  run.in.a[0] = 0xa0000000;
  run.in.a[1] = 0xa0000001;
  run.in.sp = (uint32_t)&stack[kStackStart];
  run.in.ra = 0x7a000000;
  for (uint32_t i = 0; i < kStackWords; ++i) {
    stack[i] = 0x57000000 + i;
  }
  uint32_t *saved = &stack[kStackStart + kFrameWords - kFrameRegs];
  if (is_pop(test->kind)) {
    saved[0] = (uint32_t)test->next;
  }

  *expected = run.in;
  switch (test->kind) {
    case kZcmpKindPush:
      expected->sp -= kFrameWords * sizeof(uint32_t);
      break;
    case kZcmpKindPopretz:
      expected->a[0] = 0;
      OT_FALLTHROUGH_INTENDED;
    case kZcmpKindPop:
    case kZcmpKindPopret:
      expected->sp += kFrameWords * sizeof(uint32_t);
      expected->ra = saved[0];
      for (uint32_t i = 0; i < ARRAYSIZE(expected->s); ++i) {
        expected->s[i] = saved[1 + i];
      }
      break;
    case kZcmpKindMva01s:
      expected->a[0] = run.in.s[0];
      expected->a[1] = run.in.s[1];
      break;
    case kZcmpKindMvsa01:
      expected->s[2] = run.in.a[0];
      expected->s[3] = run.in.a[1];
      break;
    default:
      break;
  }

  run.start = (uint32_t)test->insn - nops * 2;
  run.timer = (uint32_t)&no_timer;
  if (ticks != 0) {
    CHECK_DIF_OK(
        dif_rv_timer_counter_set_enabled(&timer, kHart, kDifToggleDisabled));
    CHECK_DIF_OK(dif_rv_timer_counter_write(&timer, kHart, 0));
    CHECK_DIF_OK(dif_rv_timer_arm(&timer, kHart, kComparator, ticks));
    CHECK_DIF_OK(dif_rv_timer_irq_acknowledge(
        &timer, kDtRvTimerIrqTimerExpiredHart0Timer0));
    run.timer = timer_ctrl;
  }

  uint32_t mie;
  CSR_READ(CSR_REG_MIE, &mie);
  CSR_WRITE(CSR_REG_MIE, ticks != 0 ? kMieMtie : 0);
  zcmp_run(&run);
  CSR_WRITE(CSR_REG_MIE, mie);
}

/**
 * Checks the registers and the stack after the instruction.
 */
static void check_result(const zcmp_case_t *test, const regs_t *expected) {
  int reg = regs_differ(&run.out, expected);
  CHECK(reg < 0, "%s: register %d is 0x%x, not 0x%x (mepc 0x%x)", test->name,
        reg, ((uint32_t *)&run.out)[reg], ((const uint32_t *)expected)[reg],
        run.mepc);
  if (test->kind == kZcmpKindPush) {
    const uint32_t *saved = &stack[kStackStart - kFrameRegs];
    CHECK(saved[0] == run.in.ra);
    for (uint32_t i = 0; i < ARRAYSIZE(run.in.s); ++i) {
      CHECK(saved[1 + i] == run.in.s[i], "push: s%d is 0x%x on the stack", i,
            saved[1 + i]);
    }
  }
}

/**
 * Checks what the handler saw when the instruction is to start again.
 */
static void check_restart(const zcmp_case_t *test) {
  regs_t seen = run.irq;
  if (is_pop(test->kind)) {
    // A part of the registers may be loaded already.
    memcpy(seen.s, run.in.s, sizeof(seen.s));
    seen.ra = run.in.ra;
  }
  int reg = regs_differ(&seen, &run.in);
  CHECK(reg < 0, "%s: starts again with register %d 0x%x, not 0x%x", test->name,
        reg, ((uint32_t *)&seen)[reg], ((uint32_t *)&run.in)[reg]);
}

/**
 * Moves the interrupt over the instruction.
 *
 * The instruction counts once in `minstret` also if it starts again: the count
 * without the c.nop instructions is the same as with an interrupt before it.
 * Dummy instructions are counted too, so this is only checked without them.
 */
static void sweep(const zcmp_case_t *test, bool dummies) {
  uint32_t nops = dummies ? kNopsWithDummies : kNops;
  uint32_t before = 0, restarts = 0, partial = 0, after = 0, count = 0;
  regs_t expected;
  for (uint32_t ticks = 1; after < kPhases; ++ticks) {
    CHECK(ticks < kMaxTicks, "%s: the interrupt is always early", test->name);
    after = 0;
    for (uint32_t phase = 0; phase < kPhases; ++phase) {
      run_case(test, ticks, nops - phase, &expected);
      if (run.traps == 0) {
        ++after;
      } else {
        CHECK(run.mcause == (uint32_t)kMcauseTimer,
              "%s: exception 0x%x at 0x%x", test->name, run.mcause, run.mepc);
        CHECK(run.traps == 1);
        if (run.mepc == (uint32_t)test->insn) {
          ++restarts;
          check_restart(test);
          CHECK(dummies || run.minstret - (nops - phase) == count,
                "%s: minstret counts %d, not %d", test->name,
                run.minstret - (nops - phase), count);
          // The first register that a push stores is just below the stack
          // pointer.
          partial += run.below_sp == run.in.s[11];
        } else if (run.mepc != (uint32_t)test->next &&
                   run.mepc - (uint32_t)zcmp_done > kDoneBytes) {
          ++before;
          count = run.minstret - (nops - phase);
        } else {
          ++after;
          int reg = regs_differ(&run.irq, &expected);
          CHECK(reg < 0, "%s: register %d is 0x%x after it", test->name, reg,
                ((uint32_t *)&run.irq)[reg]);
        }
      }
      check_result(test, &expected);
    }
  }
  LOG_INFO("%s: %d interrupts before it, %d at it", test->name, before,
           restarts);
  // With dummy instructions, chance decides where the interrupt comes.
  CHECK(dummies || (before > 0 && restarts > 0));
  CHECK(test->kind != kZcmpKindPush || partial > 0, "No push was interrupted");
}

/**
 * Each instruction counts once in `minstret`, however many steps it has.
 */
static void check_minstret(void) {
  regs_t expected;
  run_case(&kNopCase, 0, 0, &expected);
  uint32_t one = run.minstret;
  for (size_t i = 0; i < ARRAYSIZE(kCases); ++i) {
    run_case(&kCases[i], 0, 0, &expected);
    CHECK(run.traps == 0);
    check_result(&kCases[i], &expected);
    CHECK(run.minstret == one, "%s: minstret counts %d, not %d", kCases[i].name,
          run.minstret, one);
  }
}

/**
 * Reserved encodings are illegal, and change nothing.
 */
static void check_reserved(void) {
  regs_t expected;
  for (size_t i = 0; i < ARRAYSIZE(kReservedCases); ++i) {
    const zcmp_case_t *test = &kReservedCases[i];
    run_case(test, 0, 0, &expected);
    CHECK(run.traps == 1, "%s: no exception", test->name);
    CHECK(run.mcause == kMcauseIllegal && run.mepc == (uint32_t)test->insn);
    check_result(test, &expected);
  }
}

bool test_main(void) {
  dt_rv_timer_t dt = (dt_rv_timer_t)0;
  CHECK_DIF_OK(dif_rv_timer_init_from_dt(dt, &timer));
  CHECK_DIF_OK(dif_rv_timer_reset(&timer));
  CHECK_DIF_OK(dif_rv_timer_set_tick_params(
      &timer, kHart,
      (dif_rv_timer_tick_params_t){.prescale = 0, .tick_step = 1}));
  CHECK_DIF_OK(dif_rv_timer_irq_set_enabled(
      &timer, kDtRvTimerIrqTimerExpiredHart0Timer0, kDifToggleEnabled));
  timer_ctrl = dt_rv_timer_primary_reg_block(dt) + RV_TIMER_CTRL_REG_OFFSET;

  CSR_CLEAR_BITS(CSR_REG_MCOUNTINHIBIT, kMcountinhibitIr);
  uint32_t cpuctrl;
  CSR_READ(CSR_REG_CPUCTRL, &cpuctrl);
  uint32_t no_dummies = cpuctrl & ~(uint32_t)kCpuctrlDummyInstrEn;

  CSR_WRITE(CSR_REG_CPUCTRL, no_dummies);
  check_reserved();
  check_minstret();

  for (int dummies = 0; dummies < 2; ++dummies) {
    LOG_INFO("Dummy instructions: %d", dummies);
    // As many dummy instructions as possible: the mask is 0.
    CSR_WRITE(CSR_REG_CPUCTRL,
              dummies ? (cpuctrl & ~(uint32_t)kCpuctrlDummyInstrMask) |
                            kCpuctrlDummyInstrEn
                      : no_dummies);
    for (size_t i = 0; i < ARRAYSIZE(kCases); ++i) {
      sweep(&kCases[i], dummies != 0);
    }
  }
  CSR_WRITE(CSR_REG_CPUCTRL, cpuctrl);
  return true;
}
