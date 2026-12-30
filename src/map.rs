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
    /// LUT with optional flip-flop on its output. With `carry` set, the LUT
    /// computes "propagate" p, the cell's result is `p ^ cin`, and its carry
    /// out is `p ? cin : ins[0]`.
    Logic { tt: u16, ff: bool, init: bool, carry: Option<Carry> },
    /// Pins: raddr 0..8, waddr 8..16, wdata 16..32, we 32, re 33
    Ram { init: Vec<u16> },
    In,
    Out,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cin {
    Chain,
    Zero,
    One,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Carry {
    pub cin: Cin,
    /// Inverts `ins[0]` on its way into the carry
    pub invert: bool,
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
    /// Cells that must sit in consecutive sites, in carry order
    pub chains: Vec<Vec<u32>>,
    pub depth: u32,
}

/// Required depth of each node, given the current cover.
fn needs(g: &Aig, best: &[Cut], used: &[u32], roots: &[Lit], depth: u32) -> Vec<u32> {
    let mut req = vec![u32::MAX; g.nodes.len()];
    roots.iter().for_each(|l| req[(l >> 1) as usize] = depth);
    for i in (0..g.nodes.len()).rev() {
        let r = req[i].min(depth);
        match g.nodes[i] {
            Node::And(..) if used[i] > 0 => {
                for &l in best[i].leaves() {
                    req[l as usize] = req[l as usize].min(r.saturating_sub(1));
                }
            }
            Node::Sum(a, b, c) | Node::Carry(a, b, c) => {
                let r = r.saturating_sub(matches!(g.nodes[i], Node::Sum(..)) as u32);
                for l in [a, b, c] {
                    req[(l >> 1) as usize] = req[(l >> 1) as usize].min(r);
                }
            }
            _ => {}
        }
    }
    req
}

/// Depth of a carry-chain node.
fn hard_depth(g: &Aig, best: &[Cut], i: usize) -> u32 {
    let (k, n) = g.kids(i as u32);
    let d = k[..n].iter().map(|l| best[(l >> 1) as usize].depth).max().unwrap_or(0);
    d + matches!(g.nodes[i], Node::Sum(..)) as u32
}

pub fn map(d: &Design) -> Netlist {
    let g = &d.aig;
    let n = g.nodes.len();
    let roots = roots(d);
    let mut refs = vec![0f32; n];
    // Operands of chain cells are always needed, whatever the cover
    let mut fixed = roots.clone();
    for i in 0..n as u32 {
        let (k, count) = g.kids(i);
        if count == 3 {
            fixed.extend(k);
        }
        if count == 2 {
            k[..2].iter().for_each(|l| refs[(l >> 1) as usize] += 1.0);
        }
    }
    fixed.iter().for_each(|l| refs[(l >> 1) as usize] += 1.0);

    let mut best = vec![Cut { n: 0, leaf: [0; K], depth: 0, area: 0.0 }; n];
    let mut required = vec![u32::MAX; n];
    let mut depth = 0;
    for pass in 0..4 {
        let mut sets: Vec<Vec<Cut>> = Vec::with_capacity(n);
        for i in 0..n {
            let unit = |b: &Cut| Cut { n: 1, leaf: [i as u32, 0, 0, 0], depth: b.depth, area: b.area };
            let Node::And(a, b) = g.nodes[i] else {
                let mut z = Cut { n: 0, leaf: [0; K], depth: 0, area: 0.0 };
                if g.kids(i as u32).1 == 3 {
                    z.depth = hard_depth(g, &best, i);
                    best[i] = z;
                }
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
        fixed.iter().for_each(|l| used[(l >> 1) as usize] += 1);
        for i in (0..n).rev() {
            if used[i] > 0 && matches!(g.nodes[i], Node::And(..)) {
                for &l in best[i].leaves() {
                    used[l as usize] += 1;
                }
            }
        }
        required = needs(g, &best, &used, &roots, depth);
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
            if g.kids(i as u32).1 == 3 {
                best[i].depth = hard_depth(g, best, i);
            }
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
    required.copy_from_slice(&needs(g, best, used, roots, depth));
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
            _ => Src::Net(self.cell(format!("lut{l}"), Kind::Logic { tt, ff: false, init: false, carry: None }, ins)),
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
        let tt = truth(self.g, n, cut.leaves()) ^ flip;
        self.wire_up(tt, cut.leaves(), 0)
    }
    /// Turns a function of graph nodes into LUT contents and nets, dropping
    /// constant, repeated and unused inputs. The first `keep` inputs stay.
    fn wire_up(&mut self, mut tt: u16, leaves: &[u32], keep: usize) -> (u16, Vec<Src>) {
        let mut ins: Vec<(usize, Src)> = vec![];
        for (i, &x) in leaves.iter().enumerate() {
            let used = cofactor(tt, i, false) != cofactor(tt, i, true);
            let s = if used || i < keep { self.src(x << 1) } else { Src::Zero };
            if i >= keep {
                if let Some(&(j, _)) = ins.iter().find(|p| p.1 == s) {
                    tt = same(tt, i, j);
                    continue;
                }
            }
            match s {
                Src::Net(_) => ins.push((i, s)),
                _ => {
                    tt = cofactor(tt, i, s == Src::One);
                    if i < keep {
                        ins.push((i, s));
                    }
                }
            }
        }
        ins.retain(|&(i, _)| i < keep || cofactor(tt, i, false) != cofactor(tt, i, true));
        // Move the surviving inputs down to pins 0, 1, ...
        let mut t = 0;
        for idx in 0..16usize {
            let old = ins.iter().enumerate().fold(0, |a, (new, (i, _))| a | (idx >> new & 1) << i);
            t |= (tt >> old & 1) << idx;
        }
        (t, ins.into_iter().map(|x| x.1).collect())
    }

    /// Propagate LUT for adding `a` and `b`: contents, inputs, and whether the
    /// first input is inverted. One operand must be an input as it stands;
    /// the other may be a function that shares the LUT.
    fn propagate(&mut self, a: Lit, b: Lit) -> (u16, Vec<Src>, bool) {
        let pol = |l: Lit| if l & 1 == 1 { 0xffffu16 } else { 0 };
        if a <= 1 {
            // Smaller literals sort first, so only `a` can be the constant
            if b <= 1 {
                return (pol(a ^ b), vec![if a == T { Src::One } else { Src::Zero }], false);
            }
            let (tt, ins) = self.wire_up(0xaaaa ^ pol(a ^ b), &[b >> 1], 1);
            return (tt, ins, b & 1 == 1);
        }
        let mut pick = (a, vec![a >> 1, b >> 1]);
        for (g, f) in [(a, b), (b, a)] {
            if !matches!(self.g.nodes[(f >> 1) as usize], Node::And(..)) {
                continue;
            }
            let mut leaves = vec![g >> 1];
            let cut = self.best[(f >> 1) as usize];
            leaves.extend(cut.leaves().iter().filter(|&&l| l != g >> 1));
            if leaves.len() <= K {
                pick = (g, leaves);
                break;
            }
        }
        let (g, leaves) = pick;
        let other = if g == a { b } else { a };
        let tt = if other >> 1 == g >> 1 {
            pol(other ^ g)
        } else {
            0xaaaa ^ pol(g) ^ truth(self.g, other >> 1, &leaves) ^ pol(other)
        };
        let (tt, ins) = self.wire_up(tt, &leaves, 1);
        (tt, ins, g & 1 == 1)
    }
}

/// `tt` when input `i` always equals input `j`.
fn same(tt: u16, i: usize, j: usize) -> u16 {
    (0..16).fold(0, |a, idx| {
        let old = idx & !(1 << i) | (idx >> j & 1) << i;
        a | (tt >> old & 1) << idx
    })
}

/// `tt` with input `i` fixed.
fn cofactor(tt: u16, i: usize, one: bool) -> u16 {
    let m = [0xaaaau16, 0xcccc, 0xf0f0, 0xff00][i];
    let s = 1 << i;
    if one { (tt & m) | (tt & m) >> s } else { (tt & !m) | (tt & !m) << s }
}

#[derive(Clone, Copy)]
struct Position {
    at: (Lit, Lit, Lit),
    sum: Option<Lit>,
}

/// Groups chain nodes into runs. A carry read by two different successors is
/// computed twice, since a cell's carry only reaches its neighbour.
fn plan_chains(g: &Aig) -> Vec<Vec<Position>> {
    let mut index: HashMap<(Lit, Lit, Lit), usize> = HashMap::new();
    let mut all: Vec<(Position, Option<usize>, bool)> = vec![];
    let mut maker: HashMap<Lit, usize> = HashMap::new();
    for (i, n) in g.nodes.iter().enumerate() {
        let (at, sum) = match *n {
            Node::Sum(a, b, c) => ((a, b, c), true),
            Node::Carry(a, b, c) => ((a, b, c), false),
            _ => continue,
        };
        let k = *index.entry(at).or_insert_with(|| {
            let before = maker.get(&at.2).copied();
            assert!(at.2 <= 1 || before.is_some(), "carry input comes from a chain");
            if let Some(p) = before {
                all[p].2 = true;
            }
            all.push((Position { at, sum: None }, before, false));
            all.len() - 1
        });
        if sum {
            all[k].0.sum = Some((i as Lit) << 1);
        } else {
            maker.insert((i as Lit) << 1, k);
        }
    }
    let mut out = vec![];
    for last in (0..all.len()).filter(|&i| !all[i].2).collect::<Vec<_>>() {
        let (mut run, mut at) = (vec![], Some(last));
        while let Some(i) = at {
            // The first run to visit a position provides its sum
            run.push(Position { sum: all[i].0.sum.take(), ..all[i].0 });
            at = all[i].1;
        }
        run.reverse();
        out.push(run);
    }
    out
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
        let n = b.cell(f.name.clone(), Kind::Logic { tt: 0, ff: true, init: f.init, carry: None }, vec![]);
        b.net.insert(f.q, Src::Net(n));
    }
    let chains = plan_chains(&d.aig);
    let mut reads = vec![0u32; d.aig.nodes.len()];
    for i in 0..reads.len() as u32 {
        let (k, n) = d.aig.kids(i);
        k[..n].iter().for_each(|l| reads[(l >> 1) as usize] += 1);
    }
    roots(d).iter().for_each(|l| reads[(l >> 1) as usize] += 1);
    let owner: HashMap<Lit, usize> = d.ffs.iter().enumerate().map(|(i, f)| (f.d, ffs[i])).collect();
    let mut in_chain = vec![];
    let mut chain_ffs = std::collections::HashSet::new();
    for chain in &chains {
        let mut cells = vec![];
        for (k, p) in chain.iter().enumerate() {
            let cin = match p.at.2 {
                F => Cin::Zero,
                T => Cin::One,
                _ => Cin::Chain,
            };
            debug_assert_eq!(cin == Cin::Chain, k > 0);
            let c = match (p.sum, p.sum.and_then(|s| owner.get(&s))) {
                // The register of a sum bit used nowhere else joins its cell
                (Some(s), Some(&c)) if reads[(s >> 1) as usize] == 1 => {
                    chain_ffs.insert(c);
                    c
                }
                (sum, _) => {
                    let c = b.nl.cells.len();
                    let kind = Kind::Logic { tt: 0, ff: false, init: false, carry: None };
                    let n = b.cell(format!("carry{c}"), kind, vec![]);
                    if let Some(s) = sum {
                        b.net.insert(s, Src::Net(n));
                    }
                    c
                }
            };
            cells.push(c as u32);
            in_chain.push((c, *p, cin));
        }
        b.nl.chains.push(cells);
    }
    let mut rams = vec![];
    for r in &d.rams {
        rams.push(b.nl.cells.len());
        let n = b.cell(r.name.clone(), Kind::Ram { init: r.init.clone() }, vec![]);
        r.q.iter().enumerate().for_each(|(i, &q)| {
            b.net.insert(q, Src::Net(n + i as u32));
        });
    }
    for (c, p, cin) in in_chain {
        let (t, ins, invert) = b.propagate(p.at.0, p.at.1);
        if let Kind::Logic { tt, carry, .. } = &mut b.nl.cells[c].kind {
            *tt = t;
            *carry = Some(Carry { cin, invert });
        }
        b.nl.cells[c].ins = ins;
    }
    for (f, &c) in d.ffs.iter().zip(&ffs).filter(|x| !chain_ffs.contains(x.1)) {
        let (tt, ins) = b.func(f.d);
        b.nl.cells[c].kind = Kind::Logic { tt, ff: true, init: f.init, carry: None };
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
