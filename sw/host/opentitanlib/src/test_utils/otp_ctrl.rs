// Copyright lowRISC contributors (OpenTitan project).
// Copyright Mark Hayter.
// Licensed under the Apache License, Version 2.0, see LICENSE for details.
// SPDX-License-Identifier: Apache-2.0

//! This module contains code for programming and reading OTP parameters
//! through the Direct Access Interface.
//!
//! Beware that OTP parameters can only be written once and can be corrupted if
//! written again.
//!
//! Parameters and partitions are named as in the top's OTP memory map (`DEVICE_ID`,
//! `HW_CFG0`), which comes from the top description.

use std::mem;
use std::time::Duration;

use anyhow::bail;
use thiserror::Error;

use ot_hal::dif::otp_ctrl::Granularity;
use ot_hal::top::TopDescription;
use ot_hal::util::bitfield::BitField;

use crate::io::jtag::Jtag;
use crate::test_utils::poll;

/// Controls for reading and writing OTP parameters.
pub struct OtpParam;
impl OtpParam {
    /// Read parameter `param` (`DEVICE_ID`) from OTP into an output buffer.
    pub fn read_param(
        jtag: &mut dyn Jtag,
        top: &TopDescription,
        param: &str,
        out_buf: &mut [u32],
    ) -> OtpDaiResult<()> {
        let dai = OtpDai::new(top)?;
        let (byte_addr, size, access_granule, _) = Self::lookup(top, param)?;

        if mem::size_of_val(out_buf) < size as usize {
            let err = OtpDaiError::BufSize {
                buf_size: mem::size_of_val(out_buf),
                param_size: size,
            };
            return Err(err);
        }

        match access_granule {
            Granularity::B32 => {
                let out_iter = out_buf.iter_mut().take(size as usize);
                for (idx, out_word) in out_iter.enumerate() {
                    let addr = byte_addr + (idx * mem::size_of::<u32>()) as u32;
                    let [lower, _] = dai.read(jtag, addr, access_granule)?;
                    *out_word = lower;
                }
            }
            Granularity::B64 => {
                let out_iter = out_buf.chunks_mut(2).take(size as usize / 2);
                for (idx, out_words) in out_iter.enumerate() {
                    let addr = byte_addr + (idx * mem::size_of::<u64>()) as u32;
                    let otp_words = dai.read(jtag, addr, access_granule)?;
                    out_words[0] = otp_words[0];
                    out_words[1] = otp_words[1];
                }
            }
        }

        Ok(())
    }

    /// Write a value from a buffer to OTP parameter `param` (`DEVICE_ID`).
    pub fn write_param(
        jtag: &mut dyn Jtag,
        top: &TopDescription,
        param: &str,
        data: &[u32],
    ) -> OtpDaiResult<()> {
        let dai = OtpDai::new(top)?;
        let (byte_addr, size, access_granule, secret) = Self::lookup(top, param)?;

        // Check if the word has been written already.
        // Note: we can only check non-secret partitions, since secret partitions are scrambled,
        // when they are backdoor loaded with 0s they will be garbage when read out.
        // An item smaller than a word (such as EN_SRAM_IFETCH) is read as a whole word, and
        // only its own bytes are checked.
        if !secret {
            let mut curr_value = vec![0u32; size.div_ceil(4) as usize];
            Self::read_param(jtag, top, param, curr_value.as_mut_slice())?;
            let bytes = curr_value.iter().flat_map(|word| word.to_le_bytes());
            if bytes.take(size as usize).any(|byte| byte != 0) {
                let value = curr_value
                    .iter()
                    .copied()
                    .find(|&word| word != 0)
                    .unwrap_or(0);
                return Err(OtpDaiError::WriteErrorAlreadyWritten { value });
            }
        }

        if mem::size_of_val(data) > size as usize {
            let err = OtpDaiError::BufSize {
                buf_size: mem::size_of_val(data),
                param_size: size,
            };
            return Err(err);
        }

        match access_granule {
            Granularity::B32 => {
                let data_iter = data.iter().take(size as usize);
                for (idx, data_word) in data_iter.enumerate() {
                    let addr = byte_addr + (idx * mem::size_of::<u32>()) as u32;
                    dai.write(jtag, addr, access_granule, [*data_word, 0x00])?;
                }
            }
            Granularity::B64 => {
                let data_iter = data.chunks(2).take(size as usize / 2);
                for (idx, data_words) in data_iter.enumerate() {
                    let addr = byte_addr + (idx * mem::size_of::<u64>()) as u32;
                    dai.write(jtag, addr, access_granule, [data_words[0], data_words[1]])?;
                }
            }
        }

        Ok(())
    }

    /// Returns the byte address, size and access granularity of parameter `param`, and whether
    /// its partition is secret.
    ///
    /// A partition's digest and zeroization marker (`*_ZER`) are refused: the DAI accesses
    /// them 64 bits at a time whatever the partition. Use `OtpPartition::read_digest()` and
    /// `OtpPartition::lock()` for digests.
    fn lookup(top: &TopDescription, param: &str) -> OtpDaiResult<(u32, u32, Granularity, bool)> {
        let item = top
            .otp_item(param)
            .map_err(|source| OtpDaiError::Top { source })?;
        let part = top
            .otp_partition(&item.partition)
            .map_err(|source| OtpDaiError::Top { source })?;
        let is = |range: Option<ot_hal::top::desc::OtpRange>| {
            range.is_some_and(|range| range.offset == item.offset)
        };
        if is(part.digest) || is(part.zer) {
            return Err(OtpDaiError::DigestOrZer {
                param: param.to_string(),
            });
        }
        Ok((item.offset, item.size, part.access_granule(), part.secret))
    }
}

/// Commands for operating on OTP partitions.
pub struct OtpPartition;
impl OtpPartition {
    /// Lock partition `partition` (`HW_CFG0`) by calculating its digest. Only partitions
    /// with a hardware digest can be locked this way.
    pub fn lock(jtag: &mut dyn Jtag, top: &TopDescription, partition: &str) -> OtpDaiResult<()> {
        let partition = top
            .otp_partition(partition)
            .map_err(|source| OtpDaiError::Top { source })?;
        if !partition.hw_digest {
            return Err(OtpDaiError::NotSupported);
        }
        OtpDai::new(top)?.lock(jtag, partition.offset)
    }

    /// Read back this partition's digest from the OTP.
    ///
    /// This goes via the DAI, but partitions are also exposed via CSRs after reset.
    pub fn read_digest(
        jtag: &mut dyn Jtag,
        top: &TopDescription,
        partition: &str,
    ) -> OtpDaiResult<[u32; 2]> {
        let digest = top
            .otp_partition(partition)
            .map_err(|source| OtpDaiError::Top { source })?
            .digest
            .ok_or(OtpDaiError::NotSupported)?;
        if digest.size != 8 {
            return Err(OtpDaiError::Top {
                source: anyhow::anyhow!(
                    "OTP partition {partition} has a digest of {} bytes, not 8",
                    digest.size
                ),
            });
        }

        OtpDai::new(top)?.read(jtag, digest.offset, Granularity::B64)
    }
}

/// Direct Access Interface to the OTP.
struct OtpDai {
    /// Addresses of the OTP controller's registers.
    status: u32,
    cmd: u32,
    address: u32,
    wdata: [u32; 2],
    rdata: [u32; 2],
    /// DIRECT_ACCESS_CMD values that start a read, a write and a digest calculation.
    cmd_rd: u32,
    cmd_wr: u32,
    cmd_digest: u32,
    /// STATUS masks: DAI_IDLE, the error fields (`*_ERROR`) and all the fields.
    status_dai_idle: u32,
    status_errors: u32,
    status_fields: u32,
}
impl OtpDai {
    fn new(top: &TopDescription) -> OtpDaiResult<Self> {
        let addrs = || -> anyhow::Result<Self> {
            let base = top.base_addr("otp_ctrl_core")? as u32;
            let reg =
                |name| -> anyhow::Result<u32> { Ok(base + top.register_offset("otp_ctrl", name)?) };
            let cmd_field = |name| top.field_mask("otp_ctrl", "DIRECT_ACCESS_CMD", name);
            let status_errors = top
                .per_top_used_fields
                .get("otp_ctrl")
                .and_then(|regs| regs.get("STATUS"))
                .into_iter()
                .flatten()
                .filter(|(name, _)| name.ends_with("_ERROR"))
                .fold(0, |mask, (_, &field)| mask | BitField::from(field).mask());
            Ok(Self {
                status: reg("STATUS")?,
                cmd: reg("DIRECT_ACCESS_CMD")?,
                address: reg("DIRECT_ACCESS_ADDRESS")?,
                wdata: [reg("DIRECT_ACCESS_WDATA_0")?, reg("DIRECT_ACCESS_WDATA_1")?],
                rdata: [reg("DIRECT_ACCESS_RDATA_0")?, reg("DIRECT_ACCESS_RDATA_1")?],
                cmd_rd: cmd_field("RD")?,
                cmd_wr: cmd_field("WR")?,
                cmd_digest: cmd_field("DIGEST")?,
                status_dai_idle: top.field_mask("otp_ctrl", "STATUS", "DAI_IDLE")?,
                status_errors,
                status_fields: top.fields_mask("otp_ctrl", "STATUS")?,
            })
        };
        addrs().map_err(|source| OtpDaiError::Top { source })
    }

    // Polling timeout and delay while waiting on statuses.
    const POLL_TIMEOUT: Duration = Duration::from_millis(500);
    const POLL_DELAY: Duration = Duration::from_millis(5);

    /// Perform a single read over the Direct Access Interface.
    ///
    /// On success, returns an array of words `[lower, upper]` where `upper` is non-zero
    /// for 64-bit granularity reads.
    pub fn read(
        &self,
        jtag: &mut dyn Jtag,
        byte_addr: u32,
        granule: Granularity,
    ) -> OtpDaiResult<[u32; 2]> {
        self.wait_for_idle(jtag)?;

        // Set the DAI address to read from.
        let dai_address_addr = self.address;
        jtag.write_memory32(dai_address_addr, &[byte_addr])
            .map_err(|source| OtpDaiError::Jtag { source })?;

        // Trigger a read command.
        let dai_cmd_addr = self.cmd;
        jtag.write_memory32(dai_cmd_addr, &[self.cmd_rd])
            .map_err(|source| OtpDaiError::Jtag { source })?;

        self.wait_for_idle(jtag)?;

        let [dai_rdata0_addr, dai_rdata1_addr] = self.rdata;

        let mut rdata = [0x00; 2];

        jtag.read_memory32(dai_rdata0_addr, &mut rdata[0..=0])
            .map_err(|source| OtpDaiError::Jtag { source })?;

        if granule == Granularity::B64 {
            jtag.read_memory32(dai_rdata1_addr, &mut rdata[1..=1])
                .map_err(|source| OtpDaiError::Jtag { source })?;
        }

        Ok(rdata)
    }

    /// Perform a single write over the Direct Access Interface.
    pub fn write(
        &self,
        jtag: &mut dyn Jtag,
        byte_addr: u32,
        granule: Granularity,
        values: [u32; 2],
    ) -> OtpDaiResult<()> {
        self.wait_for_idle(jtag)?;

        // Set the DAI address to write to.
        let dai_address_addr = self.address;
        jtag.write_memory32(dai_address_addr, &[byte_addr])
            .map_err(|source| OtpDaiError::Jtag { source })?;

        let [dai_wdata0_addr, dai_wdata1_addr] = self.wdata;

        jtag.write_memory32(dai_wdata0_addr, &[values[0]])
            .map_err(|source| OtpDaiError::Jtag { source })?;

        if granule == Granularity::B64 {
            jtag.write_memory32(dai_wdata1_addr, &[values[1]])
                .map_err(|source| OtpDaiError::Jtag { source })?;
        }

        // Trigger a write command.
        let dai_cmd_addr = self.cmd;
        jtag.write_memory32(dai_cmd_addr, &[self.cmd_wr])
            .map_err(|source| OtpDaiError::Jtag { source })?;

        self.wait_for_idle(jtag)?;

        Ok(())
    }

    /// Lock the partition starting at offset `byte_addr`.
    pub fn lock(&self, jtag: &mut dyn Jtag, byte_addr: u32) -> OtpDaiResult<()> {
        self.wait_for_idle(jtag)?;

        // Set the DAI address to the start of the partition.
        let dai_address_addr = self.address;
        jtag.write_memory32(dai_address_addr, &[byte_addr])
            .map_err(|source| OtpDaiError::Jtag { source })?;

        // Trigger a digest calculation command.
        let dai_cmd_addr = self.cmd;
        jtag.write_memory32(dai_cmd_addr, &[self.cmd_digest])
            .map_err(|source| OtpDaiError::Jtag { source })?;

        self.wait_for_idle(jtag)?;

        Ok(())
    }

    /// Wait for the OTP controller's status to read `DAI_IDLE`, showing it's
    /// ready to accept commands.
    pub fn wait_for_idle(&self, jtag: &mut dyn Jtag) -> Result<(), OtpDaiError> {
        let otp_status_addr = self.status;

        poll::poll_until(Self::POLL_TIMEOUT, Self::POLL_DELAY, || {
            let mut status = [0];
            jtag.read_memory32(otp_status_addr, &mut status)
                .map_err(|source| OtpDaiError::Jtag { source })?;

            let status = status[0];
            if status & !self.status_fields != 0 {
                bail!("status {status:#b} has invalid bits set");
            }
            if status & self.status_errors != 0 {
                bail!("status {status:#b} has error bits set");
            }

            Ok(status & self.status_dai_idle != 0)
        })
        .map_err(|source| OtpDaiError::WaitForIdle { source })
    }
}

pub type OtpDaiResult<T> = Result<T, OtpDaiError>;

/// Failures to write OTP parameters through the Direct Access Interface.
#[derive(Debug, Error)]
pub enum OtpDaiError {
    #[error("provided buffer has invalid size {buf_size} for parameter of size {param_size}")]
    BufSize { buf_size: usize, param_size: u32 },

    #[error("feature not supported for current partition")]
    NotSupported,

    #[error("failed to find otp_ctrl or the OTP parameter or partition in the top description")]
    Top { source: anyhow::Error },

    #[error(
        "OTP item {param} is a partition's digest or zeroization marker, which the DAI accesses \
         64 bits at a time; use OtpPartition::read_digest() or lock() for digests"
    )]
    DigestOrZer { param: String },

    #[error("failed to communicate over JTAG")]
    Jtag { source: anyhow::Error },

    #[error("failed to wait for otp_ctrl DAI to be idle")]
    WaitForIdle { source: anyhow::Error },

    #[error("writing to otp_ctrl direct access registers is disabled")]
    WriteDisabled,

    #[error(
        "writing to OTP failed since field has already been written (with value: 0x{value:08X})"
    )]
    WriteErrorAlreadyWritten { value: u32 },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_refuses_digests_and_zer() {
        let top = TopDescription::embedded("egret").unwrap().unwrap();
        let (_, size, granule, secret) = OtpParam::lookup(&top, "DEVICE_ID").unwrap();
        assert_eq!((size, granule, secret), (32, Granularity::B32, false));
        // Egret's OTP map has no zeroization markers; Dragonfly's has.
        let dragonfly = TopDescription::embedded("dragonfly").unwrap().unwrap();
        for (top, param) in [
            (&top, "HW_CFG0_DIGEST"),
            (&dragonfly, "OWNERSHIP_SLOT_STATE_ZER"),
        ] {
            assert!(
                matches!(
                    OtpParam::lookup(top, param),
                    Err(OtpDaiError::DigestOrZer { .. })
                ),
                "{param}"
            );
        }
        assert!(matches!(
            OtpParam::lookup(&top, "NO_SUCH_ITEM"),
            Err(OtpDaiError::Top { .. })
        ));
    }
}
