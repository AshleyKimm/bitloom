// Packs the page, the worker, the designs and the WebAssembly module into one
// HTML file that also works when opened straight from disk.
const fs = require('fs'), path = require('path');
const root = path.join(__dirname, '..'), read = f => fs.readFileSync(path.join(root, f), 'utf8');
const wasm = fs.readFileSync(path.join(root, 'target/wasm32-unknown-unknown/release/bitloom.wasm')).toString('base64');
const src = Object.fromEntries(fs.readdirSync(path.join(root, 'designs')).map(f => [f, read(`designs/${f}`).replace(/\r/g, '')]));
const assets = JSON.stringify({ wasm, src, worker: read('web/core.js') + read('web/worker.js') }).replace(/</g, '\\u003c');
const put = (h, a, b) => { if (!h.includes(a)) throw new Error('missing ' + a); return h.replace(a, () => b); };
let h = read('web/index.html');
h = put(h, '<link rel="stylesheet" href="style.css">', `<style>\n${read('web/style.css')}</style>`);
h = put(h, 'type="application/json">{}', `type="application/json">${assets}`);
h = put(h, '<script src="core.js"></script>\n', '');
h = put(h, '<script src="app.js"></script>', `<script>\n${read('web/app.js')}</script>`);
fs.mkdirSync(path.join(root, 'web/dist'), { recursive: true });
fs.writeFileSync(path.join(root, 'web/dist/index.html'), h);
console.log(`web/dist/index.html ${(h.length / 1024).toFixed(0)} KB`);
