// Drives the bundled page in headless Chrome over the DevTools protocol.
// usage: node tools/browser-test.js [scenario]   Screenshots go to target/shots.
// Set BITLOOM_URL to test a hosted copy instead of web/dist.
const { spawn } = require('child_process');
const fs = require('fs'), path = require('path'), os = require('os');
const shots = path.join(__dirname, '../target/shots');
const chrome = process.env.CHROME || ['C:/Program Files/Google/Chrome/Application/chrome.exe', '/usr/bin/google-chrome', '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'].find(fs.existsSync);
const url = process.env.BITLOOM_URL || 'file:///' + path.join(__dirname, '../web/dist/index.html').replace(/\\/g, '/').replace(/^\//, '').replace(/ /g, '%20');
const sleep = t => new Promise(r => setTimeout(r, t));
fs.mkdirSync(shots, { recursive: true });

async function session(name, w, h, fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'bitloom-'));
  const p = spawn(chrome, ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${dir}`, `--window-size=${w},${h}`, '--no-first-run', 'about:blank'], { stdio: ['ignore', 'ignore', 'pipe'] });
  try {
    const ws = await new Promise((ok, no) => { let b = ''; p.stderr.on('data', d => { b += d; const m = b.match(/ws:\/\/\S+/); if (m) ok(m[0]); }); setTimeout(() => no(new Error('Chrome did not start')), 15000); });
    const port = new URL(ws).port;
    const page = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find(t => t.type === 'page');
    const s = new WebSocket(page.webSocketDebuggerUrl); await new Promise(r => s.onopen = r);
    let id = 0; const wait = new Map(), errors = [];
    s.onmessage = e => { const m = JSON.parse(e.data); if (m.id) wait.get(m.id)(m); else if (m.method === 'Runtime.exceptionThrown') errors.push(m.params.exceptionDetails.exception?.description || m.params.exceptionDetails.text); };
    const cmd = (method, params = {}) => new Promise(r => { wait.set(++id, r); s.send(JSON.stringify({ id, method, params })); });
    const js = async x => { const r = (await cmd('Runtime.evaluate', { expression: x, returnByValue: true, awaitPromise: true })).result; if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception.description); return r.result.value; };
    const until = async (x, t = 60000) => { const end = Date.now() + t; while (Date.now() < end) { if (await js(x)) return; await sleep(60); } throw new Error('timed out waiting for ' + x + '; page says ' + await js(`[pace.textContent, document.getElementById('problem').textContent].join(' | ')`)); };
    const shot = async n => fs.writeFileSync(path.join(shots, `${n}.png`), Buffer.from((await cmd('Page.captureScreenshot')).result.data, 'base64'));
    const key = (type, k) => cmd('Input.dispatchKeyEvent', { type, key: k, text: type === 'keyDown' && k.length === 1 ? k : undefined });
    const check = (ok, what) => { if (!ok) throw new Error(what); console.log(`${name}: ${what}`); };
    await cmd('Runtime.enable'); await cmd('Page.enable');
    await cmd('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile: w < 600 });
    await cmd('Page.navigate', { url });
    await until('!!window.bitloom');
    await fn({ js, until, shot, key, check });
    check(!(await js('document.documentElement.scrollWidth > innerWidth')), 'page does not overflow sideways');
    if (errors.length) throw new Error(errors.join('\n'));
    s.close();
  } finally { p.kill(); await sleep(400); try { fs.rmSync(dir, { recursive: true, force: true }); } catch { /* Chrome may still hold a lock */ } }
}
const ready = k => `bitloom.state().report && bitloom.state().kind === '${k}'`;
const PIX = `(() => { const c = document.querySelector('#stage canvas'), d = c.getContext('2d').getImageData(9, 0, 1, c.height).data; for (let y = 0; y < c.height; y++) if (d[y * 4] === 0 && d[y * 4 + 1] === 255) return y; return -1; })()`;

const tests = {
  pong: () => session('pong', 1440, 900, async t => {
    await sleep(500); await t.shot('building');
    await t.until(ready('video')); await t.until(PIX + ' >= 0'); await sleep(1500);
    const a = await t.js(PIX);
    await t.key('keyDown', 'w'); await sleep(300); await t.key('keyUp', 'w'); await sleep(100);
    const b = await t.js(PIX);
    t.check(b < a, `W moves the left paddle up (${a} to ${b})`);
    await sleep(700); console.log('pong:', await t.js('pace.textContent'));
    t.check((await t.js('s3.textContent')).includes('match the source'), 'bitstream is proved equal to the source');
    t.check(await t.js('chip.clientHeight <= innerHeight'), 'chip map fits the window');
    const fact = k => t.js(`document.getElementById('f-${k}').textContent`), state = () => t.js(`document.querySelector('#state b').textContent`);
    t.check(await state() === 'Running' && +(await fact('cycles')).replace(/\D/g, '') > 0, 'status says Running and counts clocks');
    const used = await t.js('({ c: bitloom.state().synth.cells, f: bitloom.state().synth.ffs })');
    t.check((await fact('cells')).startsWith(`${used.c} of 1,`) && (await fact('ffs')).startsWith(`${used.f} of 1,`) && (await fact('clock')) === 'clk', `status shows space used (${await fact('cells')})`);
    t.check((await fact('mhz')) === (await t.js('s4.textContent')).match(/\d+ MHz/)[0], 'status agrees with the build step on clock speed');
    await t.js('slow.click()'); await sleep(200); await t.shot('pong');
    await t.js(`document.getElementById('status').scrollIntoView()`); await sleep(200); await t.shot('status');
    await t.js(`document.getElementById('pause').click()`); await sleep(300); const c0 = await fact('cycles'); await sleep(300);
    t.check(await state() === 'Paused' && c0 === await fact('cycles'), 'pausing shows Paused and the count stops');
  }),
  snake: () => session('snake', 1440, 900, async t => {
    await t.js(`document.querySelector('[data-d=snake]').click()`);
    await t.until(ready('video'));
    // Square under the head, found by its colour in the middle of each square
    const head = `(() => { const c = document.querySelector('#stage canvas'); if (c.height < 120) return -1; const d = c.getContext('2d').getImageData(0, 0, 160, 120).data; for (let r = 0; r < 24; r++) for (let k = 0; k < 32; k++) { const i = ((r * 5 + 2) * 160 + k * 5 + 2) * 4; if (d[i] === 170 && d[i + 1] === 255 && d[i + 2] === 170) return r * 32 + k; } return -1; })()`;
    await t.until(head + ' >= 0'); const a = await t.js(head);
    await t.until(`${head} >= 0 && ${head} !== ${a}`); t.check(true, 'snake moves by itself');
    await t.key('keyDown', 'ArrowUp'); await t.until(`${head} >> 5 === 12 && (${head} & 31) < 14`); await t.key('keyUp', 'ArrowUp');
    t.check(true, 'a key starts a new game');
    await t.key('keyDown', 'ArrowUp'); await t.until(`(${head} >> 5) <= 10 && ${head} >= 0`); await t.key('keyUp', 'ArrowUp');
    t.check(true, 'the up arrow steers the snake up');
    await sleep(600); console.log('snake:', await t.js('pace.textContent')); await t.shot('snake');
    await t.js(`document.querySelector('[data-f=lib]').click(); code.value = code.value.replace('reg [31:0] pc = 0;', 'reg [31:0] pc = zero;'); code.oninput(); document.getElementById('build').click()`);
    await t.until("!document.getElementById('problem').hidden");
    const line = await t.js(`code.value.split('\\n').findIndex(l => l.includes('pc = zero')) + 1`);
    t.check((await t.js("document.getElementById('problem').textContent")) === `Line ${line}: 'zero' is not declared`, 'mistakes in a second file point to the right line');
  }),
  riscv: () => session('riscv', 1440, 900, async t => {
    await t.js(`document.querySelector('[data-d=riscv]').click()`);
    await t.until(ready('text')); await t.until(`document.querySelector('#stage pre').textContent.includes('@@@@')`);
    t.check((await t.js(`document.querySelector('#stage pre').textContent`)).startsWith('Hello from a RISC-V core'), 'processor prints its greeting');
    await t.until(`document.querySelector('#stage pre').textContent.includes('Done.')`);
    t.check(await t.js(`(p => p.scrollWidth <= p.clientWidth && p.scrollHeight <= p.clientHeight)(document.querySelector('#stage pre'))`), 'finished picture fits its panel');
    console.log('riscv:', await t.js('pace.textContent')); await t.shot('riscv');
  }),
  edit: () => session('edit', 1000, 800, async t => {
    await t.js(`document.querySelector('[data-d=counter]').click()`);
    await t.until(ready('pins')); await t.js(`document.querySelector('[data-toggle=up]').click()`); await sleep(1200);
    t.check(+(await t.js(`document.querySelector('#stage dt span').textContent`)) >= 0, 'counter shows its value');
    await t.shot('counter');
    await t.js('record.click()'); await t.until('bitloom.state().wave');
    const wave = Object.fromEntries(await t.js('bitloom.state().wave'));
    t.check(wave.count.length === 256 && wave.count.every((v, i) => !i || v === wave.count[i - 1] + 1), 'recorded counter rises by one each clock');
    t.check((await t.js('bitloom.state().vcd')).includes('$var wire 16 '), 'VCD declares the 16-bit bus');
    t.check(!(await t.js(`document.getElementById('names').textContent`)).includes('\\n'), 'complete buses are not marked as partial');
    await t.js(`code.value += '\\n'; code.oninput()`);
    t.check((await t.js(`document.getElementById('state').textContent`)).includes('not built') && await t.js(`document.getElementById('f-saved').textContent`) === 'Saved in this browser', 'editing says the chip is out of date and the edit is saved');
    await t.js('waves.scrollIntoView()'); await sleep(200); await t.shot('waves');
    await t.js(`code.value = code.value.replace('count + 1', 'cuont + 1'); code.oninput(); document.getElementById('build').click()`);
    await t.until("!document.getElementById('problem').hidden");
    console.log('edit: page says', await t.js("document.getElementById('problem').textContent"));
    t.check((await t.js("document.getElementById('problem').textContent")) === "Line 12: 'cuont' is not declared", 'mistakes are reported with their line');
    t.check(await t.js(`document.querySelector('#state b').textContent`) === 'Needs a fix', 'status reports a mistake');
    await t.shot('error');
    await t.js('revert.click()'); await t.until(ready('pins')); t.check(await t.js("document.getElementById('problem').hidden && revert.hidden"), 'undoing edits builds again');
  }),
  own: () => session('own', 1440, 900, async t => {
    const src = `document.getElementById('code').value`, text = id => t.js(`document.getElementById('${id}').textContent`);
    const start = f => t.js(`document.querySelector('[data-start="${f}"]').click()`), over = () => t.js('over.click()');
    const type = s => t.js(`code.value = ${JSON.stringify(s)}; code.oninput(); document.getElementById('build').click()`);
    await t.js(`document.querySelector('[data-d=own]').click()`);
    t.check(await t.js(`document.querySelectorAll('#starts [data-start]').length === 5 && !document.querySelector('[data-keep]')`), 'the first visit offers blank and four starters');
    await t.shot('starts');
    await start('');
    t.check(await t.js(`${src} === '' && !document.getElementById('editor').hidden && !!document.getElementById('guide')`), 'blank opens an empty editor with a guide');
    t.check(await t.js(`document.querySelector('#state b').textContent`) === 'Not built yet' && await t.js(`document.getElementById('f-cells').textContent`) === '–', 'a blank design has nothing to report');
    await sleep(300); await t.shot('blank');
    await t.js(`document.getElementById('build').click()`); await t.until(`!document.getElementById('problem').hidden`);
    t.check((await text('problem')).includes('no modules found'), 'building an empty file explains the problem');
    await type('module mine(input a, input b, output y, output z); assign y = a ^ b; endmodule');
    await t.until(ready('pins'));
    t.check((await text('notes')).includes("'z'"), 'a warning names the output that was left undriven');
    await t.js(`document.querySelector('[data-toggle=a]').click()`); await t.until(`document.querySelectorAll('.lamps i.on').length === 1`);
    t.check(true, 'typed code runs: flipping a switch lights the lamp'); await t.shot('typed');
    await t.js(`document.querySelector('[data-d=counter]').click()`); await t.until(ready('pins'));
    t.check(await t.js('tasks.hidden'), 'examples do not offer file changes');
    await t.js(`document.querySelector('[data-d=own]').click()`); await t.until(ready('pins'));
    t.check((await t.js(src)).startsWith('module mine'), 'typed code is still there after visiting an example');
    await over(); t.check(await t.js(`!!document.querySelector('[data-keep]')`), 'starting over warns before replacing code');
    await t.js(`document.querySelector('[data-keep]').click()`);
    t.check((await t.js(src)).startsWith('module mine') && await t.js(`document.getElementById('starts').hidden`), 'keeping the code returns to it');
    await over(); await start('start-lights.v'); await t.until(ready('pins') + ` && bitloom.state().synth.top === 'lights'`);
    const lamps = `[...document.querySelectorAll('.lamps i')].map(i => +i.classList.contains('on')).join('')`, was = await t.js(lamps);
    await t.until(`${lamps} !== '${was}'`); t.check(true, 'lights starter runs');
    await over(); await start('start-screen.v'); await t.until(ready('video'));
    const box = `(() => { const c = document.querySelector('#stage canvas'); if (c.width !== 160 || c.height !== 120) return -1; const d = c.getContext('2d').getImageData(0, 0, 160, 120).data; for (let i = 0; i < 19200; i++) if (d[i * 4] === 255) return i % 160; return -1; })()`;
    await t.until(box + ' >= 0'); const x = await t.js(box);
    await t.key('keyDown', 'ArrowRight'); await t.until(`${box} > ${x}`); await t.key('keyUp', 'ArrowRight');
    t.check(true, 'the right arrow moves the box in the screen starter'); await t.shot('screen');
    await over(); await start('start-text.v'); await t.until(ready('text') + ` && document.querySelector('#stage pre').textContent.includes('\\n')`);
    t.check((await t.js(`document.querySelector('#stage pre').textContent`)) === 'Hello from my chip!\n', 'text starter prints its message');
    await t.until(`document.querySelector('#state b').textContent === 'Finished'`);
    t.check(await t.js(`document.getElementById('notes').hidden`), 'starters build without warnings');
  }),
  files: () => session('files', 1440, 900, async t => {
    const src = `document.getElementById('code').value`, top = n => `bitloom.state().synth?.top === '${n}'`;
    const click = s => t.js(`document.querySelector('${s}').click()`), tabs = () => t.js(`[...document.querySelectorAll('#files button')].map(b => b.textContent + (b.getAttribute('aria-selected') === 'true' ? '*' : '')).join(' ')`);
    const type = s => t.js(`code.value = ${JSON.stringify(s)}; code.oninput()`), go = () => click('#build');
    const name = s => t.js(`document.querySelector('#ask input').value = ${JSON.stringify(s)}; document.querySelector('#yes').click()`);
    const show = id => t.js(`document.getElementById('${id}').textContent`), is = async (want, what) => { const got = await tabs(); t.check(got === want, `${what} (${got})`); };
    // Code saved by the first version, which had a single file
    await t.js(`localStorage.setItem('bitloom.yours.v', 'module old(input a, output y); assign y = a; endmodule')`);
    await click('[data-d=own]'); await t.until(ready('pins') + ' && ' + top('old'));
    await is('main.v*', 'code saved before this feature is kept');
    await click('#over'); await click('[data-start="start-parts.v"]'); await t.until(ready('pins') + ' && ' + top('scoreboard'));
    await is('main.v* digit.v', 'the two-file starter opens both files');
    await t.until(`document.querySelector('#stage').textContent.match(/tens = [1-9]/)`); t.check(true, 'modules in different files work together');
    await t.shot('files');
    await click('#add'); await name('digit'); t.check((await show('ask')).includes('already a file called digit.v'), 'a name can only be used once');
    await name('a/b'); t.check((await show('ask')).includes('Use letters'), 'odd names are refused');
    await t.shot('naming'); await name('flip');
    await is('main.v digit.v flip.v*', 'new file is created and opened');
    await type('\n\nmodule flip(input a, output y, output spare);\n  assign y = ~a;\nendmodule');
    await click('[data-f=v]');
    await type('module both(input clk, input a, output y, output [3:0] n);\n  wire w, s;\n  flip f(.a(a), .y(y), .spare(s));\n  digit d(.clk(clk), .step(s), .value(n), .wrap(w));\nendmodule');
    await go(); await t.until(ready('pins') + ' && ' + top('both'));
    t.check((await show('notes')).includes("flip.v line 3"), `warnings name the file (${await show('notes')})`);
    await click('[data-f=f1]'); await t.js(`code.value = code.value.replace('value == 9', 'valeu == 9'); code.oninput()`); await click('[data-f=f2]'); await go();
    await t.until(`!document.getElementById('problem').hidden`);
    await is('main.v digit.v* flip.v', 'a mistake opens the file it is in');
    t.check((await show('problem')) === "Line 8: 'valeu' is not declared", `and points to the right line (${await show('problem')})`);
    await t.js(`code.value = code.value.replace('valeu', 'value'); code.oninput()`);
    await click('[data-f=f2]'); await click('#rename'); await name('invert.v'); await is('main.v digit.v invert.v*', 'files can be renamed');
    await click('[data-d=counter]'); await t.until(ready('pins') + ' && ' + top('counter'));
    await t.js('location.reload()'); await sleep(500); await t.until('!!window.bitloom');
    await click('[data-d=own]'); await t.until(ready('pins') + ' && ' + top('both'));
    await is('main.v* digit.v invert.v', 'every file is still there after reloading the page');
    t.check(await t.js('remove.hidden'), 'the main file cannot be deleted');
    await click('[data-f=f2]'); await click('#remove'); await click('#no'); await is('main.v digit.v invert.v*', 'cancelling a delete keeps the file');
    await click('#remove'); await click('#yes'); await is('main.v* digit.v', 'deleting removes the file');
    await go(); await t.until(`!document.getElementById('problem').hidden`); t.check((await show('problem')).includes("'flip' is not defined"), 'a missing module is explained');
  }),
  phone: () => session('phone', 390, 844, async t => { await t.until(ready('video')); await sleep(800); await t.shot('phone'); await t.js(`document.getElementById('status').scrollIntoView()`); await sleep(200); await t.shot('phone-status'); }),
};
Promise.allSettled(Object.entries(tests).filter(([n]) => !process.argv[2] || n === process.argv[2]).map(async ([n, f]) => { try { await f(); } catch (e) { console.error(`${n} FAILED: ${e.message}`); process.exitCode = 1; } }));
