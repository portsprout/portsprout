// The USB port of a board: its flash through esptool-js, and the talk with its program.
import { ESPLoader, Transport, UnexpectedChipIdError } from './esptool.js';

/** The USB serial port that is built into the chip. */
const FILTER = { usbVendorId: 0x303a, usbProductId: 0x1001 };
const BAUD = 115200;
export const BLOCK = 0x10000;
const SECTOR = 0x1000;
/** MD5 of an empty block. */
const BLANK = 'ecb99e6ffea7be1e5419350f725da86b';
const SECURE_BOOT = 1;
const ERASE_REGION = 0xd1;
/** For one operation on up to 64 KB, or for the connection. */
const PATIENCE = 30_000;
/** A restart can take the port away for a moment. */
const GONE = 3000;

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** `kind`: busy, no-answer, lost, other-chip, locked, other-board, mismatch or stopped. */
export class Fault extends Error {
  constructor(kind, detail = '') {
    super(detail);
    this.kind = kind;
  }
}

/** Opens the list of the browser. Returns nothing if the user closes it. */
export async function choose() {
  try {
    return await navigator.serial.requestPort({ filters: [FILTER] });
  } catch (e) {
    if (e.name === 'NotFoundError') return null;
    throw new Fault('no-answer', e.message);
  }
}

/** The same port, or the only one. A board that was plugged in again can have a new one. */
export async function find(old) {
  const ports = (await navigator.serial.getPorts()).filter((port) => {
    const { usbVendorId, usbProductId } = port.getInfo();
    const board = usbVendorId === FILTER.usbVendorId && usbProductId === FILTER.usbProductId;
    return board && port.connected !== false;
  });
  if (ports.includes(old)) return old;
  return ports.length === 1 ? ports[0] : null;
}

function bits(...numbers) {
  const out = new DataView(new ArrayBuffer(4 * numbers.length));
  numbers.forEach((n, i) => out.setUint32(4 * i, n, true));
  return new Uint8Array(out.buffer);
}

export class Board {
  #transport;
  #loader;
  #lost = () => {};

  constructor(port) {
    this.port = port;
    this.connected = false;
    port.addEventListener('disconnect', () => {
      this.connected = false;
      this.#lost();
    });
  }

  /** Runs one operation and ends it when the cable is pulled. */
  async #run(operation) {
    let timer;
    const end = new Promise((_, reject) => {
      this.#lost = () => reject(new Fault('lost', 'The port was removed'));
      timer = setTimeout(() => reject(new Fault('lost', 'No answer in time')), PATIENCE);
    });
    try {
      return await Promise.race([operation(), end]);
    } catch (e) {
      if (e instanceof Fault) throw e;
      const mismatch = /MD5 of file does not match|Digest mismatch/.test(e.message);
      throw new Fault(mismatch ? 'mismatch' : 'lost', e.message);
    } finally {
      clearTimeout(timer);
      this.#lost = () => {};
    }
  }

  /** Stops the program on the board and starts the flasher stub. */
  async connect() {
    const silent = { clean() {}, write() {}, writeLine() {} };
    this.#transport = new Transport(this.port);
    this.#transport.trace = () => {};
    this.#loader = new ESPLoader({
      transport: this.#transport, baudrate: BAUD, terminal: silent,
    });
    try {
      await this.#run(() => this.#identify());
      this.connected = true;
    } catch (e) {
      await this.restart();
      throw e;
    }
  }

  async #identify() {
    const loader = this.#loader;
    try {
      await loader.connect();
    } catch (e) {
      if (e instanceof UnexpectedChipIdError) throw new Fault('other-chip');
      const busy = e.name === 'NetworkError' || e.name === 'InvalidStateError';
      throw new Fault(busy && !this.#transport.baudrate ? 'busy' : 'no-answer', e.message);
    }
    const chip = loader.chip;
    if (chip.CHIP_NAME !== 'ESP32-C3') throw new Fault('other-chip', chip.CHIP_NAME);
    const { flags, flashCryptCnt } = await loader.getSecurityInfo();
    const encrypted = flashCryptCnt.toString(2).split('1').length % 2 === 0;
    if (loader.secureDownloadMode || flags & SECURE_BOOT || encrypted) throw new Fault('locked');
    // The user can take minutes to answer the questions. esptool.py stops the watchdogs of
    // this chip in the same way.
    await loader.writeReg(0x600080a8, 0x50d83aa1);
    await loader.writeReg(0x60008090, 0);
    await loader.writeReg(0x600080a8, 0);
    await loader.writeReg(0x600080b0, 0x8f1d312a);
    await loader.writeReg(0x600080ac, (await loader.readReg(0x600080ac)) | 0x80000000);
    await loader.writeReg(0x600080b0, 0);
    this.mac = await chip.readMac(loader);
    await loader.runStub();
    this.flash = 2 ** ((await loader.readFlashId() >> 16) & 0xff);
    if (!(this.flash >= 2 ** 18 && this.flash <= 2 ** 25)) {
      throw new Fault('no-answer', 'The size of the flash memory is unknown');
    }
  }

  /** The stub reads whole sectors. */
  async read(offset, size) {
    const whole = Math.ceil(size / SECTOR) * SECTOR;
    const bytes = await this.#run(() => this.#loader.readFlash(offset, whole));
    return bytes.subarray(0, size);
  }

  async isBlank(offset) {
    return BLANK === await this.#run(() => this.#loader.flashMd5sum(offset, BLOCK));
  }

  /** Writes and compares with the flash. */
  write(offset, data) {
    return this.#run(() => this.#loader.writeFlash({
      fileArray: [{ data, address: offset }],
      flashSize: 'keep',
      flashMode: 'keep',
      flashFreq: 'keep',
      eraseAll: false,
      compress: true,
    }));
  }

  async erase(offset, size) {
    await this.#run(() => this.#loader.checkCommand(
      'erase region', ERASE_REGION, bits(offset, size), 0, 0, PATIENCE,
    ));
    const now = await this.read(offset, size);
    if (now.some((b) => b !== 0xff)) throw new Fault('mismatch', 'The area is not empty');
  }

  /** Finds the board again, also if its port has a new name. */
  async reconnect() {
    const port = await find(this.port) ?? await choose();
    if (!port) throw new Fault('no-answer', 'No port');
    const again = port === this.port ? this : new Board(port);
    const { mac } = this;
    await this.release();
    await again.connect();
    if (again.mac !== mac) {
      await again.restart();
      throw new Fault('other-board');
    }
    return again;
  }

  /** Starts the program on the board and lets go of the port. */
  async restart() {
    if (this.#transport?.baudrate) {
      await this.#run(() => this.#loader.after('hard_reset', false)).catch(() => {});
    }
    await this.release();
  }

  async release() {
    this.connected = false;
    await this.#transport?.disconnect().catch(() => {});
    this.#transport = null;
  }
}

/**
 * Talks to the program on the board until the returned function is called.
 * `heard`: takes bytes and returns an answer. `opened`: the port was opened again.
 * `gone`: whether the board is away.
 */
export function converse(port, { heard, opened, gone }) {
  let stopped = false;
  let reader;

  async function listen() {
    while (!stopped && port.readable) {
      reader = port.readable.getReader();
      try {
        for (;;) {
          const { value, done } = await reader.read();
          if (done) break;
          const answer = heard(value);
          const writer = answer.length ? port.writable?.getWriter() : null;
          if (writer) {
            await writer.write(answer).finally(() => writer.releaseLock());
            answer.fill(0);
          }
        }
      } catch (e) {
        if (!(e instanceof DOMException)) throw e;
        // A lost byte ends the stream, but not the port.
        if (e.name === 'NetworkError') return;
      } finally {
        reader.releaseLock();
      }
      await sleep(10);
    }
  }

  async function run() {
    let lost = performance.now();
    let told = false;
    while (!stopped) {
      try {
        port = await find(port) ?? port;
        await port.open({ baudRate: BAUD, bufferSize: 0x4000 });
      } catch {
        if (!told && performance.now() - lost > GONE) {
          told = true;
          gone(true);
        }
        await sleep(200);
        continue;
      }
      if (told) gone(false);
      told = false;
      opened();
      await listen();
      lost = performance.now();
      await port.close().catch(() => {});
      await sleep(100);
    }
  }

  const ended = run();
  return async () => {
    stopped = true;
    await reader?.cancel().catch(() => {});
    await ended;
  };
}
