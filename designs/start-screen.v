// Screen and arrow keys. There is no frame buffer: the chip works out the
// colour of one pixel on every clock, left to right and top to bottom.
//
// Try this: change the colours, the box size or the speed. Then add a second
// box, or a wall that the box can't cross.
module game (
    input  wire       clk,
    input  wire [3:0] btn,         // up, left, down, right
    output reg  [5:0] rgb,         // 2 bits each of red, green and blue
    output reg        de,          // 1 while a visible pixel is being sent
    output reg        vsync        // 1 once per frame, after the last line
);
    localparam W = 160, H = 120;   // visible size
    localparam BOX = 12, SPEED = 2;

    // ---- Which pixel is being drawn ----
    reg [7:0] x = 0;
    reg [6:0] y = 0;
    wire line_end  = (x == W + 7);              // 8 spare clocks per line
    wire frame_end = line_end && (y == H + 3);  // 4 spare lines per frame
    always @(posedge clk) begin
        x <= line_end ? 0 : x + 1;
        if (line_end) y <= frame_end ? 0 : y + 1;
    end

    // ---- Move the box once per frame ----
    reg [7:0] bx = 74;
    reg [6:0] by = 54;
    always @(posedge clk) if (frame_end) begin
        if (btn[0] && by >= SPEED)          by <= by - SPEED;
        if (btn[2] && by < H - BOX - SPEED) by <= by + SPEED;
        if (btn[1] && bx >= SPEED)          bx <= bx - SPEED;
        if (btn[3] && bx < W - BOX - SPEED) bx <= bx + SPEED;
    end

    // ---- Pick this pixel's colour ----
    wire in_box = x >= bx && x < bx + BOX && y >= by && y < by + BOX;
    wire tile   = x[4] ^ y[4];
    always @(posedge clk) begin
        rgb   <= in_box ? 6'b11_10_00 : tile ? 6'b00_00_10 : 6'b00_00_01;
        de    <= x < W && y < H;
        vsync <= frame_end;
    end
endmodule
