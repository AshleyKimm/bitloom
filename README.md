# Bitloom

An FPGA toolchain written from scratch in Rust, with no dependencies. It
compiles Verilog to a bitstream for a made-up FPGA, then simulates that FPGA
from the bitstream alone, in the browser, fast enough to play a game on it.

**Try it:** build it (below), then open `web/dist/index.html`. No server needed.

## What happens when you press Build

| Step | What it does | Code |
| --- | --- | --- |
| Parse and elaborate | Verilog subset to an and-inverter graph, by symbolically executing each process | `parser.rs`, `elab.rs`, `aig.rs` |
| Optimise | Removes dead and constant logic, merges registers, balances trees | `opt.rs` |
| Map | Covers the graph with 4-input lookup tables: depth first, then area | `map.rs` |
| Place | Timing-driven simulated annealing | `place.rs` |
| Route | PathFinder negotiated congestion with A* search | `route.rs` |
| Time | Static timing analysis; reports the slowest path | `timing.rs` |
| Encode | Packs every switch and truth table into bits, with a CRC | `bits.rs` |
| Simulate | Decodes the bits, traces the wires, rebuilds the circuit | `fabric.rs` |
| Prove | Shows every output and register equals the source, using a built-in SAT solver | `prove.rs`, `sat.rs` |
| Speed up | Translates the circuit into a WebAssembly module | `jit.rs` |

The simulator never sees the source or the netlist, so a mistake in any
earlier step shows up as a broken design.

## Example designs
- `pong.v`: Pong as pure logic, with no processor or frame buffer.
- `cpu.v`: an RV32I processor, used by the next two.
- `console.v`: the processor plus a video circuit. It runs Snake (`snake.s`), written in assembly and built by the included assembler.
- `riscv.v`: the processor with a text port. It runs `mandel.s`, which draws the Mandelbrot set.
- `counter.v`: a small one to edit first.

## Carry chains
Each logic cell passes a carry straight to the next one, so an adder bit costs
one cell and very little delay. The lookup table computes "propagate", which
leaves two inputs free to absorb nearby logic such as the inverter in a
subtractor. Chains are placed as rigid columns. Short adders stay in plain
logic, because measurements showed chains only pay off from about 8 bits.

| Design | LUTs before | LUTs after | Clock before | Clock after |
| --- | --- | --- | --- | --- |
| RISC-V core | 2,091 | 1,742 | 48.2 MHz | 60.3 MHz |
| Pong | 691 | 644 | 69.0 MHz | 72.4 MHz |
| Counter | 65 | 53 | 178.3 MHz | 228.8 MHz |

One build each, with seed 1, measured with `tools/wasm-test.js` when chains were
added; later changes to the designs shift the figures slightly. Clock speeds vary by a
few MHz between seeds and use this project's invented delays.

## How it is tested
- **Expressions**: random Verilog expressions are compared with a separate evaluator in the tests.
- **Whole flow**: designs are compiled to bytes, decoded, and compared with the source logic on random inputs, cycle by cycle.
- **Proof**: every build can be proved equivalent to its elaborated source. The tests also break finished chips, one switch or truth-table bit at a time; whenever simulation from random states shows a difference, the prover must have rejected the chip.
- **SAT solver**: 3,000 random formulas are compared with brute force.
- **Processor**: random programs must print the same results on the core and on a separate instruction-set simulator.
- **Snake**: the game plays itself for hundreds of moves while the test checks the rules from the picture alone.
- **Generated code**: the WebAssembly must match the interpreter on every signal checked.
- **Page**: headless Chrome builds each design, plays Pong and checks error messages.

The proof starts from the elaborated logic, so the Verilog front end itself is
covered by the tests above rather than by the proof.

## Build
```sh
rustup target add wasm32-unknown-unknown
cargo build --release --lib --target wasm32-unknown-unknown
node tools/bundle.js                 # writes web/dist/index.html
cargo run --release -- build designs/pong.v --prove -o pong.blm
cargo run --release -- build designs/cpu.v designs/console.v --asm designs/snake.s

sh tools/check.sh                    # Rust tests
node tools/wasm-test.js              # generated code
node tools/browser-test.js           # needs Chrome
```

## Limits
- The FPGA is invented and its delays are plausible constants, so reported clock speeds are not those of a real chip.
- One clock, synchronous resets, two-state logic (no X or Z). Tasks, `while` loops, structs and most SystemVerilog are not supported.
