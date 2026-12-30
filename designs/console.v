// A tiny games console: the RISC-V processor plus a video circuit.
//
// The picture is 32x24 coloured squares, kept in block RAM. The program
// writes squares while the video circuit reads them out, five pixels wide
// and five lines tall, as a 160x120 picture. Memory-mapped I/O:
//   0x10000004 read: clock counter   0x10000008 read: buttons
//   0x10010000 + 4 * (32 * row + column) write: colour as rrggbb
module console (
    input  wire       clk,
    input  wire [3:0] btn,     // up, left, down, right
    output reg  [5:0] rgb,
    output reg        de,      // display enable
    output reg        vsync
);
    wire        we;
    wire [27:0] addr;
    wire [31:0] data;
    reg  [31:0] clocks = 0;
    always @(posedge clk) clocks <= clocks + 1;

    cpu core (
        .clk(clk), .rst(1'b0), .halted(),
        .bus_we(we), .bus_addr(addr), .bus_out(data),
        .bus_in(addr[3] ? {28'b0, btn} : clocks)
    );

    // ---- Beam: 160x120 visible, 168x124 in all ----
    reg [7:0] x = 0;
    reg [6:0] y = 0;
    reg [2:0] px = 0, py = 0;     // position inside a square
    reg [4:0] col = 0, row = 0;   // which square
    wire line_end  = x == 167;
    wire frame_end = line_end && y == 123;
    always @(posedge clk) begin
        x   <= line_end ? 0 : x + 1;
        px  <= (line_end || px == 4) ? 0 : px + 1;
        col <= line_end ? 0 : col + (px == 4);
        if (line_end) begin
            y   <= frame_end ? 0 : y + 1;
            py  <= (frame_end || py == 4) ? 0 : py + 1;
            row <= frame_end ? 0 : row + (py == 4);
        end
    end

    // ---- Picture memory: written by the program, read by the beam ----
    reg [5:0] squares [0:767];
    reg [5:0] colour;
    always @(posedge clk) begin
        if (we && addr[16]) squares[addr[11:2]] <= data[5:0];
        colour <= squares[{row, col}];
    end

    // The memory answers one clock late, so the sync signals wait for it
    reg active, last;
    always @(posedge clk) begin
        active <= x < 160 && y < 120;
        last   <= frame_end;
        de     <= active;
        vsync  <= last;
        rgb    <= active ? colour : 6'b0;
    end
endmodule
