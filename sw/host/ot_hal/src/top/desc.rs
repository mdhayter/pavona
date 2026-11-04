// Copyright Mark Hayter.
// Licensed under the Apache License, Version 2.0, see LICENSE for details.
// SPDX-License-Identifier: Apache-2.0

//! Runtime description of a top, loaded from the `top_<top>.host.json` file that
//! `util/gen_top_host.py` generates (Bazel target `//hw/top_<top>/data:host_desc`).
//!
//! The descriptions of the registered tops (`host_desc` in their `pavona_top()`), including
//! tops registered from outside this repository, are embedded at build time, so a top can be
//! selected by name. An unregistered top can be selected by the path of its description file.

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

use crate::util::bitfield::BitField;

/// The address space seen by the main processor.
pub const HART_ADDR_SPACE: &str = "hart";

// `EMBEDDED: &[(&str, &str)]`, the (name, JSON) descriptions of the registered tops, generated
// from their `host_desc` attributes (//sw/host/ot_hal:embedded_host_descs).
include!("embedded.rs");

/// A range of addresses.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub struct AddrRange {
    pub base_addr: usize,
    pub size_bytes: usize,
}

/// A device register interface.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Device {
    #[serde(flatten)]
    pub range: AddrRange,
    /// The IP block type of the device's instance (`uart` for `uart0`). Required: a top's
    /// `.host.json` generated before the field was added must be regenerated (this matters for
    /// tops loaded by path).
    pub ip: String,
}

/// The device, memory and named subranges (such as `mmio`) of one address space.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct AddrSpace {
    /// Device register interfaces, keyed by instance name, with the interface name appended
    /// when the instance has more than one (`uart0`, `lc_ctrl_regs`).
    pub devices: BTreeMap<String, Device>,
    /// Memories, keyed by instance and memory name (`sram_ctrl_main_ram`).
    pub memories: BTreeMap<String, AddrRange>,
    #[serde(default)]
    pub subranges: BTreeMap<String, AddrRange>,
}

impl AddrSpace {
    /// Looks up a device or memory by name.
    pub fn range(&self, name: &str) -> Option<&AddrRange> {
        self.devices
            .get(name)
            .map(|device| &device.range)
            .or_else(|| self.memories.get(name))
    }

    /// Iterates over the devices of IP block type `ip` (`uart`), as (name, device) pairs in
    /// name order. It yields every register interface of every instance: `lc_ctrl_regs` and
    /// `lc_ctrl_dmi` for lc_ctrl, for example.
    pub fn devices_of<'a>(&'a self, ip: &'a str) -> impl Iterator<Item = (&'a str, &'a Device)> {
        self.devices
            .iter()
            .filter(move |(_, device)| device.ip == ip)
            .map(|(name, device)| (name.as_str(), device))
    }
}

/// A table of names and their values, as in a topgen enum.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct NameTable(BTreeMap<String, u32>);

impl NameTable {
    /// Returns the value of `name`.
    pub fn get(&self, name: &str) -> Option<u32> {
        self.0.get(name).copied()
    }

    /// Returns the name of `value`.
    pub fn name_of(&self, value: u32) -> Option<&str> {
        self.0
            .iter()
            .find(|(_, v)| **v == value)
            .map(|(k, _)| k.as_str())
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Returns the smallest value from 0 to `len() - 1` that no name has, if any: tables whose
    /// values must run from 0 without gaps have none.
    pub fn first_gap(&self) -> Option<u32> {
        let values: std::collections::BTreeSet<u32> = self.0.values().copied().collect();
        (0..self.len() as u32).find(|value| !values.contains(value))
    }

    /// Iterates over the (name, value) pairs in name order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, u32)> {
        self.0.iter().map(|(k, v)| (k.as_str(), *v))
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct AlertHandler {
    pub peripherals: NameTable,
    pub alerts: NameTable,
    pub alert_to_peripheral: BTreeMap<String, String>,
    /// The numbers of alert classes, escalation phases and local alerts.
    pub num_classes: usize,
    pub num_phases: usize,
    pub num_local_alerts: usize,
    /// The value of each class (`ClassA`, ...) in the alert class registers.
    pub class_values: NameTable,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Pinmux {
    pub num_mio_pads: u32,
    pub num_dio_pads: u32,
    pub peripheral_in: NameTable,
    pub insel: NameTable,
    pub mio_out: NameTable,
    pub outsel: NameTable,
    pub direct_pads: NameTable,
    pub muxed_pads: NameTable,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Pwrmgr {
    pub wakeups: NameTable,
    pub reset_requests: NameTable,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Rstmgr {
    pub sw_resets: NameTable,
    /// The bit of each reset cause in the RESET_INFO register: `Por`, `LowPowerExit`,
    /// `SwReset`, then the hardware reset requests: the peripheral ones (the names in
    /// `Pwrmgr::reset_requests`), then the fixed internal and debug ones, `MainPwr` (main
    /// power unstable), `Esc` (escalation) and `Ndm` (non-debug-module reset request).
    pub reset_info: NameTable,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Clkmgr {
    pub gateable_clocks: NameTable,
    pub hintable_clocks: NameTable,
    /// Whether the clock manager supports external clock bypass (has the EXTCLK registers).
    pub ext_clk_bypass: bool,
}

/// A range of bytes in OTP.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash)]
pub struct OtpRange {
    /// Byte offset in OTP.
    pub offset: u32,
    pub size: u32,
}

/// An OTP partition.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct OtpPartition {
    /// Byte offset in OTP.
    pub offset: u32,
    pub size: u32,
    /// Scrambled, and not readable once locked.
    pub secret: bool,
    /// Locked by a digest that the OTP controller computes (the DAI digest command).
    pub hw_digest: bool,
    /// The partition's digest, if it has one.
    pub digest: Option<OtpRange>,
    /// The partition's zeroization marker (`*_ZER`), if it has one.
    pub zer: Option<OtpRange>,
}

/// An item in an OTP partition.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct OtpItem {
    /// Byte offset in OTP.
    pub offset: u32,
    pub size: u32,
    /// Name of the partition the item is in.
    pub partition: String,
}

/// A register entry of an IP block in the description: the offset of a register or window,
/// or a multiregister of several registers (`NAME_0`, `NAME_1`, ...).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum Register {
    Offset(u32),
    Multi {
        offset: u32,
        count: u32,
        stride: u32,
    },
}

/// A bit field of a register in the description.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub struct Field {
    pub lsb: u32,
    pub width: u32,
}

impl From<Field> for BitField {
    fn from(field: Field) -> BitField {
        BitField::new(field.lsb, field.width)
    }
}

/// The OTP memory map, by the partition and item names of the top's OTP map
/// (`HW_CFG0`, `DEVICE_ID`).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct OtpCtrl {
    pub partitions: BTreeMap<String, OtpPartition>,
    pub items: BTreeMap<String, OtpItem>,
}

/// The host's view of a top.
#[derive(Clone, Debug, Deserialize)]
pub struct TopDescription {
    /// Top name without the `top_` prefix (`egret`).
    pub name: String,
    pub addr_spaces: BTreeMap<String, AddrSpace>,
    /// Absent on tops without an alert handler.
    #[serde(default)]
    pub alert_handler: Option<AlertHandler>,
    /// Absent on tops without the block; use `pinmux()` and the others below, which fail with
    /// the top's name.
    #[serde(default)]
    pub pinmux: Option<Pinmux>,
    #[serde(default)]
    pub pwrmgr: Option<Pwrmgr>,
    #[serde(default)]
    pub rstmgr: Option<Rstmgr>,
    #[serde(default)]
    pub clkmgr: Option<Clkmgr>,
    /// Registers of the IP blocks that host code addresses by register, by block type
    /// (`otp_ctrl`) and register name (`DIRECT_ACCESS_CMD`, or `ERR_CODE` for the
    /// multiregister of `ERR_CODE_0`, `ERR_CODE_1`, ...). See `register_offset()`.
    #[serde(default)]
    pub per_top_used_regs: BTreeMap<String, BTreeMap<String, Register>>,
    /// Fields of the registers whose bit positions host code uses, by block type, register
    /// and field name (`otp_ctrl`, `STATUS`, `DAI_IDLE`). See `field()`.
    #[serde(default)]
    pub per_top_used_fields: BTreeMap<String, BTreeMap<String, BTreeMap<String, Field>>>,
    /// The OTP memory map. Absent on tops without an OTP controller generated with ipgen.
    #[serde(default)]
    pub otp_ctrl: Option<OtpCtrl>,
    /// JTAG IDCODE of the debug module TAP, from the top's JTAG ID package. Absent on
    /// tops without one.
    #[serde(default)]
    pub dm_idcode: Option<u32>,
    /// JTAG IDCODE of the life cycle controller TAP; the same as `dm_idcode` on a top
    /// with one combined TAP.
    #[serde(default)]
    pub lc_idcode: Option<u32>,
}

impl TopDescription {
    /// Parses a description from its JSON text.
    pub fn from_json(json: &str) -> Result<Self> {
        let desc: Self = serde_json::from_str(json)?;
        desc.check()?;
        Ok(desc)
    }

    /// Checks what host code relies on beyond the JSON's shape: the pinmux selections and MIO
    /// outputs run from 0 without gaps, so that their number is the end marker of a list.
    fn check(&self) -> Result<()> {
        if let Some(pinmux) = &self.pinmux {
            for (kind, table) in [
                ("peripheral_in", &pinmux.peripheral_in),
                ("insel", &pinmux.insel),
                ("mio_out", &pinmux.mio_out),
                ("outsel", &pinmux.outsel),
            ] {
                if let Some(gap) = table.first_gap() {
                    bail!(
                        "Top {}: pinmux {kind} has no value {gap}; its values must run from 0",
                        self.name
                    );
                }
            }
        }
        Ok(())
    }

    /// Loads a description from a `top_<top>.host.json` file.
    pub fn load(path: &Path) -> Result<Self> {
        let json = std::fs::read_to_string(path)
            .with_context(|| format!("Reading top description {}", path.display()))?;
        Self::from_json(&json)
            .with_context(|| format!("Parsing top description {}", path.display()))
    }

    /// The names of the tops whose descriptions are embedded in this build.
    pub fn embedded_names() -> impl Iterator<Item = &'static str> {
        EMBEDDED.iter().map(|(name, _)| *name)
    }

    /// Returns the embedded description of top `name` (`egret` or `top_egret`), if there is one.
    ///
    /// The description takes the name the top is registered under, which differs from the name
    /// in its JSON when the top is registered with `rename_top`.
    pub fn embedded(name: &str) -> Option<Result<Self>> {
        let name = name.strip_prefix("top_").unwrap_or(name);
        EMBEDDED.iter().find(|(n, _)| *n == name).map(|(n, json)| {
            let mut desc =
                Self::from_json(json).with_context(|| format!("Parsing embedded top {n}"))?;
            desc.name = n.to_string();
            Ok(desc)
        })
    }

    /// Resolves `top`, which is either the name of an embedded top or the path of a description
    /// file.
    pub fn from_name_or_path(top: &str) -> Result<Self> {
        if let Some(desc) = Self::embedded(top) {
            return desc;
        }
        let path = Path::new(top);
        if !path.is_file() {
            bail!(
                "Unknown top {top:?}: not one of [{}] and not a file",
                Self::embedded_names().collect::<Vec<_>>().join(", ")
            );
        }
        Self::load(path)
    }

    /// Returns the address space `name`.
    pub fn addr_space(&self, name: &str) -> Result<&AddrSpace> {
        match self.addr_spaces.get(name) {
            Some(space) => Ok(space),
            None => bail!("Top {} has no address space {name:?}", self.name),
        }
    }

    /// Returns the address range of device or memory `name` in the hart address space.
    pub fn range(&self, name: &str) -> Result<&AddrRange> {
        match self.addr_space(HART_ADDR_SPACE)?.range(name) {
            Some(range) => Ok(range),
            None => bail!("Top {} has no device or memory {name:?}", self.name),
        }
    }

    /// Iterates over the devices of IP block type `ip` (`uart`) in the hart address space, as
    /// (name, device) pairs in name order: every register interface of every instance (see
    /// `AddrSpace::devices_of()`).
    pub fn devices_of<'a>(
        &'a self,
        ip: &'a str,
    ) -> Result<impl Iterator<Item = (&'a str, &'a Device)>> {
        Ok(self.addr_space(HART_ADDR_SPACE)?.devices_of(ip))
    }

    /// Returns the base address of device or memory `name` (`rstmgr_aon`, `sram_ctrl_main_ram`)
    /// in the hart address space.
    pub fn base_addr(&self, name: &str) -> Result<usize> {
        Ok(self.range(name)?.base_addr)
    }

    /// Returns the size of device or memory `name` in the hart address space.
    pub fn size_bytes(&self, name: &str) -> Result<usize> {
        Ok(self.range(name)?.size_bytes)
    }

    /// Returns the pinmux section, failing if the top has no pinmux.
    pub fn pinmux(&self) -> Result<&Pinmux> {
        match &self.pinmux {
            Some(pinmux) => Ok(pinmux),
            None => bail!("Top {} has no pinmux", self.name),
        }
    }

    /// Returns the power manager section, failing if the top has no power manager.
    pub fn pwrmgr(&self) -> Result<&Pwrmgr> {
        match &self.pwrmgr {
            Some(pwrmgr) => Ok(pwrmgr),
            None => bail!("Top {} has no pwrmgr", self.name),
        }
    }

    /// Returns the reset manager section, failing if the top has no reset manager.
    pub fn rstmgr(&self) -> Result<&Rstmgr> {
        match &self.rstmgr {
            Some(rstmgr) => Ok(rstmgr),
            None => bail!("Top {} has no rstmgr", self.name),
        }
    }

    /// Returns the clock manager section, failing if the top has no clock manager.
    pub fn clkmgr(&self) -> Result<&Clkmgr> {
        match &self.clkmgr {
            Some(clkmgr) => Ok(clkmgr),
            None => bail!("Top {} has no clkmgr", self.name),
        }
    }

    /// Returns the mask of reset cause `name` (see `Rstmgr::reset_info`) in the reset manager's
    /// RESET_INFO register.
    pub fn reset_info_mask(&self, name: &str) -> Result<u32> {
        match self.rstmgr()?.reset_info.get(name) {
            Some(bit) => Ok(1 << bit),
            None => bail!("Top {} has no reset cause {name:?}", self.name),
        }
    }

    /// Returns the offset of register `reg` (`DIRECT_ACCESS_CMD`, or `ERR_CODE_3` in a
    /// multiregister) of IP block type `ip` (`otp_ctrl`).
    pub fn register_offset(&self, ip: &str, reg: &str) -> Result<u32> {
        let regs = self.per_top_used_regs.get(ip);
        if let Some(&Register::Offset(offset)) = regs.and_then(|regs| regs.get(reg)) {
            return Ok(offset);
        }
        if let Some((name, n)) = reg.rsplit_once('_')
            && let Ok(n) = n.parse::<u32>()
            && let Some(&Register::Multi {
                offset,
                count,
                stride,
            }) = regs.and_then(|regs| regs.get(name))
            && n < count
        {
            return Ok(offset + n * stride);
        }
        bail!("Top {} has no {ip} register {reg:?}", self.name)
    }

    /// Returns field `field` (`DAI_IDLE`) of register `reg` (`STATUS`) of IP block type
    /// `ip` (`otp_ctrl`).
    pub fn field(&self, ip: &str, reg: &str, field: &str) -> Result<BitField> {
        match self
            .per_top_used_fields
            .get(ip)
            .and_then(|regs| regs.get(reg))
            .and_then(|fields| fields.get(field))
        {
            Some(&field) => Ok(field.into()),
            None => bail!("Top {} has no {ip} register field {reg}.{field}", self.name),
        }
    }

    /// Returns the mask of field `field` of register `reg` of IP block type `ip`.
    pub fn field_mask(&self, ip: &str, reg: &str, field: &str) -> Result<u32> {
        Ok(self.field(ip, reg, field)?.mask())
    }

    /// Returns the mask of all the fields of register `reg` of IP block type `ip`.
    pub fn fields_mask(&self, ip: &str, reg: &str) -> Result<u32> {
        match self
            .per_top_used_fields
            .get(ip)
            .and_then(|regs| regs.get(reg))
        {
            Some(fields) => Ok(fields
                .values()
                .fold(0, |mask, &field| mask | BitField::from(field).mask())),
            None => bail!("Top {} has no fields for {ip} register {reg}", self.name),
        }
    }

    fn otp_map(&self) -> Result<&OtpCtrl> {
        match &self.otp_ctrl {
            Some(otp) => Ok(otp),
            None => bail!("Top {} has no OTP memory map", self.name),
        }
    }

    /// Returns OTP partition `name` (`HW_CFG0`).
    pub fn otp_partition(&self, name: &str) -> Result<&OtpPartition> {
        match self.otp_map()?.partitions.get(name) {
            Some(partition) => Ok(partition),
            None => bail!("Top {} has no OTP partition {name:?}", self.name),
        }
    }

    /// Returns OTP item `name` (`DEVICE_ID`).
    pub fn otp_item(&self, name: &str) -> Result<&OtpItem> {
        match self.otp_map()?.items.get(name) {
            Some(item) => Ok(item),
            None => bail!("Top {} has no OTP item {name:?}", self.name),
        }
    }

    /// Returns the MMIO region of the hart address space.
    pub fn mmio(&self) -> Result<&AddrRange> {
        match self.addr_space(HART_ADDR_SPACE)?.subranges.get("mmio") {
            Some(range) => Ok(range),
            None => bail!("Top {} has no MMIO region", self.name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The top that this `ot_hal_<top>_test` cross-checks, named by its crate feature.
    #[cfg(any(feature = "egret", feature = "dragonfly"))]
    const TOP: &str = if cfg!(feature = "egret") {
        "egret"
    } else {
        "dragonfly"
    };

    #[test]
    fn embedded_jtag_idcodes() -> Result<()> {
        let idcodes = |name| -> Result<_> {
            let desc = TopDescription::embedded(name).unwrap()?;
            Ok((desc.dm_idcode, desc.lc_idcode))
        };
        assert_eq!(idcodes("egret")?, (Some(0x10001cdf), Some(0x10002cdf)));
        assert_eq!(idcodes("dragonfly")?, (Some(0x10013cdf), Some(0x10013cdf)));
        assert_eq!(idcodes("scafi_deprecated")?, (None, None));
        Ok(())
    }

    #[test]
    fn embedded_devices_of() -> Result<()> {
        let names = |top, ip| -> Result<Vec<String>> {
            let desc = TopDescription::embedded(top).unwrap()?;
            Ok(desc
                .devices_of(ip)?
                .map(|(name, _)| name.to_string())
                .collect())
        };
        assert_eq!(
            names("egret", "uart")?,
            ["uart0", "uart1", "uart2", "uart3"]
        );
        assert_eq!(names("egret", "otp_ctrl")?, ["otp_ctrl_core"]);
        assert_eq!(names("egret", "pinmux")?, ["pinmux_aon"]);
        assert_eq!(names("dragonfly", "i2c")?, ["i2c0"]);
        assert!(names("scafi_deprecated", "i2c")?.is_empty());
        Ok(())
    }

    #[test]
    fn embedded_reset_info() -> Result<()> {
        let egret = TopDescription::embedded("egret").unwrap()?;
        assert_eq!(egret.reset_info_mask("Por")?, 1 << 0);
        assert_eq!(egret.reset_info_mask("SwReset")?, 1 << 2);
        assert_eq!(egret.reset_info_mask("AonTimerAonAonTimerRstReq")?, 1 << 4);
        assert_eq!(egret.reset_info_mask("Ndm")?, 1 << 7);
        assert!(egret.reset_info_mask("Watchdog").is_err());
        let dragonfly = TopDescription::embedded("dragonfly").unwrap()?;
        assert_eq!(
            dragonfly.reset_info_mask("AonTimerAonAonTimerRstReq")?,
            1 << 3
        );
        Ok(())
    }

    #[test]
    fn embedded_otp_map() -> Result<()> {
        let egret = TopDescription::embedded("egret").unwrap()?;
        assert_eq!(
            egret.register_offset("otp_ctrl", "DIRECT_ACCESS_CMD")?,
            0x50
        );
        let item = egret.otp_item("DEVICE_ID")?;
        assert_eq!(
            (item.offset, item.size, item.partition.as_str()),
            (1656, 32, "HW_CFG0")
        );
        let secret0 = egret.otp_partition("SECRET0")?;
        assert!(secret0.secret && secret0.hw_digest);
        assert_eq!(
            secret0.digest,
            Some(OtpRange {
                offset: 1776,
                size: 8
            })
        );
        assert!(egret.otp_item("NO_SUCH_ITEM").is_err());
        let dragonfly = TopDescription::embedded("dragonfly").unwrap()?;
        assert_eq!(
            dragonfly.register_offset("otp_ctrl", "DIRECT_ACCESS_CMD")?,
            0x8c
        );
        assert_eq!(dragonfly.otp_item("DEVICE_ID")?.offset, 20008);
        let scafi = TopDescription::embedded("scafi_deprecated").unwrap()?;
        assert!(scafi.otp_partition("HW_CFG0").is_err());
        Ok(())
    }

    #[test]
    fn embedded_registers() -> Result<()> {
        let egret = TopDescription::embedded("egret").unwrap()?;
        assert_eq!(egret.register_offset("pinmux", "MIO_PAD_ATTR_0")?, 1024);
        assert_eq!(
            egret.register_offset("pinmux", "MIO_PAD_ATTR_46")?,
            1024 + 46 * 4
        );
        // Past the end of the multiregister, the multiregister itself, and unknown names.
        assert!(egret.register_offset("pinmux", "MIO_PAD_ATTR_47").is_err());
        assert!(egret.register_offset("pinmux", "MIO_PAD_ATTR").is_err());
        assert!(egret.register_offset("pinmux", "NO_SUCH_REG_0").is_err());
        assert!(egret.register_offset("no_such_ip", "INTR_ENABLE").is_err());
        assert_eq!(
            egret.register_offset("otp_ctrl", "ERR_CODE_12")?,
            0x18 + 12 * 4
        );
        assert!(egret.register_offset("pwm", "INVERT").is_ok());
        // Fixed blocks take their registers from hw/ip (`dif::<ip>_regs`), not the description.
        assert!(egret.register_offset("uart", "INTR_ENABLE").is_err());
        let dragonfly = TopDescription::embedded("dragonfly").unwrap()?;
        assert_eq!(dragonfly.register_offset("pinmux", "MIO_PAD_ATTR_0")?, 180);
        assert!(dragonfly.register_offset("pwm", "INVERT").is_err());
        Ok(())
    }

    /// The OTP map and otp_ctrl registers of the cross-checked top match its DIF, for the ones
    /// that host code used from the DIF.
    #[cfg(any(feature = "egret", feature = "dragonfly"))]
    #[test]
    fn otp_matches_dif() -> Result<()> {
        use ot_bindgen_top_dif as dif;

        let desc = TopDescription::embedded(TOP).unwrap()?;
        for (name, offset) in [
            ("STATUS", dif::OTP_CTRL_STATUS_REG_OFFSET),
            (
                "DIRECT_ACCESS_REGWEN",
                dif::OTP_CTRL_DIRECT_ACCESS_REGWEN_REG_OFFSET,
            ),
            (
                "DIRECT_ACCESS_CMD",
                dif::OTP_CTRL_DIRECT_ACCESS_CMD_REG_OFFSET,
            ),
            (
                "DIRECT_ACCESS_ADDRESS",
                dif::OTP_CTRL_DIRECT_ACCESS_ADDRESS_REG_OFFSET,
            ),
            (
                "DIRECT_ACCESS_WDATA_0",
                dif::OTP_CTRL_DIRECT_ACCESS_WDATA_0_REG_OFFSET,
            ),
            (
                "DIRECT_ACCESS_WDATA_1",
                dif::OTP_CTRL_DIRECT_ACCESS_WDATA_1_REG_OFFSET,
            ),
            (
                "DIRECT_ACCESS_RDATA_0",
                dif::OTP_CTRL_DIRECT_ACCESS_RDATA_0_REG_OFFSET,
            ),
            (
                "DIRECT_ACCESS_RDATA_1",
                dif::OTP_CTRL_DIRECT_ACCESS_RDATA_1_REG_OFFSET,
            ),
        ] {
            assert_eq!(desc.register_offset("otp_ctrl", name)?, offset, "{name}");
        }
        for (name, offset, size) in [
            (
                "DEVICE_ID",
                dif::OTP_CTRL_PARAM_DEVICE_ID_OFFSET,
                dif::OTP_CTRL_PARAM_DEVICE_ID_SIZE,
            ),
            (
                "MANUF_STATE",
                dif::OTP_CTRL_PARAM_MANUF_STATE_OFFSET,
                dif::OTP_CTRL_PARAM_MANUF_STATE_SIZE,
            ),
            (
                "TEST_UNLOCK_TOKEN",
                dif::OTP_CTRL_PARAM_TEST_UNLOCK_TOKEN_OFFSET,
                dif::OTP_CTRL_PARAM_TEST_UNLOCK_TOKEN_SIZE,
            ),
            (
                "RMA_TOKEN",
                dif::OTP_CTRL_PARAM_RMA_TOKEN_OFFSET,
                dif::OTP_CTRL_PARAM_RMA_TOKEN_SIZE,
            ),
        ] {
            let item = desc.otp_item(name)?;
            assert_eq!((item.offset, item.size), (offset, size), "{name}");
        }
        for (name, offset, digest_offset) in [
            (
                "HW_CFG0",
                dif::OTP_CTRL_PARAM_HW_CFG0_OFFSET,
                dif::OTP_CTRL_PARAM_HW_CFG0_DIGEST_OFFSET,
            ),
            (
                "SECRET0",
                dif::OTP_CTRL_PARAM_SECRET0_OFFSET,
                dif::OTP_CTRL_PARAM_SECRET0_DIGEST_OFFSET,
            ),
            (
                "SECRET2",
                dif::OTP_CTRL_PARAM_SECRET2_OFFSET,
                dif::OTP_CTRL_PARAM_SECRET2_DIGEST_OFFSET,
            ),
        ] {
            let partition = desc.otp_partition(name)?;
            assert_eq!(partition.offset, offset, "{name}");
            assert_eq!(
                partition.digest.map(|d| d.offset),
                Some(digest_offset),
                "{name}"
            );
        }
        Ok(())
    }

    /// The offsets of the per-top registers that the rv_dm csr_rw test uses match the
    /// cross-checked top's generated constants.
    #[cfg(any(feature = "egret", feature = "dragonfly"))]
    #[test]
    fn registers_match_dif() -> Result<()> {
        use ot_bindgen_top_dif as dif;

        let desc = TopDescription::embedded(TOP).unwrap()?;
        let common = [
            (
                "alert_handler",
                "INTR_ENABLE",
                dif::ALERT_HANDLER_INTR_ENABLE_REG_OFFSET,
            ),
            ("gpio", "INTR_ENABLE", dif::GPIO_INTR_ENABLE_REG_OFFSET),
            (
                "otp_ctrl",
                "INTR_ENABLE",
                dif::OTP_CTRL_INTR_ENABLE_REG_OFFSET,
            ),
            (
                "pinmux",
                "MIO_PAD_ATTR_0",
                dif::PINMUX_MIO_PAD_ATTR_0_REG_OFFSET,
            ),
            ("pwrmgr", "INTR_ENABLE", dif::PWRMGR_INTR_ENABLE_REG_OFFSET),
            (
                "rstmgr",
                "CPU_INFO_CTRL",
                dif::RSTMGR_CPU_INFO_CTRL_REG_OFFSET,
            ),
        ];
        #[cfg(feature = "egret")]
        let top_only = [
            (
                "flash_ctrl",
                "INTR_ENABLE",
                dif::FLASH_CTRL_INTR_ENABLE_REG_OFFSET,
            ),
            ("pwm", "INVERT", dif::PWM_INVERT_REG_OFFSET),
            (
                "sensor_ctrl",
                "INTR_ENABLE",
                dif::SENSOR_CTRL_INTR_ENABLE_REG_OFFSET,
            ),
        ];
        #[cfg(feature = "dragonfly")]
        let top_only: [(&str, &str, u32); 0] = [];
        for (ip, reg, offset) in common.into_iter().chain(top_only) {
            assert_eq!(desc.register_offset(ip, reg)?, offset, "{ip} {reg}");
        }
        Ok(())
    }

    /// The otp_ctrl and rstmgr fields and rstmgr registers of the cross-checked top match its
    /// DIF, for the ones that host code used from the DIF.
    #[cfg(any(feature = "egret", feature = "dragonfly"))]
    #[test]
    fn fields_match_dif() -> Result<()> {
        use ot_bindgen_top_dif as dif;

        let desc = TopDescription::embedded(TOP).unwrap()?;
        for (ip, reg, field, value) in [
            (
                "otp_ctrl",
                "DIRECT_ACCESS_CMD",
                "DIGEST",
                dif::OTP_CTRL_DIRECT_ACCESS_CMD_DIGEST_BIT,
            ),
            (
                "otp_ctrl",
                "DIRECT_ACCESS_CMD",
                "RD",
                dif::OTP_CTRL_DIRECT_ACCESS_CMD_RD_BIT,
            ),
            (
                "otp_ctrl",
                "DIRECT_ACCESS_CMD",
                "WR",
                dif::OTP_CTRL_DIRECT_ACCESS_CMD_WR_BIT,
            ),
            (
                "otp_ctrl",
                "STATUS",
                "BUS_INTEG_ERROR",
                dif::OTP_CTRL_STATUS_BUS_INTEG_ERROR_BIT,
            ),
            (
                "otp_ctrl",
                "STATUS",
                "CHECK_PENDING",
                dif::OTP_CTRL_STATUS_CHECK_PENDING_BIT,
            ),
            (
                "otp_ctrl",
                "STATUS",
                "DAI_ERROR",
                dif::OTP_CTRL_STATUS_DAI_ERROR_BIT,
            ),
            (
                "otp_ctrl",
                "STATUS",
                "DAI_IDLE",
                dif::OTP_CTRL_STATUS_DAI_IDLE_BIT,
            ),
            (
                "otp_ctrl",
                "STATUS",
                "KEY_DERIV_FSM_ERROR",
                dif::OTP_CTRL_STATUS_KEY_DERIV_FSM_ERROR_BIT,
            ),
            (
                "otp_ctrl",
                "STATUS",
                "LCI_ERROR",
                dif::OTP_CTRL_STATUS_LCI_ERROR_BIT,
            ),
            (
                "otp_ctrl",
                "STATUS",
                "LFSR_FSM_ERROR",
                dif::OTP_CTRL_STATUS_LFSR_FSM_ERROR_BIT,
            ),
            (
                "otp_ctrl",
                "STATUS",
                "PARTITION_ERROR",
                dif::OTP_CTRL_STATUS_PARTITION_ERROR_BIT,
            ),
            (
                "otp_ctrl",
                "STATUS",
                "SCRAMBLING_FSM_ERROR",
                dif::OTP_CTRL_STATUS_SCRAMBLING_FSM_ERROR_BIT,
            ),
            (
                "otp_ctrl",
                "STATUS",
                "TIMEOUT_ERROR",
                dif::OTP_CTRL_STATUS_TIMEOUT_ERROR_BIT,
            ),
            ("rstmgr", "CPU_REGWEN", "EN", dif::RSTMGR_CPU_REGWEN_EN_BIT),
            (
                "rstmgr",
                "CPU_INFO_CTRL",
                "EN",
                dif::RSTMGR_CPU_INFO_CTRL_EN_BIT,
            ),
            (
                "rstmgr",
                "ALERT_INFO_CTRL",
                "EN",
                dif::RSTMGR_ALERT_INFO_CTRL_EN_BIT,
            ),
        ] {
            assert_eq!(
                desc.field(ip, reg, field)?,
                BitField::new(value, 1),
                "{reg}.{field}"
            );
        }
        for (reg, offset, mask) in [
            (
                "CPU_INFO_CTRL",
                dif::RSTMGR_CPU_INFO_CTRL_INDEX_OFFSET,
                dif::RSTMGR_CPU_INFO_CTRL_INDEX_MASK,
            ),
            (
                "ALERT_INFO_CTRL",
                dif::RSTMGR_ALERT_INFO_CTRL_INDEX_OFFSET,
                dif::RSTMGR_ALERT_INFO_CTRL_INDEX_MASK,
            ),
        ] {
            let index = desc.field("rstmgr", reg, "INDEX")?;
            assert_eq!(index.mask(), mask << offset, "{reg}.INDEX");
        }
        for (name, offset) in [
            ("RESET_INFO", dif::RSTMGR_RESET_INFO_REG_OFFSET),
            ("CPU_REGWEN", dif::RSTMGR_CPU_REGWEN_REG_OFFSET),
            ("CPU_INFO_CTRL", dif::RSTMGR_CPU_INFO_CTRL_REG_OFFSET),
            ("CPU_INFO_ATTR", dif::RSTMGR_CPU_INFO_ATTR_REG_OFFSET),
            ("CPU_INFO", dif::RSTMGR_CPU_INFO_REG_OFFSET),
            ("ALERT_INFO_CTRL", dif::RSTMGR_ALERT_INFO_CTRL_REG_OFFSET),
            ("ALERT_INFO_ATTR", dif::RSTMGR_ALERT_INFO_ATTR_REG_OFFSET),
            ("ALERT_INFO", dif::RSTMGR_ALERT_INFO_REG_OFFSET),
        ] {
            assert_eq!(desc.register_offset("rstmgr", name)?, offset, "{name}");
        }
        Ok(())
    }

    #[test]
    fn embedded_fields() -> Result<()> {
        let egret = TopDescription::embedded("egret").unwrap()?;
        assert_eq!(
            egret.field("rstmgr", "CPU_INFO_CTRL", "INDEX")?,
            BitField::new(4, 4)
        );
        assert_eq!(egret.field_mask("otp_ctrl", "STATUS", "DAI_IDLE")?, 1 << 8);
        assert_eq!(egret.fields_mask("otp_ctrl", "STATUS")?, 0x3ff);
        assert!(egret.field("otp_ctrl", "STATUS", "NO_SUCH_FIELD").is_err());
        assert!(egret.fields_mask("otp_ctrl", "NO_SUCH_REG").is_err());
        // Scafi's reset manager has no alert crash dump registers.
        let scafi = TopDescription::embedded("scafi_deprecated").unwrap()?;
        assert!(scafi.field("rstmgr", "ALERT_INFO_CTRL", "EN").is_err());
        assert!(scafi.field("rstmgr", "CPU_INFO_CTRL", "EN").is_ok());
        // The alert handler's class configuration, as the ROM's alert driver programs it.
        let alert_handler = egret.alert_handler.as_ref().unwrap();
        assert_eq!(
            (
                alert_handler.num_classes,
                alert_handler.num_phases,
                alert_handler.num_local_alerts
            ),
            (4, 4, 7)
        );
        assert_eq!(alert_handler.class_values.get("ClassB"), Some(1));
        assert_eq!(
            egret.field("alert_handler", "CLASSA_CTRL_SHADOWED", "MAP_E3")?,
            BitField::new(12, 2)
        );
        // Only clock managers with external clock bypass have the EXTCLK registers.
        assert_eq!(egret.register_offset("clkmgr", "EXTCLK_CTRL")?, 8);
        assert_eq!(
            egret.field("clkmgr", "EXTCLK_CTRL", "HI_SPEED_SEL")?,
            BitField::new(4, 4)
        );
        let dragonfly = TopDescription::embedded("dragonfly").unwrap()?;
        assert!(dragonfly.register_offset("clkmgr", "EXTCLK_CTRL").is_err());
        assert!(dragonfly.field("clkmgr", "EXTCLK_CTRL", "SEL").is_err());
        Ok(())
    }

    /// The clock manager's EXTCLK registers and fields match Egret's generated constants
    /// (Dragonfly's clock manager has no external clock bypass).
    #[cfg(feature = "egret")]
    #[test]
    fn extclk_matches_dif() -> Result<()> {
        use ot_bindgen_top_dif as dif;

        let desc = TopDescription::embedded("egret").unwrap()?;
        for (name, offset) in [
            (
                "EXTCLK_CTRL_REGWEN",
                dif::CLKMGR_EXTCLK_CTRL_REGWEN_REG_OFFSET,
            ),
            ("EXTCLK_CTRL", dif::CLKMGR_EXTCLK_CTRL_REG_OFFSET),
            ("EXTCLK_STATUS", dif::CLKMGR_EXTCLK_STATUS_REG_OFFSET),
        ] {
            assert_eq!(desc.register_offset("clkmgr", name)?, offset, "{name}");
        }
        for (reg, field, offset, mask) in [
            (
                "EXTCLK_CTRL_REGWEN",
                "EN",
                dif::CLKMGR_EXTCLK_CTRL_REGWEN_EN_BIT,
                1,
            ),
            (
                "EXTCLK_CTRL",
                "SEL",
                dif::CLKMGR_EXTCLK_CTRL_SEL_OFFSET,
                dif::CLKMGR_EXTCLK_CTRL_SEL_MASK,
            ),
            (
                "EXTCLK_CTRL",
                "HI_SPEED_SEL",
                dif::CLKMGR_EXTCLK_CTRL_HI_SPEED_SEL_OFFSET,
                dif::CLKMGR_EXTCLK_CTRL_HI_SPEED_SEL_MASK,
            ),
            (
                "EXTCLK_STATUS",
                "ACK",
                dif::CLKMGR_EXTCLK_STATUS_ACK_OFFSET,
                dif::CLKMGR_EXTCLK_STATUS_ACK_MASK,
            ),
        ] {
            assert_eq!(
                desc.field_mask("clkmgr", reg, field)?,
                mask << offset,
                "{reg}.{field}"
            );
        }
        Ok(())
    }

    /// The reset causes of the cross-checked top match its DIF.
    #[cfg(any(feature = "egret", feature = "dragonfly"))]
    #[test]
    fn reset_info_matches_dif() -> Result<()> {
        use ot_bindgen_top_dif as dif;

        let desc = TopDescription::embedded(TOP).unwrap()?;
        #[cfg(feature = "egret")]
        let hw_requests = [
            (
                "SysrstCtrlAonRstReq",
                dif::dif_rstmgr_reset_info_kDifRstmgrResetInfoSysRstCtrl,
            ),
            (
                "AonTimerAonAonTimerRstReq",
                dif::dif_rstmgr_reset_info_kDifRstmgrResetInfoWatchdog,
            ),
        ];
        #[cfg(feature = "dragonfly")]
        let hw_requests = [
            (
                "AonTimerAonAonTimerRstReq",
                dif::dif_rstmgr_reset_info_kDifRstmgrResetInfoWatchdog,
            ),
            (
                "SocProxyRstReqExternal",
                dif::dif_rstmgr_reset_info_kDifRstmgrResetInfoExternalRst,
            ),
        ];
        let causes = [
            ("Por", dif::dif_rstmgr_reset_info_kDifRstmgrResetInfoPor),
            (
                "LowPowerExit",
                dif::dif_rstmgr_reset_info_kDifRstmgrResetInfoLowPowerExit,
            ),
            ("SwReset", dif::dif_rstmgr_reset_info_kDifRstmgrResetInfoSw),
            (
                "MainPwr",
                dif::dif_rstmgr_reset_info_kDifRstmgrResetInfoPowerUnstable,
            ),
            (
                "Esc",
                dif::dif_rstmgr_reset_info_kDifRstmgrResetInfoEscalation,
            ),
            ("Ndm", dif::dif_rstmgr_reset_info_kDifRstmgrResetInfoNdm),
        ];
        for (name, mask) in causes.into_iter().chain(hw_requests) {
            assert_eq!(desc.reset_info_mask(name)?, mask, "{name}");
        }
        assert_eq!(
            desc.rstmgr()?.reset_info.len(),
            causes.len() + hw_requests.len()
        );
        Ok(())
    }

    #[test]
    fn embedded_tops_parse() -> Result<()> {
        for name in TopDescription::embedded_names() {
            let desc = TopDescription::embedded(name).unwrap()?;
            assert_eq!(desc.name, name);
            assert!(desc.mmio()?.size_bytes > 0);
            if let Some(pinmux) = &desc.pinmux {
                assert_eq!(pinmux.muxed_pads.len(), pinmux.num_mio_pads as usize);
                assert_eq!(pinmux.direct_pads.len(), pinmux.num_dio_pads as usize);
            }
        }
        Ok(())
    }

    #[test]
    fn names_and_prefix() -> Result<()> {
        assert_eq!(
            TopDescription::from_name_or_path("top_egret")?.name,
            "egret"
        );
        assert_eq!(
            TopDescription::from_name_or_path("dragonfly")?.name,
            "dragonfly"
        );
        let err = TopDescription::from_name_or_path("no_such_top").unwrap_err();
        assert!(err.to_string().contains("egret"), "{err}");
        Ok(())
    }

    #[test]
    fn load_from_file() -> Result<()> {
        // Bazel gives each test its own TEST_TMPDIR.
        let dir = std::env::var_os("TEST_TMPDIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let pid = std::process::id();

        // A copy of a built-in description loads the same, by `load` and by path.
        let (_, json) = EMBEDDED.iter().find(|(name, _)| *name == "egret").unwrap();
        let good = dir.join(format!("desc_test_{pid}.host.json"));
        std::fs::write(&good, json)?;
        let desc = TopDescription::load(&good)?;
        assert_eq!(desc.name, "egret");
        let by_path = TopDescription::from_name_or_path(good.to_str().unwrap())?;
        assert_eq!(by_path.name, "egret");
        assert_eq!(*by_path.mmio()?, *desc.mmio()?);
        assert_eq!(
            by_path.base_addr("rstmgr_aon")?,
            desc.base_addr("rstmgr_aon")?
        );

        // Errors name the file: one that doesn't parse, and one that doesn't exist.
        let bad = dir.join(format!("desc_test_{pid}.bad.json"));
        std::fs::write(&bad, r#"{"name": "incomplete"}"#)?;
        let err = TopDescription::from_name_or_path(bad.to_str().unwrap()).unwrap_err();
        assert!(
            format!("{err:#}").contains(bad.to_str().unwrap()),
            "{err:#}"
        );
        let missing = dir.join(format!("desc_test_{pid}.missing.json"));
        let err = TopDescription::load(&missing).unwrap_err();
        assert!(
            format!("{err:#}").contains(missing.to_str().unwrap()),
            "{err:#}"
        );

        std::fs::remove_file(&good)?;
        std::fs::remove_file(&bad)?;
        Ok(())
    }

    #[test]
    fn lookups() -> Result<()> {
        let desc = TopDescription::from_json(
            r#"{
                "SPDX-License-Identifier": "Apache-2.0",
                "name": "test",
                "addr_spaces": {"hart": {
                    "devices": {"uart0": {"base_addr": 4096, "size_bytes": 64, "ip": "uart"}},
                    "memories": {"ram": {"base_addr": 8192, "size_bytes": 1024}},
                    "subranges": {"mmio": {"base_addr": 4096, "size_bytes": 4096}}
                }},
                "pinmux": {
                    "num_mio_pads": 1, "num_dio_pads": 0,
                    "peripheral_in": {}, "insel": {"ConstantZero": 0, "ConstantOne": 1, "Ioa0": 2},
                    "mio_out": {}, "outsel": {}, "direct_pads": {}, "muxed_pads": {"Ioa0": 0}
                },
                "pwrmgr": {"wakeups": {}, "reset_requests": {}},
                "rstmgr": {"sw_resets": {}, "reset_info": {"Por": 0}},
                "clkmgr": {"gateable_clocks": {}, "hintable_clocks": {}, "ext_clk_bypass": false}
            }"#,
        )?;
        assert_eq!(desc.base_addr("uart0")?, 4096);
        assert_eq!(desc.size_bytes("ram")?, 1024);
        assert_eq!(
            *desc.mmio()?,
            AddrRange {
                base_addr: 4096,
                size_bytes: 4096
            }
        );
        assert!(desc.base_addr("uart1").is_err());
        assert!(desc.addr_space("other").is_err());
        assert!(desc.alert_handler.is_none());
        assert!(!desc.clkmgr()?.ext_clk_bypass);
        assert_eq!(desc.pinmux()?.insel.get("Ioa0"), Some(2));
        assert_eq!(desc.pinmux()?.insel.name_of(0), Some("ConstantZero"));
        assert_eq!(desc.pinmux()?.insel.get("Ioa1"), None);
        Ok(())
    }

    #[test]
    fn embedded_ext_clk_bypass() -> Result<()> {
        let egret = TopDescription::embedded("egret").unwrap()?;
        assert!(egret.clkmgr()?.ext_clk_bypass);
        let dragonfly = TopDescription::embedded("dragonfly").unwrap()?;
        assert!(!dragonfly.clkmgr()?.ext_clk_bypass);
        Ok(())
    }

    #[test]
    fn pinmux_gap() {
        let err = TopDescription::from_json(
            r#"{
                "name": "gappy",
                "addr_spaces": {"hart": {"devices": {}, "memories": {}}},
                "pinmux": {
                    "num_mio_pads": 1, "num_dio_pads": 0,
                    "peripheral_in": {}, "insel": {"ConstantZero": 0, "Ioa0": 2},
                    "mio_out": {}, "outsel": {}, "direct_pads": {}, "muxed_pads": {"Ioa0": 0}
                }
            }"#,
        )
        .unwrap_err();
        assert!(err.to_string().contains("insel has no value 1"), "{err}");
    }

    #[test]
    fn missing_blocks() -> Result<()> {
        let desc = TopDescription::from_json(
            r#"{
                "name": "tiny",
                "addr_spaces": {"hart": {"devices": {}, "memories": {}}}
            }"#,
        )?;
        let err = desc.pinmux().unwrap_err();
        assert!(err.to_string().contains("tiny"), "{err}");
        assert!(desc.pwrmgr().is_err());
        assert!(desc.rstmgr().is_err());
        assert!(desc.clkmgr().is_err());
        Ok(())
    }

    /// Checks a description table against a topgen enum, in both directions. The enum's
    /// trailing `End` is not in the description.
    #[cfg(any(feature = "egret", feature = "dragonfly"))]
    fn check_table<E: clap::ValueEnum + Copy + Into<u32>>(
        table: &NameTable,
        variants: &[&str],
        what: &str,
    ) {
        let values = E::value_variants();
        assert_eq!(variants.len(), values.len());
        let mut count = 0;
        for (name, value) in variants.iter().zip(values) {
            if *name == "End" {
                continue;
            }
            assert_eq!(table.get(name), Some((*value).into()), "{what} {name}");
            count += 1;
        }
        assert_eq!(table.len(), count, "{what}");
    }

    /// Checks the cross-checked top's description against its generated pinmux enums.
    #[cfg(any(feature = "egret", feature = "dragonfly"))]
    fn check_against_constants(desc: &TopDescription) -> Result<()> {
        #[cfg(feature = "dragonfly")]
        use crate::top::autogen::dragonfly::{
            DirectPads, MuxedPads, PinmuxInsel, PinmuxMioOut, PinmuxOutsel, PinmuxPeripheralIn,
        };
        #[cfg(feature = "egret")]
        use crate::top::autogen::egret::{
            DirectPads, MuxedPads, PinmuxInsel, PinmuxMioOut, PinmuxOutsel, PinmuxPeripheralIn,
        };

        let p = desc.pinmux()?;
        check_table::<PinmuxPeripheralIn>(
            &p.peripheral_in,
            PinmuxPeripheralIn::VARIANTS,
            "peripheral_in",
        );
        check_table::<PinmuxInsel>(&p.insel, PinmuxInsel::VARIANTS, "insel");
        check_table::<PinmuxMioOut>(&p.mio_out, PinmuxMioOut::VARIANTS, "mio_out");
        check_table::<PinmuxOutsel>(&p.outsel, PinmuxOutsel::VARIANTS, "outsel");
        check_table::<DirectPads>(&p.direct_pads, DirectPads::VARIANTS, "direct_pads");
        check_table::<MuxedPads>(&p.muxed_pads, MuxedPads::VARIANTS, "muxed_pads");
        Ok(())
    }

    #[cfg(feature = "egret")]
    #[test]
    fn egret_matches_constants() -> Result<()> {
        use top_egret::top_egret as top;

        let desc = TopDescription::embedded("egret").unwrap()?;
        check_against_constants(&desc)?;
        assert_eq!(
            *desc.mmio()?,
            AddrRange {
                base_addr: top::TOP_EGRET_MMIO_BASE_ADDR,
                size_bytes: top::TOP_EGRET_MMIO_SIZE_BYTES,
            }
        );
        // The constants that host code uses today.
        for (name, addr) in [
            ("acc", top::ACC_BASE_ADDR),
            ("adc_ctrl_aon", top::ADC_CTRL_AON_BASE_ADDR),
            ("aes", top::AES_BASE_ADDR),
            ("alert_handler", top::ALERT_HANDLER_BASE_ADDR),
            ("aon_timer_aon", top::AON_TIMER_AON_BASE_ADDR),
            ("clkmgr_aon", top::CLKMGR_AON_BASE_ADDR),
            ("csrng", top::CSRNG_BASE_ADDR),
            ("edn0", top::EDN0_BASE_ADDR),
            ("edn1", top::EDN1_BASE_ADDR),
            ("entropy_src", top::ENTROPY_SRC_BASE_ADDR),
            ("flash_ctrl_core", top::FLASH_CTRL_CORE_BASE_ADDR),
            ("gpio", top::GPIO_BASE_ADDR),
            ("hmac", top::HMAC_BASE_ADDR),
            ("i2c0", top::I2C0_BASE_ADDR),
            ("i2c1", top::I2C1_BASE_ADDR),
            ("i2c2", top::I2C2_BASE_ADDR),
            ("keymgr", top::KEYMGR_BASE_ADDR),
            ("kmac", top::KMAC_BASE_ADDR),
            ("lc_ctrl_regs", top::LC_CTRL_REGS_BASE_ADDR),
            ("otp_ctrl_core", top::OTP_CTRL_CORE_BASE_ADDR),
            ("pattgen", top::PATTGEN_BASE_ADDR),
            ("pinmux_aon", top::PINMUX_AON_BASE_ADDR),
            ("pwm_aon", top::PWM_AON_BASE_ADDR),
            ("pwrmgr_aon", top::PWRMGR_AON_BASE_ADDR),
            ("rom_ctrl_rom", top::ROM_CTRL_ROM_BASE_ADDR),
            ("rstmgr_aon", top::RSTMGR_AON_BASE_ADDR),
            ("rv_timer", top::RV_TIMER_BASE_ADDR),
            ("sensor_ctrl_aon", top::SENSOR_CTRL_AON_BASE_ADDR),
            ("spi_device", top::SPI_DEVICE_BASE_ADDR),
            ("spi_host0", top::SPI_HOST0_BASE_ADDR),
            ("spi_host1", top::SPI_HOST1_BASE_ADDR),
            ("sram_ctrl_main_ram", top::SRAM_CTRL_MAIN_RAM_BASE_ADDR),
            ("sram_ctrl_main_regs", top::SRAM_CTRL_MAIN_REGS_BASE_ADDR),
            (
                "sram_ctrl_ret_aon_ram",
                top::SRAM_CTRL_RET_AON_RAM_BASE_ADDR,
            ),
            ("sysrst_ctrl_aon", top::SYSRST_CTRL_AON_BASE_ADDR),
            ("uart0", top::UART0_BASE_ADDR),
            ("uart1", top::UART1_BASE_ADDR),
            ("uart2", top::UART2_BASE_ADDR),
            ("uart3", top::UART3_BASE_ADDR),
            ("usbdev", top::USBDEV_BASE_ADDR),
        ] {
            assert_eq!(desc.base_addr(name)?, addr, "{name}");
        }
        for (name, size) in [
            ("rom_ctrl_rom", top::ROM_CTRL_ROM_SIZE_BYTES),
            ("sram_ctrl_main_ram", top::SRAM_CTRL_MAIN_RAM_SIZE_BYTES),
            (
                "sram_ctrl_ret_aon_ram",
                top::SRAM_CTRL_RET_AON_RAM_SIZE_BYTES,
            ),
        ] {
            assert_eq!(desc.size_bytes(name)?, size, "{name}");
        }
        Ok(())
    }

    #[cfg(feature = "dragonfly")]
    #[test]
    fn dragonfly_matches_constants() -> Result<()> {
        use top_dragonfly::top_dragonfly as top;

        let desc = TopDescription::embedded("dragonfly").unwrap()?;
        check_against_constants(&desc)?;
        assert_eq!(
            *desc.mmio()?,
            AddrRange {
                base_addr: top::TOP_DRAGONFLY_MMIO_BASE_ADDR,
                size_bytes: top::TOP_DRAGONFLY_MMIO_SIZE_BYTES,
            }
        );
        // The constants that host code uses today.
        for (name, addr) in [
            ("acc", top::ACC_BASE_ADDR),
            ("aes", top::AES_BASE_ADDR),
            ("alert_handler", top::ALERT_HANDLER_BASE_ADDR),
            ("aon_timer_aon", top::AON_TIMER_AON_BASE_ADDR),
            ("clkmgr_aon", top::CLKMGR_AON_BASE_ADDR),
            ("csrng", top::CSRNG_BASE_ADDR),
            ("edn0", top::EDN0_BASE_ADDR),
            ("edn1", top::EDN1_BASE_ADDR),
            ("entropy_src", top::ENTROPY_SRC_BASE_ADDR),
            ("gpio", top::GPIO_BASE_ADDR),
            ("hmac", top::HMAC_BASE_ADDR),
            ("i2c0", top::I2C0_BASE_ADDR),
            ("keymgr_dpe", top::KEYMGR_DPE_BASE_ADDR),
            ("kmac", top::KMAC_BASE_ADDR),
            ("lc_ctrl_regs", top::LC_CTRL_REGS_BASE_ADDR),
            ("otp_ctrl_core", top::OTP_CTRL_CORE_BASE_ADDR),
            ("pinmux_aon", top::PINMUX_AON_BASE_ADDR),
            ("pwrmgr_aon", top::PWRMGR_AON_BASE_ADDR),
            ("rom_ctrl0_rom", top::ROM_CTRL0_ROM_BASE_ADDR),
            ("rstmgr_aon", top::RSTMGR_AON_BASE_ADDR),
            ("rv_timer", top::RV_TIMER_BASE_ADDR),
            ("spi_device", top::SPI_DEVICE_BASE_ADDR),
            ("spi_host0", top::SPI_HOST0_BASE_ADDR),
            ("sram_ctrl_main_ram", top::SRAM_CTRL_MAIN_RAM_BASE_ADDR),
            ("sram_ctrl_main_regs", top::SRAM_CTRL_MAIN_REGS_BASE_ADDR),
            (
                "sram_ctrl_ret_aon_ram",
                top::SRAM_CTRL_RET_AON_RAM_BASE_ADDR,
            ),
            ("uart0", top::UART0_BASE_ADDR),
        ] {
            assert_eq!(desc.base_addr(name)?, addr, "{name}");
        }
        for (name, size) in [
            ("rom_ctrl0_rom", top::ROM_CTRL0_ROM_SIZE_BYTES),
            ("sram_ctrl_main_ram", top::SRAM_CTRL_MAIN_RAM_SIZE_BYTES),
            (
                "sram_ctrl_ret_aon_ram",
                top::SRAM_CTRL_RET_AON_RAM_SIZE_BYTES,
            ),
        ] {
            assert_eq!(desc.size_bytes(name)?, size, "{name}");
        }
        Ok(())
    }
}
