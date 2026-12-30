//! Glue for running the whole toolchain in one call.
use crate::arch::*;
use crate::elab::*;
use crate::map::{Kind, Netlist};
use crate::place::{Placer, Site};
use crate::route::{Router, Tree};
use crate::timing::{Graph, Report};
use crate::{bits, map, parser, rewrite};
use std::collections::HashMap;

pub struct Usage {
    pub luts: usize,
    pub ffs: usize,
    pub cells: usize,
    pub rams: usize,
    pub pads: usize,
    pub carries: usize,
}

pub fn usage(nl: &Netlist) -> Usage {
    let n = |f: &dyn Fn(&Kind) -> bool| nl.cells.iter().filter(|c| f(&c.kind)).count();
    let luts = nl
        .cells
        .iter()
        // A register fed straight from another signal uses its LUT as a wire
        .filter(|c| matches!(c.kind, Kind::Logic { tt, ff, carry, .. } if carry.is_some() || !(ff && c.ins.len() == 1 && tt == 0xaaaa)))
        .count();
    Usage {
        luts,
        ffs: n(&|k| matches!(k, Kind::Logic { ff: true, .. })),
        cells: n(&|k| matches!(k, Kind::Logic { .. })),
        rams: n(&|k| matches!(k, Kind::Ram { .. })),
        carries: nl.chains.iter().map(|c| c.len()).sum(),
        pads: n(&|k| matches!(k, Kind::In | Kind::Out)),
    }
}

/// Smallest device that fits, leaving some free cells so routing succeeds.
pub fn pick_device(nl: &Netlist) -> Result<usize, String> {
    let u = usage(nl);
    for (i, &(_, size)) in DEVICES.iter().enumerate() {
        let (l, r, p) = Arch::capacity(size);
        let limit = if i + 1 == DEVICES.len() { l } else { l * 9 / 10 };
        if crate::place::pack_chains(nl, size).is_none() {
            continue;
        }
        if u.cells <= limit && u.rams <= r && u.pads <= p {
            return Ok(size);
        }
    }
    Err(format!(
        "design needs {} logic cells, {} block RAMs and {} pins, which is more than the largest device has",
        u.cells, u.rams, u.pads
    ))
}

/// Returns the design as read from the source, which proofs refer to, and the
/// netlist of its optimised form.
pub fn front(src: &str, top: Option<&str>, files: &HashMap<String, String>) -> Result<(Design, Netlist), crate::lexer::Error> {
    front_with(src, top, files, true)
}

pub fn front_with(src: &str, top: Option<&str>, files: &HashMap<String, String>, optimise: bool) -> Result<(Design, Netlist), crate::lexer::Error> {
    let mods = parser::parse(src)?;
    let d = elaborate(&mods, &Options { top, files })?;
    let nl = if optimise { rewrite::optimise(&d).1 } else { map::map(&d) };
    Ok((d, nl))
}

pub struct Built {
    pub arch: Arch,
    pub sites: Vec<Site>,
    pub trees: Vec<Tree>,
    pub report: Report,
    pub bitstream: Vec<u8>,
    pub place_rounds: u32,
    pub route_rounds: u32,
}

pub fn back(nl: &Netlist, seed: u64, effort: f32) -> Result<Built, String> {
    let tg = Graph::new(nl);
    let mut size = pick_device(nl)?;
    loop {
        let mut p = Placer::new(nl, &tg, size, seed, effort);
        while !p.done {
            p.step();
        }
        let (sites, place_rounds) = (std::mem::take(&mut p.sites), p.round);
        let arch = Arch::new(size);
        let mut r = Router::new(&arch, nl, &tg, &sites);
        while !r.done && r.step() {}
        if r.done {
            let report = tg.analyse(nl, &r.wire);
            let (trees, route_rounds) = (std::mem::take(&mut r.trees), r.round);
            let cfg = bits::assemble(&arch, nl, &sites, &trees);
            let bitstream = bits::encode(&arch, &cfg);
            return Ok(Built { arch, sites, trees, report, bitstream, place_rounds, route_rounds });
        }
        match DEVICES.iter().find(|d| d.1 > size) {
            Some(d) => size = d.1,
            None => return Err("the design could not be routed, even on the largest device".into()),
        }
    }
}

/// Pad slot of every pin, by name: the pin-out that accompanies a bitstream.
pub fn pinout(nl: &Netlist, size: usize, sites: &[Site]) -> HashMap<String, u32> {
    let pads = nl.cells.iter().zip(sites).filter(|(c, _)| matches!(c.kind, Kind::In | Kind::Out));
    pads.map(|(c, s)| (c.name.clone(), ((s.y as usize * size + s.x as usize) * PADS + s.z as usize) as u32)).collect()
}
