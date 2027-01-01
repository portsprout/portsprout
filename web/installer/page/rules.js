// The rules of sprout as WebAssembly. They take bytes and answer with lines of a name and
// a value, see rules/src/installer.rs.

/** One value for each name. Without a value it is an empty text. */
function lines(text) {
  return text.split('\n').slice(0, -1).map((line) => {
    const at = line.indexOf(' ');
    return at < 0 ? [line, ''] : [line.slice(0, at), line.slice(at + 1)];
  });
}

export class Rules {
  #calls;

  static async load(source) {
    const rules = new Rules();
    const { instance } = await WebAssembly.instantiate(source);
    rules.#calls = instance.exports;
    return rules;
  }

  #put(...parts) {
    const size = parts.reduce((sum, p) => sum + p.length, 0);
    const start = this.#calls.input(size);
    let at = start;
    for (const part of parts) {
      new Uint8Array(this.#calls.memory.buffer, at, part.length).set(part);
      at += part.length;
    }
  }

  /** A copy of the answer. The original is overwritten by the next call. */
  #bytes(size) {
    return new Uint8Array(this.#calls.memory.buffer, this.#calls.output(), size).slice();
  }

  #list(size) {
    return lines(new TextDecoder().decode(this.#bytes(size)));
  }

  #answer(size) {
    return Object.fromEntries(this.#list(size));
  }

  /** The services that a board can run. */
  services() {
    const values = this.#list(this.#calls.services());
    const out = [];
    for (const [name, value] of values) {
      if (name === 'project') out.push({});
      out.at(-1)[name] = value;
    }
    return out;
  }

  release(bootloader, table, image) {
    this.#put(bootloader, table, image);
    return this.#answer(this.#calls.release(bootloader.length, table.length));
  }

  /** `head`: the first 128 KB of the flash. `used`: which blocks of 64 KB hold data. */
  examine(flash, head, used) {
    this.#put(head, Uint8Array.from(used, Number));
    return this.#answer(this.#calls.examine(flash, head.length));
  }

  application(offset, start) {
    this.#put(start);
    return this.#answer(this.#calls.application(offset));
  }

  settings(release) {
    return this.#answer(this.#calls.settings(release));
  }

  plan(release, erase) {
    return this.#answer(this.#calls.plan(release, Number(erase)));
  }

  step(number) {
    return this.#answer(this.#calls.step(number));
  }

  data(number) {
    return this.#bytes(this.#calls.data(number));
  }

  after(done) {
    return this.#answer(this.#calls.after(done));
  }

  tunnel(file) {
    this.#put(file);
    return this.#answer(this.#calls.tunnel());
  }

  forgetTunnel() {
    this.#calls.forget_tunnel();
  }

  /** Without a name the board keeps its network. */
  talk(release, name, passphrase) {
    const bytes = new TextEncoder().encode(name);
    this.#put(bytes, passphrase);
    return this.#answer(this.#calls.talk(release, bytes.length));
  }

  reopened() {
    this.#calls.reopened();
  }

  /** What the board said, and the bytes that answer it. */
  heard(bytes) {
    this.#put(bytes);
    const reports = this.#list(this.#calls.heard());
    return { reports, answer: this.#bytes(this.#calls.frames()) };
  }
}
