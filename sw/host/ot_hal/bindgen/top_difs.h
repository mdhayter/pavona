// Copyright Mark Hayter.
// Licensed under the Apache License, Version 2.0, see LICENSE for details.
// SPDX-License-Identifier: Apache-2.0

#ifndef OPENTITAN_SW_HOST_OT_HAL_BINDGEN_TOP_DIFS_H_
#define OPENTITAN_SW_HOST_OT_HAL_BINDGEN_TOP_DIFS_H_

// The per-top definitions that the `ot_hal_<top>_test`s check the top
// descriptions against.

#include "sw/device/lib/dif/dif_rstmgr.h"

#include "hw/top/alert_handler_regs.h"  // Generated.
#include "hw/top/clkmgr_regs.h"         // Generated.
#include "hw/top/gpio_regs.h"           // Generated.
#include "hw/top/otp_ctrl_regs.h"       // Generated.
#include "hw/top/pinmux_regs.h"         // Generated.
#include "hw/top/pwrmgr_regs.h"         // Generated.
#include "hw/top/rstmgr_regs.h"         // Generated.

// Blocks that not every cross-checked top has.
#if __has_include("hw/top/flash_ctrl_regs.h")
#include "hw/top/flash_ctrl_regs.h"  // Generated.
#endif
#if __has_include("hw/top/pwm_regs.h")
#include "hw/top/pwm_regs.h"  // Generated.
#endif
#if __has_include("hw/top/sensor_ctrl_regs.h")
#include "hw/top/sensor_ctrl_regs.h"  // Generated.
#endif

#endif  // OPENTITAN_SW_HOST_OT_HAL_BINDGEN_TOP_DIFS_H_
