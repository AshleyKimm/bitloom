//! The equivalence prover: it must accept every correct build, and must
//! reject any single changed truth-table bit, switch or initial value.
mod common;
use bitloom::{asm, bits, fabric::Fabric, flow, place::Rng, prove::prove, sat::Solver};
use std::collections::HashMap;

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

fn check(src: &str, files: &HashMap<String, String>, faults: usize, cycles: usize) {
    let (d, nl) = flow::front(src, None, files).unwrap_or_else(|e| panic!("{e}"));
    let b = flow::back(&nl, 3, 0.3).unwrap();
    let (arch, cfg) = bits::decode(&b.bitstream).unwrap();
    let t = std::time::Instant::now();
    let p = prove(&d, &nl, &arch, &b.sites, &Fabric::new(&arch, &cfg).unwrap()).unwrap();
    println!("{}: {p:?} in {:?}", d.top, t.elapsed());
    assert!(p.functions >= d.ffs.len() + d.outputs.len());

    // Break one thing at a time. A change may be harmless (an unreachable
    // truth-table row), so compare with simulation: whenever random inputs
    // expose a difference, the prover must have rejected the build.
    let mut r = Rng(42);
    let (mut caught, mut exposed) = (0, 0);
    for k in 0..faults {
        let mut c = cfg.clone();
        if k % 2 == 0 {
            let used: Vec<usize> = (0..c.lut.len()).filter(|&i| c.lut[i] != 0).collect();
            c.lut[used[r.below(used.len())]] ^= 1 << r.below(18);
        } else {
            let used: Vec<usize> = (0..c.mux.len()).filter(|&i| c.mux[i] > 1).collect();
            c.mux[used[r.below(used.len())]] -= 1;
        }
        let Ok(mut bad) = Fabric::new(&arch, &c) else {
            caught += 1;
            continue;
        };
        let rejected = prove(&d, &nl, &arch, &b.sites, &bad).is_err();
        caught += rejected as usize;
        let mut good = Fabric::new(&arch, &cfg).unwrap();
        let same_pins = good.inputs == bad.inputs && good.outputs.len() == bad.outputs.len();
        let differs = !same_pins || (0..cycles).any(|_| {
            for i in 0..good.inputs.len() {
                let v = r.below(2) as u8;
                let (g, b) = (good.inputs[i].1 as usize, bad.inputs[i].1 as usize);
                good.vals[g] = v;
                bad.vals[b] = v;
            }
            good.eval();
            bad.eval();
            let d = good.outputs.iter().zip(&bad.outputs).any(|(g, b)| good.vals[g.1 as usize] != bad.vals[b.1 as usize]);
            good.clock();
            bad.clock();
            d
        });
        exposed += differs as usize;
        assert!(rejected || !differs, "fault {k} changes the outputs but was accepted");
    }
    println!("{}: {faults} faults, {exposed} visible in simulation, {caught} rejected", d.top);
    assert!(caught * 10 >= faults * 7, "too few faults were rejected");
    // With only a handful of faults, none may happen to reach an output
    assert!(faults < 10 || exposed > 0, "the faults never mattered");
}

#[test]
fn counter() {
    check(include_str!("../designs/counter.v"), &HashMap::new(), 60, 300);
}
#[test]
fn pong() {
    check(include_str!("../designs/pong.v"), &HashMap::new(), 12, 22_000);
}
#[test]
fn riscv() {
    let words = asm::assemble(include_str!("../designs/mandel.s")).unwrap();
    check(include_str!("../designs/riscv.v"), &HashMap::from([("prog.hex".into(), asm::hex(&words))]), 4, 3000);
}
#[test]
fn multiplier() {
    check(
        "module m(input clk, input [6:0] a, input [6:0] b, output reg [13:0] p, output reg [6:0] q);
        always @(posedge clk) begin p <= a * b; q <= a / b; end endmodule",
        &HashMap::new(),
        10,
        300,
    );
}
