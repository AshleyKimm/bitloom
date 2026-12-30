//! Logic optimisation: wire resolution, dead-code and constant removal,
//! register sweeping and AND-tree balancing.
use crate::aig::*;
use crate::elab::*;
use crate::lexer::{err, Pos, Res};
use std::collections::HashMap;

type NameOf<'a> = &'a dyn Fn(u32) -> (String, Pos);
const NONE: u32 = u32::MAX;

pub fn clean(raw: Design, clocks: &mut [(Lit, bool, Pos)], name: NameOf) -> Res<Design> {
    let clock = resolve_clock(&raw, clocks, name)?;
    let mut d = rebuild(&raw, name)?;
    loop {
        let before = (d.ffs.len(), d.rams.len(), d.aig.nodes.len());
        d = rebuild(&d, name)?;
        if (d.ffs.len(), d.rams.len(), d.aig.nodes.len()) == before {
            break;
        }
    }
    let mut d = balance(&soften(&d));
    d = rebuild(&d, name)?;
    d.clock = clock;
    Ok(d)
}

fn resolve_clock(d: &Design, clocks: &[(Lit, bool, Pos)], name: NameOf) -> Res<Option<String>> {
    let mut found: Option<(Lit, bool)> = None;
    for &(l, edge, pos) in clocks {
        let mut l = l;
        for _ in 0..1000 {
            match d.aig.nodes[(l >> 1) as usize] {
                Node::Buf(Some(n)) => l = n ^ (l & 1),
                _ => break,
            }
        }
        if !d.inputs.iter().any(|p| p.bits == [l & !1]) {
            let n = name(l >> 1).0;
            return err(pos, format!("clocks must come straight from a top-level input; gate the logic with an enable instead {n}"));
        }
        let edge = edge ^ (l & 1 == 1);
        match found {
            None => found = Some((l & !1, edge)),
            Some(f) if f == (l & !1, edge) => {}
            Some(_) => return err(pos, "all processes must use the same clock and the same edge"),
        }
    }
    Ok(found.map(|(l, _)| d.inputs.iter().find(|p| p.bits == [l]).unwrap().name.clone()))
}

struct Copy<'a> {
    old: &'a Aig,
    new: Aig,
    map: Vec<u32>,
    state: Vec<u8>,
    /// CIs reached so far, in discovery order
    found: Vec<u32>,
}

impl Copy<'_> {
    fn lit(&mut self, root: Lit, name: NameOf) -> Res<Lit> {
        let mut stack = vec![root >> 1];
        while let Some(&n) = stack.last() {
            let i = n as usize;
            if self.map[i] != NONE {
                stack.pop();
                continue;
            }
            let kids: [Option<Lit>; 3] = match self.old.nodes[i] {
                Node::Const => {
                    self.map[i] = F;
                    continue;
                }
                Node::Ci => {
                    self.map[i] = self.new.push(Node::Ci);
                    self.found.push(n);
                    continue;
                }
                Node::Buf(None) => {
                    self.map[i] = F;
                    continue;
                }
                Node::Buf(Some(a)) => [Some(a), None, None],
                Node::And(a, b) => [Some(a), Some(b), None],
                Node::Sum(a, b, c) | Node::Carry(a, b, c) => [Some(a), Some(b), Some(c)],
            };
            let pending: Vec<u32> =
                kids.iter().flatten().map(|l| l >> 1).filter(|&k| self.map[k as usize] == NONE).collect();
            if pending.is_empty() {
                let m = |l: Lit| self.map[(l >> 1) as usize] ^ (l & 1);
                self.map[i] = match self.old.nodes[i] {
                    Node::Buf(Some(a)) => m(a),
                    Node::And(a, b) => {
                        let (a, b) = (m(a), m(b));
                        self.new.and(a, b)
                    }
                    Node::Sum(a, b, c) => {
                        let (a, b, c) = (m(a), m(b), m(c));
                        self.new.sum(a, b, c)
                    }
                    Node::Carry(a, b, c) => {
                        let (a, b, c) = (m(a), m(b), m(c));
                        self.new.carry(a, b, c)
                    }
                    _ => unreachable!(),
                };
                stack.pop();
                continue;
            }
            if self.state[i] == 1 {
                // Revisited while its fanins are unresolved: a combinational cycle
                let at = stack.iter().position(|&x| x == n).unwrap();
                let (s, p) = stack[at..]
                    .iter()
                    .filter(|&&x| matches!(self.old.nodes[x as usize], Node::Buf(_)))
                    .map(|&x| name(x))
                    .find(|x| !x.0.is_empty())
                    .unwrap_or_default();
                return err(p, format!("'{s}' depends on itself without a register (a latch or combinational loop); assign it on every path"));
            }
            self.state[i] = 1;
            for k in pending {
                if self.state[k as usize] == 1 {
                    stack.push(k);
                    // Force the cycle report above on the next iteration
                    break;
                }
                stack.push(k);
            }
        }
        Ok(self.map[(root >> 1) as usize] ^ (root & 1))
    }
}

pub fn rebuild(d: &Design, name: NameOf) -> Res<Design> {
    let n = d.aig.nodes.len();
    let mut c =
        Copy { old: &d.aig, new: Aig::new(), map: vec![NONE; n], state: vec![0; n], found: vec![] };
    let mut inputs = d.inputs.clone();
    for p in &mut inputs {
        for b in &mut p.bits {
            let l = c.new.push(Node::Ci);
            c.map[(*b >> 1) as usize] = l;
            *b = l;
        }
    }
    // Registers stuck at their initial value become constants, and registers
    // with identical data and initial values are merged.
    let mut twins: HashMap<(Lit, bool), Lit> = HashMap::new();
    let mut owner: HashMap<u32, (bool, usize)> = HashMap::new();
    for (i, f) in d.ffs.iter().enumerate() {
        let q = (f.q >> 1) as usize;
        if f.d == f.init as Lit || f.d == f.q {
            c.map[q] = f.init as Lit;
        } else if let Some(&t) = twins.get(&(f.d, f.init)) {
            let l = c.lit(t, name)?;
            c.map[q] = l;
        } else {
            twins.insert((f.d, f.init), f.q);
            owner.insert(f.q >> 1, (true, i));
        }
    }
    for (i, r) in d.rams.iter().enumerate() {
        r.q.iter().for_each(|q| {
            owner.insert(q >> 1, (false, i));
        });
    }
    let mut outputs = d.outputs.clone();
    for p in &mut outputs {
        for b in &mut p.bits {
            *b = c.lit(*b, name)?;
        }
    }
    let (mut ffs, mut rams) = (vec![], vec![]);
    let mut ram_done = vec![false; d.rams.len()];
    let mut k = 0;
    while k < c.found.len() {
        let node = c.found[k];
        k += 1;
        match owner.get(&node) {
            Some(&(true, i)) => {
                let f = &d.ffs[i];
                let (q, dd) = (c.map[node as usize], c.lit(f.d, name)?);
                ffs.push((i, Ff { name: f.name.clone(), q, d: dd, init: f.init }));
            }
            Some(&(false, i)) if !ram_done[i] => {
                ram_done[i] = true;
                let r = &d.rams[i];
                let mut o = r.clone();
                for x in o.raddr.iter_mut().chain(&mut o.waddr).chain(&mut o.wdata).chain(&mut o.q) {
                    *x = c.lit(*x, name)?;
                }
                o.we = c.lit(r.we, name)?;
                o.re = c.lit(r.re, name)?;
                rams.push((i, o));
            }
            _ => {}
        }
    }
    ffs.sort_by_key(|x| x.0);
    rams.sort_by_key(|x| x.0);
    Ok(Design {
        top: d.top.clone(),
        aig: c.new,
        inputs,
        outputs,
        ffs: ffs.into_iter().map(|x| x.1).collect(),
        rams: rams.into_iter().map(|x| x.1).collect(),
        clock: d.clock.clone(),
        warnings: d.warnings.clone(),
    })
}

/// All combinational sinks of the design.
pub fn roots(d: &Design) -> Vec<Lit> {
    let mut v: Vec<Lit> = d.outputs.iter().flat_map(|p| p.bits.iter().copied()).collect();
    v.extend(d.ffs.iter().map(|f| f.d));
    for r in &d.rams {
        v.extend(r.raddr.iter().chain(&r.waddr).chain(&r.wdata).chain([&r.we, &r.re]));
    }
    v
}

pub fn remap(d: &Design, aig: Aig, m: &[Lit]) -> Design {
    let mut o = d.clone();
    let f = |l: &mut Lit| *l = m[(*l >> 1) as usize] ^ (*l & 1);
    o.aig = aig;
    o.inputs.iter_mut().chain(&mut o.outputs).flat_map(|p| &mut p.bits).for_each(f);
    for x in &mut o.ffs {
        f(&mut x.q);
        f(&mut x.d);
    }
    for r in &mut o.rams {
        r.raddr.iter_mut().chain(&mut r.waddr).chain(&mut r.wdata).chain(&mut r.q).for_each(f);
        f(&mut r.we);
        f(&mut r.re);
    }
    o
}

/// Shortest chains worth keeping, for two variable operands and for adding a
/// constant. Measured on Pong and the RISC-V core over three seeds.
const MIN_CHAIN: u32 = 8;
const MIN_CHAIN_CONST: u32 = 12;

/// Turns short carry chains back into plain logic. This has to wait until
/// optimisation has trimmed them: Verilog computes `x + 1` in 32 bits.
fn soften(d: &Design) -> Design {
    let old = &d.aig;
    let n = old.nodes.len();
    // Longest run through each chain, stored at the chain's first carry
    let (mut root, mut place, mut length) = (vec![0u32; n], vec![0u32; n], vec![0u32; n]);
    let mut varies = vec![false; n];
    let mut first: HashMap<(Lit, Lit, Lit), u32> = HashMap::new();
    for i in 0..n {
        let (Node::Sum(a, b, c) | Node::Carry(a, b, c)) = old.nodes[i] else { continue };
        let (r, p) = if c > 1 {
            (root[(c >> 1) as usize], place[(c >> 1) as usize] + 1)
        } else {
            (*first.entry((a, b, c)).or_insert(i as u32), 1)
        };
        (root[i], place[i]) = (r, p);
        length[r as usize] = length[r as usize].max(p);
        varies[r as usize] |= a > 1;
    }
    let mut g = Aig::new();
    let mut m = vec![F; n];
    for (i, node) in old.nodes.iter().enumerate() {
        let f = |l: &Lit| m[(l >> 1) as usize] ^ (l & 1);
        m[i] = match node {
            Node::Ci => g.push(Node::Ci),
            Node::And(a, b) => {
                let (a, b) = (f(a), f(b));
                g.and(a, b)
            }
            Node::Sum(a, b, c) | Node::Carry(a, b, c) => {
                let (a, b, c) = (f(a), f(b), f(c));
                let r = root[i] as usize;
                let short = length[r] < if varies[r] { MIN_CHAIN } else { MIN_CHAIN_CONST };
                match (matches!(node, Node::Sum(..)), short) {
                    (true, false) => g.sum(a, b, c),
                    (false, false) => g.carry(a, b, c),
                    (true, true) => {
                        let p = g.xor(a, b);
                        g.xor(p, c)
                    }
                    (false, true) => {
                        let (p, q) = (g.xor(a, b), g.and(a, b));
                        let t = g.and(p, c);
                        g.or(q, t)
                    }
                }
            }
            _ => F,
        };
    }
    remap(d, g, &m)
}

/// Extends `level` to nodes just added. Carries are nearly free.
pub fn grow(g: &Aig, level: &mut Vec<u32>) {
    while level.len() < g.nodes.len() {
        let n = level.len() as u32;
        let (k, count) = g.kids(n);
        let top = k[..count].iter().map(|l| level[(l >> 1) as usize]).max().unwrap_or(0);
        level.push(top + !matches!(g.nodes[n as usize], Node::Carry(..)) as u32);
    }
}

/// Rebuilds every multi-input AND as a tree that joins early signals first.
pub fn balance(d: &Design) -> Design {
    let old = &d.aig;
    let mut refs = vec![0u32; old.nodes.len()];
    let mut inv = vec![false; old.nodes.len()];
    let mut see = |l: Lit| {
        refs[(l >> 1) as usize] += 1;
        inv[(l >> 1) as usize] |= l & 1 == 1;
    };
    for n in 0..old.nodes.len() as u32 {
        let (k, count) = old.kids(n);
        k[..count].iter().for_each(|&l| see(l));
    }
    roots(d).into_iter().for_each(|l| {
        see(l);
        see(l)
    });
    let mut g = Aig::new();
    let mut level = vec![0u32];
    let mut m = vec![F; old.nodes.len()];
    for (i, n) in old.nodes.iter().enumerate() {
        match n {
            Node::Ci => {
                m[i] = g.push(Node::Ci);
                level.push(0);
            }
            Node::And(a, b) => {
                let mut leaves = vec![];
                let mut st = vec![*a, *b];
                while let Some(l) = st.pop() {
                    let k = (l >> 1) as usize;
                    match old.nodes[k] {
                        Node::And(p, q) if l & 1 == 0 && refs[k] == 1 && leaves.len() + st.len() < 64 => {
                            st.push(p);
                            st.push(q);
                        }
                        _ => leaves.push(m[k] ^ (l & 1)),
                    }
                }
                leaves.sort_unstable();
                leaves.dedup();
                while leaves.len() > 1 {
                    leaves.sort_by_key(|l| std::cmp::Reverse((level[(l >> 1) as usize], *l)));
                    let (x, y) = (leaves.pop().unwrap(), leaves.pop().unwrap());
                    let l = g.and(x, y);
                    grow(&g, &mut level);
                    leaves.push(l);
                }
                m[i] = leaves[0];
            }
            Node::Sum(a, b, c) | Node::Carry(a, b, c) => {
                let f = |l: &Lit| m[(l >> 1) as usize] ^ (l & 1);
                let (a, b, c) = (f(a), f(b), f(c));
                let hard = matches!(n, Node::Carry(..));
                let l = if hard { g.carry(a, b, c) } else { g.sum(a, b, c) };
                grow(&g, &mut level);
                m[i] = l;
            }
            _ => {}
        }
    }
    remap(d, g, &m)
}
