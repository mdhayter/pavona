// Copyright Mark Hayter.
// Licensed under the Apache License, Version 2.0, see LICENSE for details.
// SPDX-License-Identifier: Apache-2.0

#ifndef OPENTITAN_SW_DEVICE_LIB_TESTING_TEST_ROM_TEST_ROM_CORE_H_
#define OPENTITAN_SW_DEVICE_LIB_TESTING_TEST_ROM_TEST_ROM_CORE_H_

#include <stdint.h>

/**
 * @file
 * @brief What the test ROM needs from a core other than rv_core_ibex.
 *
 * A top without rv_core_ibex names a library with these functions in its
 * `test_rom_core` attribute (see `pavona_top()`). Without the attribute,
 * `test_rom_core_none.c` is used.
 */

/**
 * Configures the core, for example enables its instruction cache.
 *
 * Called early in the test ROM, after the C runtime is set up and before any
 * peripheral is.
 */
void test_rom_core_init(void);

/**
 * Reads the FPGA bitstream's ID, which host tools use to tell whether the
 * bitstream they want is loaded.
 *
 * @return The ID, or 0 if this isn't an FPGA or the top has no such register.
 */
uint32_t test_rom_core_fpga_info(void);

#endif  // OPENTITAN_SW_DEVICE_LIB_TESTING_TEST_ROM_TEST_ROM_CORE_H_
