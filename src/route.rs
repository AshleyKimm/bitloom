//! Negotiated-congestion routing (PathFinder) with a timing-driven A* search.
use crate::arch::*;
use crate::map::*;
use crate::place::Site;
use crate::timing::Graph;
use std::collections::BinaryHeap;

/// Route of one net: every node with the index of its parent in the list.
#[derive(Clone, Default, Debug)]
pub struct Tree {
    pub nodes: Vec<(u32, u32)>,
}

pub struct Router<'a> {
    pub arch: &'a Arch,
    nl: &'a Netlist,
    tg: &'a Graph,
    sites: &'a [Site],
    pub trees: Vec<Tree>,
    occ: Vec<u16>,
    history: Vec<f32>,
    order: Vec<u32>,
    pub wire: Vec<f32>,
    crit: Vec<f32>,
    pub round: u32,
    pub overused: usize,
    pub period: f32,
    pub done: bool,
    present: f32,
    best: Vec<f32>,
    from: Vec<u32>,
    touched: Vec<u32>,
}

#[derive(PartialEq)]
struct Item(f32, f32, u32);
impl Eq for Item {}
impl PartialOrd for Item {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Item {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        o.0.total_cmp(&self.0).then(o.2.cmp(&self.2))
    }
}

pub fn source(arch: &Arch, nl: &Netlist, sites: &[Site], net: usize) -> u32 {
    let (c, pin) = nl.driver[net];
    let s = sites[c as usize];
    let k = if matches!(nl.cells[c as usize].kind, Kind::Ram { .. }) { pin as usize } else { s.z as usize };
    arch.out_node(s.x as usize, s.y as usize, k)
}

/// Physical pins that can serve a logical input. LUT inputs are
/// interchangeable because the truth table can be permuted to match.
pub fn targets(arch: &Arch, nl: &Netlist, sites: &[Site], cell: u32, pin: u8) -> (u32, u32) {
    let s = sites[cell as usize];
    let at = |k: usize| arch.in_node(s.x as usize, s.y as usize, k);
    match nl.cells[cell as usize].kind {
        // The first input of a carry cell also feeds its carry, so it is fixed
        Kind::Logic { carry: Some(_), .. } if pin == 0 => (at(s.z as usize * 4), 1),
        Kind::Logic { carry: Some(_), .. } => (at(s.z as usize * 4 + 1), 3),
        Kind::Logic { .. } => (at(s.z as usize * 4), 4),
        Kind::Ram { .. } => (at(pin as usize), 1),
        _ => (at(s.z as usize), 1),
    }
}

impl<'a> Router<'a> {
    pub fn new(arch: &'a Arch, nl: &'a Netlist, tg: &'a Graph, sites: &'a [Site]) -> Router<'a> {
        let n = arch.nodes();
        let conns = *tg.at.last().unwrap() as usize;
        let mut order: Vec<u32> = (0..nl.driver.len() as u32).filter(|&i| !nl.sinks[i as usize].is_empty()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(nl.sinks[i as usize].len()));
        Router {
            arch, nl, tg, sites,
            trees: vec![Tree::default(); nl.driver.len()],
            occ: vec![0; n],
            history: vec![0.0; n],
            order,
            wire: vec![0.0; conns],
            crit: vec![0.9; conns],
            round: 0,
            overused: 0,
            period: 0.0,
            done: false,
            present: 0.5,
            best: vec![f32::INFINITY; n],
            from: vec![u32::MAX; n],
            touched: vec![],
        }
    }

    fn node_cost(&self, n: u32, crit: f32) -> f32 {
        let i = n as usize;
        let base = match self.arch.kind(n) {
            NodeKind::Wire(4, ..) => 0.55,
            NodeKind::Wire(..) => 0.24,
            _ => 0.1,
        };
        let over = self.occ[i] as f32;
        let congestion = (base + self.history[i]) * (1.0 + over * self.present);
        crit * self.arch.delay(n) + (1.0 - crit) * congestion
    }

    /// One pass over the nets. The first routes all; later ones only nets
    /// that share a wire. Returns false when the fabric cannot be routed.
    pub fn step(&mut self) -> bool {
        let order = self.order.clone();
        for net in order {
            let net = net as usize;
            if self.round > 0 && !self.trees[net].nodes.iter().any(|&(n, _)| self.occ[n as usize] > 1) {
                continue;
            }
            for (n, _) in std::mem::take(&mut self.trees[net].nodes) {
                self.occ[n as usize] -= 1;
            }
            if !self.route_net(net) {
                return false;
            }
        }
        self.overused = 0;
        for i in 0..self.occ.len() {
            if self.occ[i] > 1 {
                self.overused += 1;
                self.history[i] += 0.4 * (self.occ[i] - 1) as f32;
            }
        }
        self.present = (self.present * 1.6).min(1000.0);
        let r = self.tg.analyse(self.nl, &self.wire);
        self.period = r.period;
        // Keep some congestion awareness on even the most critical net
        self.crit = r.crit.iter().map(|c| c.powi(3).min(0.97)).collect();
        self.round += 1;
        self.done = self.overused == 0;
        self.done || self.round < 120
    }

    fn route_net(&mut self, net: usize) -> bool {
        let src = source(self.arch, self.nl, self.sites, net);
        let mut tree = vec![(src, u32::MAX)];
        let mut delays = vec![0f32];
        let mut sinks = self.nl.sinks[net].clone();
        let at = |s: &(u32, u8)| self.tg.at[s.0 as usize] as usize + s.1 as usize;
        sinks.sort_by(|a, b| self.crit[at(b)].total_cmp(&self.crit[at(a)]));
        for s in sinks {
            let conn = self.tg.at[s.0 as usize] as usize + s.1 as usize;
            let crit = self.crit[conn];
            let (goal, count) = targets(self.arch, self.nl, self.sites, s.0, s.1);
            let (gx, gy) = self.arch.xy(goal);
            let per_tile = crit * delay::SPAN4 / 4.0 + (1.0 - crit) * 0.55 / 4.0;
            let ahead = |a: &Arch, n: u32| {
                let (x, y) = a.end(n);
                (x.abs_diff(gx) + y.abs_diff(gy)) as f32 * per_tile
            };
            let mut heap = BinaryHeap::new();
            for (i, &(n, _)) in tree.iter().enumerate() {
                if matches!(self.arch.kind(n), NodeKind::In(_)) {
                    continue;
                }
                let g = crit * delays[i];
                if g < self.best[n as usize] {
                    self.best[n as usize] = g;
                    self.from[n as usize] = n;
                    self.touched.push(n);
                    heap.push(Item(g + ahead(self.arch, n), g, n));
                }
            }
            let mut hit = u32::MAX;
            while let Some(Item(_, g, n)) = heap.pop() {
                if g > self.best[n as usize] {
                    continue;
                }
                if n >= goal && n < goal + count {
                    hit = n;
                    break;
                }
                for &m in self.arch.fanout(n) {
                    if matches!(self.arch.kind(m), NodeKind::In(_)) && !(m >= goal && m < goal + count) {
                        continue;
                    }
                    if self.from[m as usize] == m {
                        continue; // already in this net's tree: its driver is fixed
                    }
                    let c = g + self.node_cost(m, crit);
                    if c < self.best[m as usize] {
                        self.best[m as usize] = c;
                        self.from[m as usize] = n;
                        self.touched.push(m);
                        heap.push(Item(c + ahead(self.arch, m), c, m));
                    }
                }
            }
            if hit == u32::MAX {
                return false;
            }
            let mut path = vec![hit];
            while self.from[*path.last().unwrap() as usize] != *path.last().unwrap() {
                path.push(self.from[*path.last().unwrap() as usize]);
            }
            let root = path.pop().unwrap();
            let mut parent = tree.iter().position(|t| t.0 == root).unwrap();
            for &n in path.iter().rev() {
                tree.push((n, parent as u32));
                delays.push(delays[parent] + self.arch.delay(n));
                parent = tree.len() - 1;
            }
            self.wire[conn] = delays[parent];
            for t in self.touched.drain(..) {
                self.best[t as usize] = f32::INFINITY;
                self.from[t as usize] = u32::MAX;
            }
        }
        for &(n, _) in &tree {
            self.occ[n as usize] += 1;
        }
        self.trees[net].nodes = tree;
        true
    }
}
