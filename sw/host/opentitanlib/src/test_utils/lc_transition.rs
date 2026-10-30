// Copyright lowRISC contributors (OpenTitan project).
// Copyright Mark Hayter.
// Licensed under the Apache License, Version 2.0, see LICENSE for details.
// SPDX-License-Identifier: Apache-2.0

use std::iter;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use ot_hal::dif::lc_ctrl::{
    DifLcCtrlState, LcCtrlReg, LcCtrlStatus, LcCtrlTransitionCmd, LcCtrlTransitionCtrl,
};
use ot_hal::top::TopDescription;
use ot_hal::util::multibits::MultiBitBool8;

use crate::app::{TransportWrapper, UartRx};
use crate::impl_serializable_error;
use crate::io::jtag::{Jtag, JtagParams, JtagTap};
use crate::test_utils::poll;

/// Errors related to performing an LcTransition.
#[derive(Error, Debug, Deserialize, Serialize)]
pub enum LcTransitionError {
    #[error("LC controller not ready to perform an LC transition (status: 0x{0:x}).")]
    LcCtrlNotReady(LcCtrlStatus),
    #[error("LC transition mutex was already claimed.")]
    MutexAlreadyClaimed,
    #[error("Failed to claim LC transition mutex.")]
    FailedToClaimMutex,
    #[error("Volatile raw unlock is not supported on this chip.")]
    VolatileRawUnlockNotSupported,
    #[error("Volatile raw unlock is unexpectedly supported on this chip.")]
    VolatileRawUnlockSupported,
    #[error("LC transition target programming failed (target state: 0x{0:x}).")]
    TargetProgrammingFailed(u32),
    #[error("LC transition failed (status: 0x{0:x}).")]
    TransitionFailed(LcCtrlStatus),
    #[error("Bad post transition LC state: 0x{0:x}.")]
    BadPostTransitionState(u32),
    #[error("Invalid LC state: {0:x}")]
    InvalidState(u32),
    #[error("Generic error {0}")]
    Generic(String),
}
impl_serializable_error!(LcTransitionError);

pub fn claim_lc_mutex(jtag: &mut dyn Jtag, claim: bool) -> Result<()> {
    if claim {
        // Check the LC transition mutex has not been claimed yet.
        if jtag.read_lc_ctrl_reg(&LcCtrlReg::ClaimTransitionIf)?
            == u8::from(MultiBitBool8::True) as u32
        {
            return Err(LcTransitionError::MutexAlreadyClaimed.into());
        }

        // Attempt to claim the LC transition mutex.
        jtag.write_lc_ctrl_reg(
            &LcCtrlReg::ClaimTransitionIf,
            u8::from(MultiBitBool8::True) as u32,
        )?;

        // Check the LC transition mutex was claimed.
        if jtag.read_lc_ctrl_reg(&LcCtrlReg::ClaimTransitionIf)?
            != u8::from(MultiBitBool8::True) as u32
        {
            return Err(LcTransitionError::FailedToClaimMutex.into());
        }
    } else {
        // Release the LC transition mutex.
        jtag.write_lc_ctrl_reg(
            &LcCtrlReg::ClaimTransitionIf,
            u8::from(MultiBitBool8::False) as u32,
        )?;
    }
    Ok(())
}

fn setup_lc_transition(
    jtag: &mut dyn Jtag,
    target_lc_state: DifLcCtrlState,
    token: Option<[u32; 4]>,
) -> Result<()> {
    // Check the lc_ctrl is initialized and ready to accept a transition request.
    let status = jtag.read_lc_ctrl_reg(&LcCtrlReg::Status)?;
    let status = LcCtrlStatus::from_bits(status).ok_or(LcTransitionError::InvalidState(status))?;
    if status != LcCtrlStatus::INITIALIZED | LcCtrlStatus::READY {
        return Err(LcTransitionError::LcCtrlNotReady(status).into());
    }

    claim_lc_mutex(jtag, true)?;

    // Program the target LC state.
    jtag.write_lc_ctrl_reg(
        &LcCtrlReg::TransitionTarget,
        target_lc_state.redundant_encoding(),
    )?;

    // Check correct target LC state was programmed.
    let target_lc_state_programmed = DifLcCtrlState::from_redundant_encoding(
        jtag.read_lc_ctrl_reg(&LcCtrlReg::TransitionTarget)?,
    )?;
    if target_lc_state_programmed != target_lc_state {
        return Err(
            LcTransitionError::TargetProgrammingFailed(target_lc_state_programmed.into()).into(),
        );
    }

    // If the transition requires a token, write it to the multi-register.
    if let Some(token_words) = token {
        let token_regs = [
            &LcCtrlReg::TransitionToken0,
            &LcCtrlReg::TransitionToken1,
            &LcCtrlReg::TransitionToken2,
            &LcCtrlReg::TransitionToken3,
        ];

        for (reg, value) in iter::zip(token_regs, token_words) {
            jtag.write_lc_ctrl_reg(reg, value)?;
        }
    }

    Ok(())
}

/// Perform a lifecycle transition through the JTAG interface to the LC CTRL.
///
/// Requires the `jtag` to be already connected to the LC TAP.
/// The device will be reset into the new lifecycle state.
/// The `jtag` will be disconnected before resetting the device.
/// Optionally, the function will setup JTAG straps to the requested interface.
///
/// # Examples
///
/// ```rust
/// let init: InitializedTest;
/// let transport = init.init_target().unwrap();
///
/// // Set TAP strapping to the LC controller.
/// let tap_lc_strapping = transport.pin_strapping("PINMUX_TAP_LC").unwrap();
/// tap_lc_strapping.apply().expect("failed to apply strapping");
///
/// // Reset into the new strapping.
/// transport.reset(UartRx::Clear).unwrap();
///
/// // Connect to the LC controller TAP.
/// let mut jtag = transport
///     .jtag(jtag_opts)
///     .unwrap()
///     .connect(JtagTap::LcTap)
///     .expect("failed to connect to LC TAP");
///
/// let test_exit_token = DifLcCtrlToken::from([0xff; 16]);
///
/// lc_transition::trigger_lc_transition(
///     &transport,
///     jtag,
///     DifLcCtrlState::Prod,
///     Some(test_exit_token.into_register_values()),
///     true,
///     Some(JtagTap::LcTap),
/// ).expect("failed to trigger transition to prod");
///
/// jtag = transport
///     .jtag(jtag_opts)
///     .unwrap()
///     .connect(JtagTap::LcTap)
///     .expect("failed to reconnect to LC TAP");
///
/// assert_eq!(
///     jtag.read_lc_ctrl_reg(&LcCtrlReg::LCState).unwrap(),
///     DifLcCtrlState::Prod.redundant_encoding(),
/// );
/// ```
pub fn trigger_lc_transition(
    transport: &TransportWrapper,
    mut jtag: Box<dyn Jtag + '_>,
    target_lc_state: DifLcCtrlState,
    token: Option<[u32; 4]>,
    use_external_clk: bool,
    reset_tap_straps: Option<JtagTap>,
) -> Result<()> {
    // Wait for the lc_ctrl to become initialized, claim the mutex, and program the target state
    // and token CSRs.
    setup_lc_transition(&mut *jtag, target_lc_state, token)?;

    // Configure external clock.
    if use_external_clk {
        jtag.write_lc_ctrl_reg(
            &LcCtrlReg::TransitionCtrl,
            LcCtrlTransitionCtrl::EXT_CLOCK_EN.bits(),
        )?;
    } else {
        jtag.write_lc_ctrl_reg(&LcCtrlReg::TransitionCtrl, 0)?;
    }

    // Find the status register before starting, so that a failure leaves no transition behind.
    let status_addr = status_reg_addr(transport, jtag.tap())?;

    // Initiate LC transition and poll status register until transition is completed.
    jtag.write_lc_ctrl_reg(&LcCtrlReg::TransitionCmd, LcCtrlTransitionCmd::START.bits())?;

    wait_for_status_at(
        &mut *jtag,
        status_addr,
        Duration::from_secs(3),
        LcCtrlStatus::TRANSITION_SUCCESSFUL,
    )
    .context("failed waiting for TRANSITION_SUCCESSFUL status.")?;

    // Check we have entered the post transition state.
    let post_transition_lc_state = jtag.read_lc_ctrl_reg(&LcCtrlReg::LcState)?;
    if post_transition_lc_state != DifLcCtrlState::PostTransition.redundant_encoding() {
        return Err(LcTransitionError::BadPostTransitionState(post_transition_lc_state).into());
    }

    // Reset the chip, selecting the requested JTAG TAP if necessary
    jtag.disconnect()?;
    if let Some(tap) = reset_tap_straps {
        transport.pin_strapping("PINMUX_TAP_LC")?.remove()?;
        match tap {
            JtagTap::LcTap => transport.pin_strapping("PINMUX_TAP_LC")?.apply()?,
            JtagTap::RiscvTap => transport.pin_strapping("PINMUX_TAP_RISCV")?.apply()?,
        }
    }
    transport.reset(UartRx::Clear)?;

    Ok(())
}

/// Perform a volatile raw unlock transition through the LC JTAG interface.
///
/// Requires the `jtag` to be already connected to the LC TAP. Requires the pre-hashed token be
/// provided (a pre-requisite of the volatile operation. The device will NOT be reset into the
/// new lifecycle state as TAP straps are sampled again on a successfull transition. However,
/// the TAP can be switched from LC to RISCV on a successfull transition.
///
/// If the feature is not present in HW we expect the transition to fail with
/// a token error since the token is invalid for a real RAW unlock
/// transition. Use the expect_raw_unlock_supported argument to indicate
/// whether we expect this transition to succeed or not.
#[allow(clippy::too_many_arguments)]
pub fn trigger_volatile_raw_unlock<'t>(
    transport: &'t TransportWrapper,
    mut jtag: Box<dyn Jtag + 't>,
    target_lc_state: DifLcCtrlState,
    hashed_token: Option<[u32; 4]>,
    use_external_clk: bool,
    post_transition_tap: JtagTap,
    jtag_params: &JtagParams,
    expect_raw_unlock_supported: bool,
) -> Result<Box<dyn Jtag + 't>> {
    // Wait for the lc_ctrl to become initialized, claim the mutex, and program the target state
    // and token CSRs.
    setup_lc_transition(&mut *jtag, target_lc_state, hashed_token)?;

    // Configure external clock and set volatile raw unlock bit.
    let mut ctrl = LcCtrlTransitionCtrl::VOLATILE_RAW_UNLOCK;
    if use_external_clk {
        ctrl |= LcCtrlTransitionCtrl::EXT_CLOCK_EN;
    }
    jtag.write_lc_ctrl_reg(&LcCtrlReg::TransitionCtrl, ctrl.bits())?;

    // Read back the volatile raw unlock bit to see if the feature is supported in the silicon.
    let read = jtag.read_lc_ctrl_reg(&LcCtrlReg::TransitionCtrl)?;
    if read < 2u32 && expect_raw_unlock_supported {
        return Err(LcTransitionError::VolatileRawUnlockNotSupported.into());
    } else if read >= 2u32 && !expect_raw_unlock_supported {
        return Err(LcTransitionError::VolatileRawUnlockSupported.into());
    }

    // Find the status register on the TAP used after the transition before starting, so that a
    // failure leaves no transition behind.
    let status_addr = status_reg_addr(transport, post_transition_tap)?;

    // Select the requested JTAG TAP to connect to post-transition.
    if post_transition_tap == JtagTap::RiscvTap {
        transport.pin_strapping("PINMUX_TAP_LC")?.remove()?;
        transport.pin_strapping("PINMUX_TAP_RISCV")?.apply()?;
    }

    // Initiate LC transition and poll status register until transition is completed.
    jtag.write_lc_ctrl_reg(&LcCtrlReg::TransitionCmd, LcCtrlTransitionCmd::START.bits())?;

    // Disconnect and reconnect to JTAG if we are switching to the RISCV TAP, as TAP straps are
    // re-sampled on a successfull transition. We do this before we poll the status register
    // because a volatile unlock will trigger a TAP strap resampling immediately upon success.
    if post_transition_tap == JtagTap::RiscvTap {
        jtag.disconnect()?;
        jtag = transport.jtag(jtag_params)?.connect(JtagTap::RiscvTap)?;
    }

    if expect_raw_unlock_supported {
        wait_for_status_at(
            &mut *jtag,
            status_addr,
            Duration::from_secs(3),
            LcCtrlStatus::TRANSITION_SUCCESSFUL,
        )
        .context("failed waiting for TRANSITION_SUCCESSFUL status.")?;
    } else {
        let mut status = LcCtrlStatus::INITIALIZED | LcCtrlStatus::TOKEN_ERROR;
        if use_external_clk {
            status |= LcCtrlStatus::EXT_CLOCK_SWITCHED;
        }
        wait_for_status_at(&mut *jtag, status_addr, Duration::from_secs(3), status)
            .context("failed waiting for TOKEN_ERROR status.")?;
    }
    Ok(jtag)
}

/// Returns the address of lc_ctrl register `reg` in the hart address space of `top`.
pub fn lc_ctrl_reg_addr(top: &TopDescription, reg: LcCtrlReg) -> Result<u32> {
    let base = top.base_addr("lc_ctrl_regs")?;
    u32::try_from(base)
        .ok()
        .and_then(|base| base.checked_add(reg as u32))
        .with_context(|| {
            format!("lc_ctrl register {reg:?} (base {base:#x}) is not a 32-bit address")
        })
}

/// Returns the address of lc_ctrl's status register on `tap`: `None` on the LC TAP, which reads
/// it without an address (and needs no top), the address in the selected top on the RISC-V TAP.
fn status_reg_addr(transport: &TransportWrapper, tap: JtagTap) -> Result<Option<u32>> {
    match tap {
        JtagTap::LcTap => Ok(None),
        JtagTap::RiscvTap => Ok(Some(lc_ctrl_reg_addr(transport.top()?, LcCtrlReg::Status)?)),
    }
}

/// Waits until lc_ctrl's status has all of `status`. Over the RISC-V TAP, the status register is
/// found in the transport's top.
pub fn wait_for_status(
    jtag: &mut dyn Jtag,
    transport: &TransportWrapper,
    timeout: Duration,
    status: LcCtrlStatus,
) -> Result<()> {
    let status_addr = status_reg_addr(transport, jtag.tap())?;
    wait_for_status_at(jtag, status_addr, timeout, status)
}

/// As `wait_for_status`, with the status register's address from `status_reg_addr`.
fn wait_for_status_at(
    jtag: &mut dyn Jtag,
    status_addr: Option<u32>,
    timeout: Duration,
    status: LcCtrlStatus,
) -> Result<()> {
    let jtag_tap = jtag.tap();

    // Wait for LC controller to be ready.
    poll::poll_until(timeout, Duration::from_millis(1), || {
        let polled_status = match (jtag_tap, status_addr) {
            (JtagTap::LcTap, _) => jtag.read_lc_ctrl_reg(&LcCtrlReg::Status)?,
            (JtagTap::RiscvTap, Some(addr)) => {
                let mut status = [0u32];
                jtag.read_memory32(addr, &mut status)?;
                status[0]
            }
            (JtagTap::RiscvTap, None) => bail!("no lc_ctrl status address for the RISC-V TAP"),
        };

        let polled_status =
            LcCtrlStatus::from_bits(polled_status).context("status has invalid bits set")?;

        // Check for any error bits set - however, we exclude the status that
        // we are looking for in this comparison, since otherwise this
        // function would just bail.
        if polled_status.intersects(LcCtrlStatus::ERRORS & !status) {
            bail!("status {polled_status:#b} has error bits set");
        }

        Ok(polled_status.contains(status))
    })
}
