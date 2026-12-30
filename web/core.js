// Thin wrapper around the WebAssembly module. Used by the page's worker and
// by the Node tests, so it touches neither the DOM nor the network.
class Bitloom {
  static async create(wasmModule) {
    const b = new Bitloom();
    b.x = (await WebAssembly.instantiate(wasmModule, {})).exports;
    return b;
  }
  bytes() { return new Uint8Array(this.x.memory.buffer); }
  put(text) {
    const d = new TextEncoder().encode(text);
    const p = this.x.alloc(Math.max(1, d.length));
    this.bytes().set(d, p);
    return [p, d.length];
  }
  out() { const p = this.x.out_ptr(); return this.bytes().slice(p, p + this.x.out_len()); }
  json() { return JSON.parse(new TextDecoder().decode(this.out())); }

  assemble(src) { this.x.assemble(...this.put(src)); return this.json(); }
  synth(src) { this.x.synth(...this.put(src)); return this.json(); }
  placeStep() {
    const done = this.x.place_step();
    return { done: !!done, sites: new Uint16Array(this.out().buffer), wire: this.x.place_wire(), period: this.x.place_period() };
  }
  wires() { this.x.wires(); return new Int16Array(this.out().buffer); }

  finish() {
    this.x.finish();
    const r = this.json();
    if (!r.error) { this.pins = r.pins; this.valsAt = this.x.vals(); this.count = Math.max(1, ...r.cellSig) + 16; }
    return r;
  }
  verify() { this.x.verify(); return this.json(); }
  set(pin, v) { this.bytes()[this.valsAt + this.pins[pin]] = v ? 1 : 0; }
  get(pin) { return this.bytes()[this.valsAt + this.pins[pin]]; }

  // Prepares simulation. `trace` lists up to 16 pins recorded every cycle.
  async start(trace, batch, useJit = true) {
    trace.forEach((p, i) => this.x.trace_bit(i, this.pins[p] ?? 0));
    this.batch = batch;
    this.traceAt = this.x.trace_buffer(batch);
    this.fn = null;
    this.fresh = true;
    if (useJit) {
      this.x.jit_module();
      const { instance } = await WebAssembly.instantiate(this.out(), { e: { m: this.x.memory } });
      this.fn = instance.exports.run;
    }
  }
  reset() { this.x.reset(); this.fresh = true; }
  // Runs n cycles and returns the 16-bit trace word of each.
  run(n) {
    if (n > this.batch) throw new Error('batch too large');
    if (!this.fresh) this.x.tick();
    this.fresh = false;
    if (this.fn) this.fn(n, this.traceAt); else this.x.interpret(n);
    return new Uint16Array(this.x.memory.buffer, this.traceAt, n);
  }
}
if (typeof module !== 'undefined') module.exports = { Bitloom };
