//! Reference simulator for the elaborated design, before mapping.
use crate::aig::*;
use crate::elab::*;

pub struct Golden<'a> {
    d: &'a Design,
    pub v: Vec<u8>,
    rams: Vec<Vec<u16>>,
}

impl<'a> Golden<'a> {
    pub fn new(d: &'a Design) -> Self {
        let mut v = vec![0; d.aig.nodes.len()];
        d.ffs.iter().for_each(|f| v[(f.q >> 1) as usize] = f.init as u8);
        Golden { d, v, rams: d.rams.iter().map(|r| r.init.clone()).collect() }
    }
    fn get(&self, l: Lit) -> u8 {
        self.v[(l >> 1) as usize] ^ (l & 1) as u8
    }
    fn word(&self, b: &[Lit]) -> u128 {
        b.iter().enumerate().fold(0, |a, (i, &l)| a | (self.get(l) as u128) << i)
    }
    pub fn set(&mut self, port: &str, val: u128) {
        let p = self.d.inputs.iter().find(|p| p.name == port).expect("input exists");
        p.bits.iter().enumerate().for_each(|(i, l)| self.v[(l >> 1) as usize] = (val >> i & 1) as u8);
    }
    pub fn output(&self, port: &str) -> u128 {
        self.word(&self.d.outputs.iter().find(|p| p.name == port).expect("output exists").bits)
    }
    pub fn eval(&mut self) {
        for (i, n) in self.d.aig.nodes.iter().enumerate() {
            match n {
                Node::And(a, b) => self.v[i] = self.get(*a) & self.get(*b),
                Node::Sum(a, b, c) => self.v[i] = self.get(*a) ^ self.get(*b) ^ self.get(*c),
                Node::Carry(a, b, c) => self.v[i] = (self.get(*a) + self.get(*b) + self.get(*c)) >> 1,
                _ => {}
            }
        }
    }
    pub fn clock(&mut self) {
        let next: Vec<u8> = self.d.ffs.iter().map(|f| self.get(f.d)).collect();
        let mut out = vec![];
        for (i, r) in self.d.rams.iter().enumerate() {
            let q = self.rams[i][self.word(&r.raddr) as usize];
            if self.get(r.re) == 1 {
                out.push((i, q));
            }
            if self.get(r.we) == 1 {
                let a = self.word(&r.waddr) as usize;
                self.rams[i][a] = self.word(&r.wdata) as u16;
            }
        }
        for (i, q) in out {
            for (b, l) in self.d.rams[i].q.iter().enumerate() {
                self.v[(l >> 1) as usize] = (q >> b & 1) as u8;
            }
        }
        for (f, n) in self.d.ffs.iter().zip(next) {
            self.v[(f.q >> 1) as usize] = n;
        }
    }
}
