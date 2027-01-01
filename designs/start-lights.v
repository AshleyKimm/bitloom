// Lights and switches. Every output becomes a row of lights, and every input
// except the clock becomes a switch you can click.
//
// Try this: make the light move two places at a time, or swap the
// directions. Then press "Build my changes".
module lights (
    input  wire       clk,         // ticks by itself; the slider sets how fast
    input  wire       reverse,
    input  wire       hold,
    output reg  [7:0] led = 1,     // registers can have a starting value
    output wire       at_end
);
    // Plain logic: always up to date, no clock needed
    assign at_end = led[0] | led[7];

    // Registers: these change only when the clock ticks
    always @(posedge clk)
        if (!hold) begin
            if (reverse) led <= {led[0], led[7:1]};
            else         led <= {led[6:0], led[7]};
        end
endmodule
