//! Bitstream: the complete configuration of a device as packed bits.
//!
//! Layout: `BLM2`, grid size, then for each tile in row order its logic
//! configuration followed by one select field per routing mux, then CRC-32.
use crate::arch::*;
use crate::map::*;
use crate::place::Site;
use crate::route::{targets, Tree};

#[derive(Clone, PartialEq, Debug)]
pub struct Config {
    pub size: usize,
    /// Selected input of each mux. Wires: 0 = off, i + 1 = fan-in i.
    /// Pins: 0 and 1 are constants, i + 2 = fan-in i.
    pub mux: Vec<u8>,
    /// Truth table | flip-flop enable << 16 | initial value << 17 |
    /// carry mode << 18 (0 off, 1 from the cell below, 2 zero, 3 one) |
    /// inverted carry operand << 20
    pub lut: Vec<u32>,
    /// 0 = unused, 1 = input, 2 = output
    pub pad: Vec<u8>,
    pub ram: Vec<Option<Vec<u16>>>,
}

pub fn assemble(arch: &Arch, nl: &Netlist, sites: &[Site], trees: &[Tree]) -> Config {
    let tiles = arch.w * arch.h;
    let mut c = Config {
        size: arch.w,
        mux: vec![0; arch.nodes()],
        lut: vec![0; tiles * LCS],
        pad: vec![0; tiles * PADS],
        ram: vec![None; tiles],
    };
    for t in trees {
        for &(n, parent) in &t.nodes {
            if parent == u32::MAX {
                continue;
            }
            let from = t.nodes[parent as usize].0;
            let i = arch.fanin(n).iter().position(|&x| x == from).expect("route uses a real switch");
            let base = if matches!(arch.kind(n), NodeKind::In(_)) { 2 } else { 1 };
            c.mux[n as usize] = (i + base) as u8;
        }
    }
    for (i, cell) in nl.cells.iter().enumerate() {
        let s = sites[i];
        let tile = s.y as usize * arch.w + s.x as usize;
        let slot = tile * LCS + s.z as usize;
        for (p, src) in cell.ins.iter().enumerate() {
            if *src == Src::One {
                let (n, _) = targets(arch, nl, sites, i as u32, p as u8);
                c.mux[n as usize] = 1;
            }
        }
        match &cell.kind {
            Kind::In => c.pad[slot] = 1,
            Kind::Out => c.pad[slot] = 2,
            Kind::Ram { init } => c.ram[tile] = Some(init.clone()),
            Kind::Logic { tt, ff, init, carry } => {
                // The router picked physical pins; permute the function to suit
                let mut at = vec![];
                for (p, src) in cell.ins.iter().enumerate() {
                    let Src::Net(n) = src else {
                        assert!(carry.is_some() && p == 0, "LUT inputs are never constant");
                        at.push(0);
                        continue;
                    };
                    let (base, count) = targets(arch, nl, sites, i as u32, p as u8);
                    let hit = trees[*n as usize].nodes.iter().find(|x| x.0 >= base && x.0 < base + count);
                    let first = arch.in_node(s.x as usize, s.y as usize, s.z as usize * 4);
                    at.push(hit.expect("sink was routed").0 - first);
                }
                let mut t = 0u32;
                for idx in 0..16u32 {
                    let logical = at.iter().enumerate().fold(0, |a, (l, &p)| a | (idx >> p & 1) << l);
                    t |= (*tt as u32 >> logical & 1) << idx;
                }
                let carry = carry.map_or(0, |k| {
                    let mode = match k.cin {
                        Cin::Chain => 1,
                        Cin::Zero => 2,
                        Cin::One => 3,
                    };
                    mode << 18 | (k.invert as u32) << 20
                });
                c.lut[slot] = carry | t | (*ff as u32) << 16 | (*init as u32) << 17;
            }
        }
    }
    c
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |mut c, &b| {
        c ^= b as u32;
        for _ in 0..8 {
            c = c >> 1 ^ if c & 1 == 1 { 0xEDB8_8320 } else { 0 };
        }
        c
    })
}

fn field(arch: &Arch, n: u32) -> u32 {
    let k = arch.fanin(n).len();
    if k == 0 {
        // Pads and pins always exist; unreachable nodes need no bits
        return 0;
    }
    let codes = k + if matches!(arch.kind(n), NodeKind::In(_)) { 2 } else { 1 };
    usize::BITS - (codes - 1).leading_zeros()
}

/// Visits every configuration field in bitstream order.
fn fields(arch: &Arch, c: &mut Config, f: &mut dyn FnMut(&mut u32, u32)) {
    for tile in 0..arch.w * arch.h {
        let small = |v: &mut u8, bits: u32, f: &mut dyn FnMut(&mut u32, u32)| {
            let mut x = *v as u32;
            f(&mut x, bits);
            *v = x as u8;
        };
        match arch.tile(tile % arch.w, tile / arch.w) {
            Tile::Empty => {}
            Tile::Logic => c.lut[tile * LCS..][..LCS].iter_mut().for_each(|l| f(l, 21)),
            Tile::Io => c.pad[tile * PADS..][..PADS].iter_mut().for_each(|p| small(p, 2, f)),
            Tile::Ram => {
                let mut on = c.ram[tile].is_some() as u32;
                f(&mut on, 1);
                if on == 1 {
                    for w in c.ram[tile].get_or_insert_with(|| vec![0; 256]) {
                        let mut x = *w as u32;
                        f(&mut x, 16);
                        *w = x as u16;
                    }
                }
            }
        }
        for n in tile * PER_TILE..(tile + 1) * PER_TILE {
            let bits = field(arch, n as u32);
            if bits > 0 {
                small(&mut c.mux[n], bits, f);
            }
        }
    }
}

pub fn encode(arch: &Arch, c: &Config) -> Vec<u8> {
    let mut out = b"BLM2".to_vec();
    out.push(c.size as u8);
    let (mut acc, mut n) = (0u64, 0);
    fields(arch, &mut c.clone(), &mut |v, bits| {
        acc |= (*v as u64) << n;
        n += bits;
        while n >= 8 {
            out.push(acc as u8);
            acc >>= 8;
            n -= 8;
        }
    });
    if n > 0 {
        out.push(acc as u8);
    }
    let crc = crc32(&out);
    out.extend(crc.to_le_bytes());
    out
}

pub fn decode(data: &[u8]) -> Result<(Arch, Config), String> {
    if data.len() < 9 || &data[..4] != b"BLM2" {
        return Err("not a Bitloom bitstream".into());
    }
    let (body, crc) = data.split_at(data.len() - 4);
    if crc32(body).to_le_bytes() != crc {
        return Err("bitstream is corrupt (CRC mismatch)".into());
    }
    let size = body[4] as usize;
    if !DEVICES.iter().any(|d| d.1 == size) {
        return Err(format!("unknown device size {size}"));
    }
    let arch = Arch::new(size);
    let tiles = size * size;
    let mut c = Config {
        size,
        mux: vec![0; arch.nodes()],
        lut: vec![0; tiles * LCS],
        pad: vec![0; tiles * PADS],
        ram: vec![None; tiles],
    };
    let mut bits = body[5..].iter();
    let (mut acc, mut n, mut short) = (0u64, 0u32, false);
    fields(&arch, &mut c, &mut |v, w| {
        while n < w {
            short |= bits.len() == 0;
            acc |= (bits.next().copied().unwrap_or(0) as u64) << n;
            n += 8;
        }
        *v = (acc & ((1 << w) - 1)) as u32;
        acc >>= w;
        n -= w;
    });
    if short || bits.len() > 0 {
        return Err("bitstream has the wrong length".into());
    }
    Ok((arch, c))
}
