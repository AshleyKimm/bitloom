//! Translates a decoded bitstream into a WebAssembly module.
//!
//! Each signal becomes a local holding 0 or 1 and each LUT becomes a few
//! boolean instructions, so the browser's own compiler turns the configured
//! FPGA into machine code. The module exports `run(cycles, trace)`, which
//! stores 16 chosen signals per cycle at `trace`.
use crate::fabric::*;
use std::collections::HashMap;

const GET: u8 = 0x20;
const SET: u8 = 0x21;
const CONST: u8 = 0x41;
const AND: u8 = 0x71;
const OR: u8 = 0x72;
const XOR: u8 = 0x73;
const SHL: u8 = 0x74;
const SHR: u8 = 0x76;
const ADD: u8 = 0x6a;

fn uleb(out: &mut Vec<u8>, mut v: u32) {
    loop {
        let b = (v & 127) as u8;
        v >>= 7;
        out.push(if v == 0 { b } else { b | 128 });
        if v == 0 {
            return;
        }
    }
}
fn sleb(out: &mut Vec<u8>, mut v: i32) {
    loop {
        let b = (v & 127) as u8;
        v >>= 7;
        let last = (v == 0 && b & 64 == 0) || (v == -1 && b & 64 != 0);
        out.push(if last { b } else { b | 128 });
        if last {
            return;
        }
    }
}

const VARS: [u16; 4] = [0xaaaa, 0xcccc, 0xf0f0, 0xff00];

fn split(tt: u16, v: usize) -> (u16, u16) {
    let (m, s) = (VARS[v], 1 << v);
    ((tt & !m) | (tt & !m) << s, (tt & m) | (tt & m) >> s)
}

/// How to compute a function by splitting on one variable.
#[derive(Clone, Copy)]
enum Plan {
    Const(bool),
    Var(usize),
    /// v & f1, v | f0, v ^ f0, !v & f0, !v | f1
    And(usize, u16),
    Or(usize, u16),
    Xor(usize, u16),
    AndNot(usize, u16),
    OrNot(usize, u16),
    /// f0 ^ (v & (f0 ^ f1))
    Mux(usize, u16, u16),
}

#[derive(Default)]
struct Plans(HashMap<u16, (u32, Plan)>);

impl Plans {
    fn best(&mut self, tt: u16) -> (u32, Plan) {
        if tt == 0 || tt == 0xffff {
            return (1, Plan::Const(tt != 0));
        }
        if let Some(v) = VARS.iter().position(|&m| m == tt) {
            return (1, Plan::Var(v));
        }
        if let Some(&p) = self.0.get(&tt) {
            return p;
        }
        let mut best = (u32::MAX, Plan::Const(false));
        for v in 0..4 {
            let (a, b) = split(tt, v);
            if a == b {
                continue;
            }
            let c = match (a, b) {
                (0, _) => (2 + self.best(b).0, Plan::And(v, b)),
                (_, 0xffff) => (2 + self.best(a).0, Plan::Or(v, a)),
                _ if a == !b => (2 + self.best(a).0, Plan::Xor(v, a)),
                (_, 0) => (4 + self.best(a).0, Plan::AndNot(v, a)),
                (0xffff, _) => (4 + self.best(b).0, Plan::OrNot(v, b)),
                _ => (3 + self.best(a).0 + self.best(a ^ b).0, Plan::Mux(v, a, a ^ b)),
            };
            if c.0 < best.0 {
                best = c;
            }
        }
        self.0.insert(tt, best);
        best
    }
}

struct Code {
    b: Vec<u8>,
    plans: Plans,
}

impl Code {
    fn op(&mut self, op: u8) {
        self.b.push(op);
    }
    fn arg(&mut self, op: u8, v: u32) {
        self.b.push(op);
        uleb(&mut self.b, v);
    }
    fn num(&mut self, v: i32) {
        self.b.push(CONST);
        sleb(&mut self.b, v);
    }
    /// Load or store with an alignment hint and a constant offset.
    fn mem(&mut self, op: u8, align: u32, offset: u32) {
        self.arg(op, align);
        uleb(&mut self.b, offset);
    }
    fn sig(&mut self, s: Sig) {
        match s {
            0 | 1 => self.num(s as i32),
            _ => self.arg(GET, local(s)),
        }
    }
    fn func(&mut self, tt: u16, ins: &[Sig; 4]) {
        let not = |c: &mut Self, v: usize| {
            c.sig(ins[v]);
            c.num(1);
            c.op(XOR);
        };
        match self.plans.best(tt).1 {
            Plan::Const(b) => self.num(b as i32),
            Plan::Var(v) => self.sig(ins[v]),
            Plan::And(v, f) | Plan::Or(v, f) | Plan::Xor(v, f) => {
                let op = match self.plans.best(tt).1 {
                    Plan::And(..) => AND,
                    Plan::Or(..) => OR,
                    _ => XOR,
                };
                self.sig(ins[v]);
                self.func(f, ins);
                self.op(op);
            }
            Plan::AndNot(v, f) => {
                not(self, v);
                self.func(f, ins);
                self.op(AND);
            }
            Plan::OrNot(v, f) => {
                not(self, v);
                self.func(f, ins);
                self.op(OR);
            }
            Plan::Mux(v, a, x) => {
                self.func(a, ins);
                self.sig(ins[v]);
                self.func(x, ins);
                self.op(AND);
                self.op(XOR);
            }
        }
    }
    fn word(&mut self, pins: &[Sig]) {
        self.num(0);
        for (i, &p) in pins.iter().enumerate().filter(|(_, p)| **p != 0) {
            self.sig(p);
            if i > 0 {
                self.num(i as i32);
                self.op(SHL);
            }
            self.op(OR);
        }
    }
}

/// Locals 0 and 1 are the parameters, which line up with the constant signals.
fn local(s: Sig) -> u32 {
    s
}

/// `vals` is the address of the signal bytes and `rams` of each RAM's words
/// in the shared memory.
pub fn compile(f: &Fabric, vals: u32, rams: &[u32], trace: &[Sig]) -> Vec<u8> {
    let sigs = f.vals.len() as u32;
    let next = sigs;
    let word = next + f.regs.len() as u32;
    let locals = word + f.rams.len() as u32;
    let mut c = Code { b: vec![], plans: Plans::default() };

    // Bring inputs, registers and RAM outputs into locals
    let state: Vec<Sig> = f
        .inputs
        .iter()
        .map(|x| x.1)
        .chain(f.regs.iter().map(|l| l.out))
        .chain(f.rams.iter().flat_map(|r| r.q..r.q + 16))
        .collect();
    for &s in &state {
        c.num(0);
        c.mem(0x2d, 0, vals + s);
        c.arg(SET, local(s));
    }
    c.b.extend([0x03, 0x40]); // loop
    for l in &f.comb {
        c.func(l.tt, &l.ins);
        c.arg(SET, local(l.out));
    }
    // trace[0] = packed outputs; trace += 2
    c.arg(GET, 1);
    c.word(trace);
    c.mem(0x3b, 1, 0);
    c.arg(GET, 1);
    c.num(2);
    c.op(ADD);
    c.arg(SET, 1);
    // Leave the last cycle settled but not clocked, like `Fabric::eval`
    c.arg(GET, 0);
    c.num(1);
    c.op(0x46); // eq
    c.b.extend([0x04, 0x40]); // if: store everything and return
    for s in 2..sigs {
        c.num(0);
        c.arg(GET, local(s));
        c.mem(0x3a, 0, vals + s);
    }
    c.op(0x0f);
    c.op(0x0b);
    for (i, l) in f.regs.iter().enumerate() {
        c.func(l.tt, &l.ins);
        c.arg(SET, next + i as u32);
    }
    // Read every RAM before any write, then commit
    for (i, r) in f.rams.iter().enumerate() {
        c.sig(r.pins[33]);
        c.b.extend([0x04, 0x40]);
        c.word(&r.pins[..8]);
        c.num(1);
        c.op(SHL);
        c.mem(0x2f, 1, rams[i]);
        c.arg(SET, word + i as u32);
        c.op(0x0b);
        if r.pins[32] != 0 {
            c.sig(r.pins[32]);
            c.b.extend([0x04, 0x40]);
            c.word(&r.pins[8..16]);
            c.num(1);
            c.op(SHL);
            c.word(&r.pins[16..32]);
            c.mem(0x3b, 1, rams[i]);
            c.op(0x0b);
        }
    }
    // RAM pins may be other RAMs' outputs, so outputs change last. `re` can
    // itself be such an output, hence it is sampled through the enable word.
    for (i, r) in f.rams.iter().enumerate() {
        for b in 0..16 {
            c.arg(GET, word + i as u32);
            c.num(b as i32);
            c.op(SHR);
            c.num(1);
            c.op(AND);
            c.arg(SET, local(r.q + b));
        }
    }
    for (i, l) in f.regs.iter().enumerate() {
        c.arg(GET, next + i as u32);
        c.arg(SET, local(l.out));
    }
    c.arg(GET, 0);
    c.num(1);
    c.op(0x6b);
    c.arg(0x22, 0); // tee
    c.arg(0x0d, 0); // br_if loop
    c.b.extend([0x0b, 0x0b]);

    // The word locals must start out equal to the RAM outputs
    let mut pre = Code { b: vec![], plans: Plans::default() };
    for (i, r) in f.rams.iter().enumerate() {
        pre.num(0);
        for b in 0..16 {
            pre.num(0);
            pre.mem(0x2d, 0, vals + r.q + b);
            pre.num(b as i32);
            pre.op(SHL);
            pre.op(OR);
        }
        pre.arg(SET, word + i as u32);
    }

    let mut body = vec![1];
    uleb(&mut body, locals - 2);
    body.push(0x7f);
    body.extend(pre.b);
    body.extend(c.b);

    let mut m = b"\0asm\x01\0\0\0".to_vec();
    let mut section = |id: u8, b: &[u8]| {
        m.push(id);
        uleb(&mut m, b.len() as u32);
        m.extend(b);
    };
    section(1, &[1, 0x60, 2, 0x7f, 0x7f, 0]);
    section(2, b"\x01\x01e\x01m\x02\0\x01");
    section(3, &[1, 0]);
    section(7, b"\x01\x03run\0\0");
    let mut code = vec![1];
    uleb(&mut code, body.len() as u32);
    code.extend(body);
    section(10, &code);
    m
}
