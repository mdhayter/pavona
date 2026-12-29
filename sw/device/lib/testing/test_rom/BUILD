# Copyright lowRISC contributors (OpenTitan project).
# Copyright Mark Hayter.
# Licensed under the Apache License, Version 2.0, see LICENSE for details.
# SPDX-License-Identifier: Apache-2.0

load("//hw/top:defs.bzl", "pavona_alias_top_attr", "pavona_if_instance", "pavona_if_ip", "pavona_if_top_attr_true", "pavona_require_top", "pavona_select_ips", "pavona_test_envs", "pavona_test_rom_envs")
load(
    "//rules/pavona:defs.bzl",
    "PAVONA_CPU",
    "pavona_binary",
    "pavona_test",
)
load("//rules/pavona:legacy.bzl", "legacy_rom_targets")
load("//rules:files.bzl", "output_groups")
load("//rules:linker.bzl", "ld_library")
load("@rules_pkg//pkg:mappings.bzl", "pkg_files")

package(default_visibility = ["//visibility:public"])

filegroup(
    name = "doc_files",
    srcs = glob(["**/*.md"]),
)

ld_library(
    name = "linker_script",
    defines = pavona_if_instance(
        "rom_ctrl1",
        ["HAS_ROM_CTRL1"],
        [],
    ),
    script = "test_rom.ld",
    deps = [
        "//hw/top:top_ld",
        "//sw/device:info_sections",
        "//sw/device/lib/testing/test_framework:ottf_ld_top_config",
        "//sw/device/silicon_creator/lib/base:static_critical_sections",
    ],
)

pavona_binary(
    name = "test_rom",
    collect_code_coverage = 0,
    # TODO: Consider moving the in-tree tops to the `test_rom_envs` attribute too, set in
    # `pavona_top()` in hw/top_egret/defs.bzl and hw/top_dragonfly/defs.bzl, so that this list
    # is only `pavona_test_rom_envs()`. Move each top's entries in the same change: the list and
    # the attribute are not deduplicated.
    exec_env = [
        "//hw/top_egret:fpga_cw310",
        "//hw/top_egret:fpga_cw305",
        "//hw/top_egret:fpga_cw340",
        "//hw/top_egret:sim_dv_base",
        "//hw/top_egret:sim_verilator_base",
        "//hw/top_dragonfly:sim_dv_base",
        "//hw/top_dragonfly:sim_verilator_base",
    ] + pavona_test_rom_envs(),
    features = ["use_lld"],
    kind = "rom",
    linker_script = ":linker_script",
    deps = [
        ":test_rom_lib",
    ],
)

[
    # Generate targets with `sim_dv` and `sim_verilator` suffixes as expected
    # by dvsim.
    alias(
        name = "test_rom_{}".format(env),
        actual = ":test_rom",
    )
    for env in [
        "sim_dv",
        "sim_verilator",
    ]
]

# Create the legacy ROM target names so that existing splicing rules
# can find the test_rom VMEM files.
legacy_rom_targets(
    suffixes = {
        "fpga_cw310": ["//hw/top_egret:fpga_cw310"],
        "fpga_cw305": ["//hw/top_egret:fpga_cw305"],
        "fpga_cw340": ["//hw/top_egret:fpga_cw340"],
    },
    target = "test_rom",
)

[
    filegroup(
        name = "test_rom_{}_hashfile".format(dev),
        srcs = [":test_rom"],
        output_group = "{}_hashfile".format(dev),
    )
    for dev in [
        "sim_dv",
        "sim_verilator",
        "fpga_cw305",
        "fpga_cw310",
        "fpga_cw340",
    ]
]

# TODO(lowrisc/opentitan#12905): Use a slightly hollowed out version of the silicon_creator bootstrap
# and other functions necessary to build the test_rom for tops with no OTP or life cycle
# controller.
cc_library(
    name = "no_otp_test_rom_lib",
    srcs = [
        "no_otp_fake_driver_funcs.c",
        "//sw/device/silicon_creator/lib/drivers:no_otp_test_rom_driver_srcs",
        "//sw/device/silicon_creator/rom:no_otp_test_rom_bootstrap_srcs",
    ],
    local_defines = pavona_if_ip(
        "flash_ctrl",
        ["HAS_FLASH_CTRL"],
        [],
    ) + pavona_if_ip(
        "otp_ctrl",
        ["HAS_OTP_CTRL"],
        [],
    ) + pavona_if_ip(
        "lc_ctrl",
        ["HAS_LC_CTRL"],
        [],
    ),
    # This should be built only for tops with no OTP and skipped if using wildcards.
    tags = ["manual"],
    deps = [
        "//hw/top:flash_ctrl_c_regs",
        "//hw/top:gpio_c_regs",
        "//hw/top:rstmgr_c_regs",
        "//hw/top:spi_device_c_regs",
        "//hw/top:top_lib",
        "//hw/top/dt",
        "//sw/device/lib/base:abs_mmio",
        "//sw/device/lib/base:multibits",
        "//sw/device/lib/dif:rstmgr",
        "//sw/device/lib/runtime:hart",
        "//sw/device/silicon_creator/lib:stack_utilization",
        "//sw/device/silicon_creator/lib/base:chip",
        "//sw/device/silicon_creator/lib/base:sec_mmio",
    ],
)

cc_library(
    name = "egret_test_rom_lib",
    deps = [
        "//sw/device/lib/dif:rstmgr",
        "//sw/device/silicon_creator/lib/drivers:flash_ctrl",
        "//sw/device/silicon_creator/lib/drivers:retention_sram",
        "//sw/device/silicon_creator/rom:bootstrap",
    ],
)

cc_library(
    name = "dragonfly_test_rom_lib",
    srcs = [
        "dragonfly_fake_driver_funcs.c",
    ],
    deps = [
        "//sw/device/lib/dif:rstmgr",
        "//sw/device/silicon_creator/lib/drivers:retention_sram",
    ],
)

alias(
    name = "target_test_rom_lib",
    # A top without OTP gets fake versions of the drivers that read it; a top
    # without flash gets fake flash driver functions.
    actual = pavona_select_ips(
        [
            (
                {"otp_ctrl": False},
                ":no_otp_test_rom_lib",
            ),
            (
                {"flash_ctrl": False},
                ":dragonfly_test_rom_lib",
            ),
        ],
        ":egret_test_rom_lib",
    ),
    visibility = ["//visibility:private"],
)

# TODO(lowrisc/opentitan#12905): Use a slightly hollowed out version of the silicon_creator manifest
# implementation when building the test_rom for tops with no OTP or life cycle controller.
cc_library(
    name = "no_otp_test_rom_manifest",
    # The drivers come from no_otp_test_rom_lib, which compiles them with its defines.
    srcs = [
        "//sw/device/silicon_creator/lib:no_otp_test_rom_manifest_srcs",
    ],
    # This should be built only for tops with no OTP and skipped if using wildcards.
    tags = ["manual"],
    deps = [
        "//hw/top:flash_ctrl_c_regs",
        "//hw/top:spi_device_c_regs",
        "//hw/top:top_memory",
        "//hw/top/dt",
        "//sw/device/lib/base:abs_mmio",
        "//sw/device/lib/base:macros",
        "//sw/device/lib/base:multibits",
        "//sw/device/silicon_creator/lib:epmp_state",
        "//sw/device/silicon_creator/lib:error",
        "//sw/device/silicon_creator/lib:keymgr_binding",
        "//sw/device/silicon_creator/lib/base:chip",
        "//sw/device/silicon_creator/lib/base:sec_mmio",
        "//sw/device/silicon_creator/lib/drivers:lifecycle_headers",
        "//sw/device/silicon_creator/lib/sigverify:ecdsa_p256_key",
        "//sw/device/silicon_creator/lib/sigverify:rsa_key",
        "//sw/device/silicon_creator/lib/sigverify:spx_key",
    ],
)

alias(
    name = "test_rom_manifest",
    actual = pavona_if_ip(
        "otp_ctrl",
        "//sw/device/silicon_creator/lib:manifest",
        ":no_otp_test_rom_manifest",
    ),
)

cc_library(
    name = "test_rom_core_intf",
    hdrs = ["test_rom_core.h"],
)

cc_library(
    name = "test_rom_core_none",
    srcs = ["test_rom_core_none.c"],
    deps = [":test_rom_core_intf"],
)

# The active top's functions for a core other than rv_core_ibex.
pavona_alias_top_attr(
    name = "test_rom_core",
    attr_name = "test_rom_core",
    default = ":test_rom_core_none",
    required = False,
)

cc_library(
    name = "test_rom_lib",
    srcs = [
        "test_rom.c",
        "test_rom_start.S",
    ],
    local_defines = pavona_if_ip(
        "rv_core_ibex",
        ["HAS_RV_CORE_IBEX"],
        [],
    ) + pavona_if_ip(
        "flash_ctrl",
        ["HAS_FLASH_CTRL"],
        [],
    ) + pavona_if_ip(
        "otp_ctrl",
        ["HAS_OTP_CTRL"],
        [],
    ) + pavona_if_instance(
        "sram_ctrl_ret_aon",
        ["HAS_RETENTION_RAM"],
        [],
    ) + pavona_if_instance(
        "rom_ctrl1",
        ["HAS_ROM_CTRL1"],
        [],
    ) + pavona_if_top_attr_true(
        "ast_init_sized",
        ["AST_INIT_SIZED"],
        [],
    ) + pavona_if_top_attr_true(
        "core_has_pmp",
        ["HAS_CORE_PMP"],
        [],
    ),
    target_compatible_with = [PAVONA_CPU],
    deps = [
        ":target_test_rom_lib",
        ":test_rom_manifest",
        "//hw/top:ast_c_regs",
        "//hw/top:clkmgr_c_regs",
        "//hw/top:sram_ctrl_c_regs",
        "//hw/top:top_lib",
        "//hw/top:top_memory",
        "//sw/device/lib/arch:device",
        "//sw/device/lib/base:abs_mmio",
        "//sw/device/lib/base:bitfield",
        "//sw/device/lib/base:mmio",
        "//sw/device/lib/crt",
        "//sw/device/lib/dif:clkmgr",
        "//sw/device/lib/dif:gpio",
        "//sw/device/lib/dif:pinmux",
        "//sw/device/lib/dif:spi_device",
        "//sw/device/lib/dif:uart",
        "//sw/device/lib/runtime:hart",
        "//sw/device/lib/runtime:log",
        "//sw/device/lib/runtime:print_uart",
        "//sw/device/lib/testing:pinmux_testutils",
        "//sw/device/lib/testing/test_framework:check",
        "//sw/device/lib/testing/test_framework:status",
        "//sw/device/silicon_creator/lib:chip_info",
        "//sw/device/silicon_creator/lib/base:sec_mmio",
        "//sw/device/silicon_creator/lib/base:static_critical",
    ] + pavona_if_ip(
        "rv_core_ibex",
        [
            "//hw/top:rv_core_ibex_c_regs",
            "//sw/device/lib/dif:rv_core_ibex",
        ],
        [":test_rom_core"],
    ) + pavona_if_ip(
        "entropy_src",
        ["//hw/top:entropy_src_c_regs"],
        [],
    ) + pavona_if_ip(
        "csrng",
        ["//hw/top:csrng_c_regs"],
        [],
    ) + pavona_if_ip(
        "edn",
        ["//hw/top:edn_c_regs"],
        [],
    ) + pavona_if_ip(
        "flash_ctrl",
        [
            "//hw/top:flash_ctrl_c_regs",
            "//hw/top/dt:flash_ctrl",
            "//sw/device/lib/dif:flash_ctrl",
            "//sw/device/lib/testing:flash_ctrl_testutils",
        ],
        [],
    ) + pavona_if_ip(
        "sensor_ctrl",
        ["//hw/top:sensor_ctrl_c_regs"],
        [],
    ) + pavona_if_ip(
        "otp_ctrl",
        [
            "//hw/top:otp_ctrl_c_regs",
            "//hw/top/dt:otp_ctrl",
        ],
        [],
    ) + pavona_if_instance(
        "sram_ctrl_ret_aon",
        ["//sw/device/silicon_creator/lib/drivers:retention_sram"],
        [],
    ),
)

pavona_test(
    name = "test_rom_test",
    srcs = ["test_rom_test.c"],
    exec_env = pavona_test_envs(["sim_verilator"]) | {
        "//hw/top_egret:fpga_cw310_test_rom": None,
        "//hw/top_egret:sim_dv": None,
    },
    deps = [
        "//sw/device/lib/testing/test_framework:ottf_main",
    ],
)

output_groups(
    name = "pre_package",
    testonly = True,
    srcs = [":test_rom"],
    groups = [
        "fpga_cw305_binary",
        "fpga_cw305_elf",
        "fpga_cw305_rom32",
        "fpga_cw305_mapfile",
        "fpga_cw310_binary",
        "fpga_cw310_elf",
        "fpga_cw310_rom",
        "fpga_cw310_mapfile",
        "fpga_cw340_binary",
        "fpga_cw340_elf",
        "fpga_cw340_rom",
        "fpga_cw340_mapfile",
        "sim_dv_elf",
        "sim_dv_rom",
        "sim_dv_logs",
        "sim_dv_mapfile",
        "sim_verilator_elf",
        "sim_verilator_rom",
        "sim_verilator_mapfile",
    ],
    target_compatible_with = pavona_require_top("egret"),
)

pkg_files(
    name = "package",
    testonly = True,
    srcs = [":pre_package"],
    prefix = "egret/test_rom",
)
