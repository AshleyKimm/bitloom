// A design in two files. This one is the main file: it uses the module in
// digit.v twice, once for each digit, and wires the two copies together.
//
// Try this: add a third digit, or press "New file" and write a module of
// your own to use here.
module scoreboard (
    input  wire       clk,
    input  wire       hold,
    output wire [3:0] ones,
    output wire [3:0] tens,
    output wire       full
);
    wire carry;                    // 1 when the ones digit is about to wrap

    digit low  (.clk(clk), .step(!hold), .value(ones), .wrap(carry));
    digit high (.clk(clk), .step(carry), .value(tens), .wrap(full));
endmodule
