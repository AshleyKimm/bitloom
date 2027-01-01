//! Tokeniser for the Verilog subset, including object-like `define macros.
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Pos {
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Debug)]
pub struct Error {
    pub pos: Pos,
    pub msg: String,
}

pub type Res<T> = Result<T, Error>;

pub fn err<T>(pos: Pos, msg: impl Into<String>) -> Res<T> {
    Err(Error { pos, msg: msg.into() })
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if self.pos.line == 0 {
            write!(f, "error: {}", self.msg)
        } else {
            write!(f, "{}:{}: error: {}", self.pos.line, self.pos.col, self.msg)
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Id(String),
    Sys(String),
    Num { width: Option<u32>, val: u128, dontcare: u128, signed: bool },
    Str(String),
    Sym(&'static str),
    Eof,
}

const SYMS: &[&str] = &[
    "<<<", ">>>", "===", "!==", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "~&", "~|", "~^",
    "^~", "+:", "-:", "**", "(", ")", "[", "]", "{", "}", ";", ":", ",", ".", "#", "@", "=", "+",
    "-", "*", "/", "%", "&", "|", "^", "~", "!", "<", ">", "?",
];

pub fn lex(src: &str) -> Res<Vec<(Tok, Pos)>> {
    let mut macros = HashMap::new();
    let b: Vec<char> = src.chars().collect();
    lex_chars(&b, &mut macros, Pos { line: 1, col: 1 })
}

fn lex_chars(
    b: &[char],
    macros: &mut HashMap<String, Vec<(Tok, Pos)>>,
    start: Pos,
) -> Res<Vec<(Tok, Pos)>> {
    let mut out = Vec::new();
    let (mut i, mut line, mut bol) = (0usize, start.line, 0usize);
    let col0 = start.col;
    let word = |mut j: usize| {
        let s = j;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == '_' || b[j] == '$') {
            j += 1;
        }
        (b[s..j].iter().collect::<String>(), j)
    };
    while i < b.len() {
        let c = b[i];
        let col = (i - bol) as u32 + if line == start.line { col0 } else { 1 };
        let pos = Pos { line, col };
        if c == '\n' {
            line += 1;
            i += 1;
            bol = i;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '/' && b.get(i + 1) == Some(&'/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && b.get(i + 1) == Some(&'*') {
            i += 2;
            loop {
                if i + 1 >= b.len() {
                    return err(pos, "unterminated block comment");
                }
                if b[i] == '*' && b[i + 1] == '/' {
                    i += 2;
                    break;
                }
                if b[i] == '\n' {
                    line += 1;
                    bol = i + 1;
                }
                i += 1;
            }
            continue;
        }
        if c == '`' {
            let (name, j) = word(i + 1);
            i = j;
            match name.as_str() {
                "define" => {
                    while i < b.len() && (b[i] == ' ' || b[i] == '\t') {
                        i += 1;
                    }
                    let (mname, j) = word(i);
                    if b.get(j) == Some(&'(') {
                        return err(pos, "function-like macros are not supported");
                    }
                    let s = j;
                    i = j;
                    while i < b.len() && b[i] != '\n' {
                        i += 1;
                    }
                    let mut toks = lex_chars(&b[s..i], macros, pos)?;
                    toks.pop();
                    macros.insert(mname, toks);
                }
                "timescale" | "default_nettype" | "resetall" => {
                    while i < b.len() && b[i] != '\n' {
                        i += 1;
                    }
                }
                _ => match macros.get(&name) {
                    Some(t) => out.extend(t.iter().map(|(t, _)| (t.clone(), pos))),
                    None => return err(pos, format!("unknown macro or directive `{name}")),
                },
            }
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let (w, j) = word(i);
            i = j;
            out.push((Tok::Id(w), pos));
            continue;
        }
        if c == '$' {
            let (w, j) = word(i + 1);
            i = j;
            out.push((Tok::Sys(w), pos));
            continue;
        }
        if c == '"' {
            let s = i + 1;
            i = s;
            while i < b.len() && b[i] != '"' && b[i] != '\n' {
                // An escaped quote does not end the string
                i += 1 + (b[i] == '\\' && matches!(b.get(i + 1), Some('"' | '\\'))) as usize;
            }
            if b.get(i) != Some(&'"') {
                return err(pos, "unterminated string");
            }
            out.push((Tok::Str(b[s..i].iter().collect()), pos));
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || c == '\'' {
            let mut width = None;
            let mut val = 0u128;
            if c != '\'' {
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == '_') {
                    if let Some(d) = b[i].to_digit(10) {
                        val = val
                            .checked_mul(10)
                            .and_then(|v| v.checked_add(d as u128))
                            .ok_or(Error { pos, msg: "number too large".into() })?;
                    }
                    i += 1;
                }
                // A size may be separated from its base by spaces: 8 'hff
                let mut j = i;
                while j < b.len() && b[j] == ' ' {
                    j += 1;
                }
                if b.get(j) != Some(&'\'') {
                    out.push((Tok::Num { width: None, val, dontcare: 0, signed: true }, pos));
                    continue;
                }
                if val == 0 || val > 128 {
                    return err(pos, "literal width must be between 1 and 128");
                }
                width = Some(val as u32);
                i = j;
            }
            i += 1;
            let mut signed = false;
            if matches!(b.get(i), Some('s' | 'S')) {
                signed = true;
                i += 1;
            }
            let bits = match b.get(i).map(|c| c.to_ascii_lowercase()) {
                Some('b') => 1,
                Some('o') => 3,
                Some('h') => 4,
                Some('d') => 0,
                _ => return err(pos, "expected base (b, o, d or h) after ' in literal"),
            };
            i += 1;
            while b.get(i) == Some(&' ') {
                i += 1;
            }
            let (mut v, mut dc, mut n) = (0u128, 0u128, 0);
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '_' || b[i] == '?') {
                let ch = b[i];
                i += 1;
                if ch == '_' {
                    continue;
                }
                n += 1;
                if bits == 0 {
                    let Some(d) = ch.to_digit(10) else {
                        return err(pos, format!("bad decimal digit '{ch}'"));
                    };
                    v = v
                        .checked_mul(10)
                        .and_then(|v| v.checked_add(d as u128))
                        .ok_or(Error { pos, msg: "number too large".into() })?;
                } else {
                    if v >> (128 - bits) != 0 {
                        return err(pos, "number too large");
                    }
                    v <<= bits;
                    dc <<= bits;
                    let mask = (1u128 << bits) - 1;
                    match ch.to_ascii_lowercase() {
                        'x' | 'z' | '?' => dc |= mask,
                        _ => match ch.to_digit(1 << bits) {
                            Some(d) => v |= d as u128,
                            None => return err(pos, format!("bad digit '{ch}' for this base")),
                        },
                    }
                }
            }
            if n == 0 {
                return err(pos, "literal has no digits");
            }
            if let Some(w) = width {
                if w < 128 {
                    v &= (1u128 << w) - 1;
                    dc &= (1u128 << w) - 1;
                }
            }
            out.push((Tok::Num { width, val: v, dontcare: dc, signed }, pos));
            continue;
        }
        let sym = SYMS
            .iter()
            .find(|s| s.chars().enumerate().all(|(k, ch)| b.get(i + k) == Some(&ch)));
        match sym {
            Some(s) => {
                i += s.len();
                out.push((Tok::Sym(s), pos));
            }
            None => return err(pos, format!("unexpected character '{c}'")),
        }
    }
    let col = (i.max(bol) - bol) as u32 + 1;
    out.push((Tok::Eof, Pos { line, col }));
    Ok(out)
}
