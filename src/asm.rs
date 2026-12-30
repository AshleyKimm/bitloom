//! Two-pass RV32I assembler with the usual pseudo-instructions.
use crate::lexer::{err, Pos, Res};
use std::collections::HashMap;

pub fn hex(words: &[u32]) -> String {
    words.iter().map(|w| format!("{w:08x}\n")).collect()
}

const ABI: [&str; 32] = [
    "zero", "ra", "sp", "gp", "tp", "t0", "t1", "t2", "s0", "s1", "a0", "a1", "a2", "a3", "a4", "a5", "a6",
    "a7", "s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9", "s10", "s11", "t3", "t4", "t5", "t6",
];

fn reg(s: &str, p: Pos) -> Res<u32> {
    if let Some(i) = ABI.iter().position(|r| *r == s) {
        return Ok(i as u32);
    }
    match s.strip_prefix('x').and_then(|n| n.parse().ok()) {
        Some(n) if n < 32 => Ok(n),
        _ if s == "fp" => Ok(8),
        _ => err(p, format!("'{s}' is not a register")),
    }
}

struct Line {
    pos: Pos,
    at: u32,
    op: String,
    args: Vec<String>,
}

fn unescape(s: &str) -> Vec<u8> {
    let mut out = vec![];
    let mut it = s.bytes();
    while let Some(c) = it.next() {
        out.push(if c != b'\\' {
            c
        } else {
            match it.next() {
                Some(b'n') => 10,
                Some(b't') => 9,
                Some(b'0') => 0,
                Some(c) => c,
                None => b'\\',
            }
        });
    }
    out
}

/// Removes a comment, ignoring comment characters inside quotes.
fn strip(l: &str) -> &str {
    let (mut quote, mut esc) = (None, false);
    for (i, c) in l.char_indices() {
        match quote {
            Some(q) => {
                if esc {
                    esc = false;
                } else if c == '\\' {
                    esc = true;
                } else if c == q {
                    quote = None;
                }
            }
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '#' || l[i..].starts_with("//") => return &l[..i],
            _ => {}
        }
    }
    l
}

struct Syms(HashMap<String, i64>);

impl Syms {
    fn value(&self, s: &str, p: Pos) -> Res<i64> {
        // Split at the last binary + or -, so "label+4" and "-3" both work
        if let Some(i) = s.char_indices().skip(1).filter(|c| c.1 == '+' || c.1 == '-').map(|c| c.0).last() {
            if !s.starts_with('\'') {
                let (a, b) = (self.value(s[..i].trim(), p)?, self.value(s[i + 1..].trim(), p)?);
                return Ok(if s.as_bytes()[i] == b'+' { a + b } else { a - b });
            }
        }
        if let Some(c) = s.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
            if let [b] = unescape(c)[..] {
                return Ok(b as i64);
            }
        }
        let (neg, t) = s.strip_prefix('-').map_or((false, s), |t| (true, t));
        let v = if let Some(h) = t.strip_prefix("0x") {
            i64::from_str_radix(h, 16).ok()
        } else if let Some(b) = t.strip_prefix("0b") {
            i64::from_str_radix(b, 2).ok()
        } else {
            t.parse().ok().or(self.0.get(t).copied())
        };
        match v {
            Some(v) if v.abs() < 1 << 33 => Ok(if neg { -v } else { v }),
            _ => err(p, format!("'{s}' is not a number or a known label")),
        }
    }
}

pub fn assemble(src: &str) -> Res<Vec<u32>> {
    let mut syms = Syms(HashMap::new());
    let mut lines: Vec<Line> = vec![];
    let mut at = 0u32;
    for (n, l) in src.lines().enumerate() {
        let pos = Pos { line: n as u32 + 1, col: 1 };
        let mut l = strip(l).trim();
        while let Some(i) = l.find(':') {
            let name = l[..i].trim();
            if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.') {
                break;
            }
            if syms.0.insert(name.into(), at as i64).is_some() {
                return err(pos, format!("label '{name}' is defined twice"));
            }
            l = l[i + 1..].trim();
        }
        if l.is_empty() {
            continue;
        }
        let (op, rest) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
        let op = op.to_lowercase();
        let rest = rest.trim();
        let args: Vec<String> = if op.starts_with(".asci") {
            vec![rest.into()]
        } else {
            rest.split(',').map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect()
        };
        let size = match op.as_str() {
            ".equ" | ".set" if args.len() == 2 => {
                let v = syms.value(&args[1], pos)?;
                syms.0.insert(args[0].clone(), v);
                continue;
            }
            ".text" | ".data" | ".globl" | ".global" | ".section" => continue,
            ".align" => {
                let a = 1u32 << syms.value(args.first().map_or("2", |s| s), pos)?.clamp(0, 12);
                at = at.next_multiple_of(a);
                continue;
            }
            ".word" => {
                if at % 4 != 0 {
                    return err(pos, ".word must be aligned; add .align 2 before it");
                }
                4 * args.len() as u32
            }
            ".byte" => args.len() as u32,
            ".space" | ".zero" => syms.value(args.first().map_or("", |s| s), pos)?.clamp(0, 1 << 20) as u32,
            ".ascii" | ".asciz" | ".string" => {
                let Some(s) = rest.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
                    return err(pos, "expected a quoted string");
                };
                unescape(s).len() as u32 + (op != ".ascii") as u32
            }
            _ if op.starts_with('.') => return err(pos, format!("directive '{op}' is not supported")),
            _ => {
                if at % 4 != 0 {
                    return err(pos, "instruction is not aligned; add .align 2 before it");
                }
                match op.as_str() {
                    "la" => 8,
                    // Long only when needed. Symbols must be defined by now for the short form
                    "li" => match args.get(1).map(|a| syms.value(a, pos)) {
                        Some(Ok(v)) if (-2048..2048).contains(&v) => 4,
                        _ => 8,
                    },
                    _ => 4,
                }
            }
        };
        lines.push(Line { pos, at, op, args });
        at += size;
        if at > 1 << 20 {
            return err(pos, "program is too large");
        }
    }
    let mut out = vec![0u8; at.next_multiple_of(4) as usize];
    for (i, l) in lines.iter().enumerate() {
        let end = lines.get(i + 1).map_or(at, |n| n.at);
        let bytes: Vec<u8> = match l.op.as_str() {
            ".word" => {
                let mut v = vec![];
                for a in &l.args {
                    v.extend((syms.value(a, l.pos)? as u32).to_le_bytes());
                }
                v
            }
            ".byte" => l.args.iter().map(|a| syms.value(a, l.pos).map(|v| v as u8)).collect::<Res<_>>()?,
            ".space" | ".zero" => vec![],
            ".ascii" | ".asciz" | ".string" => unescape(&l.args[0][1..l.args[0].len() - 1]),
            _ => encode(l, end - l.at, &syms)?.iter().flat_map(|w| w.to_le_bytes()).collect(),
        };
        out[l.at as usize..][..bytes.len()].copy_from_slice(&bytes);
    }
    Ok(out.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect())
}

fn encode(l: &Line, size: u32, syms: &Syms) -> Res<Vec<u32>> {
    let p = l.pos;
    let n = l.args.len();
    let want = |k: usize| if n == k { Ok(()) } else { err(p, format!("'{}' takes {k} operands, got {n}", l.op)) };
    let r = |i: usize| reg(&l.args[i], p);
    let imm = |i: usize| syms.value(&l.args[i], p);
    let fit = |v: i64, bits: u32| {
        if v >= -(1 << (bits - 1)) && v < 1 << (bits - 1) { Ok(v as u32) } else { err(p, format!("{v} does not fit in {bits} bits")) }
    };
    let itype = |op: u32, f3: u32, rd: u32, rs: u32, v: i64| Ok::<_, crate::lexer::Error>(op | rd << 7 | f3 << 12 | rs << 15 | fit(v, 12)? << 20);
    let rtype = |f7: u32, f3: u32, rd: u32, a: u32, b: u32| 0x33 | rd << 7 | f3 << 12 | a << 15 | b << 20 | f7 << 25;
    let branch = |f3: u32, a: u32, b: u32, to: i64| {
        let v = fit(to - l.at as i64, 13)?;
        Ok::<_, crate::lexer::Error>(0x63 | f3 << 12 | a << 15 | b << 20 | (v >> 11 & 1) << 7 | (v >> 1 & 15) << 8 | (v >> 5 & 63) << 25 | (v >> 12 & 1) << 31)
    };
    let jal = |rd: u32, to: i64| {
        let v = fit(to - l.at as i64, 21)?;
        Ok::<_, crate::lexer::Error>(0x6f | rd << 7 | (v >> 12 & 255) << 12 | (v >> 11 & 1) << 20 | (v >> 1 & 1023) << 21 | (v >> 20 & 1) << 31)
    };
    let mem = |i: usize| -> Res<(i64, u32)> {
        let s = &l.args[i];
        let Some((off, base)) = s.strip_suffix(')').and_then(|s| s.split_once('(')) else {
            return err(p, "expected an address like 4(sp)");
        };
        Ok((if off.trim().is_empty() { 0 } else { syms.value(off.trim(), p)? }, reg(base.trim(), p)?))
    };
    let split = |v: i64| ((v as u32).wrapping_add(0x800) & 0xfffff000, ((v << 52) >> 52));

    let alu = [("add", 0, 0), ("sub", 32, 0), ("sll", 0, 1), ("slt", 0, 2), ("sltu", 0, 3), ("xor", 0, 4), ("srl", 0, 5), ("sra", 32, 5), ("or", 0, 6), ("and", 0, 7)];
    let op = l.op.as_str();
    if let Some(&(_, f7, f3)) = alu.iter().find(|a| a.0 == op) {
        want(3)?;
        return Ok(vec![rtype(f7, f3, r(0)?, r(1)?, r(2)?)]);
    }
    let iname = if op == "sltiu" { Some("sltu") } else { op.strip_suffix('i') };
    if let Some(&(_, f7, f3)) = alu.iter().find(|a| Some(a.0) == iname && a.0 != "sub") {
        want(3)?;
        let mut v = imm(2)?;
        if f3 == 1 || f3 == 5 {
            if !(0..32).contains(&v) {
                return err(p, "shift amount must be 0 to 31");
            }
            v |= (f7 as i64) << 5;
        }
        return Ok(vec![itype(0x13, f3, r(0)?, r(1)?, v)?]);
    }
    if let Some(f3) = ["lb", "lh", "lw", "", "lbu", "lhu"].iter().position(|x| *x == op) {
        want(2)?;
        let (o, b) = mem(1)?;
        return Ok(vec![itype(3, f3 as u32, r(0)?, b, o)?]);
    }
    if let Some(f3) = ["sb", "sh", "sw"].iter().position(|x| *x == op) {
        want(2)?;
        let (o, b) = mem(1)?;
        let v = fit(o, 12)?;
        return Ok(vec![0x23 | (v & 31) << 7 | (f3 as u32) << 12 | b << 15 | r(0)? << 20 | (v >> 5 & 127) << 25]);
    }
    let br = [("beq", 0, false), ("bne", 1, false), ("blt", 4, false), ("bge", 5, false), ("bltu", 6, false), ("bgeu", 7, false), ("bgt", 4, true), ("ble", 5, true), ("bgtu", 6, true), ("bleu", 7, true)];
    if let Some(&(_, f3, swap)) = br.iter().find(|b| b.0 == op) {
        want(3)?;
        let (a, b) = if swap { (r(1)?, r(0)?) } else { (r(0)?, r(1)?) };
        return Ok(vec![branch(f3, a, b, imm(2)?)?]);
    }
    let bz = [("beqz", 0, false), ("bnez", 1, false), ("bltz", 4, false), ("bgez", 5, false), ("bgtz", 4, true), ("blez", 5, true)];
    if let Some(&(_, f3, swap)) = bz.iter().find(|b| b.0 == op) {
        want(2)?;
        let (a, b) = if swap { (0, r(0)?) } else { (r(0)?, 0) };
        return Ok(vec![branch(f3, a, b, imm(1)?)?]);
    }
    Ok(vec![match op {
        "lui" | "auipc" => {
            want(2)?;
            let v = imm(1)?;
            if !(0..1 << 20).contains(&v) {
                return err(p, "upper immediate must be 0 to 0xfffff");
            }
            (if op == "lui" { 0x37 } else { 0x17 }) | r(0)? << 7 | (v as u32) << 12
        }
        "li" | "la" => {
            want(2)?;
            let v = imm(1)?;
            let rd = r(0)?;
            if size == 4 {
                return Ok(vec![itype(0x13, 0, rd, 0, v)?]);
            }
            let (hi, lo) = split(v);
            return Ok(vec![0x37 | rd << 7 | hi, itype(0x13, 0, rd, rd, lo)?]);
        }
        "jal" if n == 1 => jal(1, imm(0)?)?,
        "jal" => { want(2)?; jal(r(0)?, imm(1)?)? }
        "j" => { want(1)?; jal(0, imm(0)?)? }
        "call" => { want(1)?; jal(1, imm(0)?)? }
        "jalr" if n == 1 => itype(0x67, 0, 1, r(0)?, 0)?,
        "jalr" => { want(2)?; let (o, b) = mem(1)?; itype(0x67, 0, r(0)?, b, o)? }
        "jr" => { want(1)?; itype(0x67, 0, 0, r(0)?, 0)? }
        "ret" => { want(0)?; itype(0x67, 0, 0, 1, 0)? }
        "nop" | "fence" => 0x13,
        "mv" => { want(2)?; itype(0x13, 0, r(0)?, r(1)?, 0)? }
        "not" => { want(2)?; itype(0x13, 4, r(0)?, r(1)?, -1)? }
        "neg" => { want(2)?; rtype(32, 0, r(0)?, 0, r(1)?) }
        "seqz" => { want(2)?; itype(0x13, 3, r(0)?, r(1)?, 1)? }
        "snez" => { want(2)?; rtype(0, 3, r(0)?, 0, r(1)?) }
        "ecall" => 0x73,
        "ebreak" => 0x100073,
        _ => return err(p, format!("unknown instruction '{op}'")),
    }])
}
