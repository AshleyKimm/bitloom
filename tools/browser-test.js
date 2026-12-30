// Drives the bundled page in headless Chrome over the DevTools protocol.
// usage: node tools/browser-test.js [scenario]   Screenshots go to target/shots.
const { spawn } = require('child_process');
const fs = require('fs'), path = require('path'), os = require('os');
const shots = path.join(__dirname, '../target/shots');
const chrome = process.env.CHROME || ['C:/Program Files/Google/Chrome/Application/chrome.exe', '/usr/bin/google-chrome', '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'].find(fs.existsSync);
const url = 'file:///' + path.join(__dirname, '../web/dist/index.html').replace(/\\/g, '/').replace(/^\//, '').replace(/ /g, '%20');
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
    const until = async (x, t = 25000) => { const end = Date.now() + t; while (Date.now() < end) { if (await js(x)) return; await sleep(60); } throw new Error('timed out waiting for ' + x + '; page says ' + await js(`[pace.textContent, document.getElementById('problem').textContent].join(' | ')`)); };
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
    await t.js('slow.click()'); await sleep(200); await t.shot('pong');
  }),
  riscv: () => session('riscv', 1440, 900, async t => {
    await t.js(`document.querySelector('[data-d=riscv]').click()`);
    await t.until(ready('text')); await t.until(`document.querySelector('#stage pre').textContent.includes('@@@@')`);
    t.check((await t.js(`document.querySelector('#stage pre').textContent`)).startsWith('Hello from a RISC-V core'), 'processor prints its greeting');
    t.check(await t.js(`(p => p.scrollWidth <= p.clientWidth)(document.querySelector('#stage pre'))`), 'text fits its panel'); await sleep(1500); console.log('riscv:', await t.js('pace.textContent')); await t.shot('riscv');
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
    t.check(!(await t.js(`document.getElementById('names').textContent`)).includes('*'), 'complete buses are not marked as partial');
    await t.js('waves.scrollIntoView()'); await sleep(200); await t.shot('waves');
    await t.js(`code.value = code.value.replace('count + 1', 'cuont + 1'); code.oninput(); document.getElementById('build').click()`);
    await t.until("!document.getElementById('problem').hidden");
    console.log('edit: page says', await t.js("document.getElementById('problem').textContent"));
    t.check((await t.js("document.getElementById('problem').textContent")) === "Line 12: 'cuont' is not declared", 'mistakes are reported with their line');
    await t.shot('error');
    await t.js('revert.click()'); await t.until(ready('pins')); t.check(await t.js("document.getElementById('problem').hidden && revert.hidden"), 'undoing edits builds again');
  }),
  phone: () => session('phone', 390, 844, async t => { await t.until(ready('video')); await sleep(800); await t.shot('phone'); }),
};
Promise.allSettled(Object.entries(tests).filter(([n]) => !process.argv[2] || n === process.argv[2]).map(async ([n, f]) => { try { await f(); } catch (e) { console.error(`${n} FAILED: ${e.message}`); process.exitCode = 1; } }));
