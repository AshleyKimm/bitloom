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
- Browser app with live chip map

## Next, most valuable first
1. **Snake or breakout written for the RISC-V core** with a frame buffer.
2. Second-order quality: rewriting on the logic graph, better placer cooling.
3. Benchmarks table over designs and seeds, recorded in the README.

## Notes
- A LUT's truth table is permuted in `bits.rs`; pin 0 of a carry cell is fixed.
- Decide things about adder width after optimisation: `x + 1` elaborates at 32 bits.
