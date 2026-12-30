//! Device simulator. It is built only from a decoded bitstream: it follows
//! the configured muxes from pin to pin to rediscover the circuit, so any
//! mistake in mapping, placement, routing or encoding shows up here.
use crate::arch::*;
use crate::bits::Config;

/// Signal 0 is constant 0 and signal 1 is constant 1.
pub type Sig = u32;

#[derive(Clone, Copy, Debug)]
pub struct Lut {
    pub ins: [Sig; 4],
    pub tt: u16,
    pub out: Sig,
}

#[derive(Clone, Debug)]
pub struct RamBlock {
    pub tile: u32,
    pub pins: [Sig; INS],
    pub q: Sig,
    pub data: Vec<u16>,
}

#[derive(Clone)]
pub struct Fabric {
    /// Combinational LUTs in evaluation order
    pub comb: Vec<Lut>,
    /// LUTs feeding flip-flops; `out` is the flip-flop's output signal
    pub regs: Vec<Lut>,
    pub rams: Vec<RamBlock>,
    pub vals: Vec<u8>,
    init: Vec<u8>,
    ram_init: Vec<Vec<u16>>,
    next: Vec<u8>,
    staged: Vec<(Sig, u16)>,
    /// (pad slot, signal) for pads used as inputs and outputs
    pub inputs: Vec<(u32, Sig)>,
    pub outputs: Vec<(u32, Sig)>,
    /// Signal carried by each routing node, or `u32::MAX`
    pub node_sig: Vec<Sig>,
    pub cycles: u64,
}

impl Fabric {
    pub fn new(arch: &Arch, cfg: &Config) -> Result<Fabric, String> {
        let tiles = arch.w * arch.h;
        // Give every configured output pin a signal
        let mut sig = vec![u32::MAX; arch.nodes()];
        let mut vals = vec![0u8, 1];
        for t in 0..tiles {
            let (x, y) = (t % arch.w, t / arch.w);
            let mut add = |k: usize, init: u8| {
                sig[arch.out_node(x, y, k) as usize] = vals.len() as u32;
                vals.push(init);
            };
            match arch.tile(x, y) {
                Tile::Logic => {
                    for k in 0..LCS {
                        let l = cfg.lut[t * LCS + k];
                        if l != 0 {
                            add(k, if l >> 16 & 1 == 1 { (l >> 17 & 1) as u8 } else { 0 });
                        }
                    }
                }
                Tile::Io => (0..PADS).filter(|k| cfg.pad[t * PADS + k] == 1).for_each(|k| add(k, 0)),
                Tile::Ram if cfg.ram[t].is_some() => (0..16).for_each(|k| add(k, 0)),
                _ => {}
            }
        }
        let mut f = Fabric {
            comb: vec![],
            regs: vec![],
            rams: vec![],
            init: vals.clone(),
            vals,
            ram_init: vec![],
            next: vec![],
            staged: vec![],
            inputs: vec![],
            outputs: vec![],
            node_sig: sig,
            cycles: 0,
        };
        let mut luts = vec![];
        // Carry-out signals, only for cells whose upper neighbour reads them
        let mut carry = vec![0; tiles * LCS];
        for (i, l) in cfg.lut.iter().enumerate() {
            if l >> 18 & 3 == 1 {
                let t = i / LCS;
                if let Some(s) = below(arch, t % arch.w, t / arch.w, i % LCS).filter(|&s| cfg.lut[s] >> 18 & 3 != 0) {
                    carry[s] = f.vals.len() as u32;
                    f.vals.push(0);
                }
            }
        }
        for t in 0..tiles {
            let (x, y) = (t % arch.w, t / arch.w);
            match arch.tile(x, y) {
                Tile::Logic => {
                    for k in 0..LCS {
                        let l = cfg.lut[t * LCS + k];
                        if l == 0 {
                            continue;
                        }
                        let mut ins = [0; 4];
                        for (p, i) in ins.iter_mut().enumerate() {
                            *i = f.trace(arch, cfg, arch.in_node(x, y, k * 4 + p))?;
                        }
                        let out = f.node_sig[arch.out_node(x, y, k) as usize];
                        let mut lut = Lut { ins, tt: l as u16, out };
                        if l >> 18 & 3 != 0 {
                            // Expressed as small LUTs: p, then p ^ cin, and
                            // p ? cin : operand when the next cell wants it
                            let cin = match l >> 18 & 3 {
                                2 => 0,
                                3 => 1,
                                _ => match below(arch, x, y, k).map(|s| carry[s]) {
                                    Some(c) if c != 0 => c,
                                    _ => return Err("bitstream continues a carry chain that does not exist".into()),
                                },
                            };
                            let p = f.vals.len() as u32;
                            f.vals.push(0);
                            luts.push(Lut { out: p, ..lut });
                            let c = carry[t * LCS + k];
                            if c != 0 {
                                let tt = if l >> 20 & 1 == 1 { 0x8d8d } else { 0xd8d8 };
                                luts.push(Lut { ins: [p, cin, ins[0], 0], tt, out: c });
                            }
                            lut = Lut { ins: [p, cin, 0, 0], tt: 0x6666, out };
                        }
                        if l >> 16 & 1 == 1 {
                            f.regs.push(lut);
                        } else {
                            luts.push(lut);
                        }
                    }
                }
                Tile::Io => {
                    for k in 0..PADS {
                        let slot = (t * PADS + k) as u32;
                        match cfg.pad[t * PADS + k] {
                            1 => f.inputs.push((slot, f.node_sig[arch.out_node(x, y, k) as usize])),
                            2 => {
                                let s = f.trace(arch, cfg, arch.in_node(x, y, k))?;
                                f.outputs.push((slot, s));
                            }
                            _ => {}
                        }
                    }
                }
                Tile::Ram => {
                    if let Some(init) = &cfg.ram[t] {
                        let mut pins = [0; INS];
                        for (p, i) in pins.iter_mut().enumerate() {
                            *i = f.trace(arch, cfg, arch.in_node(x, y, p))?;
                        }
                        let q = f.node_sig[arch.out_node(x, y, 0) as usize];
                        f.rams.push(RamBlock { tile: t as u32, pins, q, data: init.clone() });
                        f.ram_init.push(init.clone());
                    }
                }
                Tile::Empty => {}
            }
        }
        // Order LUTs so that each runs after the LUTs it reads
        let mut maker = vec![usize::MAX; f.vals.len()];
        luts.iter().enumerate().for_each(|(i, l)| maker[l.out as usize] = i);
        let mut wait = vec![0; luts.len()];
        let mut users = vec![vec![]; luts.len()];
        for (i, l) in luts.iter().enumerate() {
            for s in l.ins {
                if maker[s as usize] != usize::MAX {
                    wait[i] += 1;
                    users[maker[s as usize]].push(i);
                }
            }
        }
        let mut ready: Vec<usize> = (0..luts.len()).filter(|&i| wait[i] == 0).collect();
        let mut k = 0;
        while k < ready.len() {
            for &u in &users[ready[k]] {
                wait[u] -= 1;
                if wait[u] == 0 {
                    ready.push(u);
                }
            }
            k += 1;
        }
        if ready.len() != luts.len() {
            return Err("bitstream contains a combinational loop".into());
        }
        f.comb = ready.into_iter().map(|i| luts[i]).collect();
        f.next = vec![0; f.regs.len()];
        f.init = f.vals.clone();
        Ok(f)
    }

    /// Follows muxes back from an input pin to the output that drives it.
    fn trace(&mut self, arch: &Arch, cfg: &Config, pin: u32) -> Result<Sig, String> {
        let code = cfg.mux[pin as usize] as usize;
        if code < 2 {
            return Ok(code as u32);
        }
        let bad = || "bitstream selects a mux input that does not exist".to_string();
        let mut n = *arch.fanin(pin).get(code - 2).ok_or_else(bad)?;
        let mut path = vec![pin];
        let s = loop {
            if self.node_sig[n as usize] != u32::MAX {
                break self.node_sig[n as usize];
            }
            let code = cfg.mux[n as usize] as usize;
            if matches!(arch.kind(n), NodeKind::Out(_)) || code == 0 {
                return Err("bitstream routes from an undriven wire".into());
            }
            path.push(n);
            if path.len() > arch.nodes() {
                return Err("bitstream contains a routing loop".into());
            }
            n = *arch.fanin(n).get(code - 1).ok_or_else(bad)?;
        };
        path.into_iter().for_each(|p| self.node_sig[p as usize] = s);
        Ok(s)
    }

    pub fn reset(&mut self) {
        self.vals.copy_from_slice(&self.init);
        for (r, i) in self.rams.iter_mut().zip(&self.ram_init) {
            r.data.copy_from_slice(i);
        }
        self.cycles = 0;
    }

    /// Settles combinational logic for the current inputs and registers.
    pub fn eval(&mut self) {
        let v = &mut self.vals;
        for l in &self.comb {
            let r = look(v, l);
            v[l.out as usize] = r;
        }
    }

    /// Clock edge. Call after `eval`.
    pub fn clock(&mut self) {
        for (n, l) in self.next.iter_mut().zip(&self.regs) {
            *n = look(&self.vals, l);
        }
        // RAM outputs change together with the registers, after all reads
        let mut staged = std::mem::take(&mut self.staged);
        for r in &mut self.rams {
            let word = |v: &[u8], at: usize, n: usize| (0..n).fold(0usize, |a, i| a | (v[r.pins[at + i] as usize] as usize) << i);
            let (ra, wa, wd) = (word(&self.vals, 0, 8), word(&self.vals, 8, 8), word(&self.vals, 16, 16));
            let (we, re) = (self.vals[r.pins[32] as usize], self.vals[r.pins[33] as usize]);
            let q = r.data[ra];
            if we == 1 {
                r.data[wa] = wd as u16;
            }
            if re == 1 {
                staged.push((r.q, q));
            }
        }
        for (s, q) in staged.drain(..) {
            (0..16).for_each(|i| self.vals[s as usize + i] = (q >> i & 1) as u8);
        }
        self.staged = staged;
        for (n, l) in self.next.iter().zip(&self.regs) {
            self.vals[l.out as usize] = *n;
        }
        self.cycles += 1;
    }
}

/// Site whose carry enters cell `k` of tile (x, y).
fn below(arch: &Arch, x: usize, y: usize, k: usize) -> Option<usize> {
    if k > 0 {
        return Some((y * arch.w + x) * LCS + k - 1);
    }
    (y > 0 && arch.tile(x, y - 1) == Tile::Logic).then(|| ((y - 1) * arch.w + x) * LCS + LCS - 1)
}

#[inline(always)]
fn look(v: &[u8], l: &Lut) -> u8 {
    let i = v[l.ins[0] as usize] | v[l.ins[1] as usize] << 1 | v[l.ins[2] as usize] << 2 | v[l.ins[3] as usize] << 3;
    (l.tt >> i & 1) as u8
}
