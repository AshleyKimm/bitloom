# Roadmap

Working notes for continuing development. Check each item with
`sh tools/check.sh`, `node tools/wasm-test.js` and `node tools/browser-test.js`.

## Done
- Verilog front end, elaboration to an and-inverter graph, optimisation
- 4-LUT mapping (priority cuts, area recovery), block RAM inference
- Annealing placement, PathFinder routing, static timing
- Bitstream encode/decode, device simulator, bitstream-to-WebAssembly compiler
- RV32I core, assembler, instruction-set simulator cross-check
- SAT-based proof that the decoded bitstream equals the elaborated source
- Waveform recorder with VCD copy
- Carry chains, kept only where they measured better than plain logic
- Snake in RISC-V assembly on a small video console
- Cut rewriting on the logic graph, with fanout counts recounted in test builds
- `bench` command and a benchmark table in the README
- Browser app with live chip map
- "Your own" tab: blank file or starters, with compiler warnings shown
- Several files in "Your own", with errors and warnings traced to the right one
- Strings as values
- Live status badge and chip status section

## Next
Nothing planned. Everything above is built and tested.

## Tried and not kept
Placer tuning, 16 seeds each on Pong, the RISC-V core and the Snake console, at
0.6 effort. No change below gave a consistent gain beyond noise (standard errors
0.4 to 1.5 MHz), so the original settings stayed:
- cooling factor 0.965 with fewer moves per step, or 0.86 with more, instead of 0.93
- slower cooling until the move window has fully shrunk
- weighting timing 70% instead of 50%
- a sharper focus on critical paths (exponent up to 11 instead of 8)

## Notes
- A LUT's truth table is permuted in `bits.rs`; pin 0 of a carry cell is fixed.
- Decide things about adder width after optimisation: `x + 1` elaborates at 32 bits.
