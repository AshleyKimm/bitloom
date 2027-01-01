{
const $ = id => document.getElementById(id);
const A = JSON.parse($('assets').textContent);
const mobile = matchMedia('(pointer: coarse)').matches;

const DESIGNS = [
  { id: 'pong', name: 'Pong', files: { v: 'pong.v' } },
  { id: 'snake', name: 'Snake', files: { asm: 'snake.s', v: 'console.v', lib: 'cpu.v' },
    note: ['The chip is a processor running Snake, and it plays itself until you steer with the arrow keys.', 'The chip is a processor running Snake, and it plays itself until you steer.'],
    pad: [['btn[0]', 'Up', 'ArrowUp', 'w'], ['btn[1]', 'Left', 'ArrowLeft', 'a'], ['btn[2]', 'Down', 'ArrowDown', 's'], ['btn[3]', 'Right', 'ArrowRight', 'd']] },
  { id: 'riscv', name: 'RISC-V processor', files: { asm: 'mandel.s', v: 'riscv.v', lib: 'cpu.v' } },
  { id: 'counter', name: 'Counter', files: { v: 'counter.v' } },
  { id: 'own', name: 'Your own', own: true, files: { v: 'main.v' },
    note: ['Steer with the arrow keys. If they move the text cursor instead, click outside the code.', 'Hold a button to steer.'],
    pad: [['btn[0]', 'Up', 'ArrowUp', 'w'], ['btn[1]', 'Left', 'ArrowLeft', 'a'], ['btn[2]', 'Down', 'ArrowDown', 's'], ['btn[3]', 'Right', 'ArrowRight', 'd']] },
];
const STARTS = [
  // starting file, name, what it is, files that go with it
  ['', 'Blank', 'An empty file. Write everything yourself.'],
  ['start-lights.v', 'Lights and switches', 'A light that runs along a row. The best place to begin.'],
  ['start-screen.v', 'Screen and arrow keys', 'A box you can steer, ready to turn into a game.'],
  ['start-text.v', 'Text printer', 'Prints a message one character at a time.'],
  ['start-parts.v', 'Two files', 'A two-digit counter built from a smaller module.', ['digit.v']],
];
let design = DESIGNS[0], file = 'v', texts = {}, seq = 0, seed = 1, stale = false, idle = false;
let synth = null, report = null, sites = null, wires = null, size = 0, vals = null, prev = null, heat = null, kind = '';

const store = {
  get(k) { try { return localStorage.getItem('bitloom.' + k); } catch { return null; } },
  set(k, v) { try { v == null ? localStorage.removeItem('bitloom.' + k) : localStorage.setItem('bitloom.' + k, v); } catch { /* private mode */ } },
};
// Your own files: [id, name, text] for each, with the main file first under 'v'
function loadOwn() {
  let list = null;
  try { list = JSON.parse(store.get('own')); } catch { /* damaged: treat as new */ }
  // Saved before there could be several files
  if (!Array.isArray(list) || list[0]?.[0] !== 'v') { const old = store.get('yours.v'); list = old == null ? [] : [['v', 'main.v', old]]; }
  return list;
}
const ownList = () => Object.entries(design.files).map(([k, n]) => [k, n, texts[k]]);
let savedOwn = true;
function saveOwn() { const s = JSON.stringify(ownList()); store.set('own', s); savedOwn = store.get('own') === s; }
// Verilog files in the order they are built. The main one goes last, because
// the last module that no other module uses becomes the top.
const order = () => [...Object.keys(design.files).filter(k => k !== 'v' && k !== 'asm'), 'v'];
// Line n of the joined source, as a file and a line in it
function locate(n) {
  for (const k of order()) { const c = texts[k].split('\n').length; if (n <= c) return [k, n]; n -= c; }
  return ['v', null];
}
const esc = s => s.replace(/[&<>"']/g, c => `&#${c.charCodeAt(0)};`);

// ---- Status ----
// phase: idle, a build step, ready or problem. now: the latest from the simulator.
let phase = 'idle', now = null, cap = null, took = 0, proved = 0;
const FACTS = [
  ['Now', { state: 'State', cycles: 'Clock cycles run', rate: 'Simulation speed', code: 'Code', saved: 'Edits' }],
  ['Space used', { cells: 'Logic cells', ffs: 'Flip-flops', rams: 'Memories', pads: 'Pins' }],
  ['Speed', { mhz: 'Top clock speed', path: 'Slowest path', from: 'Starts at', to: 'Ends at', depth: 'Lookup tables in a row' }],
  ['Build', { top: 'Top module', clock: 'Clock signal', grid: 'Chip size', bytes: 'Bitstream', proof: 'Proved correct', warn: 'Warnings', took: 'Build time' }],
];
$('facts').innerHTML = FACTS.map(([t, rows]) => `<div><h3>${t}</h3><dl>${Object.entries(rows).map(([k, n]) =>
  `<div><dt>${n}</dt><dd id="f-${k}"></dd>${t === 'Space used' ? '<div class="bar" aria-hidden="true"><i></i></div>' : ''}</div>`).join('')}</dl></div>`).join('');
const put = (e, t) => { if (e.textContent !== t) e.textContent = t; };
function status() {
  const on = phase === 'ready';
  const [s, name] = phase === 'idle' ? ['', 'Not built yet'] : phase === 'problem' ? ['bad', 'Needs a fix'] : !on ? ['busy', phase]
    : now?.halted ? ['done', 'Finished'] : paused ? ['done', 'Paused'] : ['run', 'Running'];
  const changed = stale && phase !== 'idle', own = design.own, names = Object.keys(design.files), n = design.files[file];
  $('state').dataset.s = s;
  put($('state').children[1], name);
  put($('state').children[2], changed ? 'Your latest edits are not built yet.' : '');
  const fact = (k, t) => put($('f-' + k), t ?? '–');
  fact('state', name);
  fact('cycles', on && now ? num(now.cycles) : null);
  fact('rate', !on || !now ? null : now.halted || paused ? 'Stopped' : kind === 'pins' ? $('hz').textContent : `${speed.toFixed(2)} MHz`);
  const lines = names.reduce((t, k) => t + (texts[k] ? texts[k].trimEnd().split('\n').length : 0), 0);
  fact('code', `${names.length > 1 ? `${names.length} files` : n}, ${num(lines)} line${lines === 1 ? '' : 's'}`);
  const edits = own ? names.some(k => texts[k]) : names.some(k => texts[k] !== A.src[design.files[k]]);
  const kept = own ? savedOwn : names.every(k => texts[k] === (store.get(design.files[k]) ?? A.src[design.files[k]]));
  fact('saved', !edits ? 'None' : kept ? 'Saved in this browser' : 'Not saved');
  const pads = synth?.kinds.filter(k => k > 2).length;
  [['cells', synth?.cells, 0], ['ffs', synth?.ffs, 0], ['rams', synth?.rams, 1], ['pads', pads, 2]].forEach(([k, v, c]) => {
    const all = synth && cap ? cap[c] : 0;
    fact(k, all ? `${num(v)} of ${num(all)} (${v && v / all < 0.01 ? 'under 1' : Math.round(v / all * 100)}%)` : null);
    $('f-' + k).nextElementSibling.firstChild.style.width = all ? `${Math.min(100, v / all * 100)}%` : 0;
  });
  const p = report?.path, cell = c => synth.names[c[0]] || 'unnamed logic';
  fact('mhz', report && `${(1000 / report.period).toFixed(0)} MHz`);
  fact('path', report && `${report.period.toFixed(1)} ns, ${p.length} cells`);
  fact('from', p?.length ? cell(p[0]) : null); fact('to', p?.length ? cell(p.at(-1)) : null);
  fact('depth', synth && num(synth.depth));
  fact('top', synth?.top); fact('clock', synth && (synth.clock ?? 'None'));
  fact('grid', synth && `${size}×${size} tiles`);
  fact('bytes', report && `${num(report.bits.length / 2)} bytes`);
  fact('proof', report && `${num(proved)} of ${num(proved)} functions`);
  fact('warn', synth && num(synth.warnings.length));
  fact('took', report && ms(took));
}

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
  const t = $('code').value, re = file === 'asm' ? S : V;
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
  $('files').innerHTML = Object.entries(design.files).map(([k, n]) => `<button role="tab" data-f="${k}" aria-selected="${k === f}">${esc(n)}</button>`).join('');
  $('code').placeholder = design.own ? `module ${f === 'v' ? 'my_chip' : design.files[f].replace(/\.\w+$/, '').replace(/\W/g, '_')} (\n    input  wire clk,\n    ...` : '';
  ask();
  paint(); edited();
  $('editor').scrollTo(0, 0);
}
function edited() {
  $('revert').hidden = design.own || Object.entries(design.files).every(([k, n]) => texts[k] === A.src[n]);
  $('build').textContent = idle ? 'Build chip' : stale ? 'Build my changes' : 'Build again';
  status();
}
$('files').onclick = e => e.target.dataset.f && open(e.target.dataset.f);
$('code').oninput = () => {
  texts[file] = $('code').value; stale = true;
  if (design.own) saveOwn();
  else store.set(design.files[file], texts[file] === A.src[design.files[file]] ? null : texts[file]);
  problem(null); paint(); edited();
};
$('code').onkeydown = e => {
  if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); build(); }
  // Tab indents; Escape then Tab leaves the editor
  if (e.key === 'Escape') $('build').focus();
  if (e.key === 'Tab' && !e.shiftKey) { e.preventDefault(); $('code').setRangeText('    ', $('code').selectionStart, $('code').selectionEnd, 'end'); $('code').oninput(); }
};
$('revert').onclick = () => { for (const [k, n] of Object.entries(design.files)) { texts[k] = A.src[n]; store.set(n, null); } stale = true; problem(null); open(file); build(); };
// ---- Writing your own ----
// Asks for a file name, or for a yes, in place of the row of file buttons
let answer = null;
function ask(label, button, value, done) {
  answer = done;
  const on = !!done, [p, box] = [$('ask').querySelector('p'), $('ask').querySelector('input')];
  $('ask').hidden = !on; $('tasks').hidden = on || !design.own || !$('starts').hidden;
  $('remove').hidden = file === 'v';
  p.hidden = true;
  if (!on) return;
  $('ask').querySelector('span').textContent = label; $('yes').textContent = button;
  box.hidden = value == null; box.value = value ?? '';
  if (value == null) $('no').focus(); else { box.focus(); box.setSelectionRange(0, value.replace(/\.\w+$/, '').length); }
}
$('ask').onsubmit = e => {
  e.preventDefault();
  const why = answer($('ask').querySelector('input').value.trim()), p = $('ask').querySelector('p');
  if (why) { p.textContent = why; p.hidden = false; }
};
$('no').onclick = () => { ask(); $('code').focus(); };
$('ask').onkeydown = e => { if (e.key === 'Escape') $('no').onclick(); };
// Returns [name] or [, what is wrong with it]
function named(s, self) {
  if (!s) return [, 'Type a name for the file.'];
  if (!/\.\w+$/.test(s)) s += '.v';
  if (!/^[\w-][\w.-]*\.v$/i.test(s)) return [, 'Use letters, numbers, - and _, ending in .v'];
  if (Object.entries(design.files).some(([k, n]) => k !== self && n.toLowerCase() === s.toLowerCase())) return [, `There is already a file called ${s}.`];
  return [s];
}
$('add').onclick = () => ask('Name', 'Create', 'part.v', s => {
  const [n, why] = named(s); if (why) return why;
  let i = 1; while (design.files['f' + i]) i++;
  design.files['f' + i] = n; texts['f' + i] = ''; stale = true;
  saveOwn(); open('f' + i); $('code').focus();
});
$('rename').onclick = () => ask('Name', 'Rename', design.files[file], s => {
  const [n, why] = named(s, file); if (why) return why;
  design.files[file] = n; saveOwn(); open(file); $('code').focus();
});
$('remove').onclick = () => ask(`Delete ${design.files[file]}? This can't be undone.`, 'Delete', null, () => {
  delete design.files[file]; delete texts[file]; stale = true;
  problem(null); saveOwn(); open('v');
});
$('over').onclick = () => pick(true);
function pick(on) {
  $('starts').hidden = !on;
  $('editor').hidden = $('build').hidden = on;
  if (on) {
    const known = Object.values(A.src), mine = Object.values(texts).some(t => t?.trim() && !known.includes(t));
    $('starts').innerHTML = `<h2>Make your own chip</h2><p>${mine ? 'Choosing one of these replaces all the files you have now.' : 'Pick something to start from. Your code is saved in this browser.'}</p>` +
      (mine ? '<button data-keep><b>Keep my files</b>Go back to the editor.</button>' : '') +
      STARTS.map(([f, n, what]) => `<button data-start="${f}"><b>${n}</b>${what}</button>`).join('');
    problem(null); $('notes').hidden = true;
  }
  $('files').hidden = on; ask(); edited();
}
$('starts').onclick = e => {
  const b = e.target.closest('button'); if (!b) return;
  const f = b.dataset.start;
  if (f != null) {
    design.files = { v: 'main.v' }; texts = { v: f ? A.src[f] : '' };
    (STARTS.find(s => s[0] === f)[3] ?? []).forEach((n, i) => { design.files['f' + (i + 1)] = n; texts['f' + (i + 1)] = A.src[n]; });
    saveOwn(); stale = false;
  }
  pick(false);
  if (f == null) { $('code').focus(); return; }
  open('v');
  // Let the keys reach the chip, not the editor
  $('code').blur();
  if (f) build(); else { rest(); $('code').focus(); }
};
// Nothing built yet: explain how a chip's pins become something to look at
function rest() {
  idle = true; phase = 'idle'; clear(); send('stop', { id: ++seq }); stage(-1); edited();
  $('stage').innerHTML = `<dl id="guide">
    <dt>Lights and switches</dt><dd>Every output is shown as lights and every input as a switch.</dd>
    <dt>A screen</dt><dd>Name your outputs <code>rgb[5:0]</code>, <code>de</code> and <code>vsync</code>. An input <code>btn[3:0]</code> follows the arrow keys.</dd>
    <dt>Text</dt><dd>Name your outputs <code>tx_valid</code> and <code>tx_data[7:0]</code>.</dd></dl>`;
  $('pace').textContent = 'Write a module, then build it. The clock can have any name.';
  draw();
}
function problem(p) {
  $('problem').hidden = !p;
  if (!p) return;
  if (p.file === 'v' && p.line) { const [f, line] = locate(p.line); p = { ...p, file: f, line }; }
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
  if (design.own) {
    const list = loadOwn();
    design.files = list.length ? Object.fromEntries(list.map(([k, n]) => [k, n])) : { v: 'main.v' };
    for (const [k, , t] of list) texts[k] = t;
  } else for (const [k, n] of Object.entries(design.files)) texts[k] = store.get(n) ?? A.src[n];
  idle = stale = false;
  for (const b of $('designs').children) b.setAttribute('aria-current', b.dataset.d === id);
  problem(null); pick(false); open(Object.keys(design.files)[0]);
  if (!design.own) return build();
  if (Object.values(texts).some(t => t.trim())) return build();
  rest();
  if (texts.v == null) pick(true);
}
function clear() {
  $('notes').hidden = true; now = cap = null; speed = 0;
  synth = report = sites = wires = vals = prev = heat = null; hover = -1;
  ['s0', 's1', 's2', 's3', 's4'].forEach(i => $(i).textContent = '');
  tape = null; $('scope').hidden = true; $('record').disabled = $('vcd').disabled = true;
  $('wavenote').textContent = 'Record to see every register, input and output, clock by clock.';
  device('');
}
function build() {
  stale = idle = false; problem(null); clear(); stage(0); phase = 'Synthesising'; edited();
  send('build', { id: ++seq, src: order().map(k => texts[k]).join('\n'), asm: texts.asm, seed: seed++ });
}
$('build').onclick = build;
const stage = n => [...$('steps').children].forEach((l, i) => l.className = i < n ? 'ok' : i === n ? 'on' : '');
const ms = t => t < 1000 ? `${t.toFixed(0)} ms` : `${(t / 1000).toFixed(1)} s`;
const num = n => n.toLocaleString('en');

worker.onmessage = ({ data: m }) => {
  if (m.id !== seq) return;
  if (m.t === 'error' || m.t === 'fail') { phase = 'problem'; problem(m); stage(-1); $('pace').textContent = 'Fix the problem in the source, then build again.'; }
  else if (m.t === 'synth') {
    synth = m.s; size = synth.size; view = null; stage(1); phase = 'Placing'; took = m.ms;
    // Warnings count lines through all the files, so say which file each is in
    const many = order().length > 1;
    synth.warnings = synth.warnings.map(w => w.replace(/\bline (\d+)/, (_, n) => { const [f, l] = locate(+n); return `${many ? design.files[f] + ' ' : ''}line ${l}`; }));
    $('notes').hidden = !synth.warnings.length;
    $('notes').textContent = synth.warnings.map(w => w[0].toUpperCase() + w.slice(1) + '.').join('\n');
    $('s0').textContent = `${num(synth.luts)} lookup tables, ${num(synth.ffs)} flip-flops${synth.rams ? `, ${synth.rams} memories` : ''}. ${ms(m.ms)}`;
  } else if (m.t === 'place') {
    if (m.size !== size) { size = m.size; view = null; }
    sites = m.sites; wires = null; cap = m.cap; phase = m.done ? 'Routing' : 'Placing'; if (m.done) stage(2);
    $('s1').textContent = `${num(synth.cells)} cells on a ${size}×${size} grid, ${num(Math.round(m.wire))} wire units`;
  } else if (m.t === 'route') {
    wires = m.wires;
    $('s2').textContent = m.over ? `Pass ${m.round}: ${num(m.over)} wires contested` : `Every wire has one owner after ${m.round} passes`;
  } else if (m.t === 'proving') { stage(3); phase = 'Proving'; }
  else if (m.t === 'ready') {
    report = m.f; kind = m.kind; stage(5); phase = 'ready'; proved = m.proof.functions; took += m.ms.place + m.ms.route + m.ms.prove;
    $('s1').textContent += `. ${ms(m.ms.place)}`; $('s2').textContent += `. ${ms(m.ms.route)}`;
    $('s3').textContent = `All ${num(m.proof.functions)} functions match the source. ${ms(m.ms.prove)}`;
    $('s4').textContent = `${num(report.bits.length / 2)} bytes. Real hardware with these delays could reach ${(1000 / report.period).toFixed(0)} MHz`;
    device(kind); probes(); $('record').disabled = false;
  } else if (m.t === 'cleared') { if (kind === 'text') term.textContent = ''; }
  else if (m.t === 'waves') { tape = m; showWaves(); return; }
  else if (m.t === 'sim') { now = m; live(m); }
  status(); draw();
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
  } else if (design.pad?.every(([p]) => report.inputs.includes(p))) {
    $('keys').innerHTML = `<p>${design.note[+mobile]}</p>` + design.pad.map(([p, n]) => `<button data-hold="${p}">${n}</button>`).join('');
    for (const [p, , ...keys] of design.pad) for (const k of keys) keymap[k] = p;
    if (design.own) $('keys').innerHTML += report.inputs.filter(p => !design.pad.some(b => b[0] === p)).map(p => `<button data-toggle="${esc(p)}" aria-pressed="false">${esc(p)}</button>`).join('');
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
  if (design.id === 'pong' && key.startsWith('Arrow') && $('keys').querySelector('[data-toggle]')?.getAttribute('aria-pressed') !== 'true') return;
  if (!typing) e.preventDefault();
  drive(pin, type === 'keydown');
});
$('pause').onclick = () => { paused = !paused; $('pause').textContent = paused ? 'Resume' : 'Pause'; send('pause', { on: paused }); status(); };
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

// ---- Waveforms ----
let tape = null, signals = [], sigList = [];
const CW = 26, RH = 28;
// Collects registers and pins into named buses, most significant bit last
function probes() {
  const by = new Map(), index = new Map(); sigList = [];
  synth.names.forEach((name, i) => {
    const k = synth.kinds[i]; if (k === 0 || k === 2) return;
    const sig = k === 4 ? report.pins[name] : report.cellSig[i];
    const [, n, b] = name.match(/^(.*?)(?:\[(\d+)\])?$/);
    if (!by.has(n)) by.set(n, { name: n, rank: k > 2 ? 0 : 1, bits: [] });
    if (!index.has(sig)) { index.set(sig, sigList.length); sigList.push(sig); }
    // An output register and its pin share a name; keep one of them
    const bits = by.get(n).bits; if (!bits.some(x => x[0] === +(b ?? 0))) bits.push([+(b ?? 0), index.get(sig)]);
  });
  signals = [...by.values()].sort((a, b) => a.rank - b.rank || a.name.localeCompare(b.name));
  // Bits the optimiser removed are constant, so they are left out and noted
  for (const s of signals) { s.bits.sort((a, b) => a[0] - b[0]); s.gap = s.bits.at(-1)[0] !== s.bits.length - 1; }
}
function valueAt(s, c) {
  let v = 0n; const row = c * sigList.length;
  for (const [b, i] of s.bits) if (tape.data[row + i]) v |= 1n << BigInt(b);
  return v;
}
function showWaves() {
  const q = $('find').value.trim().toLowerCase(), list = signals.filter(s => s.name.toLowerCase().includes(q));
  $('scope').hidden = !list.length; $('vcd').disabled = false;
  $('wavenote').textContent = list.length ? `Clocks ${num(tape.from)} to ${num(tape.from + tape.clocks - 1)}. Values are hexadecimal.${list.some(s => s.gap) ? ' Bits marked * were removed because they never change or nothing uses them.' : ''}` : 'No signal has that name.';
  $('names').innerHTML = list.map(s => `<li title="${esc(s.name)}">${esc(s.name)}${s.gap ? '*' : ''}</li>`).join('');
  const c = $('trace'), w = tape.clocks * CW, h = 26 + list.length * RH, r = Math.min(devicePixelRatio || 1, 2, 16000 / Math.max(w, h));
  c.width = w * r; c.height = h * r; c.style.width = w + 'px'; c.style.height = h + 'px';
  const x = c.getContext('2d'); x.scale(r, r); x.font = '12px "Martian Mono", Consolas, monospace'; x.textBaseline = 'middle';
  x.fillStyle = '#ffc914';
  for (let i = 0; i < tape.clocks; i += 8) { x.fillText(tape.from + i, i * CW + 3, 13); x.fillRect(i * CW, 0, 1, 26); }
  list.forEach((s, k) => {
    const y = 26 + k * RH, top = y + 6, low = y + RH - 6;
    x.strokeStyle = s.bits.length > 1 || s.gap ? '#2fd3c3' : '#ff5d8f'; x.lineWidth = 1.5; x.beginPath();
    let from = 0, v = valueAt(s, 0);
    for (let i = 1; i <= tape.clocks; i++) {
      const n = i < tape.clocks ? valueAt(s, i) : null;
      if (n === v) continue;
      const a = from * CW, b = i * CW;
      if (s.bits.length > 1 || s.gap) {
        x.moveTo(a, y + RH / 2); x.lineTo(a + 3, top); x.lineTo(b - 3, top); x.lineTo(b, y + RH / 2); x.lineTo(b - 3, low); x.lineTo(a + 3, low); x.closePath();
        const t = v.toString(16), room = Math.floor((b - a - 6) / 8);
        x.fillStyle = '#fff'; if (room > 0) x.fillText(t.length > room ? (room > 1 ? t.slice(0, room - 1) + '…' : '…') : t, a + 5, y + RH / 2 + 1);
      } else { const l = v ? top : low; x.lineTo(a, l); x.lineTo(b, l); }
      from = i; v = n;
    }
    x.stroke();
  });
}
$('record').onclick = () => send('record', { clocks: 256, sigs: sigList });
$('find').oninput = () => tape && showWaves();
// Value change dump, the format waveform tools such as GTKWave read
function vcd() {
  const id = i => { let s = ''; do { s += String.fromCharCode(33 + i % 94); i = Math.floor(i / 94); } while (i); return s; };
  const wide = s => s.bits.at(-1)[0] + 1, put = (s, v, i) => wide(s) > 1 ? `b${v.toString(2)} ${id(i)}` : `${v}${id(i)}`;
  const out = ['$timescale 1ns $end', `$scope module ${synth.top} $end`, ...signals.map((s, i) => `$var wire ${wide(s)} ${id(i)} ${s.name.replace(/\s/g, '_')} $end`), '$upscope $end', '$enddefinitions $end'];
  const last = [];
  for (let c = 0; c < tape.clocks; c++) {
    const d = [];
    signals.forEach((s, i) => { const v = valueAt(s, c); if (v !== last[i]) { last[i] = v; d.push(put(s, v, i)); } });
    if (d.length) out.push('#' + (tape.from + c), ...d);
  }
  return out.join('\n') + `\n#${tape.from + tape.clocks}\n`;
}
$('vcd').onclick = async () => {
  try { await navigator.clipboard.writeText(vcd()); $('wavenote').textContent = 'Copied. Paste into a .vcd file to open it in a tool such as GTKWave.'; }
  catch { $('wavenote').textContent = 'The browser blocked copying. Allow clipboard access and try again.'; }
};

window.bitloom = { state: () => ({ vcd: tape && vcd(), wave: tape && signals.map(s => [s.name, [...Array(tape.clocks).keys()].map(c => Number(valueAt(s, c)))]), kind, synth, report, cycles: $('pace').textContent, speed }) };
choose('pong');
}
