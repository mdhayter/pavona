// Copyright lowRISC contributors (OpenTitan project).
// Copyright Mark Hayter.
// Licensed under the Apache License, Version 2.0, see LICENSE for details.
// SPDX-License-Identifier: Apache-2.0

use anyhow::{Context, Result, bail};

use crate::app::TransportWrapper;
use crate::io::jtag::{JtagParams, JtagTap};

// The rstmgr's base address, register offsets and fields come from the selected top.

/// Returns the addresses of rstmgr registers `regs` (`CPU_INFO`) in the transport's top.
fn rstmgr_reg_addrs<const N: usize>(
    transport: &TransportWrapper,
    regs: [&str; N],
) -> Result<[u32; N]> {
    let top = transport.top()?;
    let base = top.base_addr("rstmgr_aon")?;
    let base32 = u32::try_from(base).ok();
    let mut addrs = [0u32; N];
    for (addr, reg) in addrs.iter_mut().zip(regs) {
        let offset = top.register_offset("rstmgr", reg)?;
        *addr = base32
            .and_then(|base| base.checked_add(offset))
            .with_context(|| format!("rstmgr {reg} (base {base:#x}) is not a 32-bit address"))?;
    }
    Ok(addrs)
}

/// Reads out CPU crashdump info over JTAG.
///
/// Assumes we are already in a TEST_UNLOCKED* state, and TAP straps are cleared.
pub fn read_cpu_crashdump_data(
    transport: &TransportWrapper,
    jtag_params: &JtagParams,
) -> Result<()> {
    let [cpu_regwen, cpu_info_attr, cpu_info_ctrl, cpu_info] = rstmgr_reg_addrs(
        transport,
        ["CPU_REGWEN", "CPU_INFO_ATTR", "CPU_INFO_CTRL", "CPU_INFO"],
    )?;
    let top = transport.top()?;
    let regwen_en = top.field_mask("rstmgr", "CPU_REGWEN", "EN")?;
    let ctrl_en = top.field_mask("rstmgr", "CPU_INFO_CTRL", "EN")?;
    let ctrl_index = top.field("rstmgr", "CPU_INFO_CTRL", "INDEX")?;
    transport.pin_strapping("PINMUX_TAP_RISCV")?.apply()?;
    let mut jtag = jtag_params.create(transport)?.connect(JtagTap::RiscvTap)?;

    // Read out CPU crashdump info.
    let mut buf = [0u32];

    // Make sure that CPU_INFO is writable.
    jtag.read_memory32(cpu_regwen, &mut buf)?;
    if buf[0] & regwen_en == 0 {
        bail!("CPU_REGWEN.EN is 0, cannot read CPU crash dump.");
    }

    let mut cpu_crashdump_info = [0u32; 16];
    jtag.read_memory32(cpu_info_attr, &mut buf)?;
    let len = buf[0];
    log::info!("CPU Crash Dump Info ({:?} words):", len);
    for i in 0..len {
        jtag.write_memory32(cpu_info_ctrl, &[ctrl_index.emplace(i) | ctrl_en])?;
        jtag.read_memory32(cpu_info, &mut buf)?;
        cpu_crashdump_info[i as usize] = buf[0];
    }
    log::info!("  Current MTVAL         = 0x{:x?}", cpu_crashdump_info[0]);
    log::info!("  Current MPEC          = 0x{:x?}", cpu_crashdump_info[1]);
    log::info!("  Last Data Access Addr = 0x{:x?}", cpu_crashdump_info[2]);
    log::info!("  Next PC               = 0x{:x?}", cpu_crashdump_info[3]);
    log::info!("  PC                    = 0x{:x?}", cpu_crashdump_info[4]);
    log::info!("  Previous MTVAL        = 0x{:x?}", cpu_crashdump_info[5]);
    log::info!("  Previous MPEC         = 0x{:x?}", cpu_crashdump_info[6]);
    log::info!("  Double Fault          = 0x{:x?}", cpu_crashdump_info[7]);

    transport.pin_strapping("PINMUX_TAP_RISCV")?.remove()?;
    jtag.disconnect()?;

    Ok(())
}

/// Reads out alert crashdump info over JTAG.
///
/// Assumes we are already in a TEST_UNLOCKED* state, and TAP straps are cleared.
pub fn read_alert_crashdump_data(
    transport: &TransportWrapper,
    jtag_params: &JtagParams,
) -> Result<()> {
    let [alert_info_attr, alert_info_ctrl, alert_info] = rstmgr_reg_addrs(
        transport,
        ["ALERT_INFO_ATTR", "ALERT_INFO_CTRL", "ALERT_INFO"],
    )?;
    let top = transport.top()?;
    let ctrl_en = top.field_mask("rstmgr", "ALERT_INFO_CTRL", "EN")?;
    let ctrl_index = top.field("rstmgr", "ALERT_INFO_CTRL", "INDEX")?;
    transport.pin_strapping("PINMUX_TAP_RISCV")?.apply()?;
    let mut jtag = jtag_params.create(transport)?.connect(JtagTap::RiscvTap)?;

    let mut buf = [0u32];
    jtag.read_memory32(alert_info_attr, &mut buf)?;
    let len = buf[0];
    log::info!("Alert Crash Dump Info ({:?} words):", len);
    for i in 0..len {
        jtag.write_memory32(alert_info_ctrl, &[ctrl_index.emplace(i) | ctrl_en])?;
        jtag.read_memory32(alert_info, &mut buf)?;
        log::info!("  Word {:?} = 0x{:x?}", i, buf[0]);
    }

    transport.pin_strapping("PINMUX_TAP_RISCV")?.remove()?;
    jtag.disconnect()?;

    Ok(())
}

/// Reads out reset reason over JTAG.
///
/// Assumes we are already in a TEST_UNLOCKED* state, and TAP straps are cleared.
pub fn read_reset_reason(transport: &TransportWrapper, jtag_params: &JtagParams) -> Result<()> {
    let top = transport.top()?;
    let [reset_info] = rstmgr_reg_addrs(transport, ["RESET_INFO"])?;
    transport.pin_strapping("PINMUX_TAP_RISCV")?.apply()?;
    let mut jtag = jtag_params.create(transport)?.connect(JtagTap::RiscvTap)?;

    let mut buf = [0u32];
    jtag.read_memory32(reset_info, &mut buf)?;
    let reset_reason = buf[0];

    // The reset causes of the top, in RESET_INFO bit order.
    let mut causes: Vec<_> = top.rstmgr()?.reset_info.iter().collect();
    causes.sort_by_key(|&(_, bit)| bit);
    log::info!("Reset Reasons:");
    for (name, bit) in causes {
        log::info!("  {name:<26} = {:?}", (reset_reason & (1 << bit)) != 0);
    }

    transport.pin_strapping("PINMUX_TAP_RISCV")?.remove()?;
    jtag.disconnect()?;

    Ok(())
}
