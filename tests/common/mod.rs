#![allow(dead_code)]
use bitloom::{bits, fabric::Fabric, flow, golden::Golden, place::Rng};
use std::collections::HashMap;

pub fn front(src: &str) -> (bitloom::elab::Design, bitloom::map::Netlist) {
    flow::front(src, None, &HashMap::new()).unwrap_or_else(|e| panic!("{e}"))
}

pub fn fails(src: &str, needle: &str) {
    match flow::front(src, None, &HashMap::new()) {
        Ok(_) => panic!("expected an error containing '{needle}'"),
        Err(e) => assert!(e.msg.contains(needle), "got: {e}"),
    }
}

/// Runs the design through the full flow, then compares the device model
/// (built from the encoded bytes) with the reference on random inputs.
pub fn cosim(src: &str, seed: u64, cycles: usize) {
    let (d, nl) = front(src);
    let b = flow::back(&nl, seed, 0.3).unwrap();
    let pins = flow::pinout(&nl, b.arch.w, &b.sites);
    let (arch, cfg) = bits::decode(&b.bitstream).unwrap();
    let mut f = Fabric::new(&arch, &cfg).unwrap();
    let mut g = Golden::new(&d);
    let mut rng = Rng(seed * 7919 + 1);
    let name = |p: &bitloom::elab::Port, i: usize| if p.bits.len() == 1 { p.name.clone() } else { format!("{}[{i}]", p.name) };
    let ins: HashMap<u32, u32> = f.inputs.iter().copied().collect();
    let outs: HashMap<u32, u32> = f.outputs.iter().copied().collect();
    let mut changes = 0;
    let mut last = 0;
    for cyc in 0..cycles {
        for p in &d.inputs {
            if Some(&p.name) == d.clock.as_ref() {
                continue;
            }
            let v = (rng.next() as u128) << 64 | (rng.next() as u128) << 32 | rng.next() as u128;
            g.set(&p.name, v);
            for i in 0..p.bits.len() {
                f.vals[ins[&pins[&name(p, i)]] as usize] = (v >> i & 1) as u8;
            }
        }
        g.eval();
        f.eval();
        for p in &d.outputs {
            let want = g.output(&p.name);
            let got = (0..p.bits.len()).fold(0u128, |a, i| a | (f.vals[outs[&pins[&name(p, i)]] as usize] as u128) << i);
            assert_eq!(got, want, "{} differs at cycle {cyc}", p.name);
            changes += (want != last) as usize;
            last = want;
        }
        g.clock();
        f.clock();
    }
    assert!(changes > 0, "outputs never changed, so the comparison proves nothing");
}
