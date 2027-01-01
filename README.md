# Bitloom

An FPGA toolchain written from scratch in Rust, with no dependencies. It
compiles Verilog to a bitstream for a made-up FPGA, then simulates that FPGA
from the bitstream alone, in the browser, fast enough to play a game on it.

**Built with AI:** the code, tests and documentation were written by Claude
(Anthropic's AI model), using Claude Code.

**[Try it in your browser](https://ashleykimm.github.io/bitloom/)**. There is nothing to install.

![Pong running on the simulated chip. The Verilog source is on the left, the placed and wired chip with its slowest path highlighted is in the middle, and the game is on the right.](docs/pong.png)

| Snake, running on a RISC-V processor | The same processor drawing the Mandelbrot set |
| --- | --- |
| ![Snake beside the chip map of the processor that runs it](docs/snake.png) | ![Mandelbrot set drawn in text beside the chip map](docs/riscv.png) |

The page reports what the chip is doing, how full it is and what limits its speed:

![Chip status: running state, space used, slowest path and build details](docs/status.png)

Record any design to see its signals clock by clock:

![Waveform viewer showing a counter going up by one each clock](docs/waves.png)

## What happens when you press Build

| Step | What it does | Code |
| --- | --- | --- |
| Parse and elaborate | Verilog subset to an and-inverter graph, by symbolically executing each process | `parser.rs`, `elab.rs`, `aig.rs` |
| Optimise | Removes dead and constant logic, merges registers, balances trees | `opt.rs` |
| Rewrite | Replaces groups of gates with up to 4 inputs by cheaper equivalents, sharing logic that already exists | `rewrite.rs` |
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

## Write your own
The **Your own** tab starts from a blank file or from one of four starters:
lights and switches, a screen with arrow keys, a text printer, or a design in
two files. Add as many files as you like; they are built together, and the
top-level module goes in the first one. Your code is saved in your browser.
Output names decide what you see:

| Outputs | Shown as |
| --- | --- |
| `rgb[5:0]`, `de`, `vsync` | A screen, up to 320x240; an input `btn[3:0]` follows the arrow keys |
| `tx_valid`, `tx_data[7:0]` | Printed text; an optional `halted` stops the chip |
| Anything else | Lights, with a switch for every input |

![A starter design: a box steered around a chequered screen](docs/own.png)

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

## Benchmarks
Means over 8 placement seeds, with logic rewriting off and on. Every one of
these builds was proved equivalent to its source. Repeat with
`cargo run --release -- bench designs`.

| Design | Rewriting | LUTs | Flip-flops | Block RAMs | Logic depth | Clock, MHz (range) |
| --- | --- | --- | --- | --- | --- | --- |
| Counter | off | 53 | 16 | 0 | 2 | 230.3 (218.8 to 242.1) |
| Counter | on | 53 | 16 | 0 | 2 | 230.3 (218.8 to 242.1) |
| Pong | off | 644 | 72 | 0 | 12 | 70.6 (67.7 to 73.0) |
| Pong | on | 616 | 72 | 0 | 11 | 77.2 (67.8 to 84.5) |
| RISC-V core | off | 1,725 | 157 | 20 | 13 | 56.6 (54.2 to 60.0) |
| RISC-V core | on | 1,700 | 157 | 20 | 11 | 60.9 (58.9 to 63.5) |
| Snake console | off | 1,698 | 191 | 23 | 13 | 55.6 (53.5 to 57.6) |
| Snake console | on | 1,669 | 191 | 23 | 11 | 59.6 (57.1 to 64.2) |

Rewriting mostly shortens the longest path: 7 to 9% faster clocks on average for
the three larger designs, with 1 to 4% fewer lookup tables. The ranges overlap on
some designs, so a single seed can go the other way. The four designs were also
used while tuning the toolchain, so they are not an independent test.

## How it is tested
- **Expressions**: random Verilog expressions are compared with a separate evaluator in the tests.
- **Whole flow**: designs are compiled to bytes, decoded, and compared with the source logic on random inputs, cycle by cycle.
- **Proof**: every build can be proved equivalent to its elaborated source. The tests also break finished chips, one switch or truth-table bit at a time; whenever simulation from random states shows a difference, the prover must have rejected the chip.
- **Rewriting**: the replacement library is checked on all 65,536 functions of 4 inputs, and proofs compare against the logic from before rewriting.
- **SAT solver**: 3,000 random formulas are compared with brute force.
- **Processor**: random programs must print the same results on the core and on a separate instruction-set simulator.
- **Snake**: the game plays itself for hundreds of moves while the test checks the rules from the picture alone.
- **Generated code**: the WebAssembly must match the interpreter on every signal checked.
- **Page**: headless Chrome builds each design, plays Pong, writes its own circuit from a blank file, tries every starter and checks error messages.

The proof starts from the elaborated logic, so the Verilog front end itself is
covered by the tests above rather than by the proof.

## Build
```sh
rustup target add wasm32-unknown-unknown
cargo build --release --lib --target wasm32-unknown-unknown
node tools/bundle.js                 # writes web/dist/index.html, which opens without a server
cargo run --release -- build designs/pong.v --prove -o pong.blm
cargo run --release -- build designs/cpu.v designs/console.v --asm designs/snake.s

sh tools/check.sh                    # Rust tests
node tools/wasm-test.js              # generated code
node tools/browser-test.js           # needs Chrome; set BITLOOM_URL to test a hosted copy
```

## Limits
- The FPGA is invented and its delays are plausible constants, so reported clock speeds are not those of a real chip.
- One clock, synchronous resets, two-state logic (no X or Z). Tasks, `while` loops, structs and most SystemVerilog are not supported.
