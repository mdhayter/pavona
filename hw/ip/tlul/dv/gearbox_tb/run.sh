#!/bin/bash
# Copyright Mark Hayter.
# Licensed under the Apache License, Version 2.0, see LICENSE for details.
# SPDX-License-Identifier: Apache-2.0
#
# Test tlul_fifo_gearbox with Verilator (on the PATH; CXX as for its --binary mode).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); hw=$(cd "$here/../../../.." && pwd); out=${1:-$(mktemp -d)}
verilator --binary --timing --assert -Wno-fatal -Wno-lint -Wno-style -Wno-MULTIDRIVEN -Wno-BLKANDNBLK \
  -I"$hw/ip/prim/rtl" ${MAKEVARS:+-MAKEFLAGS "$MAKEVARS"} \
  "$hw"/ip/prim/rtl/prim_util_pkg.sv "$hw"/ip/prim/rtl/prim_mubi_pkg.sv \
  "$hw"/ip/prim/rtl/prim_secded_pkg.sv ${TOP_PKG:-"$hw"/top_egret/rtl/top_pkg.sv} \
  "$hw"/ip/tlul/rtl/tlul_pkg.sv "$hw"/ip/tlul/rtl/tlul_fifo_gearbox.sv \
  "$here"/tlul_fifo_gearbox_tb.sv --top-module tlul_fifo_gearbox_tb -Mdir "$out" > "$out.log" 2>&1 ||
  { grep -E "%Error|error:" "$out.log" | head; exit 1; }
"$out/Vtlul_fifo_gearbox_tb" | tee "$out.run"
grep -q "^PASS" "$out.run"
