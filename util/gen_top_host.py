#!/usr/bin/env python3
# Copyright Mark Hayter.
# Licensed under the Apache License, Version 2.0, see LICENSE for details.
# SPDX-License-Identifier: Apache-2.0
"""Generate a host-side description of a top level from its complete configuration.

Host tools such as opentitantool are currently built for one top level and get its
addresses and pinmux tables at compile time. This generator writes the same information
to a JSON file that host tools can load at run time instead:

    <outdir>/top_<topname>.host.json

The description contains, for each address space, the base address and size of every
device register block, memory and subrange (such as "mmio"), and the IP block type of each
device ("uart" for uart0). It also contains the
top's enumerations, using the same names as the generated Rust code: alert handler
peripherals and alerts, pinmux selections and pads, power manager wakeups and reset
requests, reset manager software resets and clock manager clocks. For the reset manager
it gives the bit of each reset cause in RESET_INFO, and for the clock manager whether it
supports external clock bypass (the EXTCLK registers).

The register offsets of the IP blocks in REGISTER_IPS are under "per_top_used_regs", by
block type and register name. A multiregister of several registers is one entry giving the
offset of the first, the count and the stride (NAME_0, NAME_1, ... in the generated headers).
The bit fields of the registers in FIELD_REGISTERS are under "per_top_used_fields", by block type,
register name and field name, as {"lsb", "width"}: host code takes them from here because
their positions depend on how the block was generated for the top.
If the OTP controller is generated with ipgen, "otp_ctrl" gives its memory map: the
partitions and items, with their byte offsets and sizes in OTP.


The IP block descriptions are read as topgen reads them: those of the top's own and
generated IPs from the top's directory (by default the one containing the complete
configuration, hw/top_<topname>/data/autogen/), which may be outside this repository, and
those of the other IPs from hw/ip under --repo-top.

If the top has a JTAG ID package (rtl/jtag_id_pkg.sv in the top's directory), the
description also gives the JTAG IDCODEs of the debug module TAP (dm_idcode) and the life
cycle controller TAP (lc_idcode); on a top with one combined TAP they are the same.
"""
import argparse
import json
import re
from pathlib import Path
from typing import Dict, List, Optional, Tuple

from basegen.lib import Name
from basegen.typing import ConfigT
import hjson

from reggen.lib import check_bool
from reggen.multi_register import MultiRegister
from topgen.lib import (RustArrayMapping, RustEnum, TopGen, find_module, find_module_by_name,
                        get_ip_hjson_path, is_ipgen, load_completecfg_and_blocks, top_dir_of)
from topgen.typing import IpBlocksT

REPO_TOP = Path(__file__).parents[1].resolve()
# The clock manager's default for ext_clk_bypass (hw/ip_templates/clkmgr/data/
# clkmgr.tpldesc.hjson).
CLKMGR_EXT_CLK_BYPASS_DEFAULT = True

# A localparam in a JTAG ID package, such as
#   localparam logic [3:0] JTAG_VERSION = 4'h1;
LOCALPARAM_RE = re.compile(
    r"localparam\s+logic\s*\[\s*(\d+)\s*:\s*(\d+)\s*\]\s*(\w+)\s*=\s*([^;]*);")
# A sized literal, such as 4'h1, 4'd12 or 7'b110_1111.
LITERAL_RE = re.compile(r"(\d+)\s*'\s*([bBoOdDhH])\s*([0-9a-fA-F_]+)")
LITERAL_BASES = {"b": 2, "o": 8, "d": 10, "h": 16}
# Bits of the TAP type field (bits 15:12 of an IDCODE) that mark a debug module TAP and a
# life cycle controller TAP.
IDCODE_TAP_TYPE_SHIFT = 12
IDCODE_TAP_TYPE_DM = 1 << 0
IDCODE_TAP_TYPE_LC = 1 << 1
# The reset causes at the bottom of the reset manager's RESET_INFO register, before the
# hardware reset requests (HW_REQ), named as the register's fields.
RESET_INFO_FIXED = ["Por", "LowPowerExit", "SwReset"]
# The IP blocks whose register offsets the description gives, by block type: those that are
# generated per top (ipgen, or a top's own ip directory) and that host code addresses by
# register, such as the rv_dm csr_rw test. Host code takes the registers of blocks that every
# top takes from hw/ip from their hw/ip descriptions (FIXED_IPS in sw/host/ot_hal/BUILD).
# An IP with more than one register block (such as lc_ctrl: regs and dmi) is listed as
# "<ip>:<block>"; its entry in the description is still under the IP's name.
REGISTER_IPS = [
    "alert_handler", "clkmgr", "flash_ctrl", "gpio", "otp_ctrl", "pinmux", "pwm", "pwrmgr",
    "rstmgr", "sensor_ctrl",
]
# The registers whose fields are under "per_top_used_fields", by IP block type.
FIELD_REGISTERS = {
    "alert_handler": ["CLASSA_CTRL_SHADOWED"],
    "clkmgr": ["EXTCLK_CTRL", "EXTCLK_CTRL_REGWEN", "EXTCLK_STATUS"],
    "otp_ctrl": ["DIRECT_ACCESS_CMD", "STATUS"],
    "rstmgr": ["ALERT_INFO_CTRL", "CPU_INFO_CTRL", "CPU_REGWEN"],
}
# The clock manager's default for ext_clk_bypass (hw/ip_templates/clkmgr/data/
# clkmgr.tpldesc.hjson).
CLKMGR_EXT_CLK_BYPASS_DEFAULT = True


def enum_dict(enum: RustEnum) -> Dict[str, int]:
    """Return the variants of a generated Rust enum as a name -> value dict."""
    return {name.as_rust_enum(): value for name, value, _ in enum.constants}


def mapping_dict(mapping: RustArrayMapping) -> Dict[str, str]:
    """Return a generated Rust array mapping as a variant name -> variant name dict."""
    return {
        in_name.as_rust_enum(): out_name.as_rust_enum()
        for in_name, out_name in mapping.mapping.items()
    }


def region_dict(region) -> Dict[str, int]:
    return {"base_addr": int(region.base_addr), "size_bytes": int(region.size_bytes)}


def split_concatenation(expr: str) -> List[str]:
    """Split the inside of a {...} concatenation at its top-level commas."""
    parts, depth, start = [], 0, 0
    for i, char in enumerate(expr):
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
        elif char == "," and depth == 0:
            parts.append(expr[start:i])
            start = i + 1
    parts.append(expr[start:])
    return [part.strip() for part in parts]


def eval_param_expr(expr: str, params: Dict[str, Tuple[int, int]]) -> Tuple[int, int]:
    """Evaluate a localparam value: a sized literal, an earlier localparam, or a
    concatenation of those. Returns (value, width in bits)."""
    expr = expr.strip()
    if expr.startswith("{") and expr.endswith("}"):
        value, width = 0, 0
        for part in split_concatenation(expr[1:-1]):
            part_value, part_width = eval_param_expr(part, params)
            value = (value << part_width) | part_value
            width += part_width
        return value, width
    match = LITERAL_RE.fullmatch(expr)
    if match:
        width = int(match.group(1))
        value = int(match.group(3).replace("_", ""), LITERAL_BASES[match.group(2).lower()])
        if value >> width:
            raise ValueError(f"{expr} does not fit in {width} bits")
        return value, width
    if expr in params:
        return params[expr]
    raise ValueError(f"Cannot evaluate {expr!r}: not a sized literal, an earlier "
                     "localparam or a concatenation")


def strip_comments(text: str) -> str:
    """Return SystemVerilog `text` without its comments, keeping its line breaks."""
    text = re.sub(r"/\*.*?\*/", lambda m: "\n" * m.group().count("\n"), text, flags=re.DOTALL)
    return re.sub(r"//[^\n]*", "", text)


def parse_localparams(text: str) -> Dict[str, Tuple[int, int]]:
    """Return the `localparam logic [msb:lsb]` values of a package, in declaration
    order, as {name: (value, width)}. Only the forms used by the JTAG ID packages are
    supported."""
    text = strip_comments(text)
    params: Dict[str, Tuple[int, int]] = {}
    for msb, lsb, name, expr in LOCALPARAM_RE.findall(text):
        width = int(msb) - int(lsb) + 1
        try:
            value, value_width = eval_param_expr(expr, params)
        except ValueError as e:
            raise ValueError(f"localparam {name} = {' '.join(expr.split())}: {e}") from e
        if value_width != width:
            raise ValueError(f"{name} is {width} bits wide but its value has {value_width}")
        params[name] = (value, width)
    return params


def jtag_idcodes(text: str) -> Dict[str, int]:
    """Return the debug module and life cycle controller IDCODEs of a JTAG ID package.

    Each is the first `*IDCODE` localparam whose TAP type field has the DM or the LC bit
    set. A package with no such IDCODE gives no entry. An `*IDCODE` declared in a form
    that parse_localparams() doesn't read is an error, naming its line.
    """
    params = parse_localparams(text)
    stripped = strip_comments(text)
    for match in re.finditer(r"\b(\w*IDCODE)\s*=", stripped):
        if match.group(1) not in params:
            line = stripped.count("\n", 0, match.start()) + 1
            raise ValueError(f"line {line}: cannot read the declaration of {match.group(1)}; "
                             "expected localparam logic [msb:lsb] NAME = value;")
    idcodes: Dict[str, int] = {}
    for name, (value, width) in params.items():
        if not name.endswith("IDCODE"):
            continue
        if width != 32:
            raise ValueError(f"{name} is {width} bits wide, not 32")
        tap_type = (value >> IDCODE_TAP_TYPE_SHIFT) & 0xf
        if tap_type & IDCODE_TAP_TYPE_DM:
            idcodes.setdefault("dm_idcode", value)
        if tap_type & IDCODE_TAP_TYPE_LC:
            idcodes.setdefault("lc_idcode", value)
    return idcodes


def reset_info_bits(completecfg: ConfigT) -> Dict[str, int]:
    """Return the bit of each reset cause in the reset manager's RESET_INFO register.

    The layout is the reset manager's (hw/ip_templates/rstmgr/data/rstmgr.hjson.tpl): the
    fixed causes, then a HW_REQ bit for each of the top's reset requests, which are the reset
    manager's `reqs`: the peripheral requests (named as in the power manager's reset request
    enum, such as AonTimerAonAonTimerRstReq), then the internal ones and the debug ones (named
    as in the top config, such as MainPwr, Esc and Ndm).
    """
    bits = {name: bit for bit, name in enumerate(RESET_INFO_FIXED)}
    requests = completecfg.get("reset_requests", {})
    names = [(Name.from_snake_case(request["module"]) +
              Name.from_snake_case(request["name"])).as_camel_case()
             for request in requests.get("peripheral", [])]
    names += [request["name"] for kind in ("int", "debug") for request in requests.get(kind, [])]
    for name in names:
        if name in bits:
            raise ValueError(f"Reset cause {name} appears twice in RESET_INFO")
        bits[name] = len(bits)
    return bits


def register_offsets(block, reg_block_name: Optional[str] = None) -> Dict[str, object]:
    """Return the offset of each register and window of register block `reg_block_name` of an
    IP block, or of its only register block. A multiregister of several registers gives
    {"offset", "count", "stride"} instead; its registers are NAME_0, NAME_1, ... at
    offset + n * stride."""
    names = ", ".join(str(name) for name in block.reg_blocks)
    if reg_block_name is None:
        if len(block.reg_blocks) != 1:
            raise ValueError(f"IP {block.name} has register blocks {names}: name one in "
                             f"REGISTER_IPS as {block.name}:<block>")
        (reg_block, ) = block.reg_blocks.values()
    else:
        if reg_block_name not in block.reg_blocks:
            raise ValueError(f"IP {block.name} has no register block {reg_block_name} "
                             f"(it has {names})")
        reg_block = block.reg_blocks[reg_block_name]
    offsets: Dict[str, object] = {}
    flat = {}
    for reg in reg_block.all_regs:
        if isinstance(reg, MultiRegister) and len(reg.cregs) > 1:
            first = reg.cregs[0].offset
            stride = reg.cregs[1].offset - first
            offsets[reg.name] = {"offset": first, "count": len(reg.cregs), "stride": stride}
            flat.update({f"{reg.name}_{n}": first + n * stride for n in range(len(reg.cregs))})
        else:
            # A multiregister of one register is named like a plain register.
            name, offset = (reg.cregs[0].name, reg.cregs[0].offset) \
                if isinstance(reg, MultiRegister) else (reg.name, reg.offset)
            offsets[name] = offset
            flat[name] = offset
    # The entries must describe exactly the registers in regtool's flattened list.
    if flat != {reg.name: reg.offset for reg in reg_block.flat_regs}:
        raise ValueError(f"{block.name}: registers don't match the flattened register list")
    offsets.update({window.name: window.offset for window in reg_block.windows})
    return offsets


def register_fields(block, names: List[str]) -> Dict[str, Dict[str, Dict[str, int]]]:
    """Return the fields of the named registers of an IP block with one register block, as
    {"lsb", "width"} by field name. Registers the block doesn't have are left out (Scafi's
    reset manager has no alert crash dump registers)."""
    (reg_block, ) = block.reg_blocks.values()
    regs = {reg.name: reg for reg in reg_block.flat_regs}
    fields = {}
    for name in names:
        if name not in regs:
            continue
        fields[name] = {
            field.name: {"lsb": field.bits.lsb, "width": field.bits.width()}
            for field in regs[name].fields
        }
    return fields


def alert_classes(block) -> Dict[str, object]:
    """Return the alert handler's class configuration that the ROM's alert driver programs:
    the numbers of classes, escalation phases and local alerts, and the value of each class
    in the ALERT_CLASS_SHADOWED and LOC_ALERT_CLASS_SHADOWED registers."""
    (reg_block, ) = block.reg_blocks.values()
    regs = {reg.name: reg for reg in reg_block.flat_regs}

    def class_values(multireg: str) -> Dict[str, int]:
        # The first register of the multiregister: NAME_0, or NAME when it has only one
        # register (a top with one local alert, for example), which reggen doesn't suffix.
        reg = regs.get(f"{multireg}_0") or regs.get(multireg)
        if reg is None:
            raise ValueError(f"{block.name} has no {multireg} register")
        (field, ) = reg.fields
        return {entry.name: entry.value for entry in field.enum}

    values = class_values("ALERT_CLASS_SHADOWED")
    if values != class_values("LOC_ALERT_CLASS_SHADOWED"):
        raise ValueError(f"{block.name}: alert and local alert class values differ")

    def param(name: str) -> int:
        return block.params.get(name).expand_value(f"reading {block.name}.{name}")

    return {
        "num_classes": param("N_CLASSES"),
        "num_phases": param("N_PHASES"),
        "num_local_alerts": param("N_LOC_ALERT"),
        "class_values": values,
    }


def load_otp_mmap(completecfg: ConfigT, repo_top: Path,
                  top_dir: Path) -> Optional[Dict[str, object]]:
    """Load the OTP memory map of the top's OTP controller from its ipgen configuration
    (ip_autogen/otp_ctrl/data/top_<top>_otp_ctrl.ipconfig.hjson in the top's directory, named
    after the block type as topgen names it). Returns None if the top has no OTP controller
    or it is not generated with ipgen."""
    module = find_module(completecfg["module"], "otp_ctrl")
    if not module or not is_ipgen(module):
        return None
    data_dir = get_ip_hjson_path(module["type"], completecfg, repo_top, top_dir).parent
    ipconfig = data_dir / f"top_{completecfg['name']}_{module['type']}.ipconfig.hjson"
    return hjson.loads(ipconfig.read_text())["param_values"]["otp_mmap"]


def otp_map(otp_mmap: Dict[str, object]) -> Dict[str, object]:
    """Return the partitions and items of an OTP memory map, by name.

    A partition's digest is its item marked as a digest, and its zeroization marker its item
    marked as one (*_ZER), if it has them; the DAI always accesses both 64 bits at a time.
    Secret partitions are scrambled and accessed 64 bits at a time through the DAI.
    """
    def marked(part, flag: str, what: str):
        marked_items = [item for item in part["items"] if item.get(flag)]
        if len(marked_items) > 1:
            raise ValueError(f"OTP partition {part['name']} has more than one {what}")
        if not marked_items:
            return None
        return {"offset": int(marked_items[0]["offset"]), "size": int(marked_items[0]["size"])}

    partitions = {}
    items = {}
    for part in otp_mmap["partitions"]:
        partitions[part["name"]] = {
            "offset": int(part["offset"]),
            "size": int(part["size"]),
            "secret": bool(part["secret"]),
            "hw_digest": bool(part["hw_digest"]),
            "digest": marked(part, "isdigest", "digest"),
            "zer": marked(part, "iszer", "zeroization marker"),
        }
        for item in part["items"]:
            if item["name"] in items:
                raise ValueError(f"OTP item {item['name']} is in partitions "
                                 f"{items[item['name']]['partition']} and {part['name']}")
            items[item["name"]] = {
                "offset": int(item["offset"]),
                "size": int(item["size"]),
                "partition": part["name"],
            }
    return {"partitions": partitions, "items": items}


def host_description(completecfg: ConfigT, name_to_block: IpBlocksT,
                     jtag_id_pkg_text: Optional[str] = None,
                     otp_mmap: Optional[Dict[str, object]] = None) -> Dict[str, object]:
    """Build the host description of a top from its loaded complete configuration."""
    helper = TopGen(completecfg, name_to_block, RustEnum, RustArrayMapping)
    modules = completecfg["module"]

    desc: Dict[str, object] = {
        "SPDX-License-Identifier": "Apache-2.0",
        "generator": "util/gen_top_host.py",
        "name": completecfg["name"],
    }
    if jtag_id_pkg_text is not None:
        desc.update(jtag_idcodes(jtag_id_pkg_text))

    addr_spaces = {}
    for addr_space in completecfg["addr_spaces"]:
        name = addr_space["name"]
        addr_spaces[name] = {
            "devices": {
                region.short_name.as_snake_case(): {
                    **region_dict(region),
                    "ip": find_module_by_name(modules, inst_name)["type"],
                }
                for (inst_name, _), region in helper.devices(name)
            },
            "memories": {
                region.short_name.as_snake_case(): region_dict(region)
                for _, region in helper.memories(name)
            },
            "subranges": {
                subspace_name: region_dict(region)
                for subspace_name, _, region in helper.subranges[name]
            },
        }
    desc["addr_spaces"] = addr_spaces

    registers = {}
    for entry in REGISTER_IPS:
        ip, _, reg_block_name = entry.partition(":")
        if ip in name_to_block:
            registers[ip] = register_offsets(name_to_block[ip], reg_block_name or None)
    desc["per_top_used_regs"] = registers
    desc["per_top_used_fields"] = {
        ip: register_fields(name_to_block[ip], names)
        for ip, names in FIELD_REGISTERS.items() if ip in name_to_block
    }
    if otp_mmap is not None:
        desc["otp_ctrl"] = otp_map(otp_mmap)

    if find_module(modules, "alert_handler"):
        desc["alert_handler"] = {
            "peripherals": enum_dict(helper.alert_sources),
            "alerts": enum_dict(helper.alert_alerts),
            "alert_to_peripheral": mapping_dict(helper.alert_mapping),
            **alert_classes(name_to_block["alert_handler"]),
        }

    if find_module(modules, "pinmux"):
        io_counts = completecfg["pinmux"]["io_counts"]
        dedicated = io_counts["dedicated"]
        desc["pinmux"] = {
            "num_mio_pads": int(io_counts["muxed"]["pads"]),
            "num_dio_pads": int(dedicated["inouts"] + dedicated["inputs"] +
                                dedicated["outputs"]),
            "peripheral_in": enum_dict(helper.pinmux_peripheral_in),
            "insel": enum_dict(helper.pinmux_insel),
            "mio_out": enum_dict(helper.pinmux_mio_out),
            "outsel": enum_dict(helper.pinmux_outsel),
            "direct_pads": enum_dict(helper.direct_pads),
            "muxed_pads": enum_dict(helper.muxed_pads),
        }

    if find_module(modules, "pwrmgr"):
        desc["pwrmgr"] = {
            "wakeups": enum_dict(helper.pwrmgr_wakeups),
            "reset_requests": enum_dict(helper.pwrmgr_reset_requests),
        }

    if find_module(modules, "rstmgr"):
        desc["rstmgr"] = {
            "sw_resets": enum_dict(helper.rstmgr_sw_rsts),
            "reset_info": reset_info_bits(completecfg),
        }

    clkmgr = find_module(modules, "clkmgr")
    if clkmgr:
        desc["clkmgr"] = {
            "gateable_clocks": enum_dict(helper.clkmgr_gateable_clocks),
            "hintable_clocks": enum_dict(helper.clkmgr_hintable_clocks),
            "ext_clk_bypass": check_bool(
                clkmgr.get("ipgen_params", {}).get("ext_clk_bypass",
                                                   CLKMGR_EXT_CLK_BYPASS_DEFAULT),
                "clkmgr ext_clk_bypass"),
        }

    return desc


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--completecfg", "-t",
                        type=Path,
                        required=True,
                        help="Complete top level configuration Hjson.")
    parser.add_argument("--outdir", "-o",
                        type=Path,
                        default=None,
                        help="Output directory. Defaults to the directory of the complete "
                             "configuration.")
    parser.add_argument("--repo-top",
                        type=Path,
                        default=REPO_TOP,
                        help="Repository whose hw/ip holds the descriptions of the IP blocks "
                             "that are not the top's own or generated. Defaults to the "
                             "repository containing this script.")
    parser.add_argument("--top-dir",
                        type=Path,
                        default=None,
                        help="Directory of the top (hw/top_<topname>), under which its "
                             "generated and top-specific IP block descriptions are found. "
                             "Defaults to the top directory containing --completecfg "
                             "(hw/top_<topname>/data/autogen/top_<topname>.gen.hjson).")
    jtag = parser.add_mutually_exclusive_group()
    jtag.add_argument("--jtag-id-pkg",
                      type=Path,
                      default=None,
                      help="JTAG ID package of the top. Defaults to rtl/jtag_id_pkg.sv under "
                           "the top's directory, if it exists.")
    jtag.add_argument("--no-jtag-id-pkg",
                      action="store_true",
                      help="The top has no JTAG ID package: don't look for one. Bazel always "
                           "passes --jtag-id-pkg or this, so that its result doesn't depend on "
                           "what is in the source tree.")
    args = parser.parse_args()

    top_dir = args.top_dir or top_dir_of(args.completecfg)
    completecfg, name_to_block = load_completecfg_and_blocks(args.completecfg, args.repo_top,
                                                             top_dir)
    jtag_id_pkg = args.jtag_id_pkg
    if jtag_id_pkg is None and not args.no_jtag_id_pkg:
        default = top_dir / "rtl/jtag_id_pkg.sv"
        jtag_id_pkg = default if default.exists() else None
    desc = host_description(completecfg, name_to_block,
                            jtag_id_pkg.read_text() if jtag_id_pkg else None,
                            load_otp_mmap(completecfg, args.repo_top, top_dir))

    outdir = args.outdir or args.completecfg.parent
    outfile = outdir / f"top_{completecfg['name']}.host.json"
    outfile.write_text(json.dumps(desc, indent=2) + "\n")


if __name__ == "__main__":
    main()
