// The "hello world" of FPGAs: count button presses and clock ticks.
module counter #(parameter W = 16) (
    input  wire         clk,
    input  wire         rst,
    input  wire         up,
    output reg  [W-1:0] count = 0,
    output wire         wrap
);
    assign wrap = &count;
    always @(posedge clk)
        if (rst)     count <= 0;
        else if (up) count <= count + 1;
        else         count <= count - 1;
endmodule
