//! Formal equivalence between the elaborated design and a decoded bitstream.
//!
//! Registers, block RAMs and pins of the two sides are paired by position in
//! the layout. If every pair starts equal and every paired next-state and
//! output function is equal, the two machines behave identically for ever.
//! Each function pair is settled by SAT, helped by "sweeping": internal points
//! that look equal in random simulation are proved and merged on the way up.
use crate::aig::*;
use crate::arch::*;
use crate::elab::*;
use crate::fabric::*;
use crate::map::{Kind, Netlist};
use crate::place::Site;
use crate::route::source;
use crate::sat::Solver;
use std::collections::HashMap;

/// Words of random patterns per node; more means fewer hopeless SAT calls
const SIM: usize = 24;

#[derive(Debug, Default)]
pub struct Proof {
    /// Output, register and RAM pin functions proved equal
    pub functions: usize,
    pub merged: usize,
    pub sat_calls: usize,
    pub conflicts: u64,
}

struct Sweep {
    g: Aig,
    solver: Solver,
    /// Random simulation patterns of each node
    sim: Vec<[u64; SIM]>,
    var: Vec<u32>,
    /// Proven-equal representative of each node
    rep: Vec<Lit>,
    class: HashMap<[u64; SIM], u32>,
    seed: u64,
    mark: Vec<u32>,
    stamp: u32,
    stats: Proof,
}

impl Sweep {
    fn new() -> Sweep {
        let mut s = Sweep {
            g: Aig::new(),
            solver: Solver::new(),
            sim: vec![],
            var: vec![],
            rep: vec![],
            class: HashMap::new(),
            seed: 0x1234_5678_9ABC_DEF1,
            mark: vec![],
            stamp: 0,
            stats: Proof::default(),
        };
        s.settle();
        let v = s.var[0];
        s.solver.add(&[v << 1 | 1]);
        s
    }
    fn lit(&self, l: Lit) -> u32 {
        self.var[(l >> 1) as usize] << 1 | (l & 1)
    }
    fn input(&mut self) -> Lit {
        let l = self.g.push(Node::Ci);
        self.settle();
        l
    }
    fn follow(&self, l: Lit) -> Lit {
        self.rep[(l >> 1) as usize] ^ (l & 1)
    }
    fn and(&mut self, a: Lit, b: Lit) -> Lit {
        let l = self.g.and(a, b);
        self.settle();
        self.follow(l)
    }
    /// Registers nodes that `Aig::and` just created and tries to merge them.
    fn settle(&mut self) {
        while self.rep.len() < self.g.nodes.len() {
            let i = self.rep.len() as u32;
            let v = self.solver.var();
            self.var.push(v);
            let sim = match self.g.nodes[i as usize] {
                Node::And(a, b) => {
                    let (x, y) = (self.lit(a), self.lit(b));
                    self.solver.add(&[v << 1 | 1, x]);
                    self.solver.add(&[v << 1 | 1, y]);
                    self.solver.add(&[v << 1, x ^ 1, y ^ 1]);
                    let f = |l: Lit| self.sim[(l >> 1) as usize].map(|w| if l & 1 == 1 { !w } else { w });
                    let (p, q) = (f(a), f(b));
                    std::array::from_fn(|k| p[k] & q[k])
                }
                Node::Ci => std::array::from_fn(|_| {
                    self.seed ^= self.seed << 13;
                    self.seed ^= self.seed >> 7;
                    self.seed ^= self.seed << 17;
                    self.seed
                }),
                _ => [0; SIM],
            };
            self.sim.push(sim);
            self.rep.push(i << 1);
            // Complemented functions share a class through their first bit
            let flip = (sim[0] & 1) as u32;
            let key = if flip == 1 { sim.map(|w| !w) } else { sim };
            match self.class.get(&key) {
                Some(&r) if matches!(self.g.nodes[i as usize], Node::And(..)) => {
                    let other = r ^ flip;
                    if self.equal(i << 1, other, 300) == Some(true) {
                        self.rep[i as usize] = self.follow(other);
                        self.stats.merged += 1;
                    }
                }
                Some(_) => {}
                None => {
                    self.class.insert(key, i << 1 | flip);
                }
            }
        }
    }
    /// Variables of all logic that `a` and `b` depend on.
    fn cone(&mut self, a: Lit, b: Lit) -> Vec<u32> {
        self.stamp += 1;
        self.mark.resize(self.g.nodes.len(), 0);
        let (mut todo, mut out) = (vec![a >> 1, b >> 1], vec![]);
        while let Some(n) = todo.pop() {
            if std::mem::replace(&mut self.mark[n as usize], self.stamp) == self.stamp {
                continue;
            }
            out.push(self.var[n as usize]);
            if let Node::And(p, q) = self.g.nodes[n as usize] {
                todo.extend([p >> 1, q >> 1]);
            }
        }
        out
    }
    /// Proves or refutes `a == b`; a proof is kept as clauses for later.
    fn equal(&mut self, a: Lit, b: Lit, budget: u64) -> Option<bool> {
        if a == b {
            return Some(true);
        }
        if a == b ^ 1 {
            return Some(false);
        }
        let cone = self.cone(a, b);
        self.solver.focus(&cone);
        let (x, y) = (self.lit(a), self.lit(b));
        for (p, q) in [(x, y ^ 1), (x ^ 1, y)] {
            self.stats.sat_calls += 1;
            if self.solver.solve(&[p, q], budget)? {
                return Some(false);
            }
            self.solver.add(&[p ^ 1, q ^ 1]);
        }
        Some(true)
    }
    fn lut(&mut self, tt: u16, ins: &[Lit; 4], k: usize) -> Lit {
        if tt == 0 {
            return F;
        }
        if tt == 0xffff {
            return T;
        }
        let k = k - 1;
        let m = [0xaaaau16, 0xcccc, 0xf0f0, 0xff00][k];
        let s = 1 << k;
        let hi = self.lut((tt & m) | (tt & m) >> s, ins, k);
        let lo = self.lut((tt & !m) | (tt & !m) << s, ins, k);
        if hi == lo {
            return hi;
        }
        let p = self.and(ins[k], hi);
        let q = self.and(ins[k] ^ 1, lo);
        self.and(p ^ 1, q ^ 1) ^ 1
    }
}

/// Proves that `fabric`, freshly built from a bitstream, implements `d`.
/// The netlist and sites say only where each register, RAM and pin should be;
/// a wrong pairing can make a proof fail but never succeed wrongly.
pub fn prove(d: &Design, nl: &Netlist, arch: &Arch, sites: &[Site], fabric: &Fabric) -> Result<Proof, String> {
    let mut s = Sweep::new();
    let mut left: Vec<Lit> = vec![u32::MAX; d.aig.nodes.len()];
    let mut right: Vec<Lit> = vec![u32::MAX; fabric.vals.len()];
    left[0] = F;
    right[0] = F;
    right[1] = T;
    let cells: HashMap<(u8, &str), usize> = nl
        .cells
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let k = match c.kind {
                Kind::Logic { ff: true, .. } => 0,
                Kind::Logic { .. } => 1,
                Kind::Ram { .. } => 2,
                Kind::In => 3,
                Kind::Out => 4,
            };
            ((k, c.name.as_str()), i)
        })
        .collect();
    let find = |k: u8, n: &str| cells.get(&(k, n)).copied().ok_or(format!("'{n}' has no place on the chip"));
    let sig = |i: usize| match fabric.node_sig[source(arch, nl, sites, nl.cells[i].out as usize) as usize] {
        u32::MAX => Err(format!("'{}' is not configured", nl.cells[i].name)),
        x => Ok(x),
    };
    let bit = |p: &Port, i: usize| if p.bits.len() == 1 { p.name.clone() } else { format!("{}[{i}]", p.name) };
    let mut tie = |s: &mut Sweep, l: Lit, r: Sig, what: &str| {
        let slot = &mut right[r as usize];
        if *slot != u32::MAX {
            return Err(format!("two parts of the design share the site of '{what}'"));
        }
        let x = s.input();
        left[(l >> 1) as usize] = x;
        *slot = x;
        Ok(())
    };

    // Cut points: the same free variable on both sides
    for p in d.inputs.iter().filter(|p| Some(&p.name) != d.clock.as_ref()) {
        for (i, &l) in p.bits.iter().enumerate() {
            let n = bit(p, i);
            tie(&mut s, l, sig(find(3, &n)?)?, &n)?;
        }
    }
    let regs: HashMap<Sig, &Lut> = fabric.regs.iter().map(|l| (l.out, l)).collect();
    let rams: HashMap<Sig, &RamBlock> = fabric.rams.iter().map(|r| (r.q, r)).collect();
    let mut goals: Vec<(Lit, Goal, String)> = vec![];
    for f in &d.ffs {
        let q = sig(find(0, &f.name)?)?;
        let lut = regs.get(&q).ok_or(format!("'{}' is not a register on the chip", f.name))?;
        if fabric.vals[q as usize] != f.init as u8 {
            return Err(format!("register '{}' starts with the wrong value", f.name));
        }
        tie(&mut s, f.q, q, &f.name)?;
        goals.push((f.d, Goal::Lut(**lut), f.name.clone()));
    }
    for r in &d.rams {
        let q = sig(find(2, &r.name)?)?;
        let block = rams.get(&q).ok_or(format!("'{}' is not a memory on the chip", r.name))?;
        if block.data != r.init {
            return Err(format!("memory '{}' starts with the wrong contents", r.name));
        }
        for (i, &l) in r.q.iter().enumerate() {
            tie(&mut s, l, q + i as u32, &r.name)?;
        }
        let pins = r.raddr.iter().chain(&r.waddr).chain(&r.wdata).chain([&r.we, &r.re]);
        for (i, &l) in pins.enumerate() {
            goals.push((l, Goal::Sig(block.pins[i]), format!("{} pin {i}", r.name)));
        }
    }
    if fabric.regs.len() != d.ffs.len() || fabric.rams.len() != d.rams.len() {
        return Err("the chip has registers or memories that the design does not".into());
    }
    let outs: HashMap<u32, Sig> = fabric.outputs.iter().copied().collect();
    for p in &d.outputs {
        for (i, &l) in p.bits.iter().enumerate() {
            let n = bit(p, i);
            let at = sites[find(4, &n)?];
            let slot = ((at.y as usize * arch.w + at.x as usize) * PADS + at.z as usize) as u32;
            let r = outs.get(&slot).ok_or(format!("output '{n}' is not configured"))?;
            goals.push((l, Goal::Sig(*r), n));
        }
    }

    // Build both sides into one graph. Equal logic merges as it is added.
    for i in 0..d.aig.nodes.len() {
        let (k, n) = d.aig.kids(i as u32);
        // An unpaired input can only feed logic that no goal depends on
        if n == 0 || k[..n].iter().any(|l| left[(l >> 1) as usize] == u32::MAX) {
            continue;
        }
        let [a, b, c] = k.map(|l| left[(l >> 1) as usize] ^ (l & 1));
        left[i] = match d.aig.nodes[i] {
            Node::Sum(..) => s.lut(0x9696, &[a, b, c, F], 4),
            Node::Carry(..) => s.lut(0xe8e8, &[a, b, c, F], 4),
            _ => s.and(a, b),
        };
    }
    let of = |right: &[Lit], x: Sig| match right[x as usize] {
        u32::MAX => Err("the chip reads a signal that nothing drives".to_string()),
        l => Ok(l),
    };
    let ins = |right: &[Lit], l: &Lut| -> Result<[Lit; 4], String> {
        Ok([of(right, l.ins[0])?, of(right, l.ins[1])?, of(right, l.ins[2])?, of(right, l.ins[3])?])
    };
    for l in &fabric.comb {
        let i = ins(&right, l)?;
        right[l.out as usize] = s.lut(l.tt, &i, 4);
    }
    for (l, goal, name) in goals {
        let a = left[(l >> 1) as usize];
        if a == u32::MAX {
            return Err(format!("'{name}' depends on an unpaired signal"));
        }
        let a = a ^ (l & 1);
        let b = match goal {
            Goal::Sig(x) => of(&right, x)?,
            Goal::Lut(l) => {
                let i = ins(&right, &l)?;
                s.lut(l.tt, &i, 4)
            }
        };
        match s.equal(a, b, 200_000) {
            Some(true) => s.stats.functions += 1,
            Some(false) => return Err(format!("the chip computes '{name}' differently from the source")),
            None => return Err(format!("could not decide whether '{name}' is correct within the effort limit")),
        }
    }
    s.stats.conflicts = s.solver.conflicts;
    Ok(s.stats)
}

enum Goal {
    Sig(Sig),
    Lut(Lut),
}
