// Pong, drawn directly by logic. There is no processor and no frame buffer:
// the pixel colour is computed from the beam position on every clock.
//
// Screen: 160x120, one pixel per clock, with a short blanking interval.
// Buttons: btn[0] left up, btn[1] left down, btn[2] right up,
//          btn[3] right down, btn[4] two-player mode (otherwise the right
//          paddle plays itself), btn[5] restart.
module pong (
    input  wire       clk,
    input  wire [5:0] btn,
    output reg  [5:0] rgb,
    output reg        de,      // display enable
    output reg        vsync
);
    localparam W = 160, H = 120, HT = 168, VT = 124;
    localparam PW = 3, PH = 22, BALL = 4;
    localparam LX = 8, RX = W - 8 - PW;

    // ---- Beam position ----
    reg [7:0] x = 0;
    reg [6:0] y = 0;
    wire line_end  = (x == HT - 1);
    wire frame_end = line_end && (y == VT - 1);
    always @(posedge clk) begin
        x <= line_end ? 0 : x + 1;
        if (line_end) y <= (y == VT - 1) ? 0 : y + 1;
    end

    // ---- Game state, advanced once per frame ----
    reg [6:0] ly = 49, ry = 49;       // paddle tops
    reg [7:0] bx = 78;
    reg [6:0] by = 58;                // ball corner
    reg       dx = 0, dy = 0;         // 1 = moving right / down
    reg [1:0] vy = 1;                 // vertical speed
    reg [3:0] ls = 0, rs = 0;         // scores
    reg [5:0] pause = 40;
    reg [3:0] flash = 0;

    function [6:0] steer;
        input [6:0] pos;
        input up, down;
        begin
            steer = pos;
            if (up && pos > 3)                  steer = pos - 2;
            else if (down && pos < H - PH - 3)  steer = pos + 2;
        end
    endfunction

    wire [6:0] centre = by + BALL/2;
    wire       chase  = dx && bx > 60;
    wire       ai_up   = chase && centre < ry + 8;
    wire       ai_down = chase && centre > ry + PH - 8;
    wire       hit_l = !dx && bx <= LX + PW && bx > LX - 2 && by + BALL > ly && by < ly + PH;
    wire       hit_r =  dx && bx + BALL >= RX && bx < RX + 2 && by + BALL > ry && by < ry + PH;
    wire [6:0] rel   = centre - (hit_l ? ly : ry);
    wire       over  = (ls == 9) || (rs == 9);

    always @(posedge clk) if (frame_end) begin
        ly <= steer(ly, btn[0], btn[1]);
        ry <= btn[4] ? steer(ry, btn[2], btn[3]) : steer(ry, ai_up, ai_down);
        if (flash != 0) flash <= flash - 1;

        if (btn[5]) begin
            ls <= 0; rs <= 0; bx <= 78; by <= 58; pause <= 40;
        end else if (pause != 0) begin
            pause <= pause - 1;
        end else if (!over) begin
            // Vertical motion with bounces
            if (dy) begin
                if (by >= H - BALL - 3) dy <= 0; else by <= by + vy;
            end else begin
                if (by <= 3) dy <= 1; else by <= by - vy;
            end
            // Horizontal motion, paddles and scoring
            if (hit_l || hit_r) begin
                dx    <= hit_l;
                flash <= 15;
                bx    <= hit_l ? bx + 2 : bx - 2;
                // Edge hits leave at a steeper angle
                dy    <= rel > PH / 2;
                vy    <= (rel < 5 || rel > PH - 5) ? 3 : (rel < 9 || rel > PH - 9) ? 2 : 1;
            end else if (dx) begin
                if (bx >= W - BALL - 1) begin
                    ls <= ls + 1; bx <= 78; by <= 58; pause <= 40; dx <= 0; vy <= 1;
                end else bx <= bx + 2;
            end else begin
                if (bx <= 1) begin
                    rs <= rs + 1; bx <= 78; by <= 58; pause <= 40; dx <= 1; vy <= 1;
                end else bx <= bx - 2;
            end
        end
    end

    // ---- Score digits: 3x5 font scaled by 4 ----
    function [14:0] glyph;
        input [3:0] d;
        case (d)
            0: glyph = 15'b111_101_101_101_111;
            1: glyph = 15'b010_110_010_010_111;
            2: glyph = 15'b111_001_111_100_111;
            3: glyph = 15'b111_001_111_001_111;
            4: glyph = 15'b101_101_111_001_001;
            5: glyph = 15'b111_100_111_001_111;
            6: glyph = 15'b111_100_111_101_111;
            7: glyph = 15'b111_001_010_010_010;
            8: glyph = 15'b111_101_111_101_111;
            default: glyph = 15'b111_101_111_001_111;
        endcase
    endfunction

    wire        ldig = (x >= 48 && x < 60);
    wire        rdig = (x >= 100 && x < 112);
    wire [7:0]  gx   = x - (ldig ? 48 : 100);
    wire [6:0]  gy   = y - 8;
    wire [14:0] font = glyph(ldig ? ls : rs);
    wire [3:0]  cell_no = {1'b0, gy[4:2]} * 3 + {2'b0, gx[3:2]};
    wire        digit = (ldig || rdig) && y >= 8 && y < 28 && font[14 - cell_no];

    // ---- Pixel ----
    wire ball   = x >= bx && x < bx + BALL && y >= by && y < by + BALL;
    wire left   = x >= LX && x < LX + PW && y >= ly && y < ly + PH;
    wire right  = x >= RX && x < RX + PW && y >= ry && y < ry + PH;
    wire edge_  = y < 2 || y >= H - 2;
    wire net    = (x == 79 || x == 80) && y[2];
    wire active = x < W && y < H;

    always @(posedge clk) begin
        de    <= active;
        vsync <= frame_end;
        if (!active)            rgb <= 6'b000000;
        else if (ball)          rgb <= flash[1] ? 6'b111101 : 6'b111111;
        else if (left)          rgb <= 6'b001111;
        else if (right)         rgb <= 6'b111001;
        else if (digit)         rgb <= 6'b101010;
        else if (edge_)         rgb <= 6'b010101;
        else if (net)           rgb <= 6'b010101;
        else                    rgb <= 6'b000001;
    end
endmodule
