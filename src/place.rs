//! Timing-driven placement by simulated annealing (after VPR).
use crate::arch::*;
use crate::map::*;
use crate::timing::Graph;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Site {
    pub x: u16,
    pub y: u16,
    pub z: u16,
}

pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() as u64 * n as u64) >> 32) as usize
    }
    fn unit(&mut self) -> f32 {
        self.next() as f32 / 4294967296.0
    }
}

/// Bounding box of a net with per-column and per-row pin counts, which makes
/// updates cheap even for nets with hundreds of pins.
struct Boxes {
    size: usize,
    count: Vec<u16>,
    lohi: Vec<[u16; 4]>,
}

impl Boxes {
    fn shift(&mut self, net: usize, axis: usize, from: usize, to: usize) {
        if from == to {
            return;
        }
        let at = (net * 2 + axis) * self.size;
        let c = &mut self.count[at..at + self.size];
        c[from] -= 1;
        c[to] += 1;
        let b = &mut self.lohi[net];
        let (mut lo, mut hi) = (b[axis * 2] as usize, b[axis * 2 + 1] as usize);
        lo = lo.min(to);
        hi = hi.max(to);
        while c[lo] == 0 {
            lo += 1;
        }
        while c[hi] == 0 {
            hi -= 1;
        }
        b[axis * 2] = lo as u16;
        b[axis * 2 + 1] = hi as u16;
    }
}

pub struct Placer<'a> {
    nl: &'a Netlist,
    tg: &'a Graph,
    size: usize,
    pub sites: Vec<Site>,
    /// Per class (logic, RAM, I/O): legal sites and their occupants
    pools: [Vec<Site>; 3],
    occ: Vec<u32>,
    movable: Vec<u32>,
    nets_of: Vec<Vec<u32>>,
    boxes: Boxes,
    weight: Vec<f32>,
    crit: Vec<f32>,
    rng: Rng,
    temp: f32,
    range: f32,
    pub wire: f32,
    pub timing: f32,
    pub period: f32,
    pub round: u32,
    pub done: bool,
    effort: f32,
}

const EMPTY: u32 = u32::MAX;

fn class(k: &Kind) -> usize {
    match k {
        Kind::Logic { .. } => 0,
        Kind::Ram { .. } => 1,
        _ => 2,
    }
}

impl<'a> Placer<'a> {
    pub fn new(nl: &'a Netlist, tg: &'a Graph, size: usize, seed: u64, effort: f32) -> Placer<'a> {
        let mut pools = [vec![], vec![], vec![]];
        for y in 0..size {
            for x in 0..size {
                let (c, n) = match Arch::tile_kind(size, size, x, y) {
                    Tile::Logic => (0, LCS),
                    Tile::Ram => (1, 1),
                    Tile::Io => (2, PADS),
                    Tile::Empty => continue,
                };
                for z in 0..n {
                    pools[c].push(Site { x: x as u16, y: y as u16, z: z as u16 });
                }
            }
        }
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let n = nl.cells.len();
        let mut sites = vec![Site::default(); n];
        let mut occ = vec![EMPTY; size * size * LCS];
        for (c, pool) in pools.iter().enumerate() {
            let mut free = pool.clone();
            for i in (0..n).filter(|&i| class(&nl.cells[i].kind) == c) {
                let s = free.swap_remove(rng.below(free.len()));
                sites[i] = s;
                occ[Self::slot(size, s)] = i as u32;
            }
        }
        let mut nets_of = vec![vec![]; n];
        let nets = nl.driver.len();
        let mut boxes = Boxes { size, count: vec![0; nets * 2 * size], lohi: vec![[0; 4]; nets] };
        let mut weight = vec![0.0; nets];
        for net in 0..nets {
            if nl.sinks[net].is_empty() {
                continue;
            }
            let pins = nl.sinks[net].iter().chain([&nl.driver[net]]);
            let mut b = [u16::MAX, 0, u16::MAX, 0];
            for &(c, _) in pins {
                nets_of[c as usize].push(net as u32);
                let s = sites[c as usize];
                boxes.count[net * 2 * size + s.x as usize] += 1;
                boxes.count[(net * 2 + 1) * size + s.y as usize] += 1;
                b = [b[0].min(s.x), b[1].max(s.x), b[2].min(s.y), b[3].max(s.y)];
            }
            boxes.lohi[net] = b;
            // Cheng's correction: many-pin nets need more wire than their box
            let p = nl.sinks[net].len() as f32 + 1.0;
            weight[net] = if p <= 3.0 { 1.0 } else { 1.0 + 0.0333 * (p - 3.0).min(50.0) };
        }
        let movable = (0..n as u32).collect();
        let conns = *tg.at.last().unwrap() as usize;
        let mut p = Placer {
            nl, tg, size, sites, pools, occ, movable, nets_of, boxes, weight,
            crit: vec![0.0; conns],
            rng,
            temp: 0.0,
            range: size as f32,
            wire: 0.0,
            timing: 0.0,
            period: 0.0,
            round: 0,
            done: false,
            effort,
        };
        p.refresh();
        // Starting temperature: the spread of costs over random moves
        let m = p.movable.len();
        let (mut sum, mut sq) = (0f64, 0f64);
        p.temp = f32::INFINITY;
        for _ in 0..m {
            let d = p.try_move().unwrap_or(0.0) as f64;
            sum += d;
            sq += d * d;
        }
        let mean = sum / m.max(1) as f64;
        p.temp = 20.0 * (sq / m.max(1) as f64 - mean * mean).max(0.0).sqrt() as f32;
        p.done = m < 2;
        p
    }

    fn slot(size: usize, s: Site) -> usize {
        (s.y as usize * size + s.x as usize) * LCS + s.z as usize
    }

    fn net_cost(&self, n: usize) -> f32 {
        let b = self.boxes.lohi[n];
        self.weight[n] * ((b[1] - b[0]) + (b[3] - b[2])) as f32
    }

    fn conn_delay(&self, a: u32, b: u32) -> f32 {
        let (p, q) = (self.sites[a as usize], self.sites[b as usize]);
        Arch::estimate(p.x.abs_diff(q.x) as usize, p.y.abs_diff(q.y) as usize)
    }

    /// Timing cost of all connections touching cell `c`.
    fn cell_timing(&self, c: u32) -> f32 {
        let cell = &self.nl.cells[c as usize];
        let at = self.tg.at[c as usize] as usize;
        let mut t = 0.0;
        for (p, s) in cell.ins.iter().enumerate() {
            if let Src::Net(n) = s {
                t += self.crit[at + p] * self.conn_delay(self.nl.driver[*n as usize].0, c);
            }
        }
        let outs = if matches!(cell.kind, Kind::Ram { .. }) { 16 } else { 1 };
        if !matches!(cell.kind, Kind::Out) {
            for n in cell.out..cell.out + outs {
                for &(s, p) in &self.nl.sinks[n as usize] {
                    t += self.crit[self.tg.at[s as usize] as usize + p as usize] * self.conn_delay(c, s);
                }
            }
        }
        t
    }

    /// Recomputes criticalities and the cost totals from scratch.
    fn refresh(&mut self) {
        let mut wire = vec![0.0; self.crit.len()];
        for (i, c) in self.nl.cells.iter().enumerate() {
            for (p, s) in c.ins.iter().enumerate() {
                if let Src::Net(n) = s {
                    wire[self.tg.at[i] as usize + p] = self.conn_delay(self.nl.driver[*n as usize].0, i as u32);
                }
            }
        }
        let r = self.tg.analyse(self.nl, &wire);
        self.period = r.period;
        // Sharpen the focus on critical paths as placement settles
        let sharp = 1.0 + 7.0 * (1.0 - self.range / self.size as f32).clamp(0.0, 1.0);
        self.crit = r.crit.iter().map(|c| c.powf(sharp)).collect();
        self.timing = self.crit.iter().zip(&wire).map(|(c, w)| c * w).sum::<f32>().max(1e-3);
        self.wire = (0..self.weight.len()).map(|n| self.net_cost(n)).sum::<f32>().max(1e-3);
    }

    fn relocate(&mut self, c: u32, to: Site) {
        let from = std::mem::replace(&mut self.sites[c as usize], to);
        for i in 0..self.nets_of[c as usize].len() {
            let n = self.nets_of[c as usize][i] as usize;
            self.boxes.shift(n, 0, from.x as usize, to.x as usize);
            self.boxes.shift(n, 1, from.y as usize, to.y as usize);
        }
    }

    /// Proposes one swap. Returns the cost change if it was accepted.
    fn try_move(&mut self) -> Option<f32> {
        let a = self.movable[self.rng.below(self.movable.len())];
        let k = class(&self.nl.cells[a as usize].kind);
        let from = self.sites[a as usize];
        let r = self.range.max(if k == 1 { 9.0 } else { 1.0 }) as u16;
        let mut to = from;
        for _ in 0..8 {
            let s = if k == 0 {
                // Logic fills most of the grid, so sample the window directly
                let mut pick = |c: u16| {
                    let lo = c.saturating_sub(r).max(1);
                    let hi = (c + r).min(self.size as u16 - 2);
                    lo + self.rng.below((hi - lo + 1) as usize) as u16
                };
                let (x, y) = (pick(from.x), pick(from.y));
                if x % 8 == 4 {
                    continue;
                }
                Site { x, y, z: self.rng.below(LCS) as u16 }
            } else {
                self.pools[k][self.rng.below(self.pools[k].len())]
            };
            if s != from && (k != 2 || self.range > 6.0 || s.x.abs_diff(from.x) + s.y.abs_diff(from.y) <= 2 * r + 2) {
                to = s;
                break;
            }
        }
        if to == from {
            return None;
        }
        let b = self.occ[Self::slot(self.size, to)];
        let mut nets = std::mem::take(&mut self.nets_of[a as usize]);
        let na = nets.len();
        if b != EMPTY {
            nets.extend(self.nets_of[b as usize].iter().filter(|n| !nets[..na].contains(n)).copied().collect::<Vec<_>>());
        }
        let cost = |p: &Self| {
            let w: f32 = nets.iter().map(|&n| p.net_cost(n as usize)).sum();
            let t = p.cell_timing(a) + if b != EMPTY { p.cell_timing(b) } else { 0.0 };
            0.5 * w / p.wire + 0.5 * t / p.timing
        };
        let before = cost(self);
        self.nets_of[a as usize] = nets[..na].to_vec();
        self.relocate(a, to);
        if b != EMPTY {
            self.relocate(b, from);
        }
        let delta = cost(self) - before;
        if delta <= 0.0 || self.rng.unit() < (-delta / self.temp).exp() {
            self.occ[Self::slot(self.size, to)] = a;
            self.occ[Self::slot(self.size, from)] = b;
            return Some(delta);
        }
        self.relocate(a, from);
        if b != EMPTY {
            self.relocate(b, to);
        }
        None
    }

    /// Runs one temperature step.
    pub fn step(&mut self) {
        if self.done {
            return;
        }
        self.refresh();
        let n = self.movable.len();
        let moves = ((self.effort * (n as f32).powf(1.25)) as usize).max(200);
        let mut ok = 0;
        for _ in 0..moves {
            ok += self.try_move().is_some() as usize;
        }
        self.round += 1;
        if self.temp == 0.0 {
            self.done = true;
            self.refresh();
            return;
        }
        let rate = ok as f32 / moves as f32;
        self.temp *= match rate {
            r if r > 0.96 => 0.5,
            r if r > 0.8 => 0.85,
            r if r > 0.15 => 0.93,
            _ => 0.8,
        };
        self.range = (self.range * (1.0 - 0.44 + rate)).clamp(1.0, self.size as f32);
        let nets = self.weight.iter().filter(|w| **w > 0.0).count().max(1);
        // Costs are normalised to one, so the exit test is relative to a net
        if self.temp < 0.003 / nets as f32 || self.round > 300 {
            self.temp = 0.0;
        }
    }
}
