// A small RV32I processor with 8 KB of block RAM and a text output port.
//
// Each instruction takes three clocks (fetch, decode, execute); loads and
// sub-word stores take a fourth. Memory-mapped I/O at 0x10000000:
//   +0 write: send a character     +4 read: cycle counter
//   +8 read:  buttons
module riscv (
    input  wire       clk,
    input  wire       rst,
    input  wire [3:0] btn,
    output reg        tx_valid = 0,
    output reg  [7:0] tx_data,
    output reg        halted = 0
);
    localparam FETCH = 0, DECODE = 1, EXEC = 2, FINISH = 3;

    reg [31:0] mem  [0:2047];
    reg [31:0] regs [0:31];
    initial $readmemh("prog.hex", mem);

    reg [1:0]  state = FETCH;
    reg [31:0] pc = 0;
    reg [31:0] ir;
    reg [31:0] rdata, a, b;
    reg [31:0] cycles = 0;

    // ---- Decode ----
    wire [6:0] op = ir[6:0];
    wire [2:0] f3 = ir[14:12];
    wire [4:0] rd = ir[11:7];
    wire is_lui    = op == 7'h37, is_auipc = op == 7'h17, is_jal = op == 7'h6f;
    wire is_jalr   = op == 7'h67, is_branch = op == 7'h63, is_load = op == 7'h03;
    wire is_store  = op == 7'h23, is_reg = op == 7'h33, is_imm = op == 7'h13;
    wire is_system = op == 7'h73;

    wire [31:0] imm_i = {{20{ir[31]}}, ir[31:20]};
    wire [31:0] imm_s = {{20{ir[31]}}, ir[31:25], ir[11:7]};
    wire [31:0] imm_b = {{19{ir[31]}}, ir[31], ir[7], ir[30:25], ir[11:8], 1'b0};
    wire [31:0] imm_j = {{11{ir[31]}}, ir[31], ir[19:12], ir[20], ir[30:21], 1'b0};
    wire [31:0] imm_u = {ir[31:12], 12'b0};

    // ---- Arithmetic ----
    wire [31:0] y    = is_reg ? b : imm_i;
    wire        subt = (is_reg && ir[30]);
    wire [31:0] sum  = a + (subt ? ~y : y) + {31'b0, subt};
    wire [31:0] cmp  = is_branch ? b : y;
    wire        eq   = a == cmp;
    wire        ltu  = a < cmp;
    wire        lt   = (a[31] ^ cmp[31]) ? a[31] : ltu;

    // One right shifter serves all shifts: left shifts reverse the bits
    function [31:0] flip;
        input [31:0] v;
        integer i;
        for (i = 0; i < 32; i = i + 1) flip[i] = v[31 - i];
    endfunction
    wire        left   = f3 == 3'b001;
    wire [31:0] sh_in  = left ? flip(a) : a;
    wire [32:0] sh_ext = {ir[30] & a[31] & ~left, sh_in};
    wire [32:0] sh_out = $signed(sh_ext) >>> y[4:0];

    reg [31:0] alu;
    always @* case (f3)
        3'b000: alu = sum;
        3'b001: alu = flip(sh_out[31:0]);
        3'b010: alu = {31'b0, lt};
        3'b011: alu = {31'b0, ltu};
        3'b100: alu = a ^ y;
        3'b101: alu = sh_out[31:0];
        3'b110: alu = a | y;
        3'b111: alu = a & y;
    endcase

    // ---- Next PC ----
    wire taken = f3[2] ? ((f3[1] ? ltu : lt) ^ f3[0]) : (eq ^ f3[0]);
    wire [31:0] pc4    = pc + 4;
    wire [31:0] target = (is_jalr ? a : pc) + (is_jal ? imm_j : is_jalr ? imm_i : is_auipc ? imm_u : imm_b);
    wire        jump   = is_jal || is_jalr || (is_branch && taken);

    // ---- Memory ----
    wire [31:0] addr   = a + (is_store ? imm_s : imm_i);
    reg  [31:0] addr_q, io_data;
    wire        io     = addr[28];
    wire [4:0]  lane   = {addr_q[1:0], 3'b000};
    wire        word   = f3[1:0] == 2'b10;
    wire [31:0] raw    = (addr_q[28] ? io_data : rdata) >> lane;
    wire [31:0] loaded = f3[1:0] == 0 ? {{24{raw[7]  & ~f3[2]}}, raw[7:0]}
                       : f3[1:0] == 1 ? {{16{raw[15] & ~f3[2]}}, raw[15:0]} : raw;
    wire [31:0] keep   = ~((f3[0] ? 32'hffff : 32'hff) << lane);

    wire exec     = state == EXEC && !rst;
    wire finish   = state == FINISH && !rst;
    wire mem_read = (state == FETCH && !halted) || (exec && (is_load || is_store));
    wire [10:0] mem_ra = state == FETCH ? pc[12:2] : addr[12:2];

    wire        mem_we = (exec && is_store && word && !io) || (finish && is_store && !addr_q[28]);
    wire [10:0] mem_wa = exec ? addr[12:2] : addr_q[12:2];
    wire [31:0] mem_wd = exec ? b : (rdata & keep) | ((b << lane) & ~keep);

    always @(posedge clk) begin
        if (mem_we)   mem[mem_wa] <= mem_wd;
        if (mem_read) rdata <= mem[mem_ra];
    end

    // ---- Register file ----
    wire writes = is_lui || is_auipc || is_jal || is_jalr || is_reg || is_imm;
    wire reg_we = rd != 0 && ((exec && writes) || (finish && is_load));
    wire [31:0] result = finish ? loaded : is_lui ? imm_u : is_auipc ? target
                       : (is_jal || is_jalr) ? pc4 : alu;
    always @(posedge clk) begin
        if (reg_we) regs[rd] <= result;
        if (state == DECODE) a <= regs[rdata[19:15]];
        if (state == DECODE) b <= regs[rdata[24:20]];
    end

    // ---- Control ----
    always @(posedge clk) begin
        cycles   <= cycles + 1;
        tx_valid <= 0;
        if (rst) begin
            state  <= FETCH;
            pc     <= 0;
            halted <= 0;
        end else case (state)
            FETCH:  if (!halted) state <= DECODE;
            DECODE: begin ir <= rdata; state <= EXEC; end
            EXEC: begin
                addr_q  <= addr;
                io_data <= addr[3] ? {28'b0, btn} : cycles;
                pc      <= jump ? {target[31:1], 1'b0} : pc4;
                state   <= (is_load || (is_store && !word)) ? FINISH : FETCH;
                if (is_system) halted <= 1;
                if (is_store && io) begin
                    tx_valid <= 1;
                    tx_data  <= b[7:0];
                end
            end
            FINISH: state <= FETCH;
        endcase
    end
endmodule
