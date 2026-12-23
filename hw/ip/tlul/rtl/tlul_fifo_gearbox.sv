// Copyright Mark Hayter.
// Licensed under the Apache License, Version 2.0, see LICENSE for details.
// SPDX-License-Identifier: Apache-2.0
//
// TL-UL crossing from a host to a device clock of half its frequency. Same ports as
// tlul_fifo_async, with no synchronizers, so a round trip is several cycles shorter.
//
// Both clocks must come from one source with their edges aligned: every edge of clk_d_i is also an
// edge of clk_h_i. Static timing analysis then covers all the paths between them, at one period of
// clk_h_i. Do not use it for any other pair of clocks.
//
// - Request: a queue on the host clock, then a register on the device clock, so the device side has
//   its full period. A request that comes in the last host cycle before a device edge, with nothing
//   ahead of it, goes straight into that register.
// - Response: a queue written on the device clock and read on the host clock.

`include "prim_assert.sv"

module tlul_fifo_gearbox #(
  parameter int unsigned ReqDepth = 4,  // power of 2
  parameter int unsigned RspDepth = 4   // power of 2, 4 or more for a response in each device cycle
) (
  input                      clk_h_i,
  input                      rst_h_ni,
  input                      clk_d_i,
  input                      rst_d_ni,
  input  tlul_pkg::tl_h2d_t  tl_h_i,
  output tlul_pkg::tl_d2h_t  tl_h_o,
  output tlul_pkg::tl_h2d_t  tl_d_o,
  input  tlul_pkg::tl_d2h_t  tl_d_i
);

  localparam int unsigned ReqPtrW = $clog2(ReqDepth) + 1;
  localparam int unsigned RspPtrW = $clog2(RspDepth) + 1;

  `ASSERT_INIT(ReqDepthPow2_A, ReqDepth >= 2 && ReqDepth == 2**$clog2(ReqDepth))
  `ASSERT_INIT(RspDepthPow2_A, RspDepth >= 2 && RspDepth == 2**$clog2(RspDepth))

  // The last host cycle before an edge of the device clock: tog_d changes at each device edge, so
  // in the first host cycle after one it differs from the copy, and in the second it does not.
  logic tog_d_q, tog_h_q, last_h_cycle;
  always_ff @(posedge clk_d_i or negedge rst_d_ni) begin
    if (!rst_d_ni) begin
      tog_d_q <= 1'b0;
    end else begin
      tog_d_q <= !tog_d_q;
    end
  end
  always_ff @(posedge clk_h_i or negedge rst_h_ni) begin
    if (!rst_h_ni) begin
      tog_h_q <= 1'b0;
    end else begin
      tog_h_q <= tog_d_q;
    end
  end
  // Only once the device side runs: before its first edge the two are equal too. A request that
  // the host then believed taken would be lost.
  logic d_running_q;
  always_ff @(posedge clk_h_i or negedge rst_h_ni) begin
    if (!rst_h_ni) begin
      d_running_q <= 1'b0;
    end else if (tog_d_q != tog_h_q) begin
      d_running_q <= 1'b1;
    end
  end
  assign last_h_cycle = d_running_q && (tog_d_q == tog_h_q);

  /////////////
  // Request //
  /////////////

  tlul_pkg::tl_h2d_t req_mem [ReqDepth];
  tlul_pkg::tl_h2d_t req_out_q;
  logic [ReqPtrW-1:0] req_wptr_q, req_rptr_q;
  logic req_out_valid_q, req_empty, req_full, req_push, req_direct, req_ready;

  assign req_empty  = req_wptr_q == req_rptr_q;
  assign req_full   = (req_wptr_q - req_rptr_q) == ReqPtrW'(ReqDepth);
  assign req_ready  = !req_full;
  assign req_direct = last_h_cycle && req_empty && !req_out_valid_q;
  assign req_push   = tl_h_i.a_valid && req_ready && !req_direct;

  always_ff @(posedge clk_h_i or negedge rst_h_ni) begin
    if (!rst_h_ni) begin
      req_wptr_q <= '0;
    end else if (req_push) begin
      req_wptr_q <= req_wptr_q + 1'b1;
    end
  end
  always_ff @(posedge clk_h_i) begin
    if (req_push) begin
      req_mem[req_wptr_q[ReqPtrW-2:0]] <= tl_h_i;
    end
  end

  always_ff @(posedge clk_d_i or negedge rst_d_ni) begin
    if (!rst_d_ni) begin
      req_out_valid_q <= 1'b0;
      req_rptr_q      <= '0;
    end else if (!req_out_valid_q || tl_d_i.a_ready) begin
      req_out_valid_q <= !req_empty || (req_direct && tl_h_i.a_valid);
      if (!req_empty) begin
        req_rptr_q <= req_rptr_q + 1'b1;
      end
    end
  end
  always_ff @(posedge clk_d_i) begin
    if (!req_out_valid_q || tl_d_i.a_ready) begin
      req_out_q <= req_empty ? tl_h_i : req_mem[req_rptr_q[ReqPtrW-2:0]];
    end
  end

  //////////////
  // Response //
  //////////////

  tlul_pkg::tl_d2h_t rsp_mem [RspDepth];
  tlul_pkg::tl_d2h_t rsp_head;
  logic [RspPtrW-1:0] rsp_wptr_q, rsp_rptr_q, rsp_used;
  logic rsp_ready_q, rsp_valid, rsp_push;

  // Registered, with room for the response of the cycle that it does not see.
  assign rsp_used = rsp_wptr_q - rsp_rptr_q;
  assign rsp_push = tl_d_i.d_valid && rsp_ready_q;
  always_ff @(posedge clk_d_i or negedge rst_d_ni) begin
    if (!rst_d_ni) begin
      rsp_wptr_q  <= '0;
      rsp_ready_q <= 1'b0;
    end else begin
      rsp_ready_q <= rsp_used <= RspPtrW'(RspDepth - 2);
      if (rsp_push) begin
        rsp_wptr_q <= rsp_wptr_q + 1'b1;
      end
    end
  end
  always_ff @(posedge clk_d_i) begin
    if (rsp_push) begin
      rsp_mem[rsp_wptr_q[RspPtrW-2:0]] <= tl_d_i;
    end
  end

  assign rsp_valid = rsp_wptr_q != rsp_rptr_q;
  assign rsp_head  = rsp_mem[rsp_rptr_q[RspPtrW-2:0]];
  always_ff @(posedge clk_h_i or negedge rst_h_ni) begin
    if (!rst_h_ni) begin
      rsp_rptr_q <= '0;
    end else if (rsp_valid && tl_h_i.d_ready) begin
      rsp_rptr_q <= rsp_rptr_q + 1'b1;
    end
  end

  always_comb begin
    tl_h_o         = rsp_valid ? rsp_head : tlul_pkg::TL_D2H_DEFAULT;
    tl_h_o.d_valid = rsp_valid;
    tl_h_o.a_ready = req_ready;
    tl_d_o         = req_out_q;
    tl_d_o.a_valid = req_out_valid_q;
    tl_d_o.d_ready = rsp_ready_q;
  end

  // A device edge in any cycle but the last one means that the clocks are not 2:1 and aligned.
  `ASSERT(RspNoOverflow_A, rsp_push |-> rsp_used < RspPtrW'(RspDepth), clk_d_i, !rst_d_ni)
endmodule
