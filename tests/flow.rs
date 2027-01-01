//! End-to-end: source to encoded bitstream, checked against the reference.
mod common;
use bitloom::{bits, flow};
use common::*;

#[test]
fn counter() {
    cosim(include_str!("../designs/counter.v"), 1, 3000);
}
#[test]
fn pong() {
    // Longer than one frame, so the per-frame game logic runs too
    cosim(include_str!("../designs/pong.v"), 2, 65_000);
}
#[test]
fn block_ram() {
    let src = "module m(input clk, input we, input re, input [9:0] wa, input [9:0] ra, input [19:0] d, output reg [19:0] q);
        reg [19:0] mem [0:1023]; integer i;
        initial for (i = 0; i < 1024; i = i + 1) mem[i] = i * 977;
        always @(posedge clk) begin if (we) mem[wa] <= d; if (re) q <= mem[ra]; end
    endmodule";
    let (d, _) = front(src);
    assert_eq!(d.rams.len(), 8);
    cosim(src, 3, 5000);
}
#[test]
fn register_file_and_functions() {
    cosim(
        "module m(input clk, input we, input [2:0] wa, input [2:0] ra, input [7:0] d, output [7:0] q, output [3:0] n);
        reg [7:0] r [0:7];
        always @(posedge clk) if (we) r[wa] <= d;
        assign q = r[ra];
        function [3:0] ones; input [7:0] v; integer i; begin ones = 0; for (i = 0; i < 8; i = i + 1) ones = ones + v[i]; end endfunction
        assign n = ones(q);
        endmodule",
        4,
        3000,
    );
}
#[test]
fn hierarchy_and_generate() {
    cosim(
        "module stage #(parameter N = 1)(input clk, input [7:0] a, output reg [7:0] y);
            always @(posedge clk) y <= a + N;
        endmodule
        module top(input clk, input [7:0] x, output [7:0] z, output [7:0] c);
            wire [7:0] t [0:0]; wire [39:0] w; assign w[7:0] = x;
            genvar i;
            generate for (i = 0; i < 4; i = i + 1) begin : g
                stage #(.N(i * 3 + 1)) s(.clk(clk), .a(w[i*8 +: 8]), .y(w[i*8+8 +: 8]));
            end endgenerate
            assign z = w[39:32];
            assign c[0] = x[0];
            for (i = 1; i < 8; i = i + 1) assign c[i] = c[i-1] ^ x[i];
        endmodule",
        5,
        2000,
    );
}
#[test]
fn same_seed_same_bitstream() {
    let (_, nl) = front(include_str!("../designs/counter.v"));
    let run = |s| flow::back(&nl, s, 0.3).unwrap().bitstream;
    assert_eq!(run(9), run(9));
    assert_ne!(run(9), run(10));
}
#[test]
fn damaged_bitstream_is_rejected() {
    let (_, nl) = front(include_str!("../designs/counter.v"));
    let mut b = flow::back(&nl, 1, 0.3).unwrap().bitstream;
    b[900] ^= 4;
    assert!(bits::decode(&b).err().unwrap().contains("CRC"));
}
#[test]
fn helpful_errors() {
    let m = |b: &str| format!("module m(input clk, input a, input [3:0] v, output reg q, output w);\n{b}\nendmodule");
    fails(&m("always @* if (a) q = 1;"), "latch");
    fails(&m("assign w = ~w;"), "depends on itself");
    fails(&m("assign w = nope;"), "not declared");
    fails(&m("assign w = a; assign w = clk;"), "more than one driver");
    fails(&m("always @(posedge clk) q <= a; assign w = clk & a;"), "used as data");
    fails(&m("always @(posedge clk or posedge a) q <= 1;"), "asynchronous");
    fails(&m("always @(posedge w) q <= 1; assign w = a & v[0];"), "clocks must come");
    fails(&m("always @(posedge clk) begin q <= 1;"), "no matching 'end'");
    fails("module m(input a); m x(.a(a)); endmodule", "top module");
}
#[test]
fn complete_case_is_not_a_latch() {
    cosim(
        "module m(input [1:0] s, input [3:0] v, output reg q);
        always @* case (s) 0: q = v[0]; 1: q = v[1]; 2: q = v[2]; 3: q = v[3]; endcase
        endmodule",
        6,
        200,
    );
}

/// Strings are numbers: compared with the same values written in hex.
#[test]
fn strings_are_numbers() {
    let (d, _) = front(
        r#"module m(input [7:0] a, output same, output one, output pad, output cut, output long, output none, output hit);
            localparam [23:0] P = "abc";
            wire [31:0] w = "abc";
            wire [15:0] n = "abc";
            wire [159:0] l = "0123456789abcdefghij";
            assign same = "A\n\t\\\"" == 40'h410a095c22;
            assign one = P == 24'h616263;
            assign pad = w == 32'h00616263;
            assign cut = n == 16'h6263;
            assign long = l[159:152] == 8'h30 && l[39:32] == 8'h66 && l[7:0] == 8'h6a;
            assign none = "" == 8'h00;
            assign hit = a == "q";
        endmodule"#,
    );
    for (name, l) in d.outputs.iter().map(|o| (&o.name, o.bits[0])) {
        assert!(name == "hit" || l == 1, "{name} should be constant 1");
    }
    cosim("module m(input clk, input [7:0] a, output reg [23:0] q); always @(posedge clk) case (a) \"q\": q <= \"yes\"; default: q <= {\"n\", a, \"!\"}; endcase endmodule", 9, 2000);
    fails("module m(output [7:0] a); assign a = \"\u{e9}\"; endmodule", "ASCII");
    fails("module m(output [7:0] a); assign a = \"\\q\"; endmodule", "backslash");
}

/// The starters offered by "Your own" must compile cleanly and work.
#[test]
fn starters() {
    for src in [include_str!("../designs/start-lights.v"), include_str!("../designs/start-screen.v"), include_str!("../designs/start-text.v"), concat!(include_str!("../designs/digit.v"), include_str!("../designs/start-parts.v"))] {
        assert_eq!(front(src).0.warnings, Vec::<String>::new());
        cosim(src, 11, 30_000);
    }
}
