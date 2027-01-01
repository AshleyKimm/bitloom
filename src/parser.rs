//! Recursive-descent parser producing the tree in `ast`.
use crate::ast::*;
use crate::lexer::*;

pub fn parse(src: &str) -> Res<Vec<Module>> {
    let mut p = P { t: lex(src)?, i: 0, depth: 0 };
    let mut mods: Vec<Module> = Vec::new();
    while p.peek() != &Tok::Eof {
        p.kw("module")?;
        let m = p.module()?;
        if mods.iter().any(|x| x.name == m.name) {
            return err(m.pos, format!("module '{}' is defined twice", m.name));
        }
        mods.push(m);
    }
    if mods.is_empty() {
        return err(Pos { line: 1, col: 1 }, "no modules found");
    }
    Ok(mods)
}

struct P {
    t: Vec<(Tok, Pos)>,
    i: usize,
    depth: u32,
}

const KEYWORDS: &[&str] = &[
    "module", "endmodule", "input", "output", "inout", "wire", "reg", "integer", "genvar", "assign",
    "always", "initial", "begin", "end", "if", "else", "case", "casez", "casex", "endcase", "default",
    "for", "generate", "endgenerate", "parameter", "localparam", "posedge", "negedge", "or", "signed",
    "function", "endfunction", "while", "repeat", "forever", "task", "endtask",
];

/// A string is an unsigned number with 8 bits per character, first one highest.
fn string(s: &str, pos: Pos) -> Res<Ex> {
    let mut bytes = vec![];
    let mut it = s.chars();
    while let Some(c) = it.next() {
        let c = match c {
            '\\' => match it.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some(c @ ('\\' | '"')) => c,
                _ => return err(pos, "a backslash in a string must be followed by n, t, \\ or \""),
            },
            c if c.is_ascii() => c,
            c => return err(pos, format!("'{c}' is not an ASCII character, so it doesn't fit in 8 bits")),
        };
        bytes.push(c as u8);
    }
    if bytes.is_empty() {
        bytes.push(0);
    }
    let parts = bytes.chunks(16).map(|b| {
        let val = b.iter().fold(0, |v, &c| v << 8 | c as u128);
        Expr { k: Ex::Num { width: Some(8 * b.len() as u32), val, dontcare: 0, signed: false }, pos }
    });
    Ok(Ex::Concat(parts.collect()))
}

fn show(t: &Tok) -> String {
    match t {
        Tok::Id(s) => format!("'{s}'"),
        Tok::Sys(s) => format!("'${s}'"),
        Tok::Num { .. } => "a number".into(),
        Tok::Str(_) => "a string".into(),
        Tok::Sym(s) => format!("'{s}'"),
        Tok::Eof => "end of file".into(),
    }
}

impl P {
    fn peek(&self) -> &Tok {
        &self.t[self.i].0
    }
    fn pos(&self) -> Pos {
        self.t[self.i].1
    }
    fn next(&mut self) -> Tok {
        let t = self.t[self.i].0.clone();
        if self.i + 1 < self.t.len() {
            self.i += 1;
        }
        t
    }
    fn is(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Sym(x) if *x == s)
    }
    fn is_kw(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Id(x) if x == s)
    }
    fn eat(&mut self, s: &str) -> bool {
        let r = self.is(s);
        if r {
            self.next();
        }
        r
    }
    fn eat_kw(&mut self, s: &str) -> bool {
        let r = self.is_kw(s);
        if r {
            self.next();
        }
        r
    }
    fn want(&mut self, s: &str) -> Res<()> {
        if self.eat(s) {
            return Ok(());
        }
        err(self.pos(), format!("expected '{s}', found {}", show(self.peek())))
    }
    fn kw(&mut self, s: &str) -> Res<()> {
        if self.eat_kw(s) {
            return Ok(());
        }
        err(self.pos(), format!("expected '{s}', found {}", show(self.peek())))
    }
    fn ident(&mut self) -> Res<String> {
        match self.peek().clone() {
            Tok::Id(s) if !KEYWORDS.contains(&s.as_str()) => {
                self.next();
                Ok(s)
            }
            t => err(self.pos(), format!("expected a name, found {}", show(&t))),
        }
    }
    fn range(&mut self) -> Res<Range> {
        if !self.eat("[") {
            return Ok(None);
        }
        let a = self.expr()?;
        self.want(":")?;
        let b = self.expr()?;
        self.want("]")?;
        Ok(Some((a, b)))
    }

    fn module(&mut self) -> Res<Module> {
        let pos = self.pos();
        let name = self.ident()?;
        let mut m = Module { name, pos, ports: vec![], items: vec![] };
        if self.eat("#") {
            self.want("(")?;
            loop {
                self.eat_kw("parameter");
                let signed = self.eat_kw("signed");
                let range = self.range()?;
                let pos = self.pos();
                let name = self.ident()?;
                self.want("=")?;
                let value = self.expr()?;
                m.items.push(Item::Param(Param { name, pos, range, signed, value, local: false }));
                if !self.eat(",") {
                    break;
                }
            }
            self.want(")")?;
        }
        if self.eat("(") {
            if !self.is(")") {
                let mut last: Option<(Dir, Decl)> = None;
                loop {
                    let pos = self.pos();
                    if self.is_kw("inout") {
                        return err(pos, "inout ports are not supported");
                    }
                    let dir = if self.eat_kw("input") {
                        Some(Dir::In)
                    } else if self.eat_kw("output") {
                        Some(Dir::Out)
                    } else {
                        None
                    };
                    let (dir, mut d) = match (dir, &last) {
                        (Some(dir), _) => (dir, self.decl_head(false)?),
                        (None, Some((dir, d))) => (*dir, d.clone()),
                        _ => return err(pos, "expected 'input' or 'output' (use ANSI-style ports)"),
                    };
                    d.pos = self.pos();
                    d.name = self.ident()?;
                    let head = d.clone();
                    if self.eat("=") {
                        d.init = Some(self.expr()?);
                    }
                    m.ports.push((d.name.clone(), dir));
                    m.items.push(Item::Decl(d));
                    last = Some((dir, head));
                    if !self.eat(",") {
                        break;
                    }
                }
            }
            self.want(")")?;
        }
        self.want(";")?;
        while !self.eat_kw("endmodule") {
            if self.peek() == &Tok::Eof {
                return err(self.pos(), format!("missing 'endmodule' for module '{}'", m.name));
            }
            self.item(&mut m.items)?;
        }
        Ok(m)
    }

    /// Parses `[wire|reg|integer] [signed] [range]`, leaving the name blank.
    fn decl_head(&mut self, reg: bool) -> Res<Decl> {
        let pos = self.pos();
        let mut d = Decl {
            name: String::new(),
            pos,
            range: None,
            signed: false,
            integer: false,
            mem: None,
            init: None,
            reg,
        };
        if self.eat_kw("reg") {
            d.reg = true;
        } else if self.eat_kw("integer") {
            d.reg = true;
            d.integer = true;
            d.signed = true;
        } else {
            self.eat_kw("wire");
        }
        if self.eat_kw("signed") {
            d.signed = true;
        }
        d.range = self.range()?;
        Ok(d)
    }

    fn decls(&mut self, out: &mut Vec<Decl>) -> Res<()> {
        let head = self.decl_head(false)?;
        loop {
            let mut d = head.clone();
            d.pos = self.pos();
            d.name = self.ident()?;
            d.mem = self.range()?;
            if self.eat("=") {
                d.init = Some(self.expr()?);
            }
            out.push(d);
            if !self.eat(",") {
                break;
            }
        }
        self.want(";")
    }

    fn for_head(&mut self) -> Res<(String, Expr, Expr, Expr)> {
        self.want("(")?;
        self.eat_kw("genvar");
        self.eat_kw("integer");
        let var = self.ident()?;
        self.want("=")?;
        let init = self.expr()?;
        self.want(";")?;
        let cond = self.expr()?;
        self.want(";")?;
        let pos = self.pos();
        if self.ident()? != var {
            return err(pos, format!("for-loop step must assign the loop variable '{var}'"));
        }
        self.want("=")?;
        let step = self.expr()?;
        self.want(")")?;
        Ok((var, init, cond, step))
    }

    fn gen_block(&mut self) -> Res<(Vec<Item>, String)> {
        let mut v = vec![];
        let mut label = String::new();
        if self.eat_kw("begin") {
            if self.eat(":") {
                label = self.ident()?;
            }
            while !self.eat_kw("end") {
                if self.peek() == &Tok::Eof {
                    return err(self.pos(), "missing 'end' in generate block");
                }
                self.item(&mut v)?;
            }
        } else {
            self.item(&mut v)?;
        }
        Ok((v, label))
    }

    fn item(&mut self, out: &mut Vec<Item>) -> Res<()> {
        let pos = self.pos();
        let Tok::Id(w) = self.peek().clone() else {
            return err(pos, format!("expected a module item, found {}", show(self.peek())));
        };
        match w.as_str() {
            "wire" | "reg" | "integer" => {
                let mut v = vec![];
                self.decls(&mut v)?;
                out.extend(v.into_iter().map(Item::Decl));
            }
            "genvar" => {
                self.next();
                loop {
                    self.ident()?;
                    if !self.eat(",") {
                        break;
                    }
                }
                self.want(";")?;
            }
            "parameter" | "localparam" => {
                self.next();
                let signed = self.eat_kw("signed");
                self.eat_kw("integer");
                let range = self.range()?;
                loop {
                    let pos = self.pos();
                    let name = self.ident()?;
                    self.want("=")?;
                    let value = self.expr()?;
                    let range = range.clone();
                    let local = w == "localparam";
                    out.push(Item::Param(Param { name, pos, range, signed, value, local }));
                    if !self.eat(",") {
                        break;
                    }
                }
                self.want(";")?;
            }
            "assign" => {
                self.next();
                loop {
                    let l = self.lvalue()?;
                    self.want("=")?;
                    out.push(Item::Assign(l, self.expr()?));
                    if !self.eat(",") {
                        break;
                    }
                }
                self.want(";")?;
            }
            "initial" => {
                self.next();
                out.push(Item::Initial(self.stmt()?));
            }
            "always" => {
                self.next();
                self.want("@")?;
                if self.eat("*") {
                    out.push(Item::Comb(self.stmt()?));
                    return Ok(());
                }
                self.want("(")?;
                if self.eat("*") {
                    self.want(")")?;
                    out.push(Item::Comb(self.stmt()?));
                    return Ok(());
                }
                let edge = self.is_kw("posedge") || self.is_kw("negedge");
                if edge {
                    let pose = self.is_kw("posedge");
                    self.next();
                    let clk = self.ident()?;
                    if !self.is(")") {
                        return err(
                            self.pos(),
                            "asynchronous resets are not supported: use 'always @(posedge clk)' with a synchronous reset",
                        );
                    }
                    self.want(")")?;
                    out.push(Item::Seq(clk, pose, self.stmt()?));
                } else {
                    // Explicit sensitivity list: treated as @*
                    loop {
                        self.expr()?;
                        if !self.eat(",") && !self.eat_kw("or") {
                            break;
                        }
                    }
                    self.want(")")?;
                    out.push(Item::Comb(self.stmt()?));
                }
            }
            "generate" => {
                self.next();
                while !self.eat_kw("endgenerate") {
                    if self.peek() == &Tok::Eof {
                        return err(self.pos(), "missing 'endgenerate'");
                    }
                    self.item(out)?;
                }
            }
            "for" => {
                self.next();
                let (var, init, cond, step) = self.for_head()?;
                let (body, label) = self.gen_block()?;
                out.push(Item::GenFor { var, init, cond, step, label, body });
            }
            "if" => {
                self.next();
                self.want("(")?;
                let c = self.expr()?;
                self.want(")")?;
                let (a, _) = self.gen_block()?;
                let b = if self.eat_kw("else") { self.gen_block()?.0 } else { vec![] };
                out.push(Item::GenIf(c, a, b));
            }
            "function" => {
                self.next();
                let mut head = self.decl_head(true)?;
                head.name = self.ident()?;
                let (mut args, mut locals) = (vec![], vec![]);
                if self.eat("(") {
                    let mut h: Option<Decl> = None;
                    loop {
                        if self.eat_kw("input") {
                            h = Some(self.decl_head(true)?);
                        }
                        let Some(mut d) = h.clone() else {
                            return err(self.pos(), "expected 'input'");
                        };
                        d.name = self.ident()?;
                        args.push(d);
                        if !self.eat(",") {
                            break;
                        }
                    }
                    self.want(")")?;
                }
                self.want(";")?;
                loop {
                    if self.eat_kw("input") {
                        self.decls(&mut args)?;
                    } else if self.is_kw("reg") || self.is_kw("integer") {
                        self.decls(&mut locals)?;
                    } else {
                        break;
                    }
                }
                let body = self.stmt()?;
                self.kw("endfunction")?;
                let Decl { name, range, signed, .. } = head;
                out.push(Item::Func(Function { name, range, signed, args, locals, body }));
            }
            _ if KEYWORDS.contains(&w.as_str()) => {
                return err(pos, format!("'{w}' is not supported here"));
            }
            _ => {
                let module = self.ident()?;
                let mut params = vec![];
                if self.eat("#") {
                    self.want("(")?;
                    params = self.conns()?.into_iter().filter_map(|(n, e)| e.map(|e| (n, e))).collect();
                }
                loop {
                    let pos = self.pos();
                    let name = self.ident()?;
                    self.want("(")?;
                    let conns = self.conns()?;
                    out.push(Item::Inst {
                        module: module.clone(),
                        name,
                        pos,
                        params: params.clone(),
                        conns,
                    });
                    if !self.eat(",") {
                        break;
                    }
                }
                self.want(";")?;
            }
        }
        Ok(())
    }

    /// Parses a connection list up to and including the closing parenthesis.
    fn conns(&mut self) -> Res<Vec<(Option<String>, Option<Expr>)>> {
        let mut v = vec![];
        if self.eat(")") {
            return Ok(v);
        }
        loop {
            if self.eat(".") {
                let n = self.ident()?;
                self.want("(")?;
                let e = if self.is(")") { None } else { Some(self.expr()?) };
                self.want(")")?;
                v.push((Some(n), e));
            } else {
                v.push((None, Some(self.expr()?)));
            }
            if !self.eat(",") {
                break;
            }
        }
        self.want(")")?;
        Ok(v)
    }

    fn enter(&mut self) -> Res<()> {
        self.depth += 1;
        if self.depth > 200 {
            return err(self.pos(), "code is nested too deeply");
        }
        Ok(())
    }

    fn stmt(&mut self) -> Res<Stmt> {
        self.enter()?;
        let r = self.stmt_inner();
        self.depth -= 1;
        r
    }

    fn stmt_inner(&mut self) -> Res<Stmt> {
        let pos = self.pos();
        let mk = |k| Ok(Stmt { k, pos });
        if self.eat(";") {
            return mk(St::Null);
        }
        if let Tok::Sys(s) = self.peek().clone() {
            if s == "readmemh" || s == "readmemb" {
                self.next();
                self.want("(")?;
                let Tok::Str(file) = self.next() else {
                    return err(pos, "expected a file name string");
                };
                self.want(",")?;
                let mem = self.ident()?;
                self.want(")")?;
                self.want(";")?;
                return mk(St::ReadMem { hex: s == "readmemh", file, mem });
            }
            return err(pos, format!("system task '${s}' is not supported"));
        }
        if self.eat_kw("begin") {
            if self.eat(":") {
                self.ident()?;
            }
            let mut v = vec![];
            while !self.eat_kw("end") {
                if self.peek() == &Tok::Eof || self.is_kw("endmodule") {
                    return err(pos, "this 'begin' has no matching 'end'");
                }
                v.push(self.stmt()?);
            }
            return mk(St::Block(v));
        }
        if self.eat_kw("if") {
            self.want("(")?;
            let c = self.expr()?;
            self.want(")")?;
            let a = self.stmt()?;
            let b = if self.eat_kw("else") { self.stmt()? } else { Stmt { k: St::Null, pos } };
            return mk(St::If(c, Box::new(a), Box::new(b)));
        }
        for (k, kind) in
            [("case", CaseKind::Plain), ("casez", CaseKind::Wild), ("casex", CaseKind::Wild)]
        {
            if self.eat_kw(k) {
                self.want("(")?;
                let sel = self.expr()?;
                self.want(")")?;
                let (mut arms, mut def) = (vec![], None);
                while !self.eat_kw("endcase") {
                    if self.eat_kw("default") {
                        self.eat(":");
                        def = Some(Box::new(self.stmt()?));
                        continue;
                    }
                    let mut labels = vec![self.expr()?];
                    while self.eat(",") {
                        labels.push(self.expr()?);
                    }
                    self.want(":")?;
                    arms.push((labels, self.stmt()?));
                }
                return mk(St::Case(kind, sel, arms, def));
            }
        }
        if self.eat_kw("for") {
            let (var, init, cond, step) = self.for_head()?;
            let body = Box::new(self.stmt()?);
            return mk(St::For { var, init, cond, step, body });
        }
        for k in ["while", "repeat", "forever"] {
            if self.is_kw(k) {
                return err(pos, format!("'{k}' loops are not synthesisable here; use 'for'"));
            }
        }
        if self.is("#") {
            return err(pos, "delays (#) are not synthesisable");
        }
        let lhs = self.lvalue()?;
        let blocking = if self.eat("=") {
            true
        } else if self.eat("<=") {
            false
        } else {
            return err(self.pos(), format!("expected '=' or '<=', found {}", show(self.peek())));
        };
        let rhs = self.expr()?;
        self.want(";")?;
        mk(St::Assign { lhs, rhs, blocking })
    }

    fn lvalue(&mut self) -> Res<Expr> {
        let pos = self.pos();
        if self.eat("{") {
            let mut v = vec![self.lvalue()?];
            while self.eat(",") {
                v.push(self.lvalue()?);
            }
            self.want("}")?;
            return Ok(Expr { k: Ex::Concat(v), pos });
        }
        let n = self.ident()?;
        self.selects(Expr { k: Ex::Id(n), pos })
    }

    fn selects(&mut self, mut e: Expr) -> Res<Expr> {
        while self.is("[") {
            let pos = self.pos();
            self.next();
            let a = Box::new(self.expr()?);
            let b = Box::new(e);
            let k = if self.eat(":") {
                Ex::Range(b, a, Box::new(self.expr()?))
            } else if self.eat("+:") {
                Ex::Slice(b, a, Box::new(self.expr()?), true)
            } else if self.eat("-:") {
                Ex::Slice(b, a, Box::new(self.expr()?), false)
            } else {
                Ex::Index(b, a)
            };
            self.want("]")?;
            e = Expr { k, pos };
        }
        Ok(e)
    }

    pub fn expr(&mut self) -> Res<Expr> {
        self.enter()?;
        let r = self.ternary();
        self.depth -= 1;
        r
    }

    fn ternary(&mut self) -> Res<Expr> {
        let c = self.binary(0)?;
        let pos = self.pos();
        if self.eat("?") {
            let a = self.expr()?;
            self.want(":")?;
            let b = self.expr()?;
            return Ok(Expr { k: Ex::Cond(Box::new(c), Box::new(a), Box::new(b)), pos });
        }
        Ok(c)
    }

    fn binop(&self) -> Option<(Bin, u8)> {
        let Tok::Sym(s) = self.peek() else { return None };
        Some(match *s {
            "||" => (Bin::LOr, 1),
            "&&" => (Bin::LAnd, 2),
            "|" => (Bin::Or, 3),
            "^" => (Bin::Xor, 4),
            "~^" | "^~" => (Bin::Xnor, 4),
            "&" => (Bin::And, 5),
            "==" | "===" => (Bin::Eq, 6),
            "!=" | "!==" => (Bin::Ne, 6),
            "<" => (Bin::Lt, 7),
            "<=" => (Bin::Le, 7),
            ">" => (Bin::Gt, 7),
            ">=" => (Bin::Ge, 7),
            "<<" | "<<<" => (Bin::Shl, 8),
            ">>" => (Bin::Shr, 8),
            ">>>" => (Bin::AShr, 8),
            "+" => (Bin::Add, 9),
            "-" => (Bin::Sub, 9),
            "*" => (Bin::Mul, 10),
            "/" => (Bin::Div, 10),
            "%" => (Bin::Mod, 10),
            "**" => (Bin::Pow, 11),
            _ => return None,
        })
    }

    fn binary(&mut self, min: u8) -> Res<Expr> {
        let mut a = self.unary()?;
        while let Some((op, prec)) = self.binop() {
            if prec <= min {
                break;
            }
            let pos = self.pos();
            self.next();
            let b = self.binary(prec)?;
            a = Expr { k: Ex::Bin(op, Box::new(a), Box::new(b)), pos };
        }
        Ok(a)
    }

    fn unary(&mut self) -> Res<Expr> {
        let pos = self.pos();
        if let Tok::Sym(s) = self.peek() {
            let op = match *s {
                "~" => Un::Not,
                "!" => Un::LNot,
                "-" => Un::Neg,
                "+" => Un::Plus,
                "&" => Un::RAnd,
                "|" => Un::ROr,
                "^" => Un::RXor,
                "~&" => Un::RNand,
                "~|" => Un::RNor,
                "~^" | "^~" => Un::RXnor,
                _ => return self.primary(),
            };
            self.next();
            self.enter()?;
            let e = self.unary()?;
            self.depth -= 1;
            return Ok(Expr { k: Ex::Un(op, Box::new(e)), pos });
        }
        self.primary()
    }

    fn primary(&mut self) -> Res<Expr> {
        let pos = self.pos();
        match self.peek().clone() {
            Tok::Num { width, val, dontcare, signed } => {
                self.next();
                Ok(Expr { k: Ex::Num { width, val, dontcare, signed }, pos })
            }
            Tok::Sym("(") => {
                self.next();
                let e = self.expr()?;
                self.want(")")?;
                Ok(e)
            }
            Tok::Sym("{") => {
                self.next();
                let first = self.expr()?;
                if self.eat("{") {
                    let mut v = vec![self.expr()?];
                    while self.eat(",") {
                        v.push(self.expr()?);
                    }
                    self.want("}")?;
                    self.want("}")?;
                    return Ok(Expr { k: Ex::Repl(Box::new(first), v), pos });
                }
                let mut v = vec![first];
                while self.eat(",") {
                    v.push(self.expr()?);
                }
                self.want("}")?;
                Ok(Expr { k: Ex::Concat(v), pos })
            }
            Tok::Sys(s) => {
                self.next();
                self.want("(")?;
                let e = Box::new(self.expr()?);
                self.want(")")?;
                let k = match s.as_str() {
                    "signed" => Ex::Cast(true, e),
                    "unsigned" => Ex::Cast(false, e),
                    "clog2" => Ex::Clog2(e),
                    _ => return err(pos, format!("system function '${s}' is not supported")),
                };
                Ok(Expr { k, pos })
            }
            Tok::Str(s) => {
                self.next();
                Ok(Expr { k: string(&s, pos)?, pos })
            }
            Tok::Id(_) => {
                let n = self.ident()?;
                if self.eat("(") {
                    let args = self.conns()?;
                    let args = args.into_iter().filter_map(|(_, e)| e).collect();
                    return Ok(Expr { k: Ex::Call(n, args), pos });
                }
                self.selects(Expr { k: Ex::Id(n), pos })
            }
            t => err(pos, format!("expected an expression, found {}", show(&t))),
        }
    }
}
