// Copyright lowRISC contributors (OpenTitan project).
// Copyright Mark Hayter.
// Licensed under the Apache License, Version 2.0, see LICENSE for details.
// SPDX-License-Identifier: Apache-2.0

#include <assert.h>
#include <stdbool.h>

#include "hw/top/dt/rv_core_ibex.h"
#include "sw/device/lib/arch/device.h"

#include "hw/top/rv_core_ibex_regs.h"

// Use the first dt_rv_core_ibex_t enum, i.e. the first Ibex core instance.
static const dt_rv_core_ibex_t kRvCoreIbexDt = (dt_rv_core_ibex_t)0;
static_assert(kDtRvCoreIbexCount == 1, "Only single core tops are supported");

static inline uintptr_t rv_core_ibex_base(void) {
  return (uintptr_t)dt_rv_core_ibex_primary_reg_block(kRvCoreIbexDt);
}

/**
 * Device-specific symbol definitions for the DV simulation device.
 */

const device_type_t kDeviceType = kDeviceSimDV;

// TODO: DV testbench completely randomizes these. Need to add code to
// retrieve these from a preloaded memory location set by the testbench.

// Meanwhile, use the design frequencies from the top's description: the CPU
// clock, the IO clock as the high-speed peripheral clock, and the UART's clock
// as the peripheral clock.
static_assert(OPENTITAN_RV_CORE_IBEX_CLOCK_FREQ_HZ % (1000 * 1000) == 0,
              "The CPU clock must be a whole number of MHz");
const uint64_t kClockFreqCpuMhz =
    OPENTITAN_RV_CORE_IBEX_CLOCK_FREQ_HZ / (1000 * 1000);

const uint64_t kClockFreqHiSpeedPeripheralHz = OPENTITAN_CLOCK_IO_FREQ_HZ;

const uint64_t kClockFreqPeripheralHz = OPENTITAN_UART0_CLOCK_FREQ_HZ;

#ifdef OPENTITAN_CLOCK_USB_FREQ_HZ
const uint64_t kClockFreqUsbHz = OPENTITAN_CLOCK_USB_FREQ_HZ;
#endif

const uint64_t kClockFreqAonHz = OPENTITAN_CLOCK_AON_FREQ_HZ;

uint64_t to_cpu_cycles(uint64_t usec) { return usec * kClockFreqCpuMhz; }

const uint64_t kClockFreqCpuHz = kClockFreqCpuMhz * 1000 * 1000;

const uint64_t kUartBaudrate = 1 * 1000 * 1000;  // 1Mbps

const uint32_t kUartNCOValue =
    CALCULATE_UART_NCO(kUartBaudrate, kClockFreqPeripheralHz);

const uint32_t kUartBaud115K =
    CALCULATE_UART_NCO(115200, kClockFreqPeripheralHz);
const uint32_t kUartBaud230K =
    CALCULATE_UART_NCO(115200 * 2, kClockFreqPeripheralHz);
const uint32_t kUartBaud460K =
    CALCULATE_UART_NCO(115200 * 4, kClockFreqPeripheralHz);
const uint32_t kUartBaud921K =
    CALCULATE_UART_NCO(115200 * 8, kClockFreqPeripheralHz);
const uint32_t kUartBaud1M33 =
    CALCULATE_UART_NCO(1333333, kClockFreqPeripheralHz);
const uint32_t kUartBaud1M50 =
    CALCULATE_UART_NCO(1500000, kClockFreqPeripheralHz);

const uint32_t kAstCheckPollCpuCycles =
    CALCULATE_AST_CHECK_POLL_CPU_CYCLES(kClockFreqCpuHz);

uintptr_t device_test_status_address(void) {
  return rv_core_ibex_base() + RV_CORE_IBEX_DV_SIM_WINDOW_REG_OFFSET;
}

uintptr_t device_log_bypass_uart_address(void) {
  return rv_core_ibex_base() + RV_CORE_IBEX_DV_SIM_WINDOW_REG_OFFSET + 0x04;
}
