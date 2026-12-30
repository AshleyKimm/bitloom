//! The equivalence prover: it must accept every correct build, and must
//! reject any single changed truth-table bit, switch or initial value.
mod common;
use bitloom::{asm, bits, fabric::Fabric, flow, place::Rng, prove::prove, sat::Solver};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Exhaustive check of small random formulas against brute force.
#[test]
fn sat_solver_agrees_with_brute_force() {
    let mut r = Rng(77);
    let mut counts = [0; 2];
    for _ in 0..3000 {
        let n = 3 + r.below(8);
        let cs: Vec<Vec<u32>> = (0..(n as f32 * (3.0 + r.below(30) as f32 / 10.0)) as usize)
            .map(|_| (0..1 + r.below(3).max(1)).map(|_| r.below(2 * n) as u32).collect())
            .collect();
        let holds = |m: u32| cs.iter().all(|c| c.iter().any(|l| (m >> (l >> 1) & 1) != l & 1));
        let want = (0..1u32 << n).any(holds);
        let mut s = Solver::new();
        (0..n).for_each(|_| { s.var(); });
        cs.iter().for_each(|c| s.add(c));
        assert_eq!(s.solve(&[], 1 << 40), Some(want));
        if want {
            assert!(holds((0..n as u32).fold(0, |m, v| m | (s.model(v) as u32) << v)), "model is wrong");
            // The same solver must also answer under assumptions
            let a = r.below(2 * n) as u32;
            let under = (0..1u32 << n).any(|m| (m >> (a >> 1) & 1) != a & 1 && holds(m));
            assert_eq!(s.solve(&[a], 1 << 40), Some(under));
        }
        counts[want as usize] += 1;
    }
    assert!(counts[0] > 300 && counts[1] > 300, "{counts:?}");
}

fn check(src: &str, files: &HashMap<String, String>, faults: usize, states: usize) {
    let (d, nl) = flow::front(src, None, files).unwrap_or_else(|e| panic!("{e}"));
    let b = flow::back(&nl, 3, 0.3).unwrap();
    let (arch, cfg) = bits::decode(&b.bitstream).unwrap();
    let t = std::time::Instant::now();
    let p = prove(&d, &nl, &arch, &b.sites, &Fabric::new(&arch, &cfg).unwrap()).unwrap();
    println!("{}: {p:?} in {:?}", d.top, t.elapsed());
    assert!(p.functions >= d.ffs.len() + d.outputs.len());

    // Break one thing at a time. A change may be harmless (a truth-table row
    // that can never be selected), so compare with simulation: whenever that
    // finds a difference, the prover must have rejected the build.
    // Each fault has its own seed, so the threads don't affect the outcome.
    // Returns (rejected by proof, seen by simulation), or None if undecodable.
    let try_fault = |k: usize| -> Option<(bool, bool)> {
        let mut r = Rng(42 + 7919 * k as u64);
        let mut c = cfg.clone();
        if k % 2 == 0 {
            let used: Vec<usize> = (0..c.lut.len()).filter(|&i| c.lut[i] != 0).collect();
            let slot = used[r.below(used.len())];
            // Unused inputs read a constant, so aim at a row they can select
            let (tile, z) = (slot / 8, slot % 8);
            let mut bit = r.below(18);
            for p in 0..4 {
                let m = c.mux[arch.in_node(tile % arch.w, tile / arch.w, z * 4 + p) as usize];
                if bit < 16 && m < 2 {
                    bit = bit & !(1 << p) | (m as usize) << p;
                }
            }
            c.lut[slot] ^= 1 << bit;
        } else {
            let used: Vec<usize> = (0..c.mux.len()).filter(|&i| c.mux[i] > 1).collect();
            c.mux[used[r.below(used.len())]] -= 1;
        }
        let mut bad = Fabric::new(&arch, &c).ok()?;
        let rejected = prove(&d, &nl, &arch, &b.sites, &bad).is_err();
        // Put both chips in the same random state and compare every output,
        // next register value and RAM pin: exactly what a proof promises.
        let mut good = Fabric::new(&arch, &cfg).unwrap();
        assert_eq!(good.vals.len(), bad.vals.len());
        let outs = |f: &Fabric| f.regs.iter().map(|l| l.out).collect::<Vec<_>>();
        let starts = good.vals != bad.vals;
        let mut state = outs(&good);
        state.extend(good.inputs.iter().map(|i| i.1));
        state.extend(good.rams.iter().flat_map(|r| r.q..r.q + 16));
        let differs = starts || outs(&good) != outs(&bad) || (0..states).any(|_| {
            for &x in &state {
                let v = r.below(2) as u8;
                good.vals[x as usize] = v;
                bad.vals[x as usize] = v;
            }
            good.eval();
            bad.eval();
            let seen = |f: &Fabric| -> Vec<u8> {
                let pins = f.rams.iter().flat_map(|r| r.pins).chain(f.outputs.iter().map(|o| o.1));
                pins.map(|x| f.vals[x as usize]).collect()
            };
            if seen(&good) != seen(&bad) {
                return true;
            }
            good.clock();
            bad.clock();
            state.iter().any(|&x| good.vals[x as usize] != bad.vals[x as usize])
        });
        assert!(rejected || !differs, "fault {k} changes the behaviour but was accepted");
        Some((rejected, differs))
    };
    let next = AtomicUsize::new(0);
    let worker = || {
        let mut seen = vec![];
        loop {
            let k = next.fetch_add(1, Ordering::Relaxed);
            if k >= faults {
                return seen;
            }
            seen.push(try_fault(k));
        }
    };
    let results: Vec<_> = std::thread::scope(|s| {
        let hands: Vec<_> = (0..3).map(|_| s.spawn(worker)).collect();
        hands.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(results.len(), faults);
    let undecodable = results.iter().filter(|x| x.is_none()).count();
    let caught = results.iter().flatten().filter(|x| x.0).count();
    let exposed = results.iter().flatten().filter(|x| x.1).count();
    println!("{}: {faults} faults, {undecodable} undecodable; of the rest, {exposed} seen by simulation and {caught} rejected by proof", d.top);
    // Large designs hide many faults behind rare conditions, which the proof
    // finds and random states do not, so only ask that some were visible.
    assert!(exposed > 0, "no fault was visible, so the comparison proves nothing");
}

#[test]
fn counter() {
    check(include_str!("../designs/counter.v"), &HashMap::new(), 60, 3000);
}
#[test]
fn pong() {
    check(include_str!("../designs/pong.v"), &HashMap::new(), 40, 6000);
}
#[test]
fn riscv() {
    let words = asm::assemble(include_str!("../designs/mandel.s")).unwrap();
    check(concat!(include_str!("../designs/riscv.v"), include_str!("../designs/cpu.v")), &HashMap::from([("prog.hex".into(), asm::hex(&words))]), 20, 1500);
}
#[test]
fn multiplier() {
    check(
        "module m(input clk, input [6:0] a, input [6:0] b, output reg [13:0] p, output reg [6:0] q);
        always @(posedge clk) begin p <= a * b; q <= a / b; end endmodule",
        &HashMap::new(),
        20,
        3000,
    );
}

/// Long and shared carry chains, carry-outs used as logic, inverted operands,
/// logic absorbed into adder cells, and registers inside chains.
#[test]
fn carry_chains() {
    check(
        "module m(input clk, input s, input signed [51:0] a, input signed [51:0] b, input [19:0] c,
                 output reg [51:0] sum, output [52:0] wide, output lt, output ltu, output reg [19:0] r,
                 output [15:0] low, output [19:0] mix);
            always @(posedge clk) begin sum <= s ? a - b : a + b; r <= r + c; end
            assign wide = {1'b0, a} + {1'b0, b};
            assign lt = a < b;
            assign ltu = $unsigned(a) >= $unsigned(b);
            assign low = a[15:0] + b[15:0];
            assign mix = (~c) + (c ^ {20{s}}) + (a[19:0] & b[19:0]);
        endmodule",
        &HashMap::new(),
        30,
        3000,
    );
}

#[test]
fn console() {
    let words = asm::assemble(include_str!("../designs/snake.s")).unwrap();
    let src = concat!(include_str!("../designs/console.v"), include_str!("../designs/cpu.v"));
    check(src, &HashMap::from([("prog.hex".into(), asm::hex(&words))]), 20, 1500);
}
