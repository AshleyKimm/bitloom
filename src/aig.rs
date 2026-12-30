//! Bit-level logic network: an and-inverter graph with structural hashing.
//! A literal is `node << 1 | inverted`; node 0 is constant false.
use std::collections::HashMap;

pub type Lit = u32;
pub const F: Lit = 0;
pub const T: Lit = 1;

/// Longest run of adder bits on one chain; wider adders use several.
const CHAIN: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Node {
    Const,
    /// Combinational input: primary input, flip-flop output or RAM output
    Ci,
    And(Lit, Lit),
    /// `a ^ b ^ c` and `majority(a, b, c)` on a dedicated carry chain. The
    /// third operand is a constant or another `Carry`, never plain logic, and
    /// a `Carry` is read only by the next position.
    Sum(Lit, Lit, Lit),
    Carry(Lit, Lit, Lit),
    /// Named wire placeholder, only present during elaboration
    Buf(Option<Lit>),
}

#[derive(Clone, Default)]
pub struct Aig {
    pub nodes: Vec<Node>,
    hash: HashMap<(Lit, Lit), u32>,
    hard: HashMap<Node, u32>,
}

impl Aig {
    pub fn new() -> Self {
        Aig { nodes: vec![Node::Const], hash: HashMap::new(), hard: HashMap::new() }
    }
    pub fn push(&mut self, n: Node) -> Lit {
        self.nodes.push(n);
        (self.nodes.len() as u32 - 1) << 1
    }
    /// Forgets every node from `len` on.
    pub fn rollback(&mut self, len: usize) {
        for n in self.nodes.drain(len..) {
            match n {
                Node::And(a, b) => drop(self.hash.remove(&(a, b))),
                Node::Sum(..) | Node::Carry(..) => drop(self.hard.remove(&n)),
                _ => {}
            }
        }
    }
    pub fn ands(&self) -> usize {
        self.nodes.iter().filter(|n| matches!(n, Node::And(..))).count()
    }
    fn fanins(&self, l: Lit) -> Option<(Lit, Lit)> {
        match self.nodes[(l >> 1) as usize] {
            Node::And(a, b) => Some((a, b)),
            _ => None,
        }
    }
    pub fn and(&mut self, a: Lit, b: Lit) -> Lit {
        let (a, b) = if a < b { (a, b) } else { (b, a) };
        if a == F || a == b ^ 1 {
            return F;
        }
        if a == T || a == b {
            return b;
        }
        // One-level look-through: absorption, contradiction and substitution
        for (x, y) in [(a, b), (b, a)] {
            if let Some((p, q)) = self.fanins(y) {
                if y & 1 == 0 {
                    if x == p || x == q {
                        return y;
                    }
                    if x == p ^ 1 || x == q ^ 1 {
                        return F;
                    }
                } else {
                    if x == p ^ 1 || x == q ^ 1 {
                        return x;
                    }
                    if x == p {
                        return self.and(x, q ^ 1);
                    }
                    if x == q {
                        return self.and(x, p ^ 1);
                    }
                }
            }
        }
        if let (Some((p, q)), Some((r, s))) = (self.fanins(a), self.fanins(b)) {
            if a & 1 == 0 && b & 1 == 0 && (p == r ^ 1 || p == s ^ 1 || q == r ^ 1 || q == s ^ 1) {
                return F;
            }
        }
        if let Some(&n) = self.hash.get(&(a, b)) {
            return n << 1;
        }
        let l = self.push(Node::And(a, b));
        self.hash.insert((a, b), l >> 1);
        l
    }
    pub fn or(&mut self, a: Lit, b: Lit) -> Lit {
        self.and(a ^ 1, b ^ 1) ^ 1
    }
    pub fn xor(&mut self, a: Lit, b: Lit) -> Lit {
        if a <= 1 {
            return b ^ a;
        }
        if b <= 1 {
            return a ^ b;
        }
        let p = self.and(a, b ^ 1);
        let q = self.and(a ^ 1, b);
        self.or(p, q)
    }
    /// `s ? a : b`
    pub fn mux(&mut self, s: Lit, a: Lit, b: Lit) -> Lit {
        if a == b || s == T {
            return a;
        }
        if s == F {
            return b;
        }
        if a == b ^ 1 {
            return self.xor(s, b);
        }
        let p = self.and(s, a);
        let q = self.and(s ^ 1, b);
        self.or(p, q)
    }
    fn tree(&mut self, v: &[Lit], f: fn(&mut Aig, Lit, Lit) -> Lit, unit: Lit) -> Lit {
        let mut v = v.to_vec();
        while v.len() > 1 {
            v = v.chunks(2).map(|c| if c.len() == 2 { f(self, c[0], c[1]) } else { c[0] }).collect();
        }
        v.first().copied().unwrap_or(unit)
    }
    pub fn all(&mut self, v: &[Lit]) -> Lit {
        self.tree(v, Aig::and, T)
    }
    pub fn any(&mut self, v: &[Lit]) -> Lit {
        self.tree(v, Aig::or, F)
    }
    pub fn parity(&mut self, v: &[Lit]) -> Lit {
        self.tree(v, Aig::xor, F)
    }

    fn hard(&mut self, n: Node) -> Lit {
        if let Some(&i) = self.hard.get(&n) {
            return i << 1;
        }
        let l = self.push(n);
        self.hard.insert(n, l >> 1);
        l
    }
    pub fn carry(&mut self, a: Lit, b: Lit, c: Lit) -> Lit {
        let (a, b) = (a.min(b), a.max(b));
        if a == b ^ 1 {
            return c;
        }
        if (a <= 1 && a == b) || (a <= 1 && a == c) {
            return a;
        }
        self.hard(Node::Carry(a, b, c))
    }
    pub fn sum(&mut self, a: Lit, b: Lit, c: Lit) -> Lit {
        let (a, b) = (a.min(b), a.max(b));
        if c <= 1 && (a <= 1 || a >> 1 == b >> 1) {
            return self.xor(a, b) ^ c;
        }
        self.hard(Node::Sum(a, b, c))
    }
    /// Operands of a node, whatever its kind.
    pub fn kids(&self, n: u32) -> ([Lit; 3], usize) {
        match self.nodes[n as usize] {
            Node::And(a, b) => ([a, b, 0], 2),
            Node::Sum(a, b, c) | Node::Carry(a, b, c) => ([a, b, c], 3),
            Node::Buf(Some(a)) => ([a, 0, 0], 1),
            _ => ([0; 3], 0),
        }
    }

    // ---- Word-level operators. Words are little-endian literal vectors. ----

    /// Sum with constant carry in, and carry out. Uses a carry chain unless
    /// the word is so short that plain logic is as good.
    pub fn add(&mut self, a: &[Lit], b: &[Lit], cin: Lit) -> (Vec<Lit>, Lit) {
        if a.len() < 5 {
            return self.add_soft(a, b, cin);
        }
        debug_assert!(cin <= 1);
        let (mut c, mut out) = (cin, vec![]);
        for i in 0..a.len() {
            if i > 0 && i % CHAIN == 0 && c > 1 {
                // Leave the chain through logic and start another
                let x = self.sum(F, F, c);
                c = self.carry(x, x, F);
            }
            out.push(self.sum(a[i], b[i], c));
            c = self.carry(a[i], b[i], c);
        }
        let end = if c > 1 { self.sum(F, F, c) } else { c };
        (out, end)
    }
    /// The same in plain logic. Ripple for short words, Sklansky
    /// parallel-prefix (logarithmic depth) for longer ones.
    pub fn add_soft(&mut self, a: &[Lit], b: &[Lit], cin: Lit) -> (Vec<Lit>, Lit) {
        let n = a.len();
        let p: Vec<Lit> = (0..n).map(|i| self.xor(a[i], b[i])).collect();
        let g: Vec<Lit> = (0..n).map(|i| self.and(a[i], b[i])).collect();
        let mut carry = vec![cin];
        if n <= 4 {
            for i in 0..n {
                let t = self.and(p[i], carry[i]);
                let c = self.or(g[i], t);
                carry.push(c);
            }
        } else {
            let (mut gg, mut pp) = (g.clone(), p.clone());
            let mut span = 1;
            while span < n {
                for i in 0..n {
                    if i & span != 0 {
                        let j = (i & !(span - 1)) - 1;
                        let t = self.and(pp[i], gg[j]);
                        gg[i] = self.or(gg[i], t);
                        pp[i] = self.and(pp[i], pp[j]);
                    }
                }
                span *= 2;
            }
            for i in 0..n {
                let t = self.and(pp[i], cin);
                let c = self.or(gg[i], t);
                carry.push(c);
            }
        }
        ((0..n).map(|i| self.xor(p[i], carry[i])).collect(), carry[n])
    }
    pub fn sub(&mut self, a: &[Lit], b: &[Lit]) -> (Vec<Lit>, Lit) {
        let nb: Vec<Lit> = b.iter().map(|x| x ^ 1).collect();
        self.add(a, &nb, T)
    }
    pub fn neg(&mut self, a: &[Lit]) -> Vec<Lit> {
        self.sub(&vec![F; a.len()], a).0
    }
    pub fn eq(&mut self, a: &[Lit], b: &[Lit]) -> Lit {
        let v: Vec<Lit> = a.iter().zip(b).map(|(&x, &y)| self.xor(x, y) ^ 1).collect();
        self.all(&v)
    }
    pub fn lt(&mut self, a: &[Lit], b: &[Lit], signed: bool) -> Lit {
        let (mut a, mut b) = (a.to_vec(), b.to_vec());
        if signed {
            // Flipping the sign bits maps signed order onto unsigned order
            *a.last_mut().unwrap() ^= 1;
            *b.last_mut().unwrap() ^= 1;
        }
        // Comparing with a constant collapses to a few gates in plain logic
        if a.iter().all(|&l| l < 2) || b.iter().all(|&l| l < 2) {
            let nb: Vec<Lit> = b.iter().map(|x| x ^ 1).collect();
            return self.add_soft(&a, &nb, T).1 ^ 1;
        }
        self.sub(&a, &b).1 ^ 1
    }
    pub fn mux_word(&mut self, s: Lit, a: &[Lit], b: &[Lit]) -> Vec<Lit> {
        a.iter().zip(b).map(|(&x, &y)| self.mux(s, x, y)).collect()
    }
    /// Barrel shifter; `fill` enters at the vacated end.
    pub fn shift(&mut self, a: &[Lit], by: &[Lit], left: bool, fill: Lit) -> Vec<Lit> {
        let n = a.len();
        let mut cur = a.to_vec();
        let mut over = F;
        for (k, &s) in by.iter().enumerate() {
            if k >= 31 || (1usize << k) >= n {
                over = self.or(over, s);
                continue;
            }
            let d = 1usize << k;
            let moved: Vec<Lit> = (0..n)
                .map(|i| match left {
                    true if i >= d => cur[i - d],
                    false if i + d < n => cur[i + d],
                    _ => fill,
                })
                .collect();
            cur = self.mux_word(s, &moved, &cur);
        }
        self.mux_word(over, &vec![fill; n], &cur)
    }
    /// Multiplier: carry-save reduction followed by one fast adder.
    pub fn mul(&mut self, a: &[Lit], b: &[Lit]) -> Vec<Lit> {
        let n = a.len();
        let mut cols: Vec<Vec<Lit>> = vec![vec![]; n];
        for i in 0..n {
            for j in 0..n - i {
                let t = self.and(a[i], b[j]);
                if t != F {
                    cols[i + j].push(t);
                }
            }
        }
        while cols.iter().any(|c| c.len() > 2) {
            let mut next: Vec<Vec<Lit>> = vec![vec![]; n + 1];
            for (i, c) in cols.iter().enumerate() {
                for t in c.chunks(3) {
                    if t.len() < 3 {
                        next[i].extend(t);
                        continue;
                    }
                    let x = self.xor(t[0], t[1]);
                    let s = self.xor(x, t[2]);
                    let p = self.and(t[0], t[1]);
                    let q = self.and(x, t[2]);
                    let c = self.or(p, q);
                    next[i].push(s);
                    next[i + 1].push(c);
                }
            }
            next.truncate(n);
            cols = next;
        }
        let row = |k: usize| cols.iter().map(|c| c.get(k).copied().unwrap_or(F)).collect::<Vec<_>>();
        self.add(&row(0), &row(1), F).0
    }
    /// Unsigned restoring division: (quotient, remainder).
    /// Division by zero gives all-ones and the dividend, as in RISC-V.
    pub fn divmod(&mut self, a: &[Lit], b: &[Lit]) -> (Vec<Lit>, Vec<Lit>) {
        let n = a.len();
        let mut wide = b.to_vec();
        wide.push(F);
        let mut r = vec![F; n + 1];
        let mut q = vec![F; n];
        for i in (0..n).rev() {
            r.insert(0, a[i]);
            r.pop();
            let (d, ge) = self.sub(&r, &wide);
            q[i] = ge;
            r = self.mux_word(ge, &d, &r);
        }
        r.pop();
        (q, r)
    }
    /// Selects `words[addr]` with a balanced mux tree; out of range reads 0.
    pub fn select(&mut self, words: &[Vec<Lit>], addr: &[Lit], w: usize) -> Vec<Lit> {
        if words.is_empty() {
            return vec![F; w];
        }
        let mut cur = words.to_vec();
        for (k, &s) in addr.iter().enumerate() {
            if cur.len() == 1 {
                let hi = self.any(&addr[k..]);
                return self.mux_word(hi, &vec![F; w], &cur[0]);
            }
            let zero = vec![F; w];
            let next = cur
                .chunks(2)
                .map(|c| self.mux_word(s, c.get(1).unwrap_or(&zero), &c[0]))
                .collect();
            cur = next;
        }
        cur.swap_remove(0)
    }
}

pub fn constant(val: u128, w: usize) -> Vec<Lit> {
    (0..w).map(|i| if i < 128 { (val >> i & 1) as u32 } else { F }).collect()
}
