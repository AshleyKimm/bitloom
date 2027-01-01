//! Plain C interface for the browser. One module instance handles one build,
//! so the instance's memory is the arena and leaking into it is intentional.
use crate::arch::*;
use crate::elab::Design;
use crate::fabric::*;
use crate::map::{Kind, Netlist};
use crate::place::{Placer, Site};
use crate::route::Router;
use crate::timing::{Graph, Report};
use crate::{asm, bits, flow, jit};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write;

#[derive(Default)]
struct State {
    out: Vec<u8>,
    files: HashMap<String, String>,
    design: Option<Design>,
    nl: Option<&'static Netlist>,
    tg: Option<&'static Graph>,
    size: usize,
    placer: Option<Placer<'static>>,
    sites: &'static [Site],
    arch: Option<&'static Arch>,
    router: Option<Router<'static>>,
    fabric: Option<Fabric>,
    trace_sigs: Vec<Sig>,
    trace: Vec<u16>,
}

thread_local!(static S: RefCell<State> = RefCell::new(State::default()));

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    S.with(|s| f(&mut s.borrow_mut()))
}
fn keep<T>(v: T) -> &'static T {
    Box::leak(Box::new(v))
}
fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => o.extend(['\\', c]),
            c if (c as u32) < 32 => write!(o, "\\u{:04x}", c as u32).unwrap(),
            c => o.push(c),
        }
    }
    o + "\""
}
fn error(line: u32, col: u32, msg: &str) -> String {
    format!("{{\"error\":{{\"line\":{line},\"col\":{col},\"msg\":{}}}}}", quote(msg))
}
fn list<T>(v: impl IntoIterator<Item = T>, f: impl FnMut(T) -> String) -> String {
    format!("[{}]", v.into_iter().map(f).collect::<Vec<_>>().join(","))
}

#[no_mangle]
pub extern "C" fn alloc(n: usize) -> *mut u8 {
    Box::leak(vec![0u8; n].into_boxed_slice()).as_mut_ptr()
}
#[no_mangle]
pub extern "C" fn out_ptr() -> *const u8 {
    with(|s| s.out.as_ptr())
}
#[no_mangle]
pub extern "C" fn out_len() -> usize {
    with(|s| s.out.len())
}

/// # Safety
/// `p` must point to `n` bytes obtained from `alloc`.
unsafe fn text(p: *const u8, n: usize) -> String {
    String::from_utf8_lossy(std::slice::from_raw_parts(p, n)).into_owned()
}

/// # Safety
/// Both pointers must come from `alloc` with the given lengths.
#[no_mangle]
pub unsafe extern "C" fn add_file(name: *const u8, nn: usize, data: *const u8, dn: usize) {
    let (n, d) = (text(name, nn), text(data, dn));
    with(|s| s.files.insert(n, d));
}

/// Assembles RISC-V source and stores the image as `prog.hex`.
/// # Safety
/// `p` must point to `n` bytes obtained from `alloc`.
#[no_mangle]
pub unsafe extern "C" fn assemble(p: *const u8, n: usize) {
    let src = text(p, n);
    with(|s| {
        s.out = match asm::assemble(&src) {
            Ok(w) if w.len() <= 2048 => {
                s.files.insert("prog.hex".into(), asm::hex(&w));
                format!("{{\"words\":{}}}", w.len())
            }
            Ok(w) => error(0, 0, &format!("program is {} words but the core has 2048", w.len())),
            Err(e) => error(e.pos.line, e.pos.col, &e.msg),
        }
        .into_bytes()
    });
}

/// # Safety
/// `p` must point to `n` bytes obtained from `alloc`.
#[no_mangle]
pub unsafe extern "C" fn synth(p: *const u8, n: usize) {
    let src = text(p, n);
    with(|s| {
        s.out = match flow::front(&src, None, &s.files) {
            Err(e) => error(e.pos.line, e.pos.col, &e.msg),
            Ok((d, nl)) => match flow::pick_device(&nl) {
                Err(e) => error(0, 0, &e),
                Ok(size) => {
                    let u = flow::usage(&nl);
                    s.size = size;
                    let json = format!(
                        "{{\"top\":{},\"ands\":{},\"luts\":{},\"ffs\":{},\"cells\":{},\"rams\":{},\"depth\":{},\"size\":{size},\"clock\":{},\"warnings\":{},\"names\":{},\"kinds\":{}}}",
                        quote(&d.top), d.aig.ands(), u.luts, u.ffs, u.cells, u.rams, nl.depth,
                        d.clock.as_ref().map_or("null".into(), |c| quote(c)),
                        list(&d.warnings, |w| quote(w)),
                        list(&nl.cells, |c| quote(&c.name)),
                        list(&nl.cells, |c| match c.kind {
                            Kind::Logic { ff, .. } => (ff as u8).to_string(),
                            Kind::Ram { .. } => "2".into(),
                            Kind::In => "3".into(),
                            Kind::Out => "4".into(),
                        }),
                    );
                    s.design = Some(d);
                    let nl = keep(nl);
                    s.tg = Some(keep(Graph::new(nl)));
                    s.nl = Some(nl);
                    json
                }
            },
        }
        .into_bytes()
    });
}

#[no_mangle]
pub extern "C" fn place_begin(seed: u32, effort: f32) {
    with(|s| s.placer = Some(Placer::new(s.nl.unwrap(), s.tg.unwrap(), s.size, seed as u64, effort)));
}

/// Runs one annealing round. The sites are then at `out` as (x, y, z) triples
/// of u16. Returns 1 when placement has finished.
#[no_mangle]
pub extern "C" fn place_step() -> u32 {
    with(|s| {
        let p = s.placer.as_mut().unwrap();
        p.step();
        s.out = p.sites.iter().flat_map(|a| [a.x, a.y, a.z]).flat_map(u16::to_le_bytes).collect();
        p.done as u32
    })
}
#[no_mangle]
pub extern "C" fn place_wire() -> f32 {
    with(|s| s.placer.as_ref().unwrap().wire)
}
#[no_mangle]
pub extern "C" fn place_period() -> f32 {
    with(|s| s.placer.as_ref().unwrap().period)
}

#[no_mangle]
pub extern "C" fn route_begin() {
    with(|s| {
        s.sites = keep(s.placer.take().unwrap().sites);
        s.arch = Some(keep(Arch::new(s.size)));
        s.router = Some(Router::new(s.arch.unwrap(), s.nl.unwrap(), s.tg.unwrap(), s.sites));
    });
}
/// One routing pass: 0 = continue, 1 = finished, 2 = cannot be routed.
#[no_mangle]
pub extern "C" fn route_step() -> u32 {
    with(|s| {
        let r = s.router.as_mut().unwrap();
        let ok = r.step();
        if r.done { 1 } else if ok { 0 } else { 2 }
    })
}
#[no_mangle]
pub extern "C" fn route_overused() -> u32 {
    with(|s| s.router.as_ref().unwrap().overused as u32)
}
/// Moves to the next larger device after a routing failure; 0 if none.
#[no_mangle]
pub extern "C" fn grow() -> u32 {
    with(|s| {
        let next = DEVICES.iter().find(|d| d.1 > s.size).map_or(0, |d| d.1);
        s.size = next.max(s.size);
        next as u32
    })
}

/// Current wires at `out` as i16 records: x, y, length, direction, track, net.
#[no_mangle]
pub extern "C" fn wires() {
    with(|s| {
        let (r, a) = (s.router.as_ref().unwrap(), s.arch.unwrap());
        let mut v: Vec<i16> = vec![];
        for (net, t) in r.trees.iter().enumerate() {
            for &(n, _) in &t.nodes {
                if let NodeKind::Wire(l, d, k) = a.kind(n) {
                    let (x, y) = a.xy(n);
                    v.extend([x as i16, y as i16, l as i16, d as i16, k as i16, net as i16]);
                }
            }
        }
        s.out = v.into_iter().flat_map(i16::to_le_bytes).collect();
    })
}

/// Encodes the bitstream, then forgets the design and rebuilds a device from
/// the encoded bytes alone. The report maps names to its signals.
#[no_mangle]
pub extern "C" fn finish() {
    with(|s| {
        let (nl, a, r) = (s.nl.unwrap(), s.arch.unwrap(), s.router.as_ref().unwrap());
        let rep: Report = s.tg.unwrap().analyse(nl, &r.wire);
        let bytes = bits::encode(a, &bits::assemble(a, nl, s.sites, &r.trees));
        let built = bits::decode(&bytes).and_then(|(a, c)| Fabric::new(&a, &c));
        let f = match built {
            Ok(f) => f,
            Err(e) => return s.out = error(0, 0, &e).into_bytes(),
        };
        let pins = flow::pinout(nl, a.w, s.sites);
        let sig_of: HashMap<u32, Sig> = f.inputs.iter().chain(&f.outputs).copied().collect();
        let mut names: Vec<_> = pins.iter().collect();
        names.sort();
        let cell_sig = |i: usize| {
            let c = &nl.cells[i];
            match c.kind {
                Kind::Out => -1,
                _ => f.node_sig[crate::route::source(a, nl, s.sites, c.out as usize) as usize] as i32,
            }
        };
        let net_sig = |n: usize| f.node_sig[crate::route::source(a, nl, s.sites, n) as usize] as i32;
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let j = format!(
            "{{\"period\":{},\"path\":{},\"pins\":{{{}}},\"inputs\":{},\"cellSig\":{},\"netSig\":{},\"bits\":\"{hex}\",\"wirelength\":{}}}",
            rep.period,
            list(&rep.path, |(c, t)| format!("[{c},{t:.3}]")),
            names.iter().map(|(n, p)| format!("{}:{}", quote(n), sig_of[p])).collect::<Vec<_>>().join(","),
            list(nl.cells.iter().filter(|c| c.kind == Kind::In), |c| quote(&c.name)),
            list(0..nl.cells.len(), |i| cell_sig(i).to_string()),
            list(0..nl.driver.len(), |i| net_sig(i).to_string()),
            r.trees.iter().flat_map(|t| &t.nodes).map(|x| match a.kind(x.0) { NodeKind::Wire(l, ..) => l as u32, _ => 0 }).sum::<u32>(),
        );
        s.fabric = Some(f);
        s.out = j.into_bytes();
    });
}

/// How many logic cells (0), block RAMs (1) or pins (2) a device holds.
#[no_mangle]
pub extern "C" fn capacity(size: usize, what: u32) -> usize {
    let (logic, rams, pads) = Arch::capacity(size);
    [logic, rams, pads][what as usize]
}

/// Proves the device built by `finish` equivalent to the source. Call it
/// before simulating, while registers still hold their initial values.
#[no_mangle]
pub extern "C" fn verify() {
    with(|s| {
        let f = s.fabric.as_ref().unwrap();
        s.out = match crate::prove::prove(s.design.as_ref().unwrap(), s.nl.unwrap(), s.arch.unwrap(), s.sites, f) {
            Ok(p) => format!("{{\"functions\":{},\"conflicts\":{}}}", p.functions, p.conflicts),
            Err(e) => error(0, 0, &e),
        }
        .into_bytes()
    });
}

/// Address of the signal bytes; stays valid while the device exists.
#[no_mangle]
pub extern "C" fn vals() -> *mut u8 {
    with(|s| s.fabric.as_mut().unwrap().vals.as_mut_ptr())
}
#[no_mangle]
pub extern "C" fn reset() {
    with(|s| s.fabric.as_mut().unwrap().reset());
}
/// Chooses a signal for trace bit `i`.
#[no_mangle]
pub extern "C" fn trace_bit(i: usize, sig: u32) {
    with(|s| {
        s.trace_sigs.resize(s.trace_sigs.len().max(i + 1), 0);
        s.trace_sigs[i] = sig;
    });
}
#[no_mangle]
pub extern "C" fn trace_buffer(cycles: usize) -> *mut u16 {
    with(|s| {
        s.trace = vec![0; cycles];
        s.trace.as_mut_ptr()
    })
}
/// Interpreter: settles, records and clocks, leaving the last cycle unclocked.
#[no_mangle]
pub extern "C" fn interpret(cycles: usize) {
    with(|s| {
        let (f, t) = (s.fabric.as_mut().unwrap(), &mut s.trace);
        for (i, slot) in t.iter_mut().enumerate().take(cycles) {
            f.eval();
            *slot = s.trace_sigs.iter().enumerate().fold(0, |a, (b, &g)| a | (f.vals[g as usize] as u16) << b);
            if i + 1 < cycles {
                f.clock();
            }
        }
    });
}
/// Clocks once; used between batches because each batch ends settled.
#[no_mangle]
pub extern "C" fn tick() {
    with(|s| s.fabric.as_mut().unwrap().clock());
}
/// Writes the compiled module to `out`.
#[no_mangle]
pub extern "C" fn jit_module() {
    with(|s| {
        let f = s.fabric.as_mut().unwrap();
        let vals = f.vals.as_ptr() as usize as u32;
        let rams: Vec<u32> = f.rams.iter().map(|r| r.data.as_ptr() as usize as u32).collect();
        s.out = jit::compile(f, vals, &rams, &s.trace_sigs);
    });
}
