// Copyright Mark Hayter.
// Licensed under the Apache License, Version 2.0, see LICENSE for details.
// SPDX-License-Identifier: Apache-2.0

#include <stdbool.h>
#include <stdint.h>

#include "sw/device/lib/base/csr.h"
#include "sw/device/lib/base/macros.h"
#include "sw/device/lib/runtime/log.h"
#include "sw/device/lib/testing/test_framework/check.h"
#include "sw/device/lib/testing/test_framework/ottf_main.h"

/**
 * `minstret` counts every instruction once.
 *
 * Ibex reads and writes the counter while the instruction before may still be
 * in the writeback stage. The snippets differ in what is there: an instruction,
 * nothing after a jump or a flush, or a write to the counter itself. Dummy
 * instructions must not count.
 */

OTTF_DEFINE_TEST_CONFIG();

enum {
  kRounds = 20,
  kMcountinhibitIr = 1 << 2,
  kCpuctrlDummyInstrEn = 1 << 2,
  kCpuctrlDummyInstrMask = 7 << 3,
};

/**
 * Checks how many instructions `minstret` counts from the first of two reads to
 * the second.
 *
 * @param expected_ The snippet's instructions, without the reads.
 * @param snippet_ Assembly, which can change t0 and t1.
 */
#define CHECK_COUNT(expected_, snippet_)                             \
  do {                                                               \
    uint32_t before, after;                                          \
    asm volatile("csrr %0, minstret\n" snippet_                      \
                 "\n"                                                \
                 "csrr %1, minstret\n"                               \
                 : "=&r"(before), "=r"(after)                        \
                 :                                                   \
                 : "t0", "t1", "memory");                            \
    CHECK(after - before == (expected_) + 1, "%d instead of %d: %s", \
          after - before - 1, (expected_), snippet_);                \
  } while (false)

/**
 * Checks the value of a counter after a snippet that starts with a write to it.
 *
 * @param expected_ The value.
 * @param csr_ `minstret` or `minstreth`.
 * @param snippet_ Assembly, which can change t0 and t1.
 */
#define CHECK_VALUE(expected_, csr_, snippet_)                                 \
  do {                                                                         \
    uint32_t value;                                                            \
    asm volatile(snippet_ "\ncsrr %0, " csr_ "\n"                              \
                 : "=r"(value)                                                 \
                 :                                                             \
                 : "t0", "t1", "memory");                                      \
    CHECK(value == (expected_), csr_ " is %d, not %d: %s", value, (expected_), \
          snippet_);                                                           \
  } while (false)

static void check_all(void) {
  CHECK_COUNT(0, "");
  CHECK_COUNT(1, "nop");
  CHECK_COUNT(4, "nop\n nop\n nop\n nop");
  CHECK_COUNT(2, "lw t0, 0(sp)\n lw t1, 0(sp)");
  CHECK_COUNT(1, "div t0, t1, t1");
  // Nothing is in the writeback stage at the second read.
  CHECK_COUNT(1, "j 1f\n nop\n1:");
  CHECK_COUNT(1, "beq zero, zero, 1f\n nop\n1:");
  CHECK_COUNT(1, "fence.i");
  CHECK_COUNT(2, "csrr t0, mie\n csrw mie, t0");

  // The next instruction reads what was written.
  CHECK_VALUE(5, "minstret", "csrwi minstret, 5");
  CHECK_VALUE(6, "minstret", "csrwi minstret, 5\n nop");
  CHECK_VALUE(7, "minstreth", "csrwi minstreth, 7");
  // The other half counts the instruction before the write.
  CHECK_VALUE(1, "minstret", "csrwi minstret, 0\n nop\n csrwi minstreth, 0");
  CHECK_VALUE(8, "minstreth",
              "li t0, -1\n csrwi minstreth, 7\n csrw minstret, t0\n nop\n "
              "csrwi minstret, 0");

  // Bit 2 of mcountinhibit works from the next instruction on.
  CHECK_VALUE(1, "minstret",
              "csrwi minstret, 0\n csrsi mcountinhibit, 4\n nop\n nop");
  CHECK_VALUE(1, "minstret", "csrci mcountinhibit, 4");
}

bool test_main(void) {
  CSR_CLEAR_BITS(CSR_REG_MCOUNTINHIBIT, kMcountinhibitIr);
  uint32_t cpuctrl;
  CSR_READ(CSR_REG_CPUCTRL, &cpuctrl);
  for (int dummies = 0; dummies < 2; ++dummies) {
    LOG_INFO("%s dummy instructions", dummies ? "With" : "Without");
    // As many as possible.
    uint32_t mode =
        cpuctrl & ~(uint32_t)(kCpuctrlDummyInstrEn | kCpuctrlDummyInstrMask);
    CSR_WRITE(CSR_REG_CPUCTRL, dummies ? mode | kCpuctrlDummyInstrEn : mode);
    for (int i = 0; i < kRounds; ++i) {
      check_all();
    }
  }
  CSR_WRITE(CSR_REG_CPUCTRL, cpuctrl);
  return true;
}
