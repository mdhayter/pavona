# Copyright lowRISC contributors (OpenTitan project).
# Copyright Mark Hayter.
# Licensed under the Apache License, Version 2.0, see LICENSE for details.
# SPDX-License-Identifier: Apache-2.0
load("//rules/pavona:hw.bzl", "get_ip_attr", "get_top_attr", "has_ip_attr", "has_top_attr")
load("@tops_desc//:defs.bzl", _ALL_TOPS = "ALL_TOPS")

ALL_TOPS = _ALL_TOPS

ALL_TOP_NAMES = [
    top.name
    for top in ALL_TOPS
]

def _all_ip_names():
    names = {ip.name: 1 for top in ALL_TOPS for ip in top.ips}
    return sorted(names.keys())

ALL_IP_NAMES = _all_ip_names()

def check_ip_names(names, what):
    """
    Fail if one of the IP block names `names` is in no registered top, which usually means
    it is misspelled. `what` names the caller in the message.
    """
    for name in names:
        if name not in ALL_IP_NAMES:
            fail("{}: IP `{}` is in no registered top (known: {})".format(
                what,
                name,
                ", ".join(ALL_IP_NAMES),
            ))

def _all_seed_names():
    names = {}
    for top in ALL_TOPS:
        names.update(top.attrs.get("secret_cfgs", {}))
    return sorted(names.keys())

ALL_SEED_NAMES = _all_seed_names()

def pavona_if_ip(ip, obj, default):
    """
    Return a select expression that evaluate to `obj` if the ip is
    supported by the active top, and `default` otherwise.

    Example:
    ```python
    # Optional dependency on the usbdev with a define.
    cc_library(
      name = "my_library",
      defines = pavona_if_ip("usbdev", ["HAS_USBDEV"], []),
      deps = pavona_if_ip("usbdev", ["//sw/device/lib/dif:usbdev"], []),
    )
    ```
    """
    compatible_tops = []
    for top in ALL_TOPS:
        for _ip in top.ips:
            if _ip.name == ip:
                compatible_tops.append(top.name)
                break

    return select({
        "@pavona_pavona//hw/top:is_{}".format(top): obj
        for top in compatible_tops
    } | {
        "//conditions:default": default,
    })

def pavona_if_top_attr_true(attr_name, obj, default):
    """
    Return a select expression that evaluates to `obj` if the active top sets its attribute
    `attr_name` to `True`, and `default` otherwise, including for tops without the attribute.
    Unlike `pavona_if_top_attr()`, which tests only that the attribute exists, a top may set
    the attribute to `False`.

    Example:
    ```python
    cc_library(
      name = "my_library",
      local_defines = pavona_if_top_attr_true("ast_init_sized", ["AST_INIT_SIZED"], []),
    )
    ```
    """
    return select({
        "@pavona_pavona//hw/top:is_{}".format(top.name): obj
        for top in ALL_TOPS
        if top.attrs.get(attr_name, False)
    } | {
        "//conditions:default": default,
    })

def pavona_require_ip(ip):
    """
    Return a value that can be used with `target_compatible_with` to
    express that this target only works on top with the requested IP.

    Example:
    ```python
    cc_library(
      name = "my_library",
      target_compatible_with = pavona_require_ip("uart"),
    )
    ```
    """
    return pavona_if_ip(ip, [], ["@platforms//:incompatible"])

def pavona_if_instance(instance, obj, default):
    """
    Return a select expression that evaluates to `obj` if the active top has
    a module instance with this name, and `default` otherwise. Use it when an
    IP type is not enough, for example for one particular `sram_ctrl` such as
    the retention SRAM `sram_ctrl_ret_aon`.

    The instances come from the top's `instances` attribute, which topgen
    generates as `<TOP>_INSTANCES` in the top's `data/autogen/defs.bzl`.

    Example:
    ```python
    cc_library(
      name = "my_library",
      defines = pavona_if_instance("sram_ctrl_ret_aon", ["HAS_RETENTION_RAM"], []),
    )
    ```
    """
    compatible_tops = []
    for top in ALL_TOPS:
        if not has_top_attr(top, "instances"):
            fail("top {} has no 'instances' attribute; pass <TOP>_INSTANCES to pavona_top()".format(top.name))
        if instance in get_top_attr(top, "instances"):
            compatible_tops.append(top.name)

    return select({
        "@pavona_pavona//hw/top:is_{}".format(top): obj
        for top in compatible_tops
    } | {
        "//conditions:default": default,
    })

def pavona_select_ips(cases, default):
    """
    Select a value based on which IPs the active top has. Use this when the
    choice depends on more than one IP, which `pavona_if_ip` cannot express
    since selects do not nest.

    `cases` is a list of `(conditions, value)` pairs. `conditions` is a
    dictionary from IP name to `True` (the top must have this IP) or `False`
    (it must not). For each top, the first case whose conditions all hold
    gives the value; if none does, `default` is used. The choice is made for
    every registered top, including tops registered outside this repository.
    An IP name that no registered top has fails, since it is probably
    misspelled.

    Example:
    ```python
    alias(
      name = "my_alias",
      actual = pavona_select_ips([
        ({"otp_ctrl": False}, "//something:without_otp"),
        ({"flash_ctrl": False}, "//something:without_flash"),
      ], "//something:default"),
    )
    ```
    """
    for (conditions, _case_value) in cases:
        check_ip_names(conditions.keys(), "pavona_select_ips")
    branches = {}
    for top in ALL_TOPS:
        ips = [ip.name for ip in top.ips]
        value = default
        for (conditions, case_value) in cases:
            if all([(ip in ips) == want for (ip, want) in conditions.items()]):
                value = case_value
                break
        branches["@pavona_pavona//hw/top:is_{}".format(top.name)] = value
    return select(branches)

def _canonical_env(env):
    """
    Return an execution environment as a canonical label string, or as `//pkg:name` for one in
    this repository when it is the main one (the form tests in this repository write).
    """
    env = str(Label(env))
    if env.startswith("@@//") and Label("//hw/top:defs.bzl").repo_name == "":
        env = env.removeprefix("@@")
    return env

def pavona_test_rom_envs():
    """
    Return the execution environments that every registered top builds the test ROM
    (//sw/device/lib/testing/test_rom) for, from the tops' `test_rom_envs` attribute:
    a list of environments, usually a top's base environments, for example
    `test_rom_envs = [str(Label("//hw/top_x:sim_verilator_base"))]`. This lets a top
    registered outside this repository get the test ROM. As for `pavona_test_envs()`,
    the environments are returned as canonical label strings.
    """
    envs = []
    for top in ALL_TOPS:
        envs.extend([_canonical_env(env) for env in top.attrs.get("test_rom_envs", [])])
    return envs

def pavona_test_envs(roles, value = None, required_ips = []):
    """
    Return an `exec_env` dictionary for `pavona_test` with, for every registered
    top, its execution environment for each of the requested roles. A top names
    its environments by role in its `test_envs` attribute, for example
    `test_envs = {"sim_verilator": "//hw/top_egret:sim_verilator"}`; a top
    without the attribute, or without a role, gets nothing for it. A role may
    name a list of environments instead, such as a top's FPGA boards
    (`"fpga_test_rom": ["//hw/top_x:fpga_a_test_rom", "//hw/top_x:fpga_b_test_rom"]`),
    and the test then runs in each. A test that asks for roles instead of
    naming environments then also runs on tops added later, including tops
    registered outside this repository.

    The roles are:
    - `sim_dv`: the DV simulation;
    - `sim_verilator`: the Verilator simulation;
    - `fpga_test_rom`: the top's FPGA boards, booting from the test ROM.

    `value` is the value for every environment in the dictionary, whatever its
    role (the name of an override parameter, or `None`). Combine with explicitly
    named environments using `|`.

    The environments are returned as canonical label strings, so that they name
    the same targets from a BUILD file in any repository; when this repository
    is the main one, a label in it is returned as `//pkg:name`, as tests here
    write it. (When another repository is the main one, a label in that one
    keeps its `@@//` form: `//pkg:name` would name a package of this
    repository.) A top outside this repository should therefore give its environments as
    `str(Label("//..."))`. As for any `exec_env`, each environment must be in its
    top's directory or have a name starting with `top_<top>`, and its name must
    contain `fpga`, `verilator`, `dv`, `silicon` or `qemu`, unless `value` names
    the parameters (see `exec_env_to_top_map()` and `pavona_test`).

    `required_ips` lists the IP types the test needs (not instances): tops
    without one of them get nothing. A name that is no IP of any top fails.
    No in-tree top maps the `fpga_test_rom` role yet, so it and this filter are
    exercised only by tops kept elsewhere for now.

    Example:
    ```python
    pavona_test(
      name = "my_test",
      exec_env = pavona_test_envs(["sim_dv", "sim_verilator"]) | {
        "//hw/top_egret:fpga_cw310_test_rom": None,
      },
    )
    ```
    """
    check_ip_names(required_ips, "pavona_test_envs")
    envs = {}
    for top in ALL_TOPS:
        ips = [ip.name for ip in top.ips]
        if not all([ip in ips for ip in required_ips]):
            continue
        top_envs = top.attrs.get("test_envs", {})
        for role in roles:
            role_envs = top_envs.get(role, [])
            if type(role_envs) == "string":
                role_envs = [role_envs]
            for env in role_envs:
                envs[_canonical_env(env)] = value
    return envs

def pavona_select_top(values, default):
    """
    Select a value based on the top. If no top matches, a default
    value is returned. The values must be a dictionary where each key
    is either a string, or an array of string.

    Example:
    ```python
    alias(
      name = "my_alias",
      actual = pavona_select_top({
        "egret": "//something:egret",
        ("scafi_deprecated", "dragonfly"): "//something:else",
      }, "//something:error")
    )
    ```
    """
    branches = {}
    for (tops, value) in values.items():
        if type(tops) == "string":
            tops = [tops]
        for top in tops:
            branches["@pavona_pavona//hw/top:is_{}".format(top)] = value
    branches["//conditions:default"] = default
    return select(branches)

def pavona_require_top(top):
    """
    Return a value that can be used with `target_compatible_with` to
    express that this target only works on the requested top.
    The argument can either be a string ("egret") or a list of strings
    (["egret", "dragonfly"]).

    Example:
    ```python
    cc_library(
      name = "my_library",
      target_compatible_with = pavona_require_top("dragonfly"),
    )
    ```
    """

    # pavona_select_top() takes a tuple of tops as a key; a list can't be a dict key.
    if type(top) == "list":
        top = tuple(top)
    return pavona_select_top({top: []}, ["@platforms//:incompatible"])

def _label_list(label):
    return [label]

def pavona_select_top_label_list(attr_name, required = True):
    """
    Return a select expression giving a one-label list with a top's label attribute, for
    attributes such as `srcs`. If `required` is `False`, tops without the attribute give an
    empty list.
    """
    return pavona_select_top_attr(attr_name, required = required, default = [], fn = _label_list)

def pavona_select_top_attr(attr_name, required = True, default = None, fn = None):
    """
    Return a select expression that gives access to a chosen top attribute. Specifically,
    `fn` will be called for each top that has this attribute and the returned value will be
    inserted into the select expression. `fn` defaults to the identity function if not
    provided, returning the attribute itself.

    If `required` is set to `True`, the selection expression will only contain branches
    for tops containing the attribute and an error message will be set in case there is no match.
    Therefore informally the select will look like:
    ```py
    select({
      <if top A>: fn(<top A attribute>),
      <if top B>: fn(<top B attribute>),
      .. and so on for all tops with the given attribute ..
    }, no_match_error = "this top does not have the requested attribute")
    ```

    If `required` is set to `False`, the selection expression will contain a default branch
    whole value is set to `default`.
    Therefore informally the select will look like:
    ```py
    select({
      <if top A>: fn(<top A attribute>),
      <if top B>: fn(<top B attribute>),
      .. and so on for all tops with the given attribute ..
      <default>: default
    })
    ```
    """

    def maybe_fn(x):
        return fn(x) if fn != None else x

    branches = {
        "@pavona_pavona//hw/top:is_{}".format(top.name): maybe_fn(get_top_attr(top, attr_name))
        for top in ALL_TOPS
        if has_top_attr(top, attr_name)
    }
    if not required:
        branches["//conditions:default"] = default
        no_match_error = ""
    else:
        no_match_error = "the select top does not have attribute '{}'".format(attr_name)
    return select(branches, no_match_error = no_match_error)

def pavona_if_top_attr(attr_name, obj, default):
    """
    Return a select expression evaluating to `obj` if the top has the requested attribute
    and to `default` if it does not. Informally, this expression looks like:
    ```py
    select({
      <if top has attribute>: obj,
      <default>: default,
    })
    ```
    """
    return pavona_select_top_attr(attr_name, fn = lambda x: obj, required = False, default = default)

def pavona_require_top_attr(attr_name):
    """
    Return a select expression which can be used together with `target_compatible_with`
    to express the requirement that the top must have the required attribute.
    """
    return pavona_if_top_attr(attr_name, [], ["@platforms//:incompatible"])

def pavona_alias_top_attr(name, attr_name, required = True, default = None, fn = None):
    """
    Create an alias to a top specific top attribute.  `fn` will be called for each top that
    has this attribute and the returned value will be interpreted as a label string.
    `fn` defaults to the identity function if not provided, returning the attribute itself.

    If `required` is set to `True`, the alias will be marked as compatible only with tops
    containing the requested attribute.

    If `required` is set to `False`, the alias will point to `default` for tops which do
    not contain the requested attribute.
    """

    def maybe_fn(x):
        return fn(x) if fn != None else x

    native.alias(
        name = name,
        actual = pavona_select_top_attr(attr_name, required, default, fn),
        target_compatible_with = pavona_require_top_attr(attr_name) if required else [],
    )

def pavona_select_ip_attr(ipname, attr_name, required = True, default = None, fn = None):
    """
    Return a select expression that gives access to a chosen IP attribute. Specifically,
    `fn` will be called for each top that has this IP's attribute and the returned value will be
    inserted into the select expression. `fn` defaults to the identity function if not
    provided, returning the attribute itself.

    If `required` is set to `True`, the selection expression will only contain branches
    for tops containing the (IP and the) IP attribute and an error message will be set in
    case there is no match.

    If `required` is set to `False`, the selection expression will contain a default branch
    whole value is set to `default`.
    """

    def maybe_fn(x):
        return fn(x) if fn != None else x

    branches = {
        "@pavona_pavona//hw/top:is_{}".format(top.name): maybe_fn(get_ip_attr(top, ipname, attr_name))
        for top in ALL_TOPS
        if has_ip_attr(top, ipname, attr_name)
    }
    if not required:
        branches["//conditions:default"] = default
        no_match_error = ""
    else:
        no_match_error = "the select top does not have IP {} or its IP does not have attribute '{}'".format(ipname, attr_name)
    return select(branches, no_match_error = no_match_error)

def pavona_if_ip_attr(ipname, attr_name, obj, default):
    """
    Return a select expression evaluating to `obj` if the top has the requested IP and
    the IP has the requested attribute, and to `default` if it does not.
    """
    return pavona_select_ip_attr(ipname, attr_name, fn = lambda x: obj, required = False, default = default)

def pavona_require_ip_attr(ipname, attr_name):
    """
    Return a select expression which can be used together with `target_compatible_with`
    to express the requirement that the top must have the required IP and the IP has
    the required attribute.
    """
    return pavona_if_ip_attr(ipname, attr_name, [], ["@platforms//:incompatible"])
