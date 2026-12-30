# Roadmap

Working notes for continuing development. Check each item with
`sh tools/check.sh`, `node tools/wasm-test.js` and `node tools/browser-test.js`.

## Done
- Verilog front end, elaboration to an and-inverter graph, optimisation
- 4-LUT mapping (priority cuts, area recovery), block RAM inference
- Annealing placement, PathFinder routing, static timing
- Bitstream encode/decode, device simulator, bitstream-to-WebAssembly compiler
- RV32I core, assembler, instruction-set simulator cross-check
- Browser app with live chip map

## Next, most valuable first
1. **Formal equivalence**: a small SAT solver proving each output and register
   of the decoded bitstream equal to the source logic, not just simulated.
2. **Carry chains** in the logic cell: smaller, faster adders.
3. **Waveform viewer** in the page, with VCD export from the command line.
4. **Snake or breakout written for the RISC-V core** with a frame buffer.
5. Second-order quality: rewriting on the logic graph, better placer cooling.
6. Benchmarks table over designs and seeds, recorded in the README.
