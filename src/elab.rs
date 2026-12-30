//! Elaboration: turns the syntax tree into a flat bit-level design by
//! symbolically executing every process.
use crate::aig::*;
use crate::ast::*;
use crate::lexer::*;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

type NetId = usize;
type Word = Vec<Lit>;

#[derive(Clone, Debug)]
pub struct Port {
    pub name: String,
    pub bits: Vec<Lit>,
}

#[derive(Clone, Debug)]
pub struct Ff {
    pub name: String,
    pub q: Lit,
    pub d: Lit,
    pub init: bool,
}

/// One 256x16 block RAM with a registered read port and one write port.
#[derive(Clone, Debug)]
pub struct Ram {
    pub name: String,
    pub raddr: [Lit; 8],
    pub waddr: [Lit; 8],
    pub wdata: [Lit; 16],
    pub we: Lit,
    pub re: Lit,
    pub q: [Lit; 16],
    pub init: Vec<u16>,
}

#[derive(Clone)]
pub struct Design {
    pub top: String,
    pub aig: Aig,
    pub inputs: Vec<Port>,
    pub outputs: Vec<Port>,
    pub ffs: Vec<Ff>,
    pub rams: Vec<Ram>,
    pub clock: Option<String>,
    pub warnings: Vec<String>,
}

struct Net {
    name: String,
    pos: Pos,
    signed: bool,
    lsb: i64,
    down: bool,
    bits: Word,
    init: Vec<bool>,
    driven: Vec<bool>,
    used: bool,
}

struct Site {
    path: Vec<(u32, u32)>,
    cond: Lit,
    addr: Word,
    data: Word,
    pos: Pos,
}

struct Mem {
    name: String,
    width: usize,
    depth: usize,
    base: i64,
    init: Vec<u128>,
    writes: Vec<Site>,
    reads: Vec<(NetId, Lit, Word)>,
    /// Stored words when the memory is built from flip-flops or constants
    words: Option<Vec<Word>>,
    ever_written: bool,
}

#[derive(Clone)]
enum Sym {
    Const(i128, usize, bool),
    Net(NetId),
    Mem(usize),
    Func(Rc<Function>),
}

#[derive(Clone, Default)]
struct Scope {
    prefix: String,
    syms: HashMap<String, Sym>,
}

#[derive(Clone, Default)]
struct Env {
    cur: HashMap<NetId, Word>,
    nb: HashMap<NetId, Word>,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Comb,
    Seq,
    Init,
}

struct Ctx {
    env: Env,
    mode: Mode,
    cond: Lit,
    path: Vec<(u32, u32)>,
    touched: HashMap<NetId, Vec<bool>>,
    /// Names assigned exactly once in the enclosing module
    single: Rc<HashSet<String>>,
}

pub struct Options<'a> {
    pub top: Option<&'a str>,
    pub files: &'a HashMap<String, String>,
}

struct E<'a> {
    mods: &'a [Module],
    files: &'a HashMap<String, String>,
    g: Aig,
    nets: Vec<Net>,
    mems: Vec<Mem>,
    ffs: Vec<Ff>,
    clocks: Vec<(Lit, bool, Pos)>,
    warnings: Vec<String>,
    ifs: u32,
    depth: u32,
    work: u32,
}

pub fn elaborate(mods: &[Module], opt: &Options) -> Res<Design> {
    let top = match opt.top {
        Some(t) => mods
            .iter()
            .find(|m| m.name == t)
            .ok_or(Error { pos: Pos::default(), msg: format!("top module '{t}' not found") })?,
        None => {
            let mut used = HashSet::new();
            fn walk(items: &[Item], used: &mut HashSet<String>) {
                for i in items {
                    match i {
                        Item::Inst { module, .. } => {
                            used.insert(module.clone());
                        }
                        Item::GenFor { body, .. } => walk(body, used),
                        Item::GenIf(_, a, b) => {
                            walk(a, used);
                            walk(b, used);
                        }
                        _ => {}
                    }
                }
            }
            mods.iter().for_each(|m| walk(&m.items, &mut used));
            mods.iter()
                .rev()
                .find(|m| !used.contains(&m.name))
                .ok_or(Error { pos: mods[0].pos, msg: "every module is instantiated by another; no top module".into() })?
        }
    };
    let mut e = E {
        mods,
        files: opt.files,
        g: Aig::new(),
        nets: vec![],
        mems: vec![],
        ffs: vec![],
        clocks: vec![],
        warnings: vec![],
        ifs: 0,
        depth: 0,
        work: 0,
    };
    let scope = e.module(top, String::new(), &[], &Scope::default())?;
    let (mut inputs, mut outputs) = (vec![], vec![]);
    for (name, dir) in &top.ports {
        let Some(Sym::Net(id)) = scope.syms.get(name).cloned() else { continue };
        if *dir == Dir::In {
            let mut bits = vec![];
            for i in 0..e.nets[id].bits.len() {
                let l = e.g.push(Node::Ci);
                e.drive(id, i, l, top.pos)?;
                bits.push(l);
            }
            inputs.push(Port { name: name.clone(), bits });
        } else {
            e.nets[id].used = true;
            outputs.push(Port { name: name.clone(), bits: e.nets[id].bits.clone() });
        }
    }
    let rams = e.finish_mems()?;
    let mut undriven = vec![];
    for n in &e.nets {
        if n.used && n.driven.iter().any(|d| !d) {
            undriven.push(format!("'{}' (line {}) is used but not fully driven; reads as 0", n.name, n.pos.line));
        }
    }
    undriven.truncate(20);
    e.warnings.extend(undriven);
    let raw = Design {
        top: top.name.clone(),
        aig: std::mem::take(&mut e.g),
        inputs,
        outputs,
        ffs: std::mem::take(&mut e.ffs),
        rams,
        clock: None,
        warnings: vec![],
    };
    let names = e.nets.iter().flat_map(|n| n.bits.iter().map(move |b| (b >> 1, n))).collect::<HashMap<_, _>>();
    let mut d = crate::opt::clean(raw, &mut e.clocks, &|n| {
        names.get(&n).map(|n| (n.name.clone(), n.pos)).unwrap_or_default()
    })?;
    if let Some(c) = &d.clock {
        let l = d.inputs.iter().find(|p| &p.name == c).unwrap().bits[0];
        let used = (0..d.aig.nodes.len() as u32).any(|n| {
            let (k, count) = d.aig.kids(n);
            k[..count].iter().any(|x| x & !1 == l)
        });
        if used || crate::opt::roots(&d).iter().any(|r| r & !1 == l) {
            return err(top.pos, format!("clock '{c}' is also used as data, which the clock network cannot do"));
        }
    }
    d.warnings = e.warnings;
    Ok(d)
}

fn sx(v: &[Lit], w: usize, signed: bool) -> Word {
    let mut r = v.to_vec();
    let fill = if signed { *v.last().unwrap_or(&F) } else { F };
    r.resize(w, fill);
    r
}

fn clog2(v: i128) -> i128 {
    let mut r = 0;
    while r < 127 && (1i128 << r) < v {
        r += 1;
    }
    r
}

impl<'a> E<'a> {
    fn tick(&mut self, pos: Pos) -> Res<()> {
        self.work += 1;
        if self.work > 4_000_000 || self.g.nodes.len() > 6_000_000 {
            return err(pos, "design is too large to elaborate");
        }
        Ok(())
    }

    // ---- Constants ----

    fn konst(&mut self, e: &Expr, s: &Scope) -> Res<i128> {
        let (w, sg) = self.width(e, s)?;
        let w = w.max(32);
        let v = self.eval(e, w, sg, s, &Env::default())?;
        if v.iter().any(|&l| l > 1) {
            return err(e.pos, "expression must be constant");
        }
        Ok(word_const(&v, sg))
    }

    fn bounds(&mut self, r: &Range, s: &Scope, pos: Pos, max: i128) -> Res<(i64, i64)> {
        let Some((a, b)) = r else { return Ok((0, 0)) };
        let (a, b) = (self.konst(a, s)?, self.konst(b, s)?);
        if (a - b).abs() >= max || a.abs() > 1 << 40 {
            return err(pos, format!("range [{a}:{b}] is too large"));
        }
        Ok((a as i64, b as i64))
    }

    // ---- Declarations ----

    fn new_net(&mut self, d: &Decl, s: &Scope) -> Res<NetId> {
        let (m, l) = if d.integer { (31, 0) } else { self.bounds(&d.range, s, d.pos, 4096)? };
        let w = (m - l).unsigned_abs() as usize + 1;
        let bits = (0..w).map(|_| self.g.push(Node::Buf(None))).collect();
        self.nets.push(Net {
            name: format!("{}{}", s.prefix, d.name),
            pos: d.pos,
            signed: d.signed,
            lsb: l,
            down: m >= l,
            bits,
            init: vec![false; w],
            driven: vec![false; w],
            used: false,
        });
        Ok(self.nets.len() - 1)
    }

    fn drive(&mut self, id: NetId, bit: usize, l: Lit, pos: Pos) -> Res<()> {
        let n = &mut self.nets[id];
        if n.driven[bit] {
            return err(pos, format!("'{}' bit {} has more than one driver", n.name, bit));
        }
        n.driven[bit] = true;
        self.g.nodes[(n.bits[bit] >> 1) as usize] = Node::Buf(Some(l));
        Ok(())
    }

    fn module(
        &mut self,
        m: &Module,
        prefix: String,
        params: &[(Option<String>, i128)],
        _parent: &Scope,
    ) -> Res<Scope> {
        self.depth += 1;
        if self.depth > 40 {
            return err(m.pos, format!("module '{}' is instantiated recursively", m.name));
        }
        let mut s = Scope { prefix, syms: HashMap::new() };
        for (i, (n, v)) in params.iter().enumerate() {
            let formal: Vec<&Param> = m
                .items
                .iter()
                .filter_map(|x| match x {
                    Item::Param(p) if !p.local => Some(p),
                    _ => None,
                })
                .collect();
            let p = match n {
                Some(n) => formal.iter().find(|p| &p.name == n),
                None => formal.get(i),
            };
            match p {
                Some(p) => s.syms.insert(format!("#{}", p.name), Sym::Const(*v, 32, true)),
                None => return err(m.pos, format!("module '{}' has no matching parameter", m.name)),
            };
        }
        let mut single = HashMap::new();
        count_items(&m.items, &mut single);
        let single = Rc::new(single.into_iter().filter(|x| x.1 == 1).map(|x| x.0).collect());
        self.items(&m.items, &mut s, &single)?;
        self.depth -= 1;
        Ok(s)
    }

    fn items(&mut self, items: &[Item], s: &mut Scope, single: &Rc<HashSet<String>>) -> Res<()> {
        // Declarations first, so processes may refer to later names
        for it in items {
            match it {
                Item::Param(p) => {
                    let over = s.syms.remove(&format!("#{}", p.name));
                    let (mut w, mut sg) = self.width(&p.value, s)?;
                    let mut v = match over {
                        Some(Sym::Const(v, ..)) if !p.local => v,
                        _ => self.konst(&p.value, s)?,
                    };
                    if p.range.is_some() {
                        let (a, b) = self.bounds(&p.range, s, p.pos, 128)?;
                        w = (a - b).unsigned_abs() as usize + 1;
                        sg = p.signed;
                        v = word_const(&constant(v as u128, w), sg);
                    }
                    self.define(s, &p.name, Sym::Const(v, w.min(128), sg), p.pos)?;
                }
                Item::Decl(d) => {
                    if d.mem.is_some() {
                        let (a, b) = self.bounds(&d.mem, s, d.pos, 1 << 16)?;
                        let (m, l) = self.bounds(&d.range, s, d.pos, 128)?;
                        let depth = (a - b).unsigned_abs() as usize + 1;
                        self.mems.push(Mem {
                            name: format!("{}{}", s.prefix, d.name),
                            width: (m - l).unsigned_abs() as usize + 1,
                            depth,
                            base: a.min(b),
                            init: vec![0; depth],
                            writes: vec![],
                            reads: vec![],
                            words: None,
                            ever_written: false,
                        });
                        self.define(s, &d.name, Sym::Mem(self.mems.len() - 1), d.pos)?;
                    } else {
                        let id = self.new_net(d, s)?;
                        self.define(s, &d.name, Sym::Net(id), d.pos)?;
                    }
                }
                Item::Func(f) => {
                    s.syms.insert(f.name.clone(), Sym::Func(Rc::new(f.clone())));
                }
                _ => {}
            }
        }
        for it in items {
            if let Item::Initial(st) = it {
                let mut c = Ctx {
                    env: Env::default(),
                    mode: Mode::Init,
                    cond: T,
                    path: vec![],
                    touched: HashMap::new(),
                    single: single.clone(),
                };
                self.stmt(st, s, &mut c)?;
                for (id, v) in c.env.cur {
                    for (i, l) in v.iter().enumerate() {
                        if c.touched.get(&id).is_some_and(|t| t[i]) {
                            if *l > 1 {
                                return err(st.pos, format!("initial value of '{}' is not constant", self.nets[id].name));
                            }
                            self.nets[id].init[i] = *l == T;
                        }
                    }
                }
            }
            if let Item::Seq(_, _, st) = it {
                self.note_writes(st, s);
            }
        }
        for it in items {
            match it {
                Item::Decl(Decl { name, init: Some(e), reg, pos, .. }) => {
                    let Some(Sym::Net(id)) = s.syms.get(name).cloned() else {
                        return err(*pos, "memories cannot have an initialiser; use an initial block");
                    };
                    let n = self.nets[id].bits.len();
                    let v = self.assign_value(e, n, s, &Env::default())?;
                    for (i, &l) in v.iter().enumerate() {
                        if *reg {
                            if l > 1 {
                                return err(*pos, "register initial value must be constant");
                            }
                            self.nets[id].init[i] = l == T;
                        } else {
                            self.drive(id, i, l, *pos)?;
                        }
                    }
                }
                Item::Assign(l, r) => {
                    let mut c = self.ctx(Mode::Comb, single);
                    let st = St::Assign { lhs: l.clone(), rhs: r.clone(), blocking: true };
                    self.stmt(&Stmt { k: st, pos: l.pos }, s, &mut c)?;
                    self.commit(c, l.pos)?;
                }
                Item::Comb(st) => {
                    let mut c = self.ctx(Mode::Comb, single);
                    self.stmt(st, s, &mut c)?;
                    self.commit(c, st.pos)?;
                }
                Item::Seq(clk, pose, st) => {
                    let clk = match s.syms.get(clk) {
                        Some(Sym::Net(id)) if self.nets[*id].bits.len() == 1 => self.nets[*id].bits[0],
                        _ => return err(st.pos, format!("clock '{clk}' must be a declared 1-bit signal")),
                    };
                    self.clocks.push((clk, *pose, st.pos));
                    let mut c = self.ctx(Mode::Seq, single);
                    self.stmt(st, s, &mut c)?;
                    self.commit(c, st.pos)?;
                }
                Item::GenFor { var, init, cond, step, label, body } => {
                    let mut v = self.konst(init, s)?;
                    let mut n = 0;
                    let shadow = s.syms.get(var).cloned();
                    loop {
                        s.syms.insert(var.clone(), Sym::Const(v, 32, true));
                        if self.konst(cond, s)? == 0 {
                            break;
                        }
                        let label = if label.is_empty() { "gen" } else { label };
                        let mut inner = s.clone();
                        inner.prefix = format!("{}{label}[{v}].", s.prefix);
                        self.items(body, &mut inner, single)?;
                        v = self.konst(step, s)?;
                        n += 1;
                        if n > 4096 {
                            return err(cond.pos, "generate loop runs more than 4096 times");
                        }
                    }
                    match shadow {
                        Some(x) => s.syms.insert(var.clone(), x),
                        None => s.syms.remove(var),
                    };
                }
                Item::GenIf(c, a, b) => {
                    let v = self.konst(c, s)?;
                    let mut inner = s.clone();
                    self.items(if v != 0 { a } else { b }, &mut inner, single)?;
                }
                Item::Inst { module, name, pos, params, conns } => {
                    self.instance(module, name, *pos, params, conns, s)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn define(&mut self, s: &mut Scope, name: &str, sym: Sym, pos: Pos) -> Res<()> {
        // Inside generate blocks an inner name may shadow an outer one
        if let Some(old) = s.syms.get(name) {
            let same = match old {
                Sym::Net(id) => self.nets[*id].name == format!("{}{name}", s.prefix),
                Sym::Mem(id) => self.mems[*id].name == format!("{}{name}", s.prefix),
                _ => !s.prefix.ends_with("].") && !name.is_empty(),
            };
            if same {
                return err(pos, format!("'{name}' is declared twice"));
            }
        }
        s.syms.insert(name.into(), sym);
        Ok(())
    }

    fn ctx(&self, mode: Mode, single: &Rc<HashSet<String>>) -> Ctx {
        Ctx {
            env: Env::default(),
            mode,
            cond: T,
            path: vec![],
            touched: HashMap::new(),
            single: single.clone(),
        }
    }

    fn commit(&mut self, c: Ctx, pos: Pos) -> Res<()> {
        let mut ids: Vec<_> = c.touched.iter().collect();
        ids.sort_by_key(|x| *x.0);
        for (&id, mask) in ids {
            let v = c.env.nb.get(&id).or(c.env.cur.get(&id)).cloned().unwrap_or_default();
            for i in 0..mask.len() {
                if !mask[i] {
                    continue;
                }
                if c.mode == Mode::Seq {
                    let q = self.g.push(Node::Ci);
                    let n = &self.nets[id];
                    let name = if mask.len() == 1 { n.name.clone() } else { format!("{}[{}]", n.name, i) };
                    let ff = Ff { name, q, d: v[i], init: n.init[i] };
                    self.ffs.push(ff);
                    self.drive(id, i, q, pos)?;
                } else {
                    self.drive(id, i, v[i], pos)?;
                }
            }
        }
        Ok(())
    }

    fn instance(
        &mut self,
        module: &str,
        name: &str,
        pos: Pos,
        params: &[(Option<String>, Expr)],
        conns: &[(Option<String>, Option<Expr>)],
        s: &mut Scope,
    ) -> Res<()> {
        let mods = self.mods;
        let Some(m) = mods.iter().find(|m| m.name == module) else {
            return err(pos, format!("module '{module}' is not defined"));
        };
        let mut ps = vec![];
        for (n, e) in params {
            ps.push((n.clone(), self.konst(e, s)?));
        }
        let inner = self.module(m, format!("{}{name}.", s.prefix), &ps, s)?;
        let mut seen = HashSet::new();
        for (i, (n, e)) in conns.iter().enumerate() {
            let port = match n {
                Some(n) => m.ports.iter().find(|p| &p.0 == n),
                None => m.ports.get(i),
            };
            let Some((pname, dir)) = port else {
                let n = n.clone().unwrap_or(format!("#{i}"));
                return err(pos, format!("module '{module}' has no port '{n}'"));
            };
            if !seen.insert(pname.clone()) {
                return err(pos, format!("port '{pname}' is connected twice"));
            }
            let Some(e) = e else { continue };
            let Some(Sym::Net(id)) = inner.syms.get(pname).cloned() else { continue };
            let w = self.nets[id].bits.len();
            if *dir == Dir::In {
                let v = self.assign_value(e, w, s, &Env::default())?;
                for (i, l) in v.into_iter().enumerate() {
                    self.drive(id, i, l, pos)?;
                }
            } else {
                self.nets[id].used = true;
                let v = sx(&self.nets[id].bits.clone(), self.lhs_width(e, s)?, false);
                let single = Rc::new(HashSet::new());
                let mut c = self.ctx(Mode::Comb, &single);
                self.write(e, v, true, s, &mut c)?;
                self.commit(c, pos)?;
            }
        }
        for (p, dir) in &m.ports {
            if *dir == Dir::In && !seen.contains(p) {
                self.warnings.push(format!("line {}: input '{p}' of '{name}' is not connected", pos.line));
            }
        }
        Ok(())
    }

    // ---- Statements ----

    fn note_writes(&mut self, st: &Stmt, s: &Scope) {
        each_assign(st, &mut |l| {
            if let Ex::Index(b, _) | Ex::Range(b, ..) | Ex::Slice(b, ..) = &l.k {
                let mut b = b;
                while let Ex::Index(x, _) = &b.k {
                    b = x;
                }
                if let Ex::Id(n) = &b.k {
                    if let Some(Sym::Mem(m)) = s.syms.get(n) {
                        self.mems[*m].ever_written = true;
                    }
                }
            }
        });
    }

    fn branch(
        &mut self,
        cond: Lit,
        s: &mut Scope,
        c: &mut Ctx,
        a: &mut dyn FnMut(&mut Self, &mut Scope, &mut Ctx) -> Res<()>,
        b: &mut dyn FnMut(&mut Self, &mut Scope, &mut Ctx) -> Res<()>,
    ) -> Res<()> {
        if cond == T {
            return a(self, s, c);
        }
        if cond == F {
            return b(self, s, c);
        }
        self.ifs += 1;
        let id = self.ifs;
        let (env0, cond0) = (c.env.clone(), c.cond);
        c.cond = self.g.and(cond0, cond);
        c.path.push((id, 1));
        a(self, s, c)?;
        c.path.pop();
        let ta = std::mem::replace(&mut c.env, env0.clone());
        c.cond = self.g.and(cond0, cond ^ 1);
        c.path.push((id, 0));
        b(self, s, c)?;
        c.path.pop();
        c.cond = cond0;
        let tb = std::mem::take(&mut c.env);
        let mut out = Env::default();
        for (x, y, z, o) in [
            (&ta.cur, &tb.cur, &env0.cur, &mut out.cur),
            (&ta.nb, &tb.nb, &env0.nb, &mut out.nb),
        ] {
            let mut keys: Vec<NetId> = x.keys().chain(y.keys()).copied().collect();
            keys.sort_unstable();
            keys.dedup();
            for k in keys {
                let base = z.get(&k).unwrap_or(&self.nets[k].bits);
                let (p, q) = (x.get(&k).unwrap_or(base).clone(), y.get(&k).unwrap_or(base).clone());
                o.insert(k, self.g.mux_word(cond, &p, &q));
            }
        }
        c.env = out;
        Ok(())
    }

    fn stmt(&mut self, st: &Stmt, s: &mut Scope, c: &mut Ctx) -> Res<()> {
        self.tick(st.pos)?;
        match &st.k {
            St::Null => Ok(()),
            St::Block(v) => v.iter().try_for_each(|x| self.stmt(x, s, c)),
            St::If(e, a, b) => {
                let l = self.truth(e, s, &c.env)?;
                self.branch(l, s, c, &mut |z, s, c| z.stmt(a, s, c), &mut |z, s, c| z.stmt(b, s, c))
            }
            St::Case(kind, sel, arms, def) => {
                let (mut w, mut sg) = self.width(sel, s)?;
                let own = w;
                for (ls, _) in arms {
                    for l in ls {
                        let (a, b) = self.width(l, s)?;
                        w = w.max(a);
                        sg &= b;
                    }
                }
                let v = self.eval(sel, w, sg, s, &c.env)?;
                let mut conds = vec![];
                let mut covered = HashSet::new();
                for (ls, _) in arms {
                    let mut any = vec![];
                    for l in ls {
                        let dc = match &l.k {
                            Ex::Num { dontcare, .. } if *kind == CaseKind::Wild => *dontcare,
                            _ => 0,
                        };
                        let k = self.eval(l, w, sg, s, &c.env)?;
                        let sign = if sg && own > 0 { k[own - 1] } else { F };
                        let fits = k[own..].iter().all(|&l| l == sign);
                        if dc == 0 && fits && k.iter().all(|&l| l < 2) {
                            covered.insert(k.clone());
                        }
                        let keep = |i: &usize| *i >= 128 || dc >> i & 1 == 0;
                        let a: Word = (0..w).filter(keep).map(|i| v[i]).collect();
                        let b: Word = (0..w).filter(keep).map(|i| k[i]).collect();
                        any.push(self.g.eq(&a, &b));
                    }
                    conds.push(self.g.any(&any));
                }
                // When every value is listed the last arm acts as the default,
                // so a complete case never infers a latch.
                if def.is_none() && own < 16 && covered.len() == 1 << own {
                    if let Some(l) = conds.last_mut() {
                        *l = T;
                    }
                }
                self.arms(&conds, arms, def.as_deref(), s, c)
            }
            St::For { var, init, cond, step, body } => {
                let shadow = s.syms.get(var).cloned();
                let mut v = self.konst(init, s)?;
                let mut n = 0;
                loop {
                    s.syms.insert(var.clone(), Sym::Const(v, 32, true));
                    if self.konst(cond, s)? == 0 {
                        break;
                    }
                    self.stmt(body, s, c)?;
                    v = self.konst(step, s)?;
                    n += 1;
                    if n > 65536 {
                        return err(st.pos, "for loop runs more than 65536 times");
                    }
                }
                match shadow {
                    Some(x) => s.syms.insert(var.clone(), x),
                    None => s.syms.remove(var),
                };
                Ok(())
            }
            St::ReadMem { hex, file, mem } => {
                if c.mode != Mode::Init {
                    return err(st.pos, "$readmem is only allowed in an initial block");
                }
                let Some(Sym::Mem(m)) = s.syms.get(mem).cloned() else {
                    return err(st.pos, format!("'{mem}' is not a memory"));
                };
                let files = self.files;
                let Some(text) = files.get(file) else {
                    return err(st.pos, format!("file '{file}' was not provided"));
                };
                let mut a = 0;
                for line in text.lines() {
                    for t in line.split("//").next().unwrap().split_whitespace() {
                        let radix = if *hex { 16 } else { 2 };
                        if let Some(x) = t.strip_prefix('@') {
                            a = usize::from_str_radix(x, 16)
                                .or(err(st.pos, format!("bad address '{t}' in '{file}'")))?;
                            continue;
                        }
                        let v = u128::from_str_radix(&t.replace('_', ""), radix)
                            .or(err(st.pos, format!("bad value '{t}' in '{file}'")))?;
                        let Some(slot) = self.mems[m].init.get_mut(a) else {
                            return err(st.pos, format!("'{file}' has more words than '{mem}'"));
                        };
                        *slot = v;
                        a += 1;
                    }
                }
                Ok(())
            }
            St::Assign { lhs, rhs, blocking } => {
                if c.mode == Mode::Seq && !blocking {
                    if let (Ex::Id(q), Ex::Index(m, a)) = (&lhs.k, &rhs.k) {
                        if let (Some(Sym::Net(q_id)), Ex::Id(mn), true) =
                            (s.syms.get(q).cloned(), &m.k, c.single.contains(q))
                        {
                            if let Some(Sym::Mem(mid)) = s.syms.get(mn).cloned() {
                                let plain = self.nets[q_id].bits.len() == self.mems[mid].width
                                    && self.nets[q_id].init.iter().all(|x| !x)
                                    && self.mems[mid].width * self.mems[mid].depth >= 128;
                                if plain {
                                    let addr = self.mem_addr(mid, a, s, &c.env)?;
                                    self.mems[mid].reads.push((q_id, c.cond, addr));
                                    return Ok(());
                                }
                            }
                        }
                    }
                }
                let w = self.lhs_width(lhs, s)?;
                let v = self.assign_value(rhs, w, s, &c.env)?;
                self.write(lhs, v, *blocking, s, c)
            }
        }
    }

    fn arms(
        &mut self,
        conds: &[Lit],
        arms: &[(Vec<Expr>, Stmt)],
        def: Option<&Stmt>,
        s: &mut Scope,
        c: &mut Ctx,
    ) -> Res<()> {
        let Some((first, rest)) = conds.split_first() else {
            return def.map_or(Ok(()), |d| self.stmt(d, s, c));
        };
        self.branch(
            *first,
            s,
            c,
            &mut |z, s, c| z.stmt(&arms[0].1, s, c),
            &mut |z, s, c| z.arms(rest, &arms[1..], def, s, c),
        )
    }

    fn lhs_width(&mut self, e: &Expr, s: &Scope) -> Res<usize> {
        if let Ex::Concat(v) = &e.k {
            let mut n = 0;
            for x in v {
                n += self.lhs_width(x, s)?;
            }
            return Ok(n);
        }
        Ok(self.width(e, s)?.0)
    }

    fn write(&mut self, l: &Expr, v: Word, blocking: bool, s: &Scope, c: &mut Ctx) -> Res<()> {
        if let Ex::Concat(parts) = &l.k {
            let mut hi = v.len();
            for p in parts {
                let w = self.lhs_width(p, s)?;
                self.write(p, v[hi - w..hi].to_vec(), blocking, s, c)?;
                hi -= w;
            }
            return Ok(());
        }
        let (base, name) = match &l.k {
            Ex::Id(n) => (None, n),
            Ex::Index(b, _) | Ex::Range(b, ..) | Ex::Slice(b, ..) => match &b.k {
                Ex::Id(n) => (Some(b), n),
                _ => return err(l.pos, "writing part of a memory word is not supported; split the memory into lanes"),
            },
            _ => return err(l.pos, "cannot assign to this expression"),
        };
        match s.syms.get(name).cloned() {
            Some(Sym::Net(id)) => {
                let w = self.nets[id].bits.len();
                let env = if blocking || c.mode == Mode::Init { &c.env.cur } else { &c.env.nb };
                let old = env.get(&id).or(c.env.cur.get(&id)).unwrap_or(&self.nets[id].bits).clone();
                let mut new = old.clone();
                let mut mask = vec![false; w];
                if base.is_none() {
                    new = v;
                    mask = vec![true; w];
                } else {
                    let (lo, n) = self.select_range(l, id, s, &c.env)?;
                    match lo {
                        Lo::Const(lo) => {
                            for i in 0..n {
                                let k = lo + i as i64;
                                if k < 0 || k >= w as i64 {
                                    return err(l.pos, format!("index is outside '{name}'"));
                                }
                                new[k as usize] = v[i];
                                mask[k as usize] = true;
                            }
                        }
                        Lo::Var(a, below) => {
                            for k in 0..w {
                                for i in 0..n.min(k + below + 1) {
                                    let at = k + below - i;
                                    if a.len() < 64 && at >> a.len() != 0 {
                                        continue;
                                    }
                                    let at = constant(at as u128, a.len());
                                    let hit = self.g.eq(&a, &at);
                                    new[k] = self.g.mux(hit, v[i], new[k]);
                                }
                                mask[k] = true;
                            }
                        }
                    }
                }
                let t = c.touched.entry(id).or_insert_with(|| vec![false; w]);
                t.iter_mut().zip(&mask).for_each(|(a, b)| *a |= b);
                if blocking || c.mode == Mode::Init {
                    c.env.cur.insert(id, new);
                } else {
                    c.env.nb.insert(id, new);
                }
                Ok(())
            }
            Some(Sym::Mem(m)) => {
                let Ex::Index(_, a) = &l.k else {
                    return err(l.pos, "memories can only be written one word at a time");
                };
                let addr = self.mem_addr(m, a, s, &c.env)?;
                match c.mode {
                    Mode::Comb => err(l.pos, format!("memory '{name}' must be written in a clocked process")),
                    Mode::Init => {
                        if addr.iter().chain(&v).any(|&x| x > 1) {
                            return err(l.pos, "initial memory contents must be constant");
                        }
                        let a = word_const(&addr, false) as usize;
                        match self.mems[m].init.get_mut(a) {
                            Some(x) => *x = word_const(&v, false) as u128,
                            None => return err(l.pos, format!("address is outside '{name}'")),
                        }
                        Ok(())
                    }
                    Mode::Seq => {
                        if blocking {
                            return err(l.pos, "use '<=' to write a memory");
                        }
                        let (path, cond) = (c.path.clone(), c.cond);
                        self.mems[m].writes.push(Site { path, cond, addr, data: v, pos: l.pos });
                        Ok(())
                    }
                }
            }
            Some(_) => err(l.pos, format!("'{name}' cannot be assigned")),
            None => err(l.pos, format!("'{name}' is not declared")),
        }
    }

    // ---- Expressions ----

    fn truth(&mut self, e: &Expr, s: &Scope, env: &Env) -> Res<Lit> {
        let (w, sg) = self.width(e, s)?;
        let v = self.eval(e, w, sg, s, env)?;
        Ok(self.g.any(&v))
    }

    fn assign_value(&mut self, e: &Expr, w: usize, s: &Scope, env: &Env) -> Res<Word> {
        let (ew, sg) = self.width(e, s)?;
        let mut v = self.eval(e, ew.max(w), sg, s, env)?;
        v.truncate(w);
        Ok(v)
    }

    fn mem_addr(&mut self, m: usize, a: &Expr, s: &Scope, env: &Env) -> Res<Word> {
        let (w, sg) = self.width(a, s)?;
        let base = self.mems[m].base;
        let need = clog2(self.mems[m].depth as i128) as usize;
        let mut v = self.eval(a, w, sg, s, env)?;
        if base != 0 {
            v = sx(&v, w.max(40), sg);
            let k = constant(base as i128 as u128, v.len());
            v = self.g.sub(&v, &k).0;
        }
        if v.len() > need && v.iter().any(|&l| l > 1) {
            v.truncate(need.max(1));
        }
        Ok(v)
    }

    /// Resolves a select on a net to a starting bit position and a width.
    fn select_range(&mut self, e: &Expr, id: NetId, s: &Scope, env: &Env) -> Res<(Lo, usize)> {
        let (lsb, down) = (self.nets[id].lsb, self.nets[id].down);
        let to_bit = |i: i128| if down { i as i64 - lsb } else { lsb - i as i64 };
        let (idx, w, up) = match &e.k {
            Ex::Range(_, a, b) => {
                let (a, b) = (self.konst(a, s)?, self.konst(b, s)?);
                let (p, q) = (to_bit(a), to_bit(b));
                if p < q {
                    return err(e.pos, format!("part-select [{a}:{b}] is reversed"));
                }
                return Ok((Lo::Const(q), (p - q) as usize + 1));
            }
            Ex::Index(_, i) => (i, 1, true),
            Ex::Slice(_, i, w, up) => (i, self.slice_width(w, s)?, *up),
            _ => return err(e.pos, "bad select"),
        };
        let (iw, sg) = self.width(idx, s)?;
        // The index is self-determined; only its result is extended
        let mut v = self.eval(idx, iw, sg, s, env)?;
        let iw = if lsb != 0 || !up || !down || sg { iw.max(16) + 1 } else { iw };
        v = sx(&v, iw, sg);
        if !down {
            let k = constant(lsb as i128 as u128, iw);
            v = self.g.sub(&k, &v).0;
        } else if lsb != 0 {
            let k = constant(lsb as i128 as u128, iw);
            v = self.g.sub(&v, &k).0;
        }
        // Ascending ranges count the other way
        if up != down {
            let k = constant(w as u128 - 1, iw);
            v = self.g.sub(&v, &k).0;
        }
        if v.iter().all(|&l| l < 2) {
            let signed = iw > 16 && (lsb != 0 || !up || !down || sg);
            return Ok((Lo::Const(word_const(&v, signed) as i64), w));
        }
        // A slice may start below bit 0 and still overlap the vector, so
        // offset the index to keep it non-negative in that case.
        let below = if lsb != 0 || !up || !down || sg { w - 1 } else { 0 };
        let k = constant(below as u128, v.len());
        let v = if below > 0 { self.g.add(&v, &k, F).0 } else { v };
        Ok((Lo::Var(v, below), w))
    }

    fn slice_width(&mut self, w: &Expr, s: &Scope) -> Res<usize> {
        let v = self.konst(w, s)?;
        if !(1..=4096).contains(&v) {
            return err(w.pos, "slice width must be between 1 and 4096");
        }
        Ok(v as usize)
    }

    /// Self-determined width and signedness (IEEE 1364 section 5.4).
    fn width(&mut self, e: &Expr, s: &Scope) -> Res<(usize, bool)> {
        Ok(match &e.k {
            Ex::Num { width, signed, val, .. } => {
                let min = 128 - val.leading_zeros() as usize + *signed as usize;
                (width.map_or(min.max(32), |w| w as usize), *signed)
            }
            Ex::Id(n) => match s.syms.get(n) {
                Some(Sym::Const(_, w, sg)) => (*w, *sg),
                Some(Sym::Net(id)) => (self.nets[*id].bits.len(), self.nets[*id].signed),
                Some(Sym::Mem(_)) => return err(e.pos, format!("memory '{n}' must be indexed")),
                Some(Sym::Func(_)) => return err(e.pos, format!("function '{n}' must be called")),
                None => return err(e.pos, format!("'{n}' is not declared")),
            },
            Ex::Index(b, _) => match &b.k {
                Ex::Id(n) => match s.syms.get(n) {
                    Some(Sym::Mem(m)) => (self.mems[*m].width, false),
                    _ => {
                        self.width(b, s)?;
                        (1, false)
                    }
                },
                _ => {
                    self.width(b, s)?;
                    (1, false)
                }
            },
            Ex::Range(b, x, y) => {
                self.width(b, s)?;
                let (x, y) = (self.konst(x, s)?, self.konst(y, s)?);
                let w = (x - y).unsigned_abs() as usize + 1;
                if w > 4096 {
                    return err(e.pos, "part-select is too wide");
                }
                (w, false)
            }
            Ex::Slice(b, _, w, _) => {
                self.width(b, s)?;
                (self.slice_width(w, s)?, false)
            }
            Ex::Un(op, a) => match op {
                Un::Not | Un::Neg | Un::Plus => self.width(a, s)?,
                _ => (1, false),
            },
            Ex::Bin(op, a, b) => {
                let (aw, asg) = self.width(a, s)?;
                match op {
                    Bin::Shl | Bin::Shr | Bin::AShr | Bin::Pow => (aw, asg),
                    Bin::LAnd | Bin::LOr | Bin::Eq | Bin::Ne | Bin::Lt | Bin::Le | Bin::Gt | Bin::Ge => (1, false),
                    _ => {
                        let (bw, bsg) = self.width(b, s)?;
                        (aw.max(bw), asg && bsg)
                    }
                }
            }
            Ex::Cond(_, a, b) => {
                let ((aw, asg), (bw, bsg)) = (self.width(a, s)?, self.width(b, s)?);
                (aw.max(bw), asg && bsg)
            }
            Ex::Concat(v) => {
                let mut n = 0;
                for x in v {
                    if let Ex::Num { width: None, .. } = x.k {
                        return err(x.pos, "numbers inside {} need an explicit width");
                    }
                    n += self.width(x, s)?.0;
                }
                (n, false)
            }
            Ex::Repl(n, v) => {
                let n = self.konst(n, s)?;
                if !(1..=4096).contains(&n) {
                    return err(e.pos, "replication count must be between 1 and 4096");
                }
                let mut w = 0;
                for x in v {
                    w += self.width(x, s)?.0;
                }
                if w * n as usize > 65536 {
                    return err(e.pos, "replication is too wide");
                }
                (w * n as usize, false)
            }
            Ex::Cast(sg, a) => (self.width(a, s)?.0, *sg),
            Ex::Clog2(_) => (32, true),
            Ex::Call(n, _) => match s.syms.get(n).cloned() {
                Some(Sym::Func(f)) => {
                    let (a, b) = self.bounds(&f.range, s, e.pos, 4096)?;
                    ((a - b).unsigned_abs() as usize + 1, f.signed)
                }
                _ => return err(e.pos, format!("function '{n}' is not declared")),
            },
        })
    }

    /// Evaluates `e` in a context of width `w` and signedness `sg`.
    fn eval(&mut self, e: &Expr, w: usize, sg: bool, s: &Scope, env: &Env) -> Res<Word> {
        self.tick(e.pos)?;
        let one = |l: Lit| sx(&[l], w, false);
        Ok(match &e.k {
            Ex::Num { val, .. } => {
                let (n, own) = self.width(e, s)?;
                sx(&constant(*val, n), w, sg && own)
            }
            Ex::Id(n) => match s.syms.get(n).cloned() {
                Some(Sym::Const(v, cw, _)) => sx(&constant(v as u128, cw), w, sg),
                Some(Sym::Net(id)) => sx(&self.read(id, env), w, sg),
                _ => return self.width(e, s).map(|_| vec![]),
            },
            Ex::Index(b, i) => {
                if let Ex::Id(n) = &b.k {
                    if let Some(Sym::Mem(m)) = s.syms.get(n).cloned() {
                        let a = self.mem_addr(m, i, s, env)?;
                        let words = self.mem_words(m);
                        let mw = self.mems[m].width;
                        let v = if a.iter().all(|&l| l < 2) {
                            let k = word_const(&a, false) as usize;
                            words.get(k).cloned().unwrap_or(vec![F; mw])
                        } else {
                            self.g.select(&words, &a, mw)
                        };
                        return Ok(sx(&v, w, false));
                    }
                }
                sx(&self.part(e, b, s, env)?, w, false)
            }
            Ex::Range(b, ..) | Ex::Slice(b, ..) => sx(&self.part(e, b, s, env)?, w, false),
            Ex::Un(op, a) => match op {
                Un::Not => self.eval(a, w, sg, s, env)?.iter().map(|l| l ^ 1).collect(),
                Un::Plus => self.eval(a, w, sg, s, env)?,
                Un::Neg => {
                    let v = self.eval(a, w, sg, s, env)?;
                    self.g.neg(&v)
                }
                _ => {
                    let (aw, asg) = self.width(a, s)?;
                    let v = self.eval(a, aw, asg, s, env)?;
                    one(match op {
                        Un::LNot | Un::RNor => self.g.any(&v) ^ 1,
                        Un::ROr => self.g.any(&v),
                        Un::RAnd => self.g.all(&v),
                        Un::RNand => self.g.all(&v) ^ 1,
                        Un::RXor => self.g.parity(&v),
                        _ => self.g.parity(&v) ^ 1,
                    })
                }
            },
            Ex::Bin(op, a, b) => match op {
                Bin::LAnd | Bin::LOr => {
                    let (x, y) = (self.truth(a, s, env)?, self.truth(b, s, env)?);
                    one(if *op == Bin::LAnd { self.g.and(x, y) } else { self.g.or(x, y) })
                }
                Bin::Eq | Bin::Ne | Bin::Lt | Bin::Le | Bin::Gt | Bin::Ge => {
                    let ((aw, asg), (bw, bsg)) = (self.width(a, s)?, self.width(b, s)?);
                    let (cw, cs) = (aw.max(bw), asg && bsg);
                    let x = self.eval(a, cw, cs, s, env)?;
                    let y = self.eval(b, cw, cs, s, env)?;
                    one(match op {
                        Bin::Eq => self.g.eq(&x, &y),
                        Bin::Ne => self.g.eq(&x, &y) ^ 1,
                        Bin::Lt => self.g.lt(&x, &y, cs),
                        Bin::Ge => self.g.lt(&x, &y, cs) ^ 1,
                        Bin::Gt => self.g.lt(&y, &x, cs),
                        _ => self.g.lt(&y, &x, cs) ^ 1,
                    })
                }
                Bin::Shl | Bin::Shr | Bin::AShr => {
                    let x = self.eval(a, w, sg, s, env)?;
                    let (bw, bsg) = self.width(b, s)?;
                    let y = self.eval(b, bw, bsg, s, env)?;
                    let fill = if *op == Bin::AShr && sg { x[w - 1] } else { F };
                    self.g.shift(&x, &y, *op == Bin::Shl, fill)
                }
                Bin::Pow => {
                    let (x, y) = (self.konst(a, s)?, self.konst(b, s)?);
                    let v = u32::try_from(y).ok().and_then(|y| x.checked_pow(y));
                    match v {
                        Some(v) => constant(v as u128, w),
                        None => return err(e.pos, "power is out of range"),
                    }
                }
                _ => {
                    let x = self.eval(a, w, sg, s, env)?;
                    let y = self.eval(b, w, sg, s, env)?;
                    match op {
                        Bin::Add => self.g.add(&x, &y, F).0,
                        Bin::Sub => self.g.sub(&x, &y).0,
                        Bin::And => x.iter().zip(&y).map(|(&p, &q)| self.g.and(p, q)).collect(),
                        Bin::Or => x.iter().zip(&y).map(|(&p, &q)| self.g.or(p, q)).collect(),
                        Bin::Xor => x.iter().zip(&y).map(|(&p, &q)| self.g.xor(p, q)).collect(),
                        Bin::Xnor => x.iter().zip(&y).map(|(&p, &q)| self.g.xor(p, q) ^ 1).collect(),
                        Bin::Mul => self.g.mul(&x, &y),
                        _ => self.divide(&x, &y, sg, *op == Bin::Div),
                    }
                }
            },
            Ex::Cond(c, a, b) => {
                let l = self.truth(c, s, env)?;
                let x = self.eval(a, w, sg, s, env)?;
                let y = self.eval(b, w, sg, s, env)?;
                self.g.mux_word(l, &x, &y)
            }
            Ex::Concat(v) => sx(&self.concat(v, s, env)?, w, false),
            Ex::Repl(..) => {
                let Ex::Repl(_, v) = &e.k else { unreachable!() };
                let total = self.width(e, s)?.0;
                let part = self.concat(v, s, env)?;
                let all: Word = part.iter().copied().cycle().take(total).collect();
                sx(&all, w, false)
            }
            Ex::Cast(own, a) => {
                let (aw, _) = self.width(a, s)?;
                let (_, asg) = self.width(a, s)?;
                let v = self.eval(a, aw, asg, s, env)?;
                sx(&v, w, *own && sg)
            }
            Ex::Clog2(a) => constant(clog2(self.konst(a, s)?) as u128, w),
            Ex::Call(n, args) => {
                let (fw, fsg) = self.width(e, s)?;
                let Some(Sym::Func(f)) = s.syms.get(n).cloned() else { unreachable!() };
                sx(&self.call(&f, args, fw, e.pos, s, env)?, w, sg && fsg)
            }
        })
    }

    fn divide(&mut self, x: &[Lit], y: &[Lit], sg: bool, quot: bool) -> Word {
        // Constant powers of two are just wiring
        if !sg && y.iter().all(|&l| l < 2) && y.iter().filter(|&&l| l == T).count() == 1 {
            let k = y.iter().position(|&l| l == T).unwrap();
            return if quot { sx(&x[k..], x.len(), false) } else { sx(&x[..k], x.len(), false) };
        }
        let (nx, ny) = if sg { (x[x.len() - 1], y[y.len() - 1]) } else { (F, F) };
        let mx = self.g.neg(x);
        let my = self.g.neg(y);
        let ax = self.g.mux_word(nx, &mx, x);
        let ay = self.g.mux_word(ny, &my, y);
        let (q, r) = self.g.divmod(&ax, &ay);
        let (v, neg) = if quot { (q, self.g.xor(nx, ny)) } else { (r, nx) };
        let m = self.g.neg(&v);
        self.g.mux_word(neg, &m, &v)
    }

    fn concat(&mut self, v: &[Expr], s: &Scope, env: &Env) -> Res<Word> {
        let mut out = vec![];
        for x in v.iter().rev() {
            let (w, sg) = self.width(x, s)?;
            out.extend(self.eval(x, w, sg, s, env)?);
        }
        Ok(out)
    }

    fn read(&mut self, id: NetId, env: &Env) -> Word {
        self.nets[id].used = true;
        env.cur.get(&id).unwrap_or(&self.nets[id].bits).clone()
    }

    fn part(&mut self, e: &Expr, base: &Expr, s: &Scope, env: &Env) -> Res<Word> {
        if let Ex::Id(n) = &base.k {
            if let Some(Sym::Net(id)) = s.syms.get(n).cloned() {
                let (lo, w) = self.select_range(e, id, s, env)?;
                let v = self.read(id, env);
                return Ok(match lo {
                    Lo::Const(lo) => (0..w as i64)
                        .map(|i| usize::try_from(lo + i).ok().and_then(|k| v.get(k).copied()).unwrap_or(F))
                        .collect(),
                    Lo::Var(a, below) => {
                        let mut padded = vec![F; below];
                        padded.extend(v);
                        padded.resize(padded.len().max(w), F);
                        let mut r = self.g.shift(&padded, &a, false, F);
                        r.resize(w, F);
                        r
                    }
                });
            }
        }
        // Selecting from a memory word or a constant: shift the value down
        let (bw, bsg) = self.width(base, s)?;
        let v = self.eval(base, bw, bsg, s, env)?;
        let (idx, w) = match &e.k {
            Ex::Index(_, i) => (i, 1),
            Ex::Range(_, a, b) => {
                let w = self.konst(a, s)? - self.konst(b, s)? + 1;
                if w < 1 {
                    return err(e.pos, "part-select is reversed");
                }
                (b, w as usize)
            }
            Ex::Slice(_, i, w, true) => (i, self.slice_width(w, s)?),
            _ => return err(e.pos, "'-:' is not supported on this expression"),
        };
        let (iw, isg) = self.width(idx, s)?;
        let a = self.eval(idx, iw, isg, s, env)?;
        let mut r = self.g.shift(&v, &a, false, F);
        r.resize(w, F);
        Ok(r)
    }

    fn call(&mut self, f: &Function, args: &[Expr], w: usize, pos: Pos, s: &Scope, env: &Env) -> Res<Word> {
        if args.len() != f.args.len() {
            return err(pos, format!("'{}' takes {} arguments, got {}", f.name, f.args.len(), args.len()));
        }
        self.depth += 1;
        if self.depth > 40 {
            return err(pos, format!("function '{}' recurses too deeply", f.name));
        }
        let mut inner = s.clone();
        inner.prefix = format!("{}{}().", s.prefix, f.name);
        let mut c = self.ctx(Mode::Comb, &Rc::new(HashSet::new()));
        c.env.cur = env.cur.clone();
        for (d, a) in f.args.iter().zip(args) {
            let id = self.new_net(d, s)?;
            let n = self.nets[id].bits.len();
            let v = self.assign_value(a, n, s, env)?;
            c.env.cur.insert(id, v);
            inner.syms.insert(d.name.clone(), Sym::Net(id));
        }
        for d in &f.locals {
            let id = self.new_net(d, s)?;
            c.env.cur.insert(id, vec![F; self.nets[id].bits.len()]);
            inner.syms.insert(d.name.clone(), Sym::Net(id));
        }
        let first = self.nets.len();
        let mut ret = f.args.first().cloned().unwrap_or(Decl {
            name: String::new(),
            pos,
            range: None,
            signed: false,
            integer: false,
            mem: None,
            init: None,
            reg: true,
        });
        ret.name = f.name.clone();
        ret.range = f.range.clone();
        ret.integer = false;
        ret.signed = f.signed;
        let id = self.new_net(&ret, s)?;
        debug_assert_eq!(id, first);
        c.env.cur.insert(id, vec![F; w]);
        inner.syms.insert(f.name.clone(), Sym::Net(id));
        self.stmt(&f.body, &mut inner, &mut c)?;
        self.depth -= 1;
        // Function temporaries are never read as nets
        for n in f.args.iter().chain(&f.locals) {
            if let Some(Sym::Net(i)) = inner.syms.get(&n.name) {
                self.nets[*i].used = false;
            }
        }
        self.nets[id].used = false;
        Ok(c.env.cur.remove(&id).unwrap())
    }

    // ---- Memories ----

    fn mem_words(&mut self, m: usize) -> Vec<Word> {
        if let Some(w) = &self.mems[m].words {
            return w.clone();
        }
        let (n, w) = (self.mems[m].depth, self.mems[m].width);
        let words: Vec<Word> = if self.mems[m].ever_written {
            (0..n).map(|_| (0..w).map(|_| self.g.push(Node::Ci)).collect()).collect()
        } else {
            (0..n).map(|i| constant(self.mems[m].init[i], w)).collect()
        };
        self.mems[m].words = Some(words.clone());
        words
    }

    fn finish_mems(&mut self) -> Res<Vec<Ram>> {
        let mut out = vec![];
        for m in 0..self.mems.len() {
            let writes = std::mem::take(&mut self.mems[m].writes);
            let reads = std::mem::take(&mut self.mems[m].reads);
            let (depth, width) = (self.mems[m].depth, self.mems[m].width);
            let name = self.mems[m].name.clone();
            if self.mems[m].ever_written {
                if let Some(words) = self.mems[m].words.clone() {
                    if depth * width > 4096 {
                        return err(
                            writes.first().map(|w| w.pos).unwrap_or_default(),
                            format!("memory '{name}' is read asynchronously, so it needs {} flip-flops; register its read data to use block RAM", depth * width),
                        );
                    }
                    for (a, word) in words.iter().enumerate() {
                        let mut d = word.clone();
                        for s in &writes {
                            if s.addr.len() < 64 && a >> s.addr.len() != 0 {
                                continue;
                            }
                            let hit = self.g.eq(&s.addr, &constant(a as u128, s.addr.len()));
                            let en = self.g.and(hit, s.cond);
                            d = self.g.mux_word(en, &s.data, &d);
                        }
                        for i in 0..width {
                            let init = self.mems[m].init[a] >> i & 1 == 1;
                            let name = format!("{name}[{a}][{i}]");
                            self.ffs.push(Ff { name, q: word[i], d: d[i], init });
                        }
                    }
                }
            }
            if reads.is_empty() {
                continue;
            }
            for i in 0..writes.len() {
                for j in 0..i {
                    let apart = writes[i].path.iter().any(|a| writes[j].path.iter().any(|b| a.0 == b.0 && a.1 != b.1));
                    if !apart {
                        return err(writes[i].pos, format!("block RAM '{name}' has one write port, but two writes can happen in the same cycle"));
                    }
                }
            }
            let abits = (clog2(depth as i128) as usize).max(1);
            let full = abits.max(8);
            let (mut we, mut wa, mut wd) = (F, vec![F; full], vec![F; width]);
            for s in &writes {
                we = self.g.or(we, s.cond);
                wa = self.g.mux_word(s.cond, &sx(&s.addr, full, false), &wa);
                wd = self.g.mux_word(s.cond, &s.data, &wd);
            }
            for (ri, (q, re, ra)) in reads.into_iter().enumerate() {
                let ra = sx(&ra, full, false);
                let banks = depth.div_ceil(256);
                let mut bank_q = vec![vec![]; banks];
                for b in 0..banks {
                    let sel = constant(b as u128, full - 8);
                    let hit = self.g.eq(&wa[8..], &sel);
                    let we = self.g.and(we, hit);
                    for lane in 0..width.div_ceil(16) {
                        let q: [Lit; 16] = std::array::from_fn(|_| self.g.push(Node::Ci));
                        let init = (0..256)
                            .map(|a| self.mems[m].init.get(b * 256 + a).map_or(0, |v| (v >> (lane * 16)) as u16))
                            .collect();
                        bank_q[b].extend(q);
                        out.push(Ram {
                            name: format!("{name}.r{ri}b{b}l{lane}"),
                            raddr: std::array::from_fn(|i| ra[i]),
                            waddr: std::array::from_fn(|i| wa[i]),
                            wdata: std::array::from_fn(|i| wd.get(lane * 16 + i).copied().unwrap_or(F)),
                            we,
                            re,
                            q,
                            init,
                        });
                    }
                    bank_q[b].truncate(width);
                }
                // Remember which bank was read, one cycle later
                let mut sel = vec![];
                for (i, &a) in ra[8..].iter().enumerate() {
                    let q = self.g.push(Node::Ci);
                    let d = self.g.mux(re, a, q);
                    self.ffs.push(Ff { name: format!("{name}.bank{ri}[{i}]"), q, d, init: false });
                    sel.push(q);
                }
                let v = self.g.select(&bank_q, &sel, width);
                for (i, l) in v.into_iter().enumerate() {
                    self.drive(q, i, l, Pos::default())?;
                }
            }
        }
        Ok(out)
    }
}

enum Lo {
    Const(i64),
    /// Bit position plus a constant offset
    Var(Word, usize),
}

fn word_const(v: &[Lit], signed: bool) -> i128 {
    let mut r = 0u128;
    for i in 0..128 {
        let b = match v.get(i) {
            Some(&l) => l,
            None if signed => *v.last().unwrap_or(&F),
            None => F,
        };
        r |= ((b & 1) as u128) << i;
    }
    r as i128
}

fn each_assign(st: &Stmt, f: &mut dyn FnMut(&Expr)) {
    match &st.k {
        St::Block(v) => v.iter().for_each(|x| each_assign(x, f)),
        St::If(_, a, b) => {
            each_assign(a, f);
            each_assign(b, f);
        }
        St::Case(_, _, arms, d) => {
            arms.iter().for_each(|a| each_assign(&a.1, f));
            if let Some(d) = d {
                each_assign(d, f);
            }
        }
        St::For { body, .. } => each_assign(body, f),
        St::Assign { lhs, .. } => f(lhs),
        _ => {}
    }
}

fn count_items(items: &[Item], n: &mut HashMap<String, u32>) {
    fn names(e: &Expr, n: &mut HashMap<String, u32>) {
        match &e.k {
            Ex::Id(s) => *n.entry(s.clone()).or_default() += 1,
            Ex::Index(b, _) | Ex::Range(b, ..) | Ex::Slice(b, ..) => names(b, n),
            Ex::Concat(v) => v.iter().for_each(|x| names(x, n)),
            _ => {}
        }
    }
    for i in items {
        match i {
            Item::Seq(_, _, s) | Item::Comb(s) => each_assign(s, &mut |l| names(l, n)),
            Item::Assign(l, _) => names(l, n),
            Item::GenFor { body, .. } => {
                // A register written inside a loop is written many times
                count_items(body, n);
                count_items(body, n);
            }
            Item::GenIf(_, a, b) => {
                count_items(a, n);
                count_items(b, n);
            }
            _ => {}
        }
    }
}
