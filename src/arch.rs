//! The Bitloom fabric: a grid of tiles joined by unidirectional wires.
//!
//! * Edge tiles hold 8 I/O pads.
//! * Most inner tiles hold 8 logic cells (LUT4, carry logic, flip-flop). A
//!   dedicated wire carries from each cell to the next, up the whole column.
//! * Every eighth column holds 256x16 block RAMs.
//!
//! Wires span one or four tiles. Each wire and each input pin is driven by one
//! configurable multiplexer, so a routing choice is just "which mux input".

pub const LCS: usize = 8;
pub const PADS: usize = 8;
pub const T1: usize = 12;
pub const T4: usize = 8;
pub const OUTS: usize = 16;
pub const INS: usize = 34;
const W1: usize = OUTS + INS;
const W4: usize = W1 + 4 * T1;
pub const PER_TILE: usize = W4 + 4 * T4;

/// Fabric delays in nanoseconds.
pub mod delay {
    pub const LUT: f32 = 0.40;
    pub const CLK_Q: f32 = 0.35;
    pub const SETUP: f32 = 0.10;
    /// LUT inputs to carry out (beyond the LUT), per chain bit, and into the sum
    pub const CARRY_IN: f32 = 0.18;
    pub const CARRY: f32 = 0.04;
    pub const CARRY_OUT: f32 = 0.12;
    pub const RAM_CLK_Q: f32 = 1.40;
    pub const RAM_SETUP: f32 = 0.20;
    pub const SPAN1: f32 = 0.24;
    pub const SPAN4: f32 = 0.42;
    pub const PIN: f32 = 0.20;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tile {
    Empty,
    Io,
    Logic,
    Ram,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NodeKind {
    Out(u8),
    In(u8),
    /// (length, direction 0=E 1=N 2=W 3=S, track)
    Wire(u8, u8, u8),
}

pub const DIRS: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

pub struct Arch {
    pub w: usize,
    pub h: usize,
    /// Mux inputs of every routing node, in compressed-row form
    in_at: Vec<u32>,
    ins: Vec<u32>,
    out_at: Vec<u32>,
    outs: Vec<u32>,
}

/// Grid sizes on offer, smallest first.
pub const DEVICES: &[(&str, usize)] = &[("BL-1", 10), ("BL-2", 16), ("BL-4", 22), ("BL-6", 28), ("BL-9", 36)];

impl Arch {
    pub fn tile_kind(w: usize, h: usize, x: usize, y: usize) -> Tile {
        let ex = x == 0 || x == w - 1;
        let ey = y == 0 || y == h - 1;
        match (ex, ey) {
            (true, true) => Tile::Empty,
            (false, false) if x % 8 == 4 => Tile::Ram,
            (false, false) => Tile::Logic,
            _ => Tile::Io,
        }
    }
    pub fn tile(&self, x: usize, y: usize) -> Tile {
        Self::tile_kind(self.w, self.h, x, y)
    }
    pub fn capacity(size: usize) -> (usize, usize, usize) {
        let (mut l, mut r, mut p) = (0, 0, 0);
        for y in 0..size {
            for x in 0..size {
                match Self::tile_kind(size, size, x, y) {
                    Tile::Logic => l += LCS,
                    Tile::Ram => r += 1,
                    Tile::Io => p += PADS,
                    Tile::Empty => {}
                }
            }
        }
        (l, r, p)
    }
    pub fn nodes(&self) -> usize {
        self.w * self.h * PER_TILE
    }
    pub fn xy(&self, node: u32) -> (usize, usize) {
        let t = node as usize / PER_TILE;
        (t % self.w, t / self.w)
    }
    pub fn out_node(&self, x: usize, y: usize, k: usize) -> u32 {
        ((y * self.w + x) * PER_TILE + k) as u32
    }
    pub fn in_node(&self, x: usize, y: usize, k: usize) -> u32 {
        ((y * self.w + x) * PER_TILE + OUTS + k) as u32
    }
    pub fn kind(&self, node: u32) -> NodeKind {
        let k = node as usize % PER_TILE;
        if k < OUTS {
            NodeKind::Out(k as u8)
        } else if k < W1 {
            NodeKind::In((k - OUTS) as u8)
        } else if k < W4 {
            NodeKind::Wire(1, ((k - W1) / T1) as u8, ((k - W1) % T1) as u8)
        } else {
            NodeKind::Wire(4, ((k - W4) / T4) as u8, ((k - W4) % T4) as u8)
        }
    }
    /// Tile where a node can be tapped by the next mux.
    pub fn end(&self, node: u32) -> (usize, usize) {
        let (x, y) = self.xy(node);
        if let NodeKind::Wire(len, d, _) = self.kind(node) {
            let (dx, dy) = DIRS[d as usize];
            return ((x as i32 + dx * len as i32) as usize, (y as i32 + dy * len as i32) as usize);
        }
        (x, y)
    }
    pub fn delay(&self, node: u32) -> f32 {
        match self.kind(node) {
            NodeKind::Out(_) => 0.0,
            NodeKind::In(_) => delay::PIN,
            NodeKind::Wire(1, ..) => delay::SPAN1,
            NodeKind::Wire(..) => delay::SPAN4,
        }
    }
    pub fn fanin(&self, node: u32) -> &[u32] {
        &self.ins[self.in_at[node as usize] as usize..self.in_at[node as usize + 1] as usize]
    }
    pub fn fanout(&self, node: u32) -> &[u32] {
        &self.outs[self.out_at[node as usize] as usize..self.out_at[node as usize + 1] as usize]
    }

    pub fn new(size: usize) -> Arch {
        let mut a = Arch { w: size, h: size, in_at: vec![0], ins: vec![], out_at: vec![], outs: vec![] };
        for n in 0..a.nodes() as u32 {
            a.push_fanin(n);
            a.in_at.push(a.ins.len() as u32);
        }
        let mut count = vec![0u32; a.nodes() + 1];
        a.ins.iter().for_each(|&s| count[s as usize + 1] += 1);
        for i in 1..count.len() {
            count[i] += count[i - 1];
        }
        a.out_at = count.clone();
        a.outs = vec![0; a.ins.len()];
        for n in 0..a.nodes() {
            for i in a.in_at[n] as usize..a.in_at[n + 1] as usize {
                let s = a.ins[i] as usize;
                a.outs[count[s] as usize] = n as u32;
                count[s] += 1;
            }
        }
        a
    }

    /// The wire of this length, direction and track that reaches (x, y) after
    /// `hop` tiles, if it exists.
    fn arriving(&self, x: usize, y: usize, len: usize, d: usize, t: usize, hop: usize) -> Option<u32> {
        let (dx, dy) = DIRS[d];
        let sx = x as i32 - dx * hop as i32;
        let sy = y as i32 - dy * hop as i32;
        self.wire(sx, sy, len, d, t)
    }
    fn wire(&self, x: i32, y: i32, len: usize, d: usize, t: usize) -> Option<u32> {
        let (dx, dy) = DIRS[d];
        let (ex, ey) = (x + dx * len as i32, y + dy * len as i32);
        let ok = |x: i32, y: i32| x >= 0 && y >= 0 && x < self.w as i32 && y < self.h as i32;
        if !ok(x, y) || !ok(ex, ey) {
            return None;
        }
        let base = if len == 1 { W1 + d * T1 } else { W4 + d * T4 };
        Some(((y as usize * self.w + x as usize) * PER_TILE + base + t) as u32)
    }

    fn push_fanin(&mut self, node: u32) {
        let (x, y) = self.xy(node);
        let mut v: Vec<Option<u32>> = vec![];
        let tile = self.tile(x, y);
        let outs = match tile {
            Tile::Empty => 0,
            Tile::Ram => 16,
            _ => 8,
        };
        match self.kind(node) {
            NodeKind::Out(_) => {}
            NodeKind::In(p) => {
                let p = p as usize;
                let used = match tile {
                    Tile::Empty => 0,
                    Tile::Io => PADS,
                    Tile::Logic => LCS * 4,
                    Tile::Ram => INS,
                };
                if p >= used {
                    return;
                }
                let r = p + p / 4;
                for d in 0..4 {
                    for t in (0..T1).filter(|t| (t + r + d) % 4 == 0) {
                        v.push(self.arriving(x, y, 1, d, t, 1));
                    }
                    for t in (0..T4).filter(|t| (t + r + d) % 4 == 0) {
                        v.push(self.arriving(x, y, 4, d, t, 4));
                    }
                    v.push(self.arriving(x, y, 4, d, (r + 3 * d) % T4, 2));
                }
                if tile == Tile::Logic {
                    for k in (0..LCS).filter(|k| (k + p) % 2 == 0) {
                        v.push(Some(self.out_node(x, y, k)));
                    }
                }
            }
            NodeKind::Wire(len, d, t) => {
                let (len, d, t) = (len as usize, d as usize, t as usize);
                if self.wire(x as i32, y as i32, len, d, t).is_none() {
                    return;
                }
                for k in (0..outs).filter(|k| (k + t + d) % 4 == 0) {
                    v.push(Some(self.out_node(x, y, k)));
                }
                for from in (0..4).filter(|f| *f != (d + 2) % 4) {
                    let turn = (from + 4 - d) % 4;
                    if len == 1 {
                        v.push(self.arriving(x, y, 1, from, (t + turn) % T1, 1));
                        v.push(self.arriving(x, y, 1, from, (t + 5 + 2 * turn) % T1, 1));
                        v.push(self.arriving(x, y, 4, from, (t + turn) % T4, 4));
                    } else {
                        v.push(self.arriving(x, y, 4, from, (t + turn) % T4, 4));
                        v.push(self.arriving(x, y, 1, from, (t + turn) % T1, 1));
                    }
                }
            }
        }
        for s in v.into_iter().flatten() {
            self.ins.push(s);
        }
    }

    /// Optimistic wire delay between two tiles, used before routing exists.
    pub fn estimate(dx: usize, dy: usize) -> f32 {
        let f = |n: usize| (n / 4) as f32 * delay::SPAN4 + ((n % 4) as f32 * delay::SPAN1).min(delay::SPAN4 + delay::SPAN1);
        if dx + dy == 0 {
            return delay::PIN + 0.1;
        }
        delay::PIN + f(dx) + f(dy)
    }
}
