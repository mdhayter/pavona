// Copyright Mark Hayter.
// Licensed under the Apache License, Version 2.0, see LICENSE for details.
// SPDX-License-Identifier: Apache-2.0
//
// Test of tlul_fifo_gearbox (run.sh): numbered requests and responses with random gaps and stalls,
// each of which must come out once and in order, and the latency of an idle crossing.
`timescale 1ns / 1ps
module tlul_fifo_gearbox_tb;
  import tlul_pkg::*;
  // One source for both clocks, as from one MMCM; nonblocking, so that they change together.
  logic src = 0, clk_h = 0, clk_d = 0;
  logic rst_h_n = 0, rst_d_n = 0;
  always #5 src = !src;
  logic [1:0] div = 0;
  always @(posedge src) div <= div + 1;
  always_comb begin
    clk_h = div[0];
    clk_d = div == 1 || div == 2;  // rises with every other rising edge of clk_h
  end

  tl_h2d_t h_i, d_o;
  tl_d2h_t h_o, d_i;
  tlul_fifo_gearbox #(.ReqDepth(4), .RspDepth(4)) dut (
    .clk_h_i(clk_h), .rst_h_ni(rst_h_n), .clk_d_i(clk_d), .rst_d_ni(rst_d_n),
    .tl_h_i(h_i), .tl_h_o(h_o), .tl_d_o(d_o), .tl_d_i(d_i)
  );

  int unsigned p_req, p_ardy, p_rsp, p_drdy, errors = 0;
  int unsigned req_sent, req_seen, rsp_sent, rsp_seen, h_cyc, first_req, first_rsp;
  // Host side. Drivers change on the falling edge, so there is no race with the design.
  logic a_valid = 0, d_ready = 0;
  always @(negedge clk_h) begin
    // A request that waits must stay.
    if (!rst_h_n) a_valid <= 0;
    else if (!(a_valid && !taken)) a_valid <= ($urandom() % 100) < p_req;
    d_ready <= ($urandom() % 100) < p_drdy;
  end
  logic taken = 1;
  always @(posedge clk_h) if (rst_h_n) begin
    h_cyc <= h_cyc + 1;
    taken <= h_o.a_ready;
    if (h_i.a_valid && h_o.a_ready) begin
      if (req_sent == 0) first_req <= h_cyc;
      req_sent <= req_sent + 1;
    end
    if (h_o.d_valid && h_i.d_ready) begin
      if (h_o.d_data != rsp_seen) begin errors++; $display("ERROR rsp %0d, not %0d", h_o.d_data, rsp_seen); end
      if (rsp_seen == 0) first_rsp <= h_cyc;
      rsp_seen <= rsp_seen + 1;
    end
  end
  always_comb begin
    h_i = TL_H2D_DEFAULT; h_i.a_valid = a_valid; h_i.a_address = req_sent; h_i.d_ready = d_ready;
  end
  // Device side: a response for each request seen, not before the next cycle.
  logic a_ready = 0, d_valid = 0;
  always @(negedge clk_d) begin
    a_ready <= ($urandom() % 100) < p_ardy;
    if (!rst_d_n) d_valid <= 0;
    else d_valid <= (rsp_sent < req_seen) && ((d_valid && !rtaken) || ($urandom() % 100) < p_rsp);
  end
  logic rtaken = 1;
  always @(posedge clk_d) if (rst_d_n) begin
    rtaken <= d_o.d_ready;
    if (d_o.a_valid && d_i.a_ready) begin
      if (d_o.a_address != req_seen) begin errors++; $display("ERROR req %0d, not %0d", d_o.a_address, req_seen); end
      req_seen <= req_seen + 1;
    end
    if (d_i.d_valid && d_o.d_ready) rsp_sent <= rsp_sent + 1;
  end
  always_comb begin
    d_i = TL_D2H_DEFAULT; d_i.a_ready = a_ready; d_i.d_valid = d_valid; d_i.d_data = rsp_sent;
  end

  int unsigned lvl [4] = '{100, 60, 25, 5};
  initial begin
    for (int t = 0; t < 256; t++) begin
      p_req = lvl[t % 4]; p_ardy = lvl[(t / 4) % 4]; p_rsp = lvl[(t / 16) % 4]; p_drdy = lvl[(t / 64) % 4];
      rst_h_n = 0; rst_d_n = 0;
      repeat (4) @(negedge clk_d);
      {req_sent, req_seen, rsp_sent, rsp_seen, h_cyc} = '0;
      // Either side first out of reset, each after an edge of its own clock.
      if (t[0]) begin rst_h_n = 1; repeat (1 + t % 5) @(negedge clk_h); rst_d_n = 1; end
      else begin rst_d_n = 1; repeat (1 + t % 5) @(negedge clk_h); rst_h_n = 1; end
      repeat (4000) @(posedge clk_h);
      p_req = 0; p_ardy = 100; p_rsp = 100; p_drdy = 100;
      repeat (12000) @(posedge clk_h);
      #1;
      if (req_sent != req_seen || req_seen != rsp_sent || rsp_sent != rsp_seen || req_sent < 50) begin
        errors++; $display("ERROR run %0d: %0d %0d %0d %0d", t, req_sent, req_seen, rsp_sent, rsp_seen);
      end
      if (t == 0) $display("no stalls: %0d requests in 4000 host cycles, first response after %0d",
                           req_sent, first_rsp - first_req);
    end
    if (errors == 0) $display("PASS"); else $display("FAIL: %0d errors", errors);
    $finish;
  end
endmodule
