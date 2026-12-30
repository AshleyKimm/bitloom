{
const $ = id => document.getElementById(id);
const A = JSON.parse($('assets').textContent);
const mobile = matchMedia('(pointer: coarse)').matches;

const DESIGNS = [
  { id: 'pong', name: 'Pong', files: { v: 'pong.v' } },
  { id: 'riscv', name: 'RISC-V processor', files: { asm: 'mandel.s', v: 'riscv.v' } },
  { id: 'counter', name: 'Counter', files: { v: 'counter.v' } },
];
let design = DESIGNS[0], file = 'v', texts = {}, seq = 0, seed = 1, stale = false;
let synth = null, report = null, sites = null, wires = null, size = 0, vals = null, prev = null, heat = null, kind = '';

const store = {
  get(k) { try { return localStorage.getItem('bitloom.' + k); } catch { return null; } },
  set(k, v) { try { v == null ? localStorage.removeItem('bitloom.' + k) : localStorage.setItem('bitloom.' + k, v); } catch { /* private mode */ } },
};
const esc = s => s.replace(/[&<>"']/g, c => `&#${c.charCodeAt(0)};`);

// ---- Worker ----
const worker = new Worker(URL.createObjectURL(new Blob([A.worker], { type: 'text/javascript' })));
const raw = Uint8Array.from(atob(A.wasm), c => c.charCodeAt(0));
worker.postMessage({ cmd: 'init', wasm: raw }, [raw.buffer]);
const send = (cmd, o) => worker.postMessage({ cmd, ...o });

// ---- Editor ----
const WORDS = /\b(module|endmodule|input|output|wire|reg|integer|assign|always|initial|begin|end|if|else|case|casez|endcase|default|for|function|endfunction|parameter|localparam|posedge|generate|endgenerate|genvar|signed)\b/;
const V = new RegExp(`(\\/\\/.*|\\/\\*[\\s\\S]*?\\*\\/)|("[^"\\n]*")|${WORDS.source}|(\\b\\d*'s?[bdho][\\da-fxz_?]+|\\b\\d+\\b)`, 'gi');
const S = /(#.*)|("[^"\n]*")|(^[ \t]*\w+:|\.\w+)|(\b0x[\da-f]+|-?\b\d+\b)/gim;
function paint() {
  const t = $('code').value, re = file === 'v' ? V : S;
  let html = '', at = 0;
  for (const m of t.matchAll(re)) {
    const tag = m[1] ? 'i' : m[2] ? 's' : m[3] ? 'b' : 'u';
    html += esc(t.slice(at, m.index)) + `<${tag}>${esc(m[0])}</${tag}>`;
    at = m.index + m[0].length;
  }
  $('paint').innerHTML = html + esc(t.slice(at)) + '\n';
  $('gutter').innerHTML = t.split('\n').map((_, i) => `<span>${i + 1}</span>`).join('\n');
}
function open(f) {
  file = f;
  $('code').value = texts[f];
  $('files').innerHTML = Object.entries(design.files).map(([k, n]) => `<button role="tab" data-f="${k}" aria-selected="${k === f}">${n}</button>`).join('');
  paint(); edited();
  $('editor').scrollTo(0, 0);
}
function edited() {
  $('revert').hidden = Object.entries(design.files).every(([k, n]) => texts[k] === A.src[n]);
  $('build').textContent = stale ? 'Build my changes' : 'Build again';
}
$('files').onclick = e => e.target.dataset.f && open(e.target.dataset.f);
$('code').oninput = () => {
  texts[file] = $('code').value; stale = true;
  store.set(design.files[file], texts[file] === A.src[design.files[file]] ? null : texts[file]);
  problem(null); paint(); edited();
};
$('code').onkeydown = e => {
  if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); build(); }
  // Tab indents; Escape then Tab leaves the editor
  if (e.key === 'Escape') $('build').focus();
  if (e.key === 'Tab' && !e.shiftKey) { e.preventDefault(); $('code').setRangeText('    ', $('code').selectionStart, $('code').selectionEnd, 'end'); $('code').oninput(); }
};
$('revert').onclick = () => { for (const [k, n] of Object.entries(design.files)) { texts[k] = A.src[n]; store.set(n, null); } stale = true; problem(null); open(file); build(); };
function problem(p) {
  $('problem').hidden = !p;
  if (!p) return;
  if (p.file && p.file !== file && texts[p.file] != null) open(p.file);
  $('problem').textContent = p.line ? `Line ${p.line}: ${p.msg}` : p.msg;
  const g = $('gutter').children[p.line - 1];
  if (g) { g.className = 'bad'; $('editor').scrollTop = g.offsetTop - 120; }
}

// ---- Build ----
$('designs').innerHTML = DESIGNS.map(d => `<button data-d="${d.id}">${d.name}</button>`).join('');
$('designs').onclick = e => e.target.dataset.d && choose(e.target.dataset.d);
function choose(id) {
  design = DESIGNS.find(d => d.id === id);
  texts = {};
  for (const [k, n] of Object.entries(design.files)) texts[k] = store.get(n) ?? A.src[n];
  for (const b of $('designs').children) b.setAttribute('aria-current', b.dataset.d === id);
  problem(null); open(Object.keys(design.files)[0]); build();
}
function build() {
  stale = false; problem(null); edited();
  synth = report = sites = wires = vals = prev = heat = null; hover = -1;
  ['s0', 's1', 's2', 's3', 's4'].forEach(i => $(i).textContent = '');
  stage(0); device('');
  send('build', { id: ++seq, src: texts.v, asm: texts.asm, seed: seed++ });
}
$('build').onclick = build;
const stage = n => [...$('steps').children].forEach((l, i) => l.className = i < n ? 'ok' : i === n ? 'on' : '');
const ms = t => t < 1000 ? `${t.toFixed(0)} ms` : `${(t / 1000).toFixed(1)} s`;
const num = n => n.toLocaleString('en');

worker.onmessage = ({ data: m }) => {
  if (m.id !== seq) return;
  if (m.t === 'error' || m.t === 'fail') { problem(m); stage(-1); $('pace').textContent = 'Fix the problem in the source, then build again.'; }
  else if (m.t === 'synth') {
    synth = m.s; size = synth.size; view = null; stage(1);
    $('s0').textContent = `${num(synth.luts)} lookup tables, ${num(synth.ffs)} flip-flops${synth.rams ? `, ${synth.rams} memories` : ''}. ${ms(m.ms)}`;
  } else if (m.t === 'place') {
    if (m.size !== size) { size = m.size; view = null; }
    sites = m.sites; wires = null; if (m.done) stage(2);
    $('s1').textContent = `${num(synth.cells)} cells on a ${size}×${size} grid, ${num(Math.round(m.wire))} wire units`;
  } else if (m.t === 'route') {
    wires = m.wires;
    $('s2').textContent = m.over ? `Pass ${m.round}: ${num(m.over)} wires contested` : `Every wire has one owner after ${m.round} passes`;
  } else if (m.t === 'proving') stage(3);
  else if (m.t === 'ready') {
    report = m.f; kind = m.kind; stage(5);
    $('s1').textContent += `. ${ms(m.ms.place)}`; $('s2').textContent += `. ${ms(m.ms.route)}`;
    $('s3').textContent = `All ${num(m.proof.functions)} functions match the source. ${ms(m.ms.prove)}`;
    $('s4').textContent = `${num(report.bits.length / 2)} bytes. Real hardware with these delays could reach ${(1000 / report.period).toFixed(0)} MHz`;
    device(kind);
  } else if (m.t === 'cleared') { if (kind === 'text') term.textContent = ''; }
  else if (m.t === 'sim') live(m);
  draw();
};

// ---- Outputs and controls ----
let screen, term, lamps = [], paused = false, buses = [];
const PONG = [['btn[0]', 'Left up', 'w'], ['btn[1]', 'Left down', 's'], ['btn[2]', 'Right up', 'ArrowUp'], ['btn[3]', 'Right down', 'ArrowDown']];
let keymap = {};
function device(k) {
  paused = false; $('pause').textContent = 'Pause'; keymap = {}; lamps = [];
  $('run').hidden = !k; $('speed').hidden = k !== 'pins'; $('keys').innerHTML = '';
  if (!k) { $('stage').innerHTML = '<canvas width="160" height="120"></canvas>'; $('pace').textContent = 'Building the chip'; return; }
  if (k === 'video') { screen = $('stage').querySelector('canvas'); }
  if (k === 'text') { $('stage').innerHTML = '<pre tabindex="0" aria-label="Text printed by the processor"></pre>'; term = $('stage').firstChild; }
  if (k === 'pins') {
    const groups = {};
    for (const p of Object.keys(report.pins)) if (!report.inputs.includes(p)) {
      const [, n, i] = p.match(/^(.*?)(?:\[(\d+)\])?$/); (groups[n] ??= [])[i ?? 0] = p;
    }
    buses = Object.entries(groups);
    $('stage').innerHTML = `<dl>${buses.map(([n, b]) => `<div><dt>${esc(n)} = <span></span></dt><dd class="lamps">${b.map(() => '<i></i>').join('')}</dd></div>`).join('')}</dl>`;
    lamps = [...$('stage').querySelectorAll('dl > div')];
    $('rate').oninput();
  }
  const pong = design.id === 'pong' && report.inputs.includes('btn[5]');
  if (pong) {
    $('keys').innerHTML = `<p>${mobile ? 'You play the left paddle.' : 'You play the left paddle: press W and S.'} The chip plays the right one.</p>` +
      PONG.map(([p, n], i) => `<button data-hold="${p}"${i > 1 ? ' hidden' : ''}>${n}</button>`).join('') +
      '<button data-toggle="btn[4]" aria-pressed="false">Two players</button><button data-hold="btn[5]">New game</button>';
    for (const [p, , key] of PONG) keymap[key] = p;
  } else {
    $('keys').innerHTML = report.inputs.map(p => `<button data-toggle="${esc(p)}" aria-pressed="false">${esc(p)}</button>`).join('');
  }
}
const drive = (pin, v) => {
  send('input', { pin, v });
  const b = [...$('keys').children].find(b => b.dataset.hold === pin); if (b) b.classList.toggle('down', v);
};
$('keys').onpointerdown = e => { const p = e.target.dataset.hold; if (p) { e.target.setPointerCapture(e.pointerId); drive(p, true); } };
$('keys').onpointerup = $('keys').onpointercancel = e => e.target.dataset.hold && drive(e.target.dataset.hold, false);
$('keys').onclick = e => {
  const p = e.target.dataset.toggle; if (!p) return;
  const on = e.target.getAttribute('aria-pressed') !== 'true';
  e.target.setAttribute('aria-pressed', on); drive(p, on);
  if (p === 'btn[4]' && design.id === 'pong') {
    for (const b of $('keys').children) if (/btn\[[23]\]/.test(b.dataset.hold)) b.hidden = !on;
    $('keys').firstChild.textContent = on ? (mobile ? 'Left and right paddles each have a player.' : 'Left paddle: W and S. Right paddle: up and down arrows.') : (mobile ? 'You play the left paddle. The chip plays the right one.' : 'You play the left paddle: press W and S. The chip plays the right one.');
  }
};
for (const type of ['keydown', 'keyup']) addEventListener(type, e => {
  const typing = e.target.matches('textarea, input'), key = e.key.length === 1 ? e.key.toLowerCase() : e.key, pin = keymap[key];
  if (type === 'keyup' ? !pin : (!pin || typing || e.repeat || e.ctrlKey || e.metaKey)) { if (pin && !typing && e.repeat) e.preventDefault(); return; }
  if (key.startsWith('Arrow') && $('keys').querySelector('[data-toggle]')?.getAttribute('aria-pressed') !== 'true') return;
  if (!typing) e.preventDefault();
  drive(pin, type === 'keydown');
});
$('pause').onclick = () => { paused = !paused; $('pause').textContent = paused ? 'Resume' : 'Pause'; send('pause', { on: paused }); };
$('step').onclick = () => { paused = true; $('pause').textContent = 'Resume'; send('step'); };
$('reset').onclick = () => { paused = false; $('pause').textContent = 'Pause'; send('pause', { on: false }); send('reset'); };
$('rate').oninput = () => {
  const hz = 2 ** $('rate').value; send('rate', { rate: hz });
  $('hz').textContent = hz < 1000 ? `${hz} Hz` : hz < 1e6 ? `${(hz / 1000).toFixed(0)} kHz` : `${(hz / 1e6).toFixed(0)} MHz`;
};
let speed = 0;
function live(m) {
  prev = vals; vals = m.vals;
  heat ??= new Float32Array(vals.length);
  for (let i = 0; i < vals.length; i++) heat[i] = prev && prev[i] !== vals[i] ? 1 : heat[i] * 0.86;
  if (m.px && screen) {
    if (screen.width !== m.w || screen.height !== m.h) { screen.width = m.w; screen.height = m.h; }
    screen.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(m.px), m.w, m.h), 0, 0);
  }
  if (m.text && kind === 'text') {
    const end = term.scrollHeight - term.scrollTop - term.clientHeight < 30;
    term.append(m.text);
    if (end) term.scrollTop = term.scrollHeight;
  }
  if (kind === 'pins') buses.forEach(([, b], k) => {
    let v = 0n; const l = lamps[k].querySelectorAll('i');
    b.forEach((p, i) => { const on = vals[report.pins[p]]; v |= BigInt(on) << BigInt(i); l[b.length - 1 - i].className = on ? 'on' : ''; });
    lamps[k].querySelector('span').textContent = v;
  });
  if (m.mhz != null) speed = m.mhz;
  $('pace').textContent = m.halted ? `Program finished after ${num(m.cycles)} clock cycles.`
    : paused ? `Paused at clock ${num(m.cycles)}.`
    : kind === 'pins' ? `${num(m.cycles)} clock cycles so far.`
    : `Simulating ${speed.toFixed(2)} million clocks a second, ${num(m.cycles)} so far.`;
}

// ---- Chip map ----
const die = $('die'), g = die.getContext('2d');
let view = null, hover = -1, slow = false, queued = false;
const DX = [1, 0, -1, 0], DY = [0, 1, 0, -1];
function draw() { if (!queued) { queued = true; requestAnimationFrame(() => { queued = false; render(); }); } }
new ResizeObserver(() => { view = null; draw(); }).observe(die);
function fit() {
  const w = die.clientWidth, h = die.clientHeight, u = Math.min(w, h - 20) / size;
  return { u, x: (w - u * size) / 2, y: (h - u * size) / 2, min: u };
}
// Position of cell i in grid units
function at(i) {
  const x = sites[i * 3], y = sites[i * 3 + 1], z = sites[i * 3 + 2], k = synth.kinds[i];
  if (k === 2) return [x + 0.5, y + 0.5];
  if (k > 2) return y === 0 || y === size - 1 ? [x + 0.14 + z * 0.103, y + 0.5] : [x + 0.5, y + 0.14 + z * 0.103];
  return [x + 0.32 + (z & 1) * 0.36, y + 0.2 + (z >> 1) * 0.2];
}
function render() {
  const w = die.clientWidth, h = die.clientHeight, r = Math.min(devicePixelRatio || 1, 2);
  if (die.width !== Math.round(w * r) || die.height !== Math.round(h * r)) { die.width = Math.round(w * r); die.height = Math.round(h * r); }
  g.setTransform(r, 0, 0, r, 0, 0); g.fillStyle = '#160f26'; g.fillRect(0, 0, w, h);
  if (!synth) return;
  view ??= fit();
  const { u, x: ox, y: oy } = view, X = x => ox + x * u, Y = y => oy + y * u;
  for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) {
    const ex = x === 0 || x === size - 1, ey = y === 0 || y === size - 1;
    if (ex && ey) continue;
    g.fillStyle = ex || ey ? '#2b1d10' : x % 8 === 4 ? '#0f2c38' : '#231838';
    g.fillRect(X(x + 0.12), Y(y + 0.12), u * 0.76, u * 0.76);
  }
  if (wires) {
    // Threads are batched by look: direction, then brightness
    const paths = Array.from({ length: 6 }, () => new Path2D()), pick = new Path2D();
    const net = hover >= 0 && report ? report.cellSig[hover] : -2;
    for (let i = 0; i < wires.length; i += 6) {
      const d = wires[i + 3], len = wires[i + 2], t = wires[i + 4], up = d & 1;
      const off = 0.06 + ((len === 1 ? t : t + 12) + (d > 1 ? 20 : 0)) * 0.022;
      const x0 = wires[i] + (up ? off : 0.5), y0 = wires[i + 1] + (up ? 0.5 : off);
      const s = report ? report.netSig[wires[i + 5]] : -1;
      const b = !heat || s < 0 ? 1 : heat[s] > 0.25 ? 2 : vals[s] ? 1 : 0;
      const p = s === net ? pick : paths[up * 3 + b];
      p.moveTo(X(x0), Y(y0)); p.lineTo(X(x0 + DX[d] * len), Y(y0 + DY[d] * len));
    }
    const looks = ['#1b6d6b', '#26a89d', '#7dfff0', '#7d2f54', '#cc4a78', '#ffb3cb'];
    [0, 3, 1, 4, 2, 5].forEach(k => { g.strokeStyle = looks[k]; g.lineWidth = Math.max(0.5, u * 0.016) * (k % 3 === 2 ? 1.6 : 1); g.stroke(paths[k]); });
    g.strokeStyle = '#ffc914'; g.lineWidth = Math.max(2, u * 0.05); g.stroke(pick);
  }
  if (sites) for (let i = 0; i < synth.kinds.length; i++) {
    const [x, y] = at(i), k = synth.kinds[i], s = report ? report.cellSig[i] : -1;
    const hot = heat && s >= 0 ? heat[s] : 0;
    g.fillStyle = i === hover ? '#fff' : hot > 0.25 ? '#fff6d6' : k === 2 ? '#4fb3d9' : k > 2 ? '#e5a800' : k ? '#ff5d8f' : '#8d78c9';
    if (k === 2) g.fillRect(X(x - 0.28), Y(y - 0.28), u * 0.56, u * 0.56);
    else if (k > 2) g.fillRect(X(x) - u * 0.04, Y(y) - u * 0.04, u * 0.08, u * 0.08);
    else g.fillRect(X(x - 0.13), Y(y - 0.065), u * 0.26, u * 0.13);
  }
  if (slow && report) {
    g.strokeStyle = '#ffc914'; g.lineWidth = Math.max(2.5, u * 0.07); g.lineJoin = 'round'; g.beginPath();
    for (const [c] of report.path) { const [x, y] = at(c); g.lineTo(X(x), Y(y)); }
    g.stroke();
    g.fillStyle = '#ffc914';
    for (const [c] of report.path) { const [x, y] = at(c); g.beginPath(); g.arc(X(x), Y(y), Math.max(3.5, u * 0.12), 0, 7); g.fill(); }
  }
}
const KIND = ['Lookup table', 'Flip-flop', 'Memory block', 'Input pin', 'Output pin'];
function tip(t) { $('tip').hidden = !t; $('tip').textContent = t || ''; }
function slowTip() { tip(slow && report ? `The slowest path takes ${report.period.toFixed(1)} ns through ${report.path.length} cells, from ${synth.names[report.path[0][0]]} to ${synth.names[report.path.at(-1)[0]]}.` : ''); }
let drag = null;
die.onpointerdown = e => { drag = [e.clientX, e.clientY]; if (e.pointerType === 'mouse') die.setPointerCapture(e.pointerId); };
die.onpointerup = die.onpointercancel = () => { drag = null; };
die.onpointermove = e => {
  if (drag && view && e.buttons) { view.x += e.clientX - drag[0]; view.y += e.clientY - drag[1]; drag = [e.clientX, e.clientY]; draw(); return; }
  if (!sites || !view) return;
  const r = die.getBoundingClientRect(), px = (e.clientX - r.left - view.x) / view.u, py = (e.clientY - r.top - view.y) / view.u;
  let best = 0.06, hit = -1;
  for (let i = 0; i < synth.kinds.length; i++) { const [x, y] = at(i), d = (x - px) ** 2 + (y - py) ** 2; if (d < best) { best = d; hit = i; } }
  if (hit !== hover) {
    hover = hit;
    if (hit < 0) slowTip(); else tip(synth.kinds[hit] ? `${KIND[synth.kinds[hit]]} ${synth.names[hit]}` : KIND[0]);
    draw();
  }
};
die.onpointerleave = () => { if (hover >= 0) { hover = -1; slowTip(); draw(); } };
function zoom(f) {
  view ??= fit();
  const u = Math.min(Math.max(view.u * f, view.min), view.min * 12), k = u / view.u, cx = die.clientWidth / 2, cy = die.clientHeight / 2;
  if (u === view.min) view = fit(); else { view.x = cx - (cx - view.x) * k; view.y = cy - (cy - view.y) * k; view.u = u; }
  draw();
}
$('in').onclick = () => synth && zoom(1.6);
$('out').onclick = () => synth && zoom(1 / 1.6);
$('slow').onclick = () => { slow = !slow; $('slow').setAttribute('aria-pressed', slow); slowTip(); draw(); };
die.onkeydown = e => {
  const m = { ArrowLeft: [40, 0], ArrowRight: [-40, 0], ArrowUp: [0, 40], ArrowDown: [0, -40] }[e.key];
  if (m && view && !keymap[e.key]) { view.x += m[0]; view.y += m[1]; draw(); e.preventDefault(); }
  if (synth && (e.key === '+' || e.key === '=')) zoom(1.6);
  if (synth && e.key === '-') zoom(1 / 1.6);
};

window.bitloom = { state: () => ({ kind, synth, report, cycles: $('pace').textContent, speed }) };
choose('pong');
}
