// Runs the WebAssembly build in Node: every design is compiled, then its
// bitstream is run by the interpreter and by the generated module, and the
// two must agree on every traced bit and every signal.
const fs = require('fs'), path = require('path');
const { Bitloom } = require('../web/core.js');
const root = path.join(__dirname, '..');
const read = f => fs.readFileSync(path.join(root, f), 'utf8');
const wasm = new WebAssembly.Module(fs.readFileSync(path.join(root, process.argv[2] || 'target/wasm32-unknown-unknown/release/bitloom.wasm')));

async function build(name, asm) {
  const b = await Bitloom.create(wasm);
  if (asm) { const r = b.assemble(read(asm)); if (r.error) throw new Error(r.error.msg); }
  const t = performance.now();
  const lib = { riscv: 'cpu', console: 'cpu' }[name];
  const s = b.synth((lib ? read(`designs/${lib}.v`) + '\n' : '') + read(`designs/${name}.v`));
  if (s.error) throw new Error(`${s.error.line}: ${s.error.msg}`);
  b.x.place_begin(1, 0.5);
  while (!b.placeStep().done);
  b.x.route_begin();
  let r; while (!(r = b.x.route_step()));
  if (r !== 1) throw new Error('unroutable');
  const f = b.finish();
  if (f.error) throw new Error(f.error.msg);
  const p = b.verify();
  if (p.error) throw new Error(p.error.msg);
  console.log(`${name}: ${p.functions} functions proved, ${s.luts} LUTs, ${(1000 / f.period).toFixed(1)} MHz, built in ${(performance.now() - t).toFixed(0)} ms`);
  return { b, s, f };
}

async function compare(name, trace, asm, cycles = 60000) {
  const { b, s, f } = await build(name, asm);
  const runs = [];
  for (const jit of [false, true]) {
    let seed = 12345;
    const rnd = () => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) >> 12;
    b.reset();
    await b.start(trace, 5000, jit);
    const log = [];
    for (let c = 0; c < cycles; c += 5000) {
      for (const i of f.inputs) if (i !== 'rst') b.set(i, rnd() & 1);
      log.push(Buffer.from(b.run(5000).slice().buffer), Buffer.from(b.bytes().slice(b.valsAt, b.valsAt + b.count)));
    }
    runs.push(Buffer.concat(log));
  }
  if (!runs[0].equals(runs[1])) throw new Error(`${name}: generated code disagrees with the interpreter`);
  if (new Set(runs[0]).size < 3) throw new Error(`${name}: nothing happened`);
  // Speed, after letting the engine optimise
  const speed = {};
  for (const jit of [false, true]) {
    await b.start(trace, 20000, jit);
    for (let i = 0; i < 5; i++) b.run(20000);
    await new Promise(r => setTimeout(r, 300));
    const t = performance.now(); let n = 0;
    while (performance.now() - t < 500) { b.run(20000); n += 20000; }
    speed[jit] = n / (performance.now() - t) / 1000;
  }
  console.log(`${name}: ${cycles} cycles agree; interpreter ${speed[false].toFixed(2)} MHz, generated ${speed[true].toFixed(2)} MHz (${(speed[true] / speed[false]).toFixed(1)}x)`);
}

const jobs = {
  counter: () => compare('counter', ['wrap', 'count[0]', 'count[5]', 'count[15]']),
  pong: () => compare('pong', ['rgb[0]', 'rgb[1]', 'rgb[2]', 'rgb[3]', 'rgb[4]', 'rgb[5]', 'de', 'vsync']),
  console: () => compare('console', ['rgb[0]', 'rgb[1]', 'rgb[2]', 'rgb[3]', 'rgb[4]', 'rgb[5]', 'de', 'vsync'], 'designs/snake.s'),
  riscv: () => compare('riscv', ['tx_valid', ...Array.from({ length: 8 }, (_, i) => `tx_data[${i}]`), 'halted'], 'designs/mandel.s'),
};
(async () => { for (const k of process.argv[3] ? [process.argv[3]] : Object.keys(jobs)) await jobs[k](); })()
  .catch(e => { console.error('FAILED', e.message); process.exit(1); });
