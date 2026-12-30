//! Logic rewriting (after ABC's `rewrite`): looks at each node through its
//! 4-input cuts and rebuilds the function more cheaply where that frees more
//! gates than it adds. Registers, memories and pins are left alone, so the
//! equivalence proof can compare the final chip with the design as it was
//! before this pass.
use crate::aig::*;
use crate::elab::Design;
use crate::map::{self, Netlist};
use crate::opt::{balance, remap, roots};
use std::collections::HashMap;

const VARS: [u16; 4] = [0xaaaa, 0xcccc, 0xf0f0, 0xff00];
const CUTS: usize = 8;

#[derive(Clone, Copy, PartialEq)]
struct Cut {
    n: u8,
    leaf: [u32; 4],
    tt: u16,
}

impl Cut {
    fn leaves(&self) -> &[u32] {
        &self.leaf[..self.n as usize]
    }
}

/// Re-expresses a truth table over a larger, sorted set of leaves.
fn widen(c: &Cut, to: &[u32]) -> u16 {
    if c.leaves() == to {
        return c.tt;
    }
    let mut at = [0usize; 4];
    for (i, l) in c.leaves().iter().enumerate() {
        at[i] = to.iter().position(|x| x == l).unwrap();
    }
    (0..16).fold(0, |a, idx| {
        let old = (0..c.n as usize).fold(0, |o, i| o | (idx >> at[i] & 1) << i);
        a | (c.tt >> old & 1) << idx
    })
}

fn merge(a: &Cut, b: &Cut) -> Option<Cut> {
    let mut v = [0u32; 8];
    let mut n = 0;
    for &l in a.leaves().iter().chain(b.leaves()) {
        if !v[..n].contains(&l) {
            v[n] = l;
            n += 1;
        }
    }
    if n > 4 {
        return None;
    }
    v[..n].sort_unstable();
    Some(Cut { n: n as u8, leaf: [v[0], v[1], v[2], v[3]], tt: 0 })
}

/// A way to build a function from simpler ones.
#[derive(Clone, Copy)]
enum Plan {
    Const(bool),
    Var(usize, bool),
    /// Two smaller functions joined by a gate; flags invert the operands and
    /// the result
    And(u16, u16, bool),
    Xor(u16, u16),
    Mux(usize, u16, u16),
}

/// Cheapest known plans, found on demand and shared across the whole run.
#[derive(Default)]
struct Library(HashMap<u16, (u32, Plan)>);

fn split(tt: u16, v: usize) -> (u16, u16) {
    let (m, s) = (VARS[v], 1 << v);
    ((tt & !m) | (tt & !m) << s, (tt & m) | (tt & m) >> s)
}

impl Library {
    /// Gate count (as a tree) and plan for `tt`.
    fn best(&mut self, tt: u16) -> (u32, Plan) {
        if tt == 0 || tt == 0xffff {
            return (0, Plan::Const(tt != 0));
        }
        if let Some(v) = VARS.iter().position(|&m| m == tt || m == !tt) {
            return (0, Plan::Var(v, VARS[v] != tt));
        }
        if let Some(&p) = self.0.get(&tt) {
            return p;
        }
        let mut best = (u32::MAX, Plan::Const(false));
        let mut offer = |c: u32, p: Plan| {
            if c < best.0 {
                best = (c, p);
            }
        };
        for v in 0..4 {
            let (a, b) = split(tt, v);
            if a == b {
                continue;
            }
            let x = VARS[v];
            match (a, b) {
                (0, _) => offer(1 + self.best(b).0, Plan::And(x, b, false)),
                (_, 0) => offer(1 + self.best(a).0, Plan::And(!x, a, false)),
                (0xffff, _) => offer(1 + self.best(b).0, Plan::And(x, !b, true)),
                (_, 0xffff) => offer(1 + self.best(a).0, Plan::And(!x, !a, true)),
                _ if a == !b => offer(3 + self.best(a).0, Plan::Xor(x, a)),
                _ => offer(3 + self.best(a).0 + self.best(b).0, Plan::Mux(v, a, b)),
            }
        }
        // Two pairs of inputs joined by one gate: f = g(p, q) op h(r, s)
        for (p, q, r, s) in [(0, 1, 2, 3), (0, 2, 1, 3), (0, 3, 1, 2)] {
            let any = |f: u16, v: usize| { let (a, b) = split(f, v); a | b };
            let fix = |f: u16, v: usize| split(f, v).0;
            for (f, inv) in [(tt, false), (!tt, true)] {
                let (g, h) = (any(any(f, r), s), any(any(f, p), q));
                if g & h == f && g != 0xffff && h != 0xffff {
                    offer(1 + self.best(g).0 + self.best(h).0, Plan::And(g, h, inv));
                }
            }
            let g = fix(fix(tt, r), s);
            let h = fix(fix(tt, p), q) ^ if tt & 1 == 1 { 0xffff } else { 0 };
            if g ^ h == tt && h != 0 && g != 0 && g != 0xffff {
                offer(3 + self.best(g).0 + self.best(h).0, Plan::Xor(g, h));
            }
        }
        self.0.insert(tt, best);
        best
    }

    fn build(&mut self, g: &mut Aig, tt: u16, ins: &[Lit; 4]) -> Lit {
        match self.best(tt).1 {
            Plan::Const(b) => b as Lit,
            Plan::Var(v, inv) => ins[v] ^ inv as Lit,
            Plan::And(a, b, inv) => {
                let (x, y) = (self.build(g, a, ins), self.build(g, b, ins));
                g.and(x, y) ^ inv as Lit
            }
            Plan::Xor(a, b) => {
                let (x, y) = (self.build(g, a, ins), self.build(g, b, ins));
                g.xor(x, y)
            }
            Plan::Mux(v, a, b) => {
                let (x, y) = (self.build(g, a, ins), self.build(g, b, ins));
                g.mux(ins[v], y, x)
            }
        }
    }
}

/// Copies only the logic that something uses. Unlike `opt::rebuild` it never
/// merges or removes registers.
fn compact(d: &Design) -> Design {
    let old = &d.aig;
    let mut live = vec![false; old.nodes.len()];
    roots(d).iter().for_each(|l| live[(l >> 1) as usize] = true);
    for i in (0..live.len()).rev().filter(|&i| i > 0) {
        if live[i] {
            let (k, n) = old.kids(i as u32);
            k[..n].iter().for_each(|l| live[(l >> 1) as usize] = true);
        }
    }
    let mut g = Aig::new();
    let mut m = vec![F; live.len()];
    for (i, n) in old.nodes.iter().enumerate() {
        let f = |l: &Lit| m[(l >> 1) as usize] ^ (l & 1);
        m[i] = match n {
            Node::Ci => g.push(Node::Ci),
            Node::And(a, b) if live[i] => { let (a, b) = (f(a), f(b)); g.and(a, b) }
            Node::Sum(a, b, c) if live[i] => { let (a, b, c) = (f(a), f(b), f(c)); g.sum(a, b, c) }
            Node::Carry(a, b, c) if live[i] => { let (a, b, c) = (f(a), f(b), f(c)); g.carry(a, b, c) }
            _ => F,
        };
    }
    remap(d, g, &m)
}

/// How the pass currently sees the old graph: fanout counts, and the new
/// inputs of nodes that have been replaced.
struct Cover<'a> {
    g: &'a Aig,
    refs: Vec<u32>,
    now: Vec<Option<Cut>>,
}

impl Cover<'_> {
    fn feeds(&self, n: u32) -> ([u32; 4], usize) {
        match (&self.now[n as usize], self.g.nodes[n as usize]) {
            (Some(c), _) => (c.leaf, c.n as usize),
            (_, Node::And(a, b)) => ([a >> 1, b >> 1, 0, 0], 2),
            _ => ([0; 4], 0),
        }
    }
    /// Releases the inputs of `n` and returns how many gates that frees.
    fn release(&mut self, n: u32, stop: &[u32]) -> u32 {
        let (v, k) = self.feeds(n);
        let mut freed = (k > 0) as u32;
        for &l in &v[..k] {
            self.refs[l as usize] -= 1;
            if self.refs[l as usize] == 0 && !stop.contains(&l) {
                freed += self.release(l, stop);
            }
        }
        freed
    }
    fn restore(&mut self, n: u32, stop: &[u32]) {
        let (v, k) = self.feeds(n);
        for &l in &v[..k] {
            if self.refs[l as usize] == 0 && !stop.contains(&l) {
                self.restore(l, stop);
            }
            self.refs[l as usize] += 1;
        }
    }
    /// Recounts every reference from the roots and compares.
    fn consistent(&self, d: &Design) -> bool {
        let mut want = vec![0u32; self.refs.len()];
        roots(d).iter().for_each(|l| want[(l >> 1) as usize] += 1);
        for i in (1..want.len()).rev() {
            let gate = matches!(self.g.nodes[i], Node::And(..));
            if gate && want[i] > 0 {
                let (v, k) = self.feeds(i as u32);
                v[..k].iter().for_each(|&l| want[l as usize] += 1);
            } else if !gate {
                let (v, k) = self.g.kids(i as u32);
                v[..k].iter().for_each(|l| want[(l >> 1) as usize] += 1);
            }
        }
        // Constants and unused logic that was never live don't matter
        (1..want.len()).all(|i| want[i] == self.refs[i] || !matches!(self.g.nodes[i], Node::And(..)))
    }
}

/// One pass over the graph. With `flat`, also takes changes that free as many
/// gates as they add, which can open up savings for the next pass.
fn pass(d: &Design, lib: &mut Library, flat: bool) -> Design {
    let old = &d.aig;
    let n = old.nodes.len();
    let mut refs = vec![0u32; n];
    for i in 0..n as u32 {
        let (k, c) = old.kids(i);
        k[..c].iter().for_each(|l| refs[(l >> 1) as usize] += 1);
    }
    roots(d).iter().for_each(|l| refs[(l >> 1) as usize] += 1);
    let mut cover = Cover { g: old, refs, now: vec![None; n] };
    let mut g = Aig::new();
    let mut level = vec![0u32];
    let mut m = vec![F; n];
    let mut cuts: Vec<Vec<Cut>> = Vec::with_capacity(n);
    for i in 0..n {
        let unit = Cut { n: 1, leaf: [i as u32, 0, 0, 0], tt: 0xaaaa };
        let f = |l: Lit| m[(l >> 1) as usize] ^ (l & 1);
        let Node::And(a, b) = old.nodes[i] else {
            m[i] = match old.nodes[i] {
                Node::Ci => g.push(Node::Ci),
                Node::Sum(a, b, c) => { let (a, b, c) = (f(a), f(b), f(c)); g.sum(a, b, c) }
                Node::Carry(a, b, c) => { let (a, b, c) = (f(a), f(b), f(c)); g.carry(a, b, c) }
                _ => F,
            };
            crate::opt::grow(&g, &mut level);
            cuts.push(vec![unit]);
            continue;
        };
        let mut set: Vec<Cut> = vec![];
        for x in &cuts[(a >> 1) as usize] {
            for y in &cuts[(b >> 1) as usize] {
                let Some(mut c) = merge(x, y) else { continue };
                if set.iter().any(|o| o.leaves() == c.leaves()) {
                    continue;
                }
                let pol = |l: Lit| if l & 1 == 1 { 0xffff } else { 0 };
                c.tt = (widen(x, c.leaves()) ^ pol(a)) & (widen(y, c.leaves()) ^ pol(b));
                set.push(c);
            }
        }
        set.sort_by_key(|c| c.n);
        set.truncate(CUTS);

        let base = g.nodes.len();
        let plain = g.and(f(a), f(b));
        crate::opt::grow(&g, &mut level);
        let deepest = level[(plain >> 1) as usize];
        let own = g.nodes.len() - base;
        let mut pick: Option<(i32, u32, Cut)> = None;
        if cover.refs[i] > 0 {
            for c in set.iter().filter(|c| c.n >= 2) {
                // An earlier replacement may have freed a leaf. Its own inputs
                // are no longer counted, so it can't be used again.
                if c.leaves().iter().any(|&x| cover.refs[x as usize] == 0) {
                    continue;
                }
                let freed = cover.release(i as u32, c.leaves()) as i32;
                cover.restore(i as u32, c.leaves());
                let ins: [Lit; 4] = std::array::from_fn(|k| if k < c.n as usize { m[c.leaf[k] as usize] } else { F });
                let mark = g.nodes.len();
                let l = lib.build(&mut g, c.tt, &ins);
                crate::opt::grow(&g, &mut level);
                let (added, deep) = ((g.nodes.len() - mark) as i32, level[(l >> 1) as usize]);
                g.rollback(mark);
                level.truncate(mark);
                // `plain` itself is freed too if the replacement wins
                let gain = freed - added;
                let better = pick.is_none_or(|p| (gain, std::cmp::Reverse(deep)) > (p.0, std::cmp::Reverse(p.1)));
                if l != plain && deep <= deepest && gain >= (!flat) as i32 && better {
                    pick = Some((gain, deep, *c));
                }
            }
        }
        m[i] = match pick {
            None => plain,
            Some((_, _, c)) => {
                if own > 0 {
                    g.rollback(base);
                    level.truncate(base);
                }
                let ins: [Lit; 4] = std::array::from_fn(|k| if k < c.n as usize { m[c.leaf[k] as usize] } else { F });
                let l = lib.build(&mut g, c.tt, &ins);
                crate::opt::grow(&g, &mut level);
                cover.release(i as u32, c.leaves());
                cover.now[i] = Some(c);
                c.leaves().iter().for_each(|&x| cover.refs[x as usize] += 1);
                l
            }
        };
        set.push(unit);
        cuts.push(set);
    }
    debug_assert!(cover.consistent(d));
    compact(&remap(d, g, &m))
}

/// Maps the design several ways and keeps the best netlist, judged by the
/// product of size and depth.
pub fn optimise(d: &Design) -> (Design, Netlist) {
    let score = |n: &Netlist| n.cells.len() as u64 * (n.depth as u64 + 2);
    let mut lib = Library::default();
    let mut best = (d.clone(), map::map(d));
    let mut cur = d.clone();
    for round in 0..6 {
        cur = pass(&cur, &mut lib, round % 2 == 1);
        for alt in [cur.clone(), compact(&balance(&cur))] {
            let nl = map::map(&alt);
            if score(&nl) < score(&best.1) {
                best = (alt, nl);
            }
        }
        if round % 2 == 1 {
            cur = compact(&balance(&cur));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every plan in the library must build exactly the function asked for.
    #[test]
    fn library_builds_every_function() {
        let mut lib = Library::default();
        for tt in 0..=0xffffu16 {
            let mut g = Aig::new();
            let ins: [Lit; 4] = std::array::from_fn(|_| g.push(Node::Ci));
            let l = lib.build(&mut g, tt, &ins);
            let mut v = vec![0u16; g.nodes.len()];
            for i in 0..v.len() {
                let f = |l: Lit| v[(l >> 1) as usize] ^ if l & 1 == 1 { 0xffff } else { 0 };
                v[i] = match g.nodes[i] {
                    Node::Ci => VARS[i - 1],
                    Node::And(a, b) => f(a) & f(b),
                    _ => 0,
                };
            }
            assert_eq!(v[(l >> 1) as usize] ^ if l & 1 == 1 { 0xffff } else { 0 }, tt);
        }
    }
}
