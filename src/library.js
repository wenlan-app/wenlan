// One person's library in memory. Knows no host and no storage.
// place: { latest() -> mark, snapshot(mark) -> gzipped tar as a stream }
const enc = new TextEncoder(), dec = new TextDecoder();
const PIECE = 1 << 20;

export class Library {
  constructor({ place, engine, now, checkAfter = 5000, most = 60 << 20 }) {
    Object.assign(this, { place, engine, now, checkAfter, most, mark: null, checked: 0 });
  }

  /** Answers from the newest state. Fails rather than answer from an old one. */
  async ask(question) {
    // The opened library is taken before the call, so another question that
    // brings in a newer one cannot mix the two.
    return call(await (this.opening ??= this.fresh().finally(() => { this.opening = null; })), question);
  }

  async fresh() {
    const now = this.now();
    if (this.open && now - this.checked < this.checkAfter) return this.open;
    const mark = await this.place.latest();
    if (!this.open || mark !== this.mark) {
      this.open = null; // one library in memory at a time
      this.open = await this.load(mark);
      this.mark = mark;
    }
    this.checked = now;
    return this.open;
  }

  async load(mark) {
    const x = (await WebAssembly.instantiate(this.engine, {})).exports;
    x.reset();
    const at = x.alloc(PIECE);
    const pieces = (await this.place.snapshot(mark)).pipeThrough(new DecompressionStream('gzip')).getReader();
    let size = 0;
    for (;;) {
      const { value, done } = await pieces.read();
      if (done) break;
      if ((size += value.length) > this.most) {
        await pieces.cancel();
        throw new Problem('This library is too large for online access. Your computer can still answer.');
      }
      for (let i = 0; i < value.length; i += PIECE) {
        const part = value.subarray(i, i + PIECE);
        new Uint8Array(x.memory.buffer, at, part.length).set(part);
        x.feed(at, part.length);
      }
    }
    x.done();
    return x;
  }
}

function call(x, question) {
  const q = enc.encode(JSON.stringify(question));
  const at = x.alloc(q.length);
  new Uint8Array(x.memory.buffer, at, q.length).set(q);
  const size = x.ask(at, q.length);
  x.free(at, q.length);
  return JSON.parse(dec.decode(new Uint8Array(x.memory.buffer, x.answer(), size)));
}

/** A problem worth telling the person as it is. */
export class Problem extends Error {}
