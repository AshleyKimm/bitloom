// The RISC-V processor with a text port. Memory-mapped I/O at 0x10000000:
//   +0 write: send a character     +4 read: clock counter
//   +8 read:  buttons
module riscv (
    input  wire       clk,
    input  wire       rst,
    input  wire [3:0] btn,
    output reg        tx_valid = 0,
    output reg  [7:0] tx_data,
    output wire       halted
);
    wire        we;
    wire [27:0] addr;
    wire [31:0] data;
    reg  [31:0] clocks = 0;

    cpu core (
        .clk(clk), .rst(rst), .halted(halted),
        .bus_we(we), .bus_addr(addr), .bus_out(data),
        .bus_in(addr[3] ? {28'b0, btn} : clocks)
    );

    always @(posedge clk) begin
        clocks   <= clocks + 1;
        tx_valid <= we;
        if (we) tx_data <= data[7:0];
    end
endmodule
