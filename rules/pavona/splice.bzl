# Copyright lowRISC contributors (OpenTitan project).
# Copyright Mark Hayter.
# Licensed under the Apache License, Version 2.0, see LICENSE for details.
# SPDX-License-Identifier: Apache-2.0

load("@bazel_skylib//lib:dicts.bzl", "dicts")
load("@bazel_skylib//rules:common_settings.bzl", "BuildSettingInfo")
load("//rules/pavona:exec_env.bzl", "ExecEnvInfo")
load("//rules/pavona:providers.bzl", "get_one_binary_file")
load("//rules/pavona:toolchain.bzl", "LOCALTOOLS_TOOLCHAIN")
load("//rules/pavona:hw.bzl", "get_top_attr")
load("//rules/pavona:util.bzl", "get_fallback")
load("//hw/top:defs.bzl", "ALL_TOPS")
load("@nonhermetic//:env.bzl", "BIN_PATHS", "ENV")

# Rules for memory splicing with Vivado.

DEFAULTS = struct(
    rom = "//hw/bitstream/universal:none",
    second_rom = "//hw/bitstream/universal:none",
    otp = "//hw/bitstream/universal:none",
    env = "//hw/bitstream/universal:none",
)

def _splice_params(top_name):
    """
    Return the splicing parameters of a top, from its `bitstream_splice` attribute, a
    dictionary with
    - `otp_size`: the OTP memory map size in 2-byte words (0 without OTP),
    - `otp_padding`: padding words of the OTP image (default 0),
    - `rom_field`: the ROM binary's output to splice, "rom" (scrambled) or "rom32" (default
      "rom"),
    - `rom_instance`: the ROM's processor instance in the memory map file (default "rom"),
    as a struct with those fields. These cover the first ROM and the OTP; a second ROM and the
    OTP's instance are spliced as before.
    """
    for top in ALL_TOPS:
        if top.name == top_name:
            params = get_top_attr(top, "bitstream_splice", required = False)
            if params == None:
                fail("Top `{}` has no bitstream_splice attribute, needed for bitstream splice".format(top_name))
            for key in params:
                if key not in ["otp_size", "otp_padding", "rom_field", "rom_instance"]:
                    fail("Top `{}`'s bitstream_splice has an unknown key `{}`".format(top_name, key))
            if "otp_size" not in params:
                fail("Top `{}`'s bitstream_splice has no `otp_size`".format(top_name))
            if params.get("rom_field", "rom") not in ["rom", "rom32"]:
                fail("Top `{}`'s bitstream_splice `rom_field` must be \"rom\" or \"rom32\"".format(top_name))
            return struct(
                otp_size = params["otp_size"],
                otp_padding = params.get("otp_padding", 0),
                rom_field = params.get("rom_field", "rom"),
                rom_instance = params.get("rom_instance", "rom"),
            )
    fail("Unknown top `{}` for bitstream splice".format(top_name))

def gen_vivado_mem_file(ctx, name, src, tool, otp_size = 1024, otp_padding = 0, swap_nibbles = True, swap_crumbs = False):
    update = ctx.actions.declare_file("{}.update.mem".format(name))
    args = ctx.actions.args()
    if swap_nibbles:
        args.add("--swap-nibbles")
    if swap_crumbs:
        args.add("--swap-crumbs")
    args.add("--otp-size={}".format(otp_size))
    args.add("--otp-padding={}".format(otp_padding))
    args.add_all([src, update])
    ctx.actions.run(
        mnemonic = "GenVivadoImage",
        outputs = [update],
        inputs = [src],
        arguments = [args],
        executable = tool,
        use_default_shell_env = True,
    )
    return update

def vivado_updatemem(ctx, name, src, instance, mmi, update, debug = False):
    spliced = ctx.actions.declare_file("{}.bit".format(name))

    # Vivado's `updatemem` only accepts bitstream filenames that end with `.bit`.
    # If the filename doesn't have that extension, symlink to a name that does.
    if src.extension != "bit":
        tmpsrc = ctx.actions.declare_file("{}.tmpsrc.bit".format(name))
        ctx.actions.symlink(output = tmpsrc, target_file = src)
        src = tmpsrc

    args = ctx.actions.args()
    if debug:
        args.add("--debug")
    args.add("--force")
    args.add("--meminfo", mmi)
    args.add("--data", update)
    args.add("--bit", src)
    args.add("--proc", instance)
    args.add("--out", spliced)

    ctx.actions.run(
        mnemonic = "SpliceBitstream",
        outputs = [spliced],
        inputs = [src, mmi, update],
        arguments = [args],
        executable = "updatemem",
        use_default_shell_env = False,
        env = dicts.add(
            ENV,
            {
                "PATH": BIN_PATHS["updatemem"] + ":/bin:/usr/bin:/usr/local/bin",
            },
        ),
    )
    return spliced

def update_usr_access(ctx, name, src, tool):
    """Updates the USR_ACCESS value in the bistream.

    Updating the USR_ACCESS gives each spliced bitstream a unique value that
    can be printed out by the ROM so that test tools can determine if they are
    running with the correct bitstream for that test.
    """
    output = ctx.actions.declare_file("{}.bit".format(name))
    args = ctx.actions.args()
    args.add_all([
        "--rcfile=",
        "fpga",
        "update-usr-access",
        src,
        output,
    ])
    ctx.actions.run(
        mnemonic = "UpdateUsrAccessValue",
        outputs = [output],
        inputs = [src],
        arguments = [args],
        executable = tool,
    )
    return output

def _bitstream_splice_impl(ctx):
    tc = ctx.toolchains[LOCALTOOLS_TOOLCHAIN]
    if ctx.attr.exec_env.label.name == "none":
        # This is required so that this rule won't fail in bazel queries.
        print("{}: No exec_env.  Nothing to do.".format(ctx.label))
        return DefaultInfo()
    if ExecEnvInfo not in ctx.attr.exec_env:
        fail("Not an exec_env:", ctx.attr.exec_env.label)

    exec_env = ctx.attr.exec_env[ExecEnvInfo]
    src = ctx.file.src if ctx.file.src else exec_env.base_bitstream

    # If configured to skip bitstream loading, do not splice and forward the file:
    # opentitantool skips loading if the file is named `skip.bit`.
    if ctx.attr.skip:
        return [DefaultInfo(files = depset([src]))]

    # OTP size in number of 2-byte words, and the ROM's output and instance.
    params = _splice_params(ctx.attr._top[BuildSettingInfo].value)
    otp_size = params.otp_size
    otp_padding = params.otp_padding

    # Splice in a ROM image if we have one either in attrs or the exec_env.
    if not ctx.attr.rom or ctx.attr.rom.label.name == "none":
        rom = exec_env.rom
    else:
        rom = ctx.attr.rom

    if rom and rom.label.name != "none":
        rom = get_one_binary_file(rom, field = params.rom_field, providers = [exec_env.provider])
        mem = gen_vivado_mem_file(
            ctx = ctx,
            name = "{}-rom".format(ctx.label.name),
            src = rom,
            tool = tc.tools.gen_mem_image,
            otp_size = otp_size,
            swap_nibbles = ctx.attr.swap_nibbles,
        )
        src = vivado_updatemem(
            ctx = ctx,
            name = "{}-rom".format(ctx.label.name),
            src = src,
            instance = params.rom_instance,
            mmi = get_fallback(ctx, "file.mmi", exec_env),
            update = mem,
            debug = ctx.attr.debug,
        )

    # Splice in a Second ROM image if we have one either in attrs or the exec_env.
    if not ctx.attr.second_rom or ctx.attr.second_rom.label.name == "none":
        second_rom = exec_env.second_rom
    else:
        second_rom = ctx.attr.second_rom

    if second_rom and second_rom.label.name != "none":
        second_rom = get_one_binary_file(second_rom, field = "rom", providers = [exec_env.provider])
        mem = gen_vivado_mem_file(
            ctx = ctx,
            name = "{}-second-rom".format(ctx.label.name),
            src = second_rom,
            tool = tc.tools.gen_mem_image,
            swap_nibbles = ctx.attr.swap_nibbles,
            # The second ROM BRAMs in bitstreams for dual-ROM designs are
            # "crumb-endian". In other words, not only are the nibbles within a
            # byte swapped, so are the 2-bit "crumbs" within each nibble.
            #
            # For example, the byte 0b1100_1001 becomes 0b0110_0011.
            swap_crumbs = True,
        )
        src = vivado_updatemem(
            ctx = ctx,
            name = "{}-second-rom".format(ctx.label.name),
            src = src,
            instance = "rom1",
            mmi = get_fallback(ctx, "file.mmi", exec_env),
            update = mem,
            debug = ctx.attr.debug,
        )

    # Splice in an OTP image if we have one either in attrs or the exec_env.
    if not ctx.attr.otp or ctx.attr.otp.label.name == "none":
        otp = exec_env.otp
    else:
        otp = ctx.file.otp
    if otp:
        if otp_size == 0:
            fail("Top `{}` has no OTP (`bitstream_splice.otp_size` is 0) but an OTP image was given to splice".format(ctx.attr._top[BuildSettingInfo].value))
        mem = gen_vivado_mem_file(
            ctx = ctx,
            name = "{}-otp".format(ctx.label.name),
            src = otp,
            tool = tc.tools.gen_mem_image,
            otp_size = otp_size,
            otp_padding = otp_padding,
            swap_nibbles = ctx.attr.swap_nibbles,
        )
        src = vivado_updatemem(
            ctx = ctx,
            name = "{}-otp".format(ctx.label.name),
            src = src,
            instance = "otp",
            mmi = get_fallback(ctx, "file.mmi", exec_env),
            update = mem,
            debug = ctx.attr.debug,
        )
    output = update_usr_access(
        ctx = ctx,
        name = ctx.label.name,
        src = src,
        tool = tc.tools.opentitantool,
    )
    return DefaultInfo(files = depset([output]))

bitstream_splice_ = rule(
    implementation = _bitstream_splice_impl,
    attrs = {
        "src": attr.label(allow_single_file = True, doc = "The bitstream to splice"),
        "otp": attr.label(allow_single_file = True, doc = "The OTP image to splice into the bitstream"),
        "mmi": attr.label(allow_single_file = True, doc = "The meminfo file"),
        "rom": attr.label(doc = "The ROM image to splice into the bitstream"),
        "second_rom": attr.label(doc = "The Second ROM image to splice into the bitstream"),
        "exec_env": attr.label(providers = [[ExecEnvInfo], [DefaultInfo]], mandatory = True, doc = "The exec_env to splice for"),
        "swap_nibbles": attr.bool(default = True, doc = "Swap nybbles while preparing the memory image"),
        "debug": attr.bool(default = False, doc = "Emit debug info while updating"),
        "skip": attr.bool(default = False, doc = "Skip splice and do not modify the bitstream"),
        "_top": attr.label(doc = "The hardware top-level name", default = "//hw/top"),
    },
    toolchains = [LOCALTOOLS_TOOLCHAIN],
)

def bitstream_splice(**kwargs):
    bitstream_splice_(
        skip = select({
            Label("//hw/bitstream:bitstream_skip"): True,
            "//conditions:default": False,
        }),
        **kwargs
    )
