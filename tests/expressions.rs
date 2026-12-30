//! Differential fuzzing of expression semantics. The oracle below evaluates
//! random expressions with plain integers, sharing no code with the elaborator.
mod common;
use bitloom::{golden::Golden, place::Rng};

const VARS: [(&str, u32, bool); 5] =
    [("a", 8, false), ("b", 5, false), ("c", 7, true), ("d", 12, true), ("e", 1, false)];

enum X {
    Var(usize),
    Num(u32, bool, u128),
    Un(&'static str, Box<X>),
    Bin(&'static str, Box<X>, Box<X>),
    Cond(Box<X>, Box<X>, Box<X>),
    Cat(Vec<X>),
    Rep(u32, Box<X>),
    Cast(bool, Box<X>),
    Bit(usize, Box<X>),
    Part(usize, u32, u32),
    Up(usize, Box<X>, u32),
}
use X::*;

fn mask(w: u32) -> u128 {
    (1 << w) - 1
}
fn gen(r: &mut Rng, depth: u32) -> X {
    let sub = |r: &mut Rng| Box::new(gen(r, depth - 1));
    if depth == 0 || r.below(8) == 0 {
        return if r.below(4) == 0 {
            let w = 1 + r.below(9) as u32;
            Num(w, r.below(2) == 0, r.next() as u128 & mask(w))
        } else {
            Var(r.below(5))
        };
    }
    match r.below(12) {
        0 => Un(["~", "-", "!", "&", "|", "^", "~&", "~|", "~^", "+"][r.below(10)], sub(r)),
        1..=5 => {
            let ops = ["+", "-", "*", "/", "%", "&", "|", "^", "~^", "&&", "||", "==", "!=", "<", "<=", ">", ">=", "<<", ">>", ">>>"];
            Bin(ops[r.below(ops.len())], sub(r), sub(r))
        }
        6 => Cond(sub(r), sub(r), sub(r)),
        7 => Cat((0..1 + r.below(3)).map(|_| *sub(r)).collect()),
        8 => match r.below(2) {
            0 => Rep(1 + r.below(3) as u32, sub(r)),
            _ => Bit(r.below(4), sub(r)),
        },
        9 | 10 => Cast(r.below(2) == 0, sub(r)),
        _ => {
            let v = r.below(4);
            let w = 1 + r.below(VARS[v].1 as usize) as u32;
            if r.below(2) == 0 {
                Part(v, r.below((VARS[v].1 - w + 1) as usize) as u32, w)
            } else {
                Up(v, sub(r), w)
            }
        }
    }
}

fn text(x: &X) -> String {
    match x {
        Var(i) => VARS[*i].0.into(),
        Num(w, s, v) => format!("{w}'{}d{v}", if *s { "s" } else { "" }),
        Un(o, a) => format!("({o}({}))", text(a)),
        Bin(o, a, b) => format!("({} {o} {})", text(a), text(b)),
        Cond(c, a, b) => format!("({} ? {} : {})", text(c), text(a), text(b)),
        Cat(v) => format!("{{{}}}", v.iter().map(text).collect::<Vec<_>>().join(", ")),
        Rep(n, a) => format!("{{{n}{{{}}}}}", text(a)),
        Cast(s, a) => format!("${}({})", if *s { "signed" } else { "unsigned" }, text(a)),
        Bit(v, i) => format!("{}[{}]", VARS[*v].0, text(i)),
        Part(v, lo, w) => format!("{}[{}:{lo}]", VARS[*v].0, lo + w - 1),
        Up(v, i, w) => format!("{}[{} +: {w}]", VARS[*v].0, text(i)),
    }
}

fn size(x: &X) -> (u32, bool) {
    match x {
        Var(i) => (VARS[*i].1, VARS[*i].2),
        Num(w, s, _) => (*w, *s),
        Un("~" | "-" | "+", a) => size(a),
        Un(..) => (1, false),
        Bin(o, a, b) => match *o {
            "<<" | ">>" | ">>>" => size(a),
            "&&" | "||" | "==" | "!=" | "<" | "<=" | ">" | ">=" => (1, false),
            _ => (size(a).0.max(size(b).0), size(a).1 && size(b).1),
        },
        Cond(_, a, b) => (size(a).0.max(size(b).0), size(a).1 && size(b).1),
        Cat(v) => (v.iter().map(|x| size(x).0).sum(), false),
        Rep(n, a) => (n * size(a).0, false),
        Cast(s, a) => (size(a).0, *s),
        Bit(..) => (1, false),
        Part(_, _, w) | Up(_, _, w) => (*w, false),
    }
}

fn signed(v: u128, w: u32) -> i128 {
    if v >> (w - 1) & 1 == 1 { v as i128 - (1 << w) } else { v as i128 }
}
fn own(x: &X, env: &[u128; 5]) -> u128 {
    let (w, s) = size(x);
    eval(x, w, s, env)
}
/// Value of `x` in a context of width `w`; `s` says whether the context is signed.
fn eval(x: &X, w: u32, s: bool, env: &[u128; 5]) -> u128 {
    let extend = |v: u128, from: u32, s: bool| (if s { signed(v, from) } else { v as i128 }) as u128 & mask(w);
    let num = |v: u128| if s { signed(v, w) } else { v as i128 };
    match x {
        Var(i) => extend(env[*i], VARS[*i].1, s),
        Num(n, _, v) => extend(*v, *n, s),
        Un("~", a) => !eval(a, w, s, env) & mask(w),
        Un("-", a) => eval(a, w, s, env).wrapping_neg() & mask(w),
        Un("+", a) => eval(a, w, s, env),
        Un(o, a) => {
            let (v, m) = (own(a, env), mask(size(a).0));
            (match *o {
                "!" | "~|" => v == 0,
                "&" => v == m,
                "~&" => v != m,
                "|" => v != 0,
                "^" => v.count_ones() % 2 == 1,
                _ => v.count_ones() % 2 == 0,
            }) as u128
        }
        Bin(o @ ("&&" | "||"), a, b) => {
            let (p, q) = (own(a, env) != 0, own(b, env) != 0);
            (if *o == "&&" { p && q } else { p || q }) as u128
        }
        Bin(o @ ("==" | "!=" | "<" | "<=" | ">" | ">="), a, b) => {
            let cw = size(a).0.max(size(b).0);
            let cs = size(a).1 && size(b).1;
            let f = |x| { let v = eval(x, cw, cs, env); if cs { signed(v, cw) } else { v as i128 } };
            let (p, q) = (f(a), f(b));
            (match *o { "==" => p == q, "!=" => p != q, "<" => p < q, "<=" => p <= q, ">" => p > q, _ => p >= q }) as u128
        }
        Bin(o @ ("<<" | ">>" | ">>>"), a, b) => {
            let (v, n) = (eval(a, w, s, env), own(b, env).min(127) as u32);
            match *o {
                "<<" => v.checked_shl(n).filter(|_| n < w).unwrap_or(0) & mask(w),
                ">>>" if s => (signed(v, w) >> n) as u128 & mask(w),
                _ => v >> n,
            }
        }
        Bin(o, a, b) => {
            let (p, q) = (eval(a, w, s, env), eval(b, w, s, env));
            mask(w) & match *o {
                "+" => p + q,
                "-" => p.wrapping_sub(q),
                "*" => p.wrapping_mul(q),
                "&" => p & q,
                "|" => p | q,
                "^" => p ^ q,
                "~^" => !(p ^ q),
                // Verilog leaves division by zero undefined; skipped by the caller
                "/" => num(p).checked_div(num(q)).unwrap_or(0) as u128,
                _ => num(p).checked_rem(num(q)).unwrap_or(0) as u128,
            }
        }
        Cond(c, a, b) => if own(c, env) != 0 { eval(a, w, s, env) } else { eval(b, w, s, env) },
        Cat(v) => v.iter().fold(0, |acc, x| acc << size(x).0 | own(x, env)),
        Rep(n, a) => (0..*n).fold(0, |acc, _| acc << size(a).0 | own(a, env)),
        Cast(cs, a) => extend(own(a, env), size(a).0, *cs && s),
        Bit(v, i) => index(env[*v], i, env) & 1,
        Part(v, lo, n) => env[*v] >> lo & mask(*n),
        Up(v, i, n) => index(env[*v], i, env) & mask(*n),
    }
}
fn index(v: u128, i: &X, env: &[u128; 5]) -> u128 {
    let (w, s) = size(i);
    let i = own(i, env);
    let i = if s { signed(i, w) } else { i as i128 };
    if i < 0 { v.checked_shl((-i).min(127) as u32).unwrap_or(0) } else { v >> i.min(127) }
}
fn div_by_zero(x: &X, w: u32, s: bool, env: &[u128; 5]) -> bool {
    let o = |a: &X| { let (w, s) = size(a); div_by_zero(a, w, s, env) };
    let c = |a: &X| div_by_zero(a, w, s, env);
    match x {
        Var(_) | Num(..) | Part(..) => false,
        Un("~" | "-" | "+", a) => c(a),
        Un(_, a) | Rep(_, a) | Cast(_, a) | Bit(_, a) | Up(_, a, _) => o(a),
        Bin(op, a, b) => match *op {
            "/" | "%" => eval(b, w, s, env) == 0 || c(a) || c(b),
            "&&" | "||" => o(a) || o(b),
            "<<" | ">>" | ">>>" => c(a) || o(b),
            "==" | "!=" | "<" | "<=" | ">" | ">=" => {
                let (cw, cs) = (size(a).0.max(size(b).0), size(a).1 && size(b).1);
                div_by_zero(a, cw, cs, env) || div_by_zero(b, cw, cs, env)
            }
            _ => c(a) || c(b),
        },
        Cond(q, a, b) => o(q) || c(a) || c(b),
        Cat(v) => v.iter().any(o),
    }
}

fn fuzz(seed: u64) {
    let mut r = Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 5);
    let mut checks = 0;
    for _ in 0..20 {
        let mut list = vec![];
        while list.len() < 25 {
            let x = gen(&mut r, 4);
            if size(&x).0 <= 40 {
                list.push((x, 1 + r.below(40) as u32));
            }
        }
        let ports: Vec<String> = list.iter().enumerate().map(|(i, (_, w))| format!("output [{}:0] y{i}", w - 1)).collect();
        let body: String = list.iter().enumerate().map(|(i, (x, _))| format!("assign y{i} = {};\n", text(x))).collect();
        let src = format!(
            "module t(input [7:0] a, input [4:0] b, input signed [6:0] c, input signed [11:0] d, input e,\n{});\n{body}endmodule",
            ports.join(", ")
        );
        let (d, _) = common::front(&src);
        let mut g = Golden::new(&d);
        for _ in 0..40 {
            let env: [u128; 5] = std::array::from_fn(|i| {
                let v = [0, u32::MAX, r.next(), r.next(), r.next()][r.below(5)];
                v as u128 & mask(VARS[i].1)
            });
            (0..5).for_each(|i| g.set(VARS[i].0, env[i]));
            g.eval();
            for (i, (x, w)) in list.iter().enumerate() {
                let (xw, s) = size(x);
                let cw = xw.max(*w);
                if div_by_zero(x, cw, s, &env) {
                    continue;
                }
                checks += 1;
                assert_eq!(g.output(&format!("y{i}")), eval(x, cw, s, &env) & mask(*w), "seed {seed}, inputs {env:?}\nassign y[{}:0] = {}", w - 1, text(x));
            }
        }
    }
    assert!(checks > 5000);
}

#[test] fn fuzz_1() { fuzz(1) }
#[test] fn fuzz_2() { fuzz(2) }
#[test] fn fuzz_3() { fuzz(3) }
#[test] fn fuzz_4() { fuzz(4) }
#[test] fn fuzz_5() { fuzz(5) }
#[test] fn fuzz_6() { fuzz(6) }
