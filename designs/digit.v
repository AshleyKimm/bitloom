// One decimal digit: counts 0 to 9, then starts again.
module digit (
    input  wire       clk,
    input  wire       step,        // count on this clock
    output reg  [3:0] value = 0,
    output wire       wrap         // 1 while stepping from 9 back to 0
);
    assign wrap = step && value == 9;

    always @(posedge clk)
        if (step) value <= wrap ? 0 : value + 1;
endmodule
