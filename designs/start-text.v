// Text printer. Set tx_valid to 1 for one clock to print the character that
// is on tx_data. Set halted to 1 when there is nothing left to do.
//
// Try this: change the message, or make the chip print it three times.
module printer (
    input  wire       clk,
    output reg        tx_valid = 0,
    output reg  [7:0] tx_data = 0,
    output reg        halted = 0
);
    localparam ROOM = 32;          // the longest message, in characters

    // Each character takes 8 bits. A short message leaves zeros at the front.
    reg [8*ROOM-1:0] message = "Hello from my chip!\n";
    wire [7:0] first = message[8*ROOM-1 -: 8];

    always @(posedge clk) begin
        tx_data  <= first;
        tx_valid <= first != 0;    // skip the empty places
        message  <= message << 8;  // bring the next character to the front
        halted   <= message == 0;
    end
endmodule
