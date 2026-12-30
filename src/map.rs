//! Technology mapping: covers the logic graph with 4-input LUTs using
//! priority cuts, then builds the physical netlist.
//!
//! The first pass finds the minimum depth. Later passes keep that depth while
//! recovering area, first by area flow and then by exact local area.
use crate::aig::*;
use crate::elab::*;
use crate::opt::roots;
use std::collections::HashMap;

const K: usize = 4;
const CUTS: usize = 10;

#[derive(Clone, Copy, PartialEq, Debug)]
struct Cut {
    n: u8,
    leaf: [u32; K],
    depth: u32,
    area: f32,
}

impl Cut {
    fn leaves(&self) -> &[u32] {
        &self.leaf[..self.n as usize]
    }
    fn merge(a: &Cut, b: &Cut) -> Option<Cut> {
        let mut c = Cut { n: 0, leaf: [0; K], depth: 0, area: 0.0 };
        let (x, y) = (a.leaves(), b.leaves());
        let (mut i, mut j) = (0, 0);
        while i < x.len() || j < y.len() {
            let v = match (x.get(i), y.get(j)) {
                (Some(&p), Some(&q)) => p.min(q),
                (Some(&p), None) => p,
                (None, Some(&q)) => q,
                _ => unreachable!(),
            };
            i += (x.get(i) == Some(&v)) as usize;
            j += (y.get(j) == Some(&v)) as usize;
            if c.n as usize == K {
                return None;
            }
            c.leaf[c.n as usize] = v;
            c.n += 1;
        }
        Some(c)
    }
    fn within(&self, o: &Cut) -> bool {
        self.leaves().iter().all(|l| o.leaves().contains(l))
    }
}

/// Where a cell input comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Src {
    Zero,
    One,
    Net(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// LUT with optional flip-flop on its output
    Logic { tt: u16, ff: bool, init: bool },
    /// Pins: raddr 0..8, waddr 8..16, wdata 16..32, we 32, re 33
    Ram { init: Vec<u16> },
    In,
    Out,
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub name: String,
    pub kind: Kind,
    pub ins: Vec<Src>,
    /// First output net; RAMs own 16 consecutive nets
    pub out: u32,
}

#[derive(Clone, Default, Debug)]
pub struct Netlist {
    pub cells: Vec<Cell>,
    /// Driver (cell, output pin) of every net
    pub driver: Vec<(u32, u8)>,
    /// Sinks (cell, input pin) of every net
    pub sinks: Vec<Vec<(u32, u8)>>,
    pub depth: u32,
}

pub fn map(d: &Design) -> Netlist {
    let g = &d.aig;
    let n = g.nodes.len();
    let roots = roots(d);
    let mut refs = vec![0f32; n];
    for x in &g.nodes {
        if let Node::And(a, b) = x {
            refs[(a >> 1) as usize] += 1.0;
            refs[(b >> 1) as usize] += 1.0;
        }
    }
    roots.iter().for_each(|l| refs[(l >> 1) as usize] += 1.0);

    let mut best = vec![Cut { n: 0, leaf: [0; K], depth: 0, area: 0.0 }; n];
    let mut required = vec![u32::MAX; n];
    let mut depth = 0;
    for pass in 0..4 {
        let mut sets: Vec<Vec<Cut>> = Vec::with_capacity(n);
        for i in 0..n {
            let unit = |b: &Cut| Cut { n: 1, leaf: [i as u32, 0, 0, 0], depth: b.depth, area: b.area };
            let Node::And(a, b) = g.nodes[i] else {
                let z = Cut { n: 0, leaf: [0; K], depth: 0, area: 0.0 };
                sets.push(vec![if i == 0 { z } else { unit(&z) }]);
                continue;
            };
            let mut set: Vec<Cut> = Vec::with_capacity(CUTS + 2);
            for x in &sets[(a >> 1) as usize] {
                for y in &sets[(b >> 1) as usize] {
                    let Some(mut c) = Cut::merge(x, y) else { continue };
                    if set.iter().any(|o| o.within(&c)) {
                        continue;
                    }
                    set.retain(|o| !c.within(o));
                    for k in 0..c.n as usize {
                        let l = c.leaf[k] as usize;
                        c.depth = c.depth.max(best[l].depth);
                        c.area += best[l].area / refs[l].max(1.0);
                    }
                    c.depth += 1;
                    c.area += 1.0;
                    set.push(c);
                }
            }
            if pass > 0 {
                set.push(refreshed(&best[i], &best, &refs));
            }
            let late = |c: &Cut| c.depth > required[i];
            set.sort_by(|x, y| {
                let key = |c: &Cut| (c.depth, c.n);
                if pass == 0 {
                    key(x).cmp(&key(y)).then(x.area.total_cmp(&y.area))
                } else {
                    late(x).cmp(&late(y)).then(x.area.total_cmp(&y.area)).then(key(x).cmp(&key(y)))
                }
            });
            set.dedup();
            set.truncate(CUTS);
            best[i] = set[0];
            let u = unit(&best[i]);
            set.push(u);
            sets.push(set);
        }
        // Select the cover, then derive required times and real fanout counts
        if pass == 0 {
            depth = roots.iter().map(|l| best[(l >> 1) as usize].depth).max().unwrap_or(0);
        }
        let mut used = vec![0u32; n];
        required = vec![u32::MAX; n];
        for l in &roots {
            used[(l >> 1) as usize] += 1;
            required[(l >> 1) as usize] = depth;
        }
        for i in (0..n).rev() {
            if used[i] > 0 && matches!(g.nodes[i], Node::And(..)) {
                for &l in best[i].leaves() {
                    used[l as usize] += 1;
                    required[l as usize] = required[l as usize].min(required[i].saturating_sub(1));
                }
            }
        }
        for i in 0..n {
            refs[i] = if pass == 0 { (refs[i] + 2.0 * used[i] as f32) / 3.0 } else { used[i] as f32 };
        }
        if pass >= 1 {
            exact_area(g, &mut best, &sets, &mut used, &mut required, &roots, depth);
            for i in 0..n {
                refs[i] = used[i] as f32;
            }
        }
    }
    build(d, &best, depth)
}

fn refreshed(c: &Cut, best: &[Cut], refs: &[f32]) -> Cut {
    let mut c = Cut { depth: 0, area: 1.0, ..*c };
    for i in 0..c.n as usize {
        let l = c.leaf[i] as usize;
        c.depth = c.depth.max(best[l].depth);
        c.area += best[l].area / refs[l].max(1.0);
    }
    c.depth += 1;
    c
}

fn exact_area(
    g: &Aig,
    best: &mut [Cut],
    sets: &[Vec<Cut>],
    used: &mut [u32],
    required: &mut [u32],
    roots: &[Lit],
    depth: u32,
) {
    fn take(g: &Aig, best: &[Cut], used: &mut [u32], c: &Cut) -> u32 {
        let mut a = 1;
        for &l in c.leaves() {
            let l = l as usize;
            used[l] += 1;
            if used[l] == 1 && matches!(g.nodes[l], Node::And(..)) {
                a += take(g, best, used, &{ best[l] });
            }
        }
        a
    }
    fn drop(g: &Aig, best: &[Cut], used: &mut [u32], c: &Cut) {
        for &l in c.leaves() {
            let l = l as usize;
            used[l] -= 1;
            if used[l] == 0 && matches!(g.nodes[l], Node::And(..)) {
                drop(g, best, used, &{ best[l] });
            }
        }
    }
    for i in 0..g.nodes.len() {
        if !matches!(g.nodes[i], Node::And(..)) {
            continue;
        }
        let at = |c: &Cut, best: &[Cut]| 1 + c.leaves().iter().map(|&l| best[l as usize].depth).max().unwrap_or(0);
        if used[i] == 0 {
            best[i].depth = at(&best[i], best);
            continue;
        }
        let old = best[i];
        drop(g, best, used, &old);
        let mut pick = (u32::MAX, u32::MAX, old);
        for c in sets[i].iter().chain([&old]) {
            if c.n == 1 && c.leaf[0] == i as u32 {
                continue;
            }
            let d = at(c, best);
            if d > required[i] {
                continue;
            }
            let a = take(g, best, used, c);
            drop(g, best, used, c);
            if (a, d) < (pick.0, pick.1) {
                pick = (a, d, *c);
            }
        }
        let mut c = pick.2;
        c.depth = at(&c, best);
        take(g, best, used, &c);
        best[i] = c;
    }
    // Leaves gained by a cut need fresh required times
    required.fill(u32::MAX);
    for l in roots {
        required[(l >> 1) as usize] = depth;
    }
    for i in (0..g.nodes.len()).rev() {
        if used[i] > 0 && matches!(g.nodes[i], Node::And(..)) {
            for &l in best[i].leaves() {
                required[l as usize] = required[l as usize].min(required[i].saturating_sub(1));
            }
        }
    }
}

/// Truth table of `root` in terms of the cut's leaves.
fn truth(g: &Aig, root: u32, leaves: &[u32]) -> u16 {
    const VAR: [u16; 4] = [0xaaaa, 0xcccc, 0xf0f0, 0xff00];
    fn go(g: &Aig, n: u32, m: &mut HashMap<u32, u16>) -> u16 {
        if let Some(&t) = m.get(&n) {
            return t;
        }
        let t = match g.nodes[n as usize] {
            Node::And(a, b) => {
                let f = |l: Lit, m: &mut _| go(g, l >> 1, m) ^ if l & 1 == 1 { 0xffff } else { 0 };
                f(a, m) & f(b, m)
            }
            _ => 0,
        };
        m.insert(n, t);
        t
    }
    let mut m = leaves.iter().enumerate().map(|(i, &l)| (l, VAR[i])).collect();
    go(g, root, &mut m)
}

struct Builder<'a> {
    g: &'a Aig,
    best: &'a [Cut],
    nl: Netlist,
    net: HashMap<Lit, Src>,
}

impl Builder<'_> {
    fn cell(&mut self, name: String, kind: Kind, ins: Vec<Src>) -> u32 {
        let outs = match kind {
            Kind::Ram { .. } => 16,
            Kind::Out => 0,
            _ => 1,
        };
        let out = self.nl.driver.len() as u32;
        let id = self.nl.cells.len() as u32;
        (0..outs).for_each(|i| self.nl.driver.push((id, i)));
        self.nl.cells.push(Cell { name, kind, ins, out });
        out
    }
    fn src(&mut self, l: Lit) -> Src {
        match l {
            F => return Src::Zero,
            T => return Src::One,
            _ => {}
        }
        if let Some(&s) = self.net.get(&l) {
            return s;
        }
        let (tt, ins) = self.func(l);
        let s = match (tt, &ins[..]) {
            (0, _) => Src::Zero,
            (0xffff, _) => Src::One,
            (0xaaaa, [s]) => *s,
            _ => Src::Net(self.cell(format!("lut{l}"), Kind::Logic { tt, ff: false, init: false }, ins)),
        };
        self.net.insert(l, s);
        s
    }
    /// LUT function and inputs computing `l`, without constant or unused inputs.
    fn func(&mut self, l: Lit) -> (u16, Vec<Src>) {
        let n = l >> 1;
        let flip = if l & 1 == 1 { 0xffff } else { 0 };
        if n == 0 {
            return (flip, vec![]);
        }
        if !matches!(self.g.nodes[n as usize], Node::And(..)) {
            return (0xaaaa ^ flip, vec![self.src(n << 1)]);
        }
        let cut = self.best[n as usize];
        let mut tt = truth(self.g, n, cut.leaves()) ^ flip;
        let mut ins = vec![];
        for (i, &x) in cut.leaves().iter().enumerate() {
            let used = cofactor(tt, i, false) != cofactor(tt, i, true);
            match if used { self.src(x << 1) } else { Src::Zero } {
                Src::Net(n) => ins.push((i, Src::Net(n))),
                s => tt = cofactor(tt, i, s == Src::One),
            }
        }
        ins.retain(|&(i, _)| cofactor(tt, i, false) != cofactor(tt, i, true));
        // Move the surviving inputs down to pins 0, 1, ...
        let mut t = 0;
        for idx in 0..16usize {
            let old = ins.iter().enumerate().fold(0, |a, (new, (i, _))| a | (idx >> new & 1) << i);
            t |= (tt >> old & 1) << idx;
        }
        (t, ins.into_iter().map(|x| x.1).collect())
    }
}

/// `tt` with input `i` fixed.
fn cofactor(tt: u16, i: usize, one: bool) -> u16 {
    let m = [0xaaaau16, 0xcccc, 0xf0f0, 0xff00][i];
    let s = 1 << i;
    if one { (tt & m) | (tt & m) >> s } else { (tt & !m) | (tt & !m) << s }
}

fn build(d: &Design, best: &[Cut], depth: u32) -> Netlist {
    let mut b = Builder { g: &d.aig, best, nl: Netlist { depth, ..Default::default() }, net: HashMap::new() };
    let bit = |p: &Port, i: usize| if p.bits.len() == 1 { p.name.clone() } else { format!("{}[{i}]", p.name) };
    let clock = d.clock.as_deref();
    for p in &d.inputs {
        // The clock uses its own global network rather than a routed pin
        if Some(p.name.as_str()) == clock {
            continue;
        }
        for (i, &l) in p.bits.iter().enumerate() {
            let n = b.cell(bit(p, i), Kind::In, vec![]);
            b.net.insert(l, Src::Net(n));
        }
    }
    // Sequential cells first so that feedback finds their output nets
    let mut ffs = vec![];
    for f in &d.ffs {
        ffs.push(b.nl.cells.len());
        let n = b.cell(f.name.clone(), Kind::Logic { tt: 0, ff: true, init: f.init }, vec![]);
        b.net.insert(f.q, Src::Net(n));
    }
    let mut rams = vec![];
    for r in &d.rams {
        rams.push(b.nl.cells.len());
        let n = b.cell(r.name.clone(), Kind::Ram { init: r.init.clone() }, vec![]);
        r.q.iter().enumerate().for_each(|(i, &q)| {
            b.net.insert(q, Src::Net(n + i as u32));
        });
    }
    for (f, &c) in d.ffs.iter().zip(&ffs) {
        let (tt, ins) = b.func(f.d);
        b.nl.cells[c].kind = Kind::Logic { tt, ff: true, init: f.init };
        b.nl.cells[c].ins = ins;
    }
    for (r, &c) in d.rams.iter().zip(&rams) {
        let pins: Vec<Lit> =
            r.raddr.iter().chain(&r.waddr).chain(&r.wdata).chain([&r.we, &r.re]).copied().collect();
        b.nl.cells[c].ins = pins.into_iter().map(|l| b.src(l)).collect();
    }
    for p in &d.outputs {
        for (i, &l) in p.bits.iter().enumerate() {
            let s = b.src(l);
            b.cell(bit(p, i), Kind::Out, vec![s]);
        }
    }
    let mut nl = b.nl;
    nl.sinks = vec![vec![]; nl.driver.len()];
    for (c, cell) in nl.cells.iter().enumerate() {
        for (p, s) in cell.ins.iter().enumerate() {
            if let Src::Net(n) = s {
                nl.sinks[*n as usize].push((c as u32, p as u8));
            }
        }
    }
    nl
}
