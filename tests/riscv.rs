//! Runs programs on the RISC-V core and on a plain instruction-set simulator.
mod common;
use bitloom::{asm, bits, fabric::Fabric, flow, golden::Golden, place::Rng};
use std::collections::HashMap;

struct Iss {
    pc: u32,
    x: [u32; 32],
    mem: Vec<u8>,
    tx: Vec<u8>,
    /// Picture memory, buttons and instruction count, for the console
    squares: Vec<u8>,
    buttons: u32,
    count: u64,
}

impl Iss {
    fn new(prog: &[u32]) -> Iss {
        let mut mem: Vec<u8> = prog.iter().flat_map(|w| w.to_le_bytes()).collect();
        mem.resize(8192, 0);
        Iss { pc: 0, x: [0; 32], mem, tx: vec![], squares: vec![0; 768], buttons: 0, count: 0 }
    }
    /// Executes one instruction; false when the program stops.
    fn step(&mut self) -> bool {
        self.count += 1;
        let at = self.pc as usize;
        let i = u32::from_le_bytes(self.mem[at..at + 4].try_into().unwrap());
        let (rd, f3, a, b) = ((i >> 7 & 31) as usize, i >> 12 & 7, self.x[(i >> 15 & 31) as usize], self.x[(i >> 20 & 31) as usize]);
        let imm = (i as i32 >> 20) as u32;
        let mut next = self.pc + 4;
        let mut out = None;
        match i & 127 {
            0x37 => out = Some(i & 0xfffff000),
            0x17 => out = Some(self.pc.wrapping_add(i & 0xfffff000)),
            0x6f => {
                let v = ((i as i32 >> 31) as u32) << 20 | (i & 0xff000) | (i >> 20 & 1) << 11 | (i >> 21 & 1023) << 1;
                out = Some(next);
                next = self.pc.wrapping_add(v);
            }
            0x67 => {
                out = Some(next);
                next = a.wrapping_add(imm) & !1;
            }
            0x63 => {
                let v = ((i as i32 >> 31) as u32) << 12 | (i >> 7 & 1) << 11 | (i >> 25 & 63) << 5 | (i >> 8 & 15) << 1;
                let t = match f3 { 0 => a == b, 1 => a != b, 4 => (a as i32) < b as i32, 5 => a as i32 >= b as i32, 6 => a < b, _ => a >= b };
                if t { next = self.pc.wrapping_add(v); }
            }
            // The core takes just over three clocks per instruction
            3 if a >> 28 == 1 => out = Some(if a.wrapping_add(imm) & 8 != 0 { self.buttons } else { (self.count * 3) as u32 }),
            3 => {
                let m = &self.mem[a.wrapping_add(imm) as usize..];
                out = Some(match f3 {
                    0 => m[0] as i8 as u32,
                    1 => i16::from_le_bytes([m[0], m[1]]) as u32,
                    2 => u32::from_le_bytes([m[0], m[1], m[2], m[3]]),
                    4 => m[0] as u32,
                    _ => u16::from_le_bytes([m[0], m[1]]) as u32,
                });
            }
            0x23 => {
                let to = a.wrapping_add((i as i32 >> 25 << 5) as u32 | (i >> 7 & 31));
                if to >> 16 == 0x1001 {
                    self.squares[(to as usize & 0xffff) / 4] = b as u8;
                } else if to >> 28 == 1 {
                    self.tx.push(b as u8);
                } else {
                    (0..1usize << f3).for_each(|k| self.mem[to as usize + k] = (b >> (8 * k)) as u8);
                }
            }
            0x13 | 0x33 => {
                let reg = i & 127 == 0x33;
                let y = if reg { b } else { imm };
                let alt = i >> 30 & 1 == 1;
                out = Some(match f3 {
                    0 if reg && alt => a.wrapping_sub(y),
                    0 => a.wrapping_add(y),
                    1 => a << (y & 31),
                    2 => ((a as i32) < y as i32) as u32,
                    3 => (a < y) as u32,
                    4 => a ^ y,
                    5 if alt => (a as i32 >> (y & 31)) as u32,
                    5 => a >> (y & 31),
                    6 => a | y,
                    _ => a & y,
                });
            }
            _ => return false,
        }
        if let (Some(v), true) = (out, rd != 0) {
            self.x[rd] = v;
        }
        self.pc = next;
        true
    }
    fn run(&mut self) -> u64 {
        let mut n = 0;
        while self.step() {
            n += 1;
            assert!(n < 5_000_000, "program does not stop");
        }
        n
    }
}

fn random_program(seed: u64) -> String {
    let mut r = Rng(seed * 104729 + 3);
    let mut s = String::new();
    let any = |r: &mut Rng| format!("x{}", [0, 1, 5, 6, 7, 8, 9, 10, 11, 12][r.below(10)]);
    for i in [1, 5, 6, 7, 8, 9, 10, 11, 12] {
        s += &format!("li x{i}, {}\n", r.next() as i32);
    }
    s += "li x20, 0x1000\n";
    for k in 0..350 {
        let (d, a, b) = (any(&mut r), any(&mut r), any(&mut r));
        let imm = r.below(4096) as i32 - 2048;
        let op = r.below(10);
        s += &match r.below(12) {
            0..=3 => format!("{} {d}, {a}, {b}\n", ["add", "sub", "sll", "slt", "sltu", "xor", "srl", "sra", "or", "and"][op]),
            4 | 5 => format!("{} {d}, {a}, {imm}\n", ["addi", "slti", "sltiu", "xori", "ori", "andi"][op % 6]),
            6 => format!("{} {d}, {a}, {}\n", ["slli", "srli", "srai"][op % 3], r.below(32)),
            7 => {
                let (o, w) = [("lb", 1), ("lh", 2), ("lw", 4), ("lbu", 1), ("lhu", 2)][op % 5];
                format!("{o} {d}, {}(x20)\n", r.below(64) * w)
            }
            8 => {
                let (o, w) = [("sb", 1), ("sh", 2), ("sw", 4)][op % 3];
                format!("{o} {a}, {}(x20)\n", r.below(64) * w)
            }
            9 => format!("{} {a}, {b}, f{k}\nxori {d}, {d}, 1365\nf{k}:\n", ["beq", "bne", "blt", "bge", "bltu", "bgeu"][op % 6]),
            10 => format!("{} {d}, {}\n", ["lui", "auipc"][op % 2], r.below(1 << 20)),
            _ => format!("jal {d}, g{k}\naddi {d}, {d}, 77\ng{k}: la x21, h{k}\njalr {d}, 0(x21)\nnop\nh{k}:\n"),
        };
    }
    // Print every register and part of memory so any difference is visible
    s += "li x21, 0x10000000\n";
    for i in [1, 5, 6, 7, 8, 9, 10, 11, 12] {
        s += &format!("sw x{i}, 0(x21)\nsrli x22, x{i}, 8\nsw x22, 0(x21)\nsrli x22, x{i}, 16\nsw x22, 0(x21)\nsrli x22, x{i}, 24\nsw x22, 0(x21)\n");
    }
    s += "li x23, 0x1100\nmore: lbu x22, 0(x20)\nsw x22, 0(x21)\naddi x20, x20, 1\nblt x20, x23, more\nebreak\n";
    s
}

fn build(prog: &str) -> (bitloom::elab::Design, bitloom::map::Netlist, Vec<u32>) {
    let words = asm::assemble(prog).unwrap_or_else(|e| panic!("{e}"));
    let files = HashMap::from([("prog.hex".to_string(), asm::hex(&words))]);
    let (d, nl) = flow::front(concat!(include_str!("../designs/riscv.v"), include_str!("../designs/cpu.v")), None, &files).unwrap_or_else(|e| panic!("{e}"));
    (d, nl, words)
}

fn against_iss(seed: u64) {
    let (d, _, words) = build(&random_program(seed));
    let mut iss = Iss::new(&words);
    iss.run();
    let mut g = Golden::new(&d);
    let mut tx = vec![];
    for _ in 0..12_000 {
        g.eval();
        if g.output("tx_valid") == 1 {
            tx.push(g.output("tx_data") as u8);
        }
        if g.output("halted") == 1 {
            break;
        }
        g.clock();
    }
    assert_eq!(g.output("halted"), 1, "core did not halt");
    assert_eq!(tx, iss.tx, "seed {seed}");
    assert_eq!(tx.len(), 9 * 4 + 256);
}

#[test] fn random_programs_1() { (1..4).for_each(against_iss) }
#[test] fn random_programs_2() { (4..7).for_each(against_iss) }
#[test] fn random_programs_3() { (7..10).for_each(against_iss) }
#[test] fn random_programs_4() { (10..13).for_each(against_iss) }

#[test]
fn bitstream_runs_mandelbrot() {
    let (_, nl, words) = build(include_str!("../designs/mandel.s"));
    let mut iss = Iss::new(&words);
    let n = iss.run();
    println!("{n} instructions\n{}", String::from_utf8_lossy(&iss.tx));
    let b = flow::back(&nl, 1, 0.3).unwrap();
    let pins = flow::pinout(&nl, b.arch.w, &b.sites);
    let (arch, cfg) = bits::decode(&b.bitstream).unwrap();
    let mut f = Fabric::new(&arch, &cfg).unwrap();
    let outs: HashMap<u32, u32> = f.outputs.iter().copied().collect();
    let sig = |n: &str| outs[&pins[n]] as usize;
    let (valid, data) = (sig("tx_valid"), std::array::from_fn::<_, 8, _>(|i| sig(&format!("tx_data[{i}]"))));
    let mut tx = vec![];
    let t = std::time::Instant::now();
    // The first few hundred characters cover every kind of instruction used
    while tx.len() < 400 && f.cycles < 3_000_000 {
        f.eval();
        if f.vals[valid] == 1 {
            tx.push((0..8).fold(0, |a, i| a | f.vals[data[i]] << i));
        }
        f.clock();
    }
    println!("{} LUTs, {:.1} MHz, {} cycles in {:?}", flow::usage(&nl).luts, 1000.0 / b.report.period, f.cycles, t.elapsed());
    assert_eq!(tx, iss.tx[..tx.len()]);
    assert_eq!(tx.len(), 400);
}

/// Plays Snake on the instruction-set simulator, checking the rules by
/// looking only at the picture.
#[test]
fn snake_follows_the_rules() {
    const HEAD: u8 = 0b101110;
    const BODY: u8 = 0b001100;
    const FOOD: u8 = 0b110100;
    const WALL: u8 = 0b010110;
    const DEAD: u8 = 0b110001;
    let words = asm::assemble(include_str!("../designs/snake.s")).unwrap_or_else(|e| panic!("{e}"));
    assert!(words.len() * 4 < 0xc00, "program overlaps its data");
    let mut m = Iss::new(&words);
    let find = |m: &Iss, c: u8| (0..768).filter(|&i| m.squares[i] == c).collect::<Vec<_>>();
    // One move takes at least 20,000 instructions, so sampling faster than
    // that sees every position
    let run = |m: &mut Iss, n: u64| (0..n).for_each(|_| assert!(m.step(), "program stopped"));
    run(&mut m, 30_000);
    assert_eq!(find(&m, WALL).len(), 2 * 32 + 2 * 22);
    let (mut best, mut games, mut moves) = (0, 1, 0);
    let mut last = (find(&m, HEAD), find(&m, BODY).len());
    assert_eq!(last.1, 3);
    for _ in 0..4000 {
        run(&mut m, 5_000);
        let now = (find(&m, HEAD), find(&m, BODY).len());
        if !find(&m, DEAD).is_empty() || now.0.len() != 1 || last.0.len() != 1 || now.1 < last.1 {
            games += (now.1 < last.1) as u32;
            last = now;
            continue;
        }
        let (a, b) = (last.0[0] as i32, now.0[0] as i32);
        if a != b {
            moves += 1;
            assert!([1, 32].contains(&(a - b).abs()), "head jumped from {a} to {b}");
            assert!(now.1 - last.1 <= 1, "grew by more than one");
            assert_eq!(m.squares[a as usize], BODY);
        }
        assert_eq!(find(&m, FOOD).len(), 1);
        best = best.max(now.1);
        last = now;
    }
    println!("self-play: {moves} moves, {games} games, longest body {best}");
    assert!(moves > 500 && best > 15);

    // A button starts a real game; steering up then ends it at the wall
    m.buttons = 1;
    run(&mut m, 60_000);
    m.buttons = 0;
    assert_eq!(find(&m, BODY).len(), 3);
    let start = find(&m, HEAD)[0];
    run(&mut m, 60_000);
    let after = find(&m, HEAD)[0];
    assert!(after < start && (start - after) % 32 <= 1, "did not steer up: {start} to {after}");
    run(&mut m, 700_000);
    assert_eq!(find(&m, DEAD).len(), 1);
    assert!(find(&m, 0b111111).len() >= 20, "score is shown");
}
