// Builds designs and simulates the result off the main thread.
/* global Bitloom */
let wasm = null, job = 0, chip = null, timer = 0, sim = null;
const later = () => new Promise(r => setTimeout(r));

onmessage = async ({ data: m }) => {
  if (m.cmd === 'init') wasm = await WebAssembly.compile(m.wasm);
  else if (m.cmd === 'build') build(m).catch(e => m.id === job && postMessage({ t: 'fail', id: m.id, msg: String(e.message || e) }));
  else if (m.cmd === 'stop') { job = m.id; clearTimeout(timer); chip = sim = null; }
  else if (m.cmd === 'input' && chip) { chip.set(m.pin, m.v); sim.held[m.pin] = m.v; }
  else if (m.cmd === 'rate' && sim) sim.rate = m.rate;
  else if (m.cmd === 'pause' && sim) { sim.paused = m.on; if (!m.on) tick(); }
  else if (m.cmd === 'step' && sim) { sim.paused = true; advance(1); show(); }
  else if (m.cmd === 'record' && sim) {
    // One clock at a time, keeping only the signals the viewer shows
    const from = sim.cycles, data = new Uint8Array(m.clocks * m.sigs.length);
    for (let c = 0; c < m.clocks; c++) {
      advance(1);
      const v = chip.bytes();
      for (let i = 0; i < m.sigs.length; i++) data[c * m.sigs.length + i] = v[chip.valsAt + m.sigs[i]];
    }
    postMessage({ t: 'waves', id: sim.id, from, clocks: m.clocks, data }, [data.buffer]);
    if (sim.paused) show();
  }
  else if (m.cmd === 'reset' && sim) restart();
};

async function build({ id, src, asm, seed }) {
  job = id; clearTimeout(timer); chip = sim = null;
  while (!wasm) await new Promise(r => setTimeout(r, 10));
  const b = await Bitloom.create(wasm);
  const say = (t, o = {}, move = []) => { if (id === job) postMessage({ t, id, ...o }, move); };
  const t0 = performance.now();
  if (asm != null) {
    const r = b.assemble(asm);
    if (r.error) return say('error', { file: 'asm', ...r.error });
  }
  const s = b.synth(src);
  if (s.error) return say('error', { file: 'v', ...s.error });
  const t1 = performance.now();
  say('synth', { s, ms: t1 - t0 });
  await later();
  let sent = 0, t2;
  for (;;) {
    if (id !== job) return;
    const size = b.sizeNow || s.size;
    b.x.place_begin(seed, 0.6);
    for (let done = false; !done;) {
      const r = b.placeStep(); done = r.done;
      if (done || performance.now() - sent > 30) {
        sent = performance.now();
        say('place', { sites: r.sites, wire: r.wire, period: r.period, size, cap: [0, 1, 2].map(k => b.x.capacity(size, k)), done });
        await later();
        if (id !== job) return;
      }
    }
    t2 = performance.now();
    b.x.route_begin();
    let r = 0, round = 0;
    while (!r) {
      r = b.x.route_step(); round++;
      say('route', { wires: b.wires(), over: b.x.route_overused(), round, done: r === 1 });
      await later();
      if (id !== job) return;
    }
    if (r === 1) break;
    b.sizeNow = b.x.grow();
    if (!b.sizeNow) return say('error', { file: 'v', line: 0, col: 0, msg: 'This design could not be routed, even on the largest device.' });
  }
  const t3 = performance.now();
  const f = b.finish();
  if (f.error) return say('error', { file: 'v', ...f.error });
  say('proving');
  await later();
  const t4 = performance.now(), proof = b.verify(), t5 = performance.now();
  if (id !== job) return;
  if (proof.error) return say('error', { file: 'v', ...proof.error });
  const has = p => p in f.pins;
  const kind = has('rgb[5]') && has('de') && has('vsync') ? 'video' : has('tx_valid') && has('tx_data[7]') ? 'text' : 'pins';
  const trace = kind === 'video' ? [...Array(6).keys()].map(i => `rgb[${i}]`).concat('de', 'vsync')
    : kind === 'text' ? ['tx_valid', ...[...Array(8).keys()].map(i => `tx_data[${i}]`), ...(has('halted') ? ['halted'] : [])] : [];
  await b.start(trace, BATCH);
  if (id !== job) return;
  chip = b;
  sim = { id, kind, held: {}, paused: false, rate: kind === 'pins' ? 8 : 0, debt: 0, px: new Uint32Array(320 * 240), x: 0, y: 0, w: 0, h: 0, frame: null, text: [], halted: false, cycles: 0, last: performance.now(), mark: performance.now(), markCycles: 0 };
  say('ready', { f, kind, ms: { place: t2 - t1, route: t3 - t2, prove: t5 - t4 }, proof });
  tick();
}

const BATCH = 8192;
const RGB = Uint32Array.from({ length: 64 }, (_, c) =>
  0xff000000 | ((c & 3) * 85) << 16 | ((c >> 2 & 3) * 85) << 8 | (c >> 4 & 3) * 85);

function restart() {
  chip.reset();
  for (const p in sim.held) chip.set(p, sim.held[p]);
  Object.assign(sim, { x: 0, y: 0, w: 0, h: 0, text: [], halted: false, cycles: 0, markCycles: 0, mark: performance.now() });
  postMessage({ t: 'cleared', id: sim.id });
  tick();
}

// Runs n cycles and feeds the traced outputs to the attached display.
function advance(n) {
  const s = sim, tr = chip.run(n);
  s.cycles += n;
  if (s.kind === 'video') {
    for (let i = 0; i < n; i++) {
      const v = tr[i];
      if (v & 64) { if (s.x < 320 && s.y < 240) s.px[s.y * 320 + s.x] = RGB[v & 63]; s.x++; }
      else if (s.x) { s.w = Math.min(320, s.x); s.x = 0; s.y++; }
      if (v & 128 && s.y) { s.h = Math.min(240, s.y); s.y = 0; s.frame = true; s.frames = (s.frames || 0) + 1; }
    }
  } else if (s.kind === 'text') {
    for (let i = 0; i < n; i++) if (tr[i] & 1) s.text.push(tr[i] >> 1 & 255);
    if (tr[n - 1] >> 9 & 1) s.halted = true;
  }
}

function tick() {
  clearTimeout(timer);
  const s = sim;
  if (!s || s.paused || s.halted) return s && show();
  const now = performance.now();
  if (s.kind === 'video') {
    // Aim for 60 frames a second, and never fall into a backlog
    s.debt = Math.min(s.debt + (now - s.last) * 0.06, 2);
    while (s.debt >= 1 && performance.now() - now < 30) {
      const f = s.frames || 0;
      for (let k = 0; k < 40 && (s.frames || 0) === f; k++) advance(1024 + (s.cycles / 1024 & 7));
      s.debt--;
    }
  } else if (s.kind === 'text') {
    while (performance.now() - now < 14 && !s.halted) advance(BATCH);
  } else {
    s.debt = Math.min(s.debt + (now - s.last) * s.rate / 1000, BATCH);
    const n = Math.floor(s.debt);
    if (n) { advance(n); s.debt -= n; }
  }
  s.last = now;
  show();
  timer = setTimeout(tick, 8);
}

function show() {
  const s = sim, now = performance.now();
  const o = { t: 'sim', id: s.id, cycles: s.cycles, halted: s.halted, vals: chip.bytes().slice(chip.valsAt, chip.valsAt + chip.count) };
  const move = [o.vals.buffer];
  if (now - s.mark > 500) { o.mhz = (s.cycles - s.markCycles) / (now - s.mark) / 1000; s.mark = now; s.markCycles = s.cycles; }
  if (s.frame && s.w) {
    const p = new Uint32Array(s.w * s.h);
    for (let y = 0; y < s.h; y++) p.set(s.px.subarray(y * 320, y * 320 + s.w), y * s.w);
    Object.assign(o, { px: p.buffer, w: s.w, h: s.h }); move.push(p.buffer); s.frame = false;
  }
  if (s.text.length) { o.text = String.fromCharCode(...s.text.splice(0, 4000)); }
  postMessage(o, move);
}
