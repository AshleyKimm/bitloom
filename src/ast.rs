//! Syntax tree for the supported Verilog-2005 subset.
use crate::lexer::Pos;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Un {
    Not,
    LNot,
    Neg,
    Plus,
    RAnd,
    ROr,
    RXor,
    RNand,
    RNor,
    RXnor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bin {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    And,
    Or,
    Xor,
    Xnor,
    LAnd,
    LOr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Shl,
    Shr,
    AShr,
    Pow,
}

#[derive(Clone, Debug)]
pub enum Ex {
    Num { width: Option<u32>, val: u128, dontcare: u128, signed: bool },
    Id(String),
    /// `base[i]`: a bit of a vector, or a word of a memory
    Index(Box<Expr>, Box<Expr>),
    /// `base[msb:lsb]`
    Range(Box<Expr>, Box<Expr>, Box<Expr>),
    /// `base[start +: w]` (up = true) or `base[start -: w]`
    Slice(Box<Expr>, Box<Expr>, Box<Expr>, bool),
    Un(Un, Box<Expr>),
    Bin(Bin, Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Concat(Vec<Expr>),
    Repl(Box<Expr>, Vec<Expr>),
    Cast(bool, Box<Expr>),
    Clog2(Box<Expr>),
    Call(String, Vec<Expr>),
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub k: Ex,
    pub pos: Pos,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CaseKind {
    Plain,
    Wild,
}

#[derive(Clone, Debug)]
pub enum St {
    Null,
    Block(Vec<Stmt>),
    If(Expr, Box<Stmt>, Box<Stmt>),
    Case(CaseKind, Expr, Vec<(Vec<Expr>, Stmt)>, Option<Box<Stmt>>),
    Assign { lhs: Expr, rhs: Expr, blocking: bool },
    For { var: String, init: Expr, cond: Expr, step: Expr, body: Box<Stmt> },
    ReadMem { hex: bool, file: String, mem: String },
}

#[derive(Clone, Debug)]
pub struct Stmt {
    pub k: St,
    pub pos: Pos,
}

pub type Range = Option<(Expr, Expr)>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dir {
    In,
    Out,
}

#[derive(Clone, Debug)]
pub struct Decl {
    pub name: String,
    pub pos: Pos,
    pub range: Range,
    pub signed: bool,
    pub integer: bool,
    pub mem: Range,
    pub init: Option<Expr>,
    /// `true` for `reg`/`integer`: an initialiser is a power-on value, not a driver
    pub reg: bool,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub pos: Pos,
    pub range: Range,
    pub signed: bool,
    pub value: Expr,
    pub local: bool,
}

#[derive(Clone, Debug)]
pub struct Function {
    pub name: String,
    pub range: Range,
    pub signed: bool,
    pub args: Vec<Decl>,
    pub locals: Vec<Decl>,
    pub body: Stmt,
}

#[derive(Clone, Debug)]
pub enum Item {
    Decl(Decl),
    Param(Param),
    Assign(Expr, Expr),
    /// Clocked process; the string is the clock and the flag is true for posedge
    Seq(String, bool, Stmt),
    Comb(Stmt),
    Initial(Stmt),
    Inst {
        module: String,
        name: String,
        pos: Pos,
        params: Vec<(Option<String>, Expr)>,
        conns: Vec<(Option<String>, Option<Expr>)>,
    },
    GenFor { var: String, init: Expr, cond: Expr, step: Expr, label: String, body: Vec<Item> },
    GenIf(Expr, Vec<Item>, Vec<Item>),
    Func(Function),
}

#[derive(Clone, Debug)]
pub struct Module {
    pub name: String,
    pub pos: Pos,
    pub ports: Vec<(String, Dir)>,
    pub items: Vec<Item>,
}
