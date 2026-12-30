//! Bitloom: Verilog in, FPGA bitstream out, with no dependencies.
pub mod aig;
pub mod arch;
pub mod asm;
pub mod ast;
pub mod bits;
pub mod elab;
pub mod fabric;
pub mod flow;
pub mod golden;
pub mod lexer;
pub mod map;
pub mod opt;
pub mod parser;
pub mod place;
pub mod route;
pub mod timing;
