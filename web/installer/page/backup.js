// A copy of everything on a board, and what is known about where it is.
import { sha256 } from './images.js';
import { el } from './view.js';

const NAME = 'portsprout-backup.bin';

export class Backup {
  /** `held`: in the memory of the page only. `asked`: the browser was asked to save it, and
   *  does not say whether it did. `verified`: the page has read a file with the same bytes. */
  state = 'held';
  /** What the last attempt ended with: closed, unsaved, unreadable, size or content. */
  wrong = '';
  /** How often the browser was asked. */
  times = 0;
  #sha256;
  #copy;
  #address;
  #saving = false;

  static async of(bytes) {
    const made = new Backup();
    made.size = bytes.length;
    made.#sha256 = await sha256(bytes);
    made.#copy = new Blob([bytes], { type: 'application/octet-stream' });
    return made;
  }

  /** Whether it can still be saved. */
  get held() {
    return Boolean(this.#copy);
  }

  /** Size and checksum stay, so that a file can still be checked. */
  forget() {
    if (this.#address) URL.revokeObjectURL(this.#address);
    this.#address = null;
    this.#copy = null;
    this.wrong = '';
  }

  async save() {
    if (this.#saving) return;
    this.#saving = true;
    try {
      const handle = await this.#choose();
      if (handle) await this.#write(handle);
    } finally {
      this.#saving = false;
    }
  }

  /** Returns nothing if there is no file that the page can write. */
  async #choose() {
    if (window.showSaveFilePicker) {
      try {
        return await window.showSaveFilePicker({ suggestedName: NAME });
      } catch (e) {
        // Any other reason, such as a policy, still leaves the download.
        if (e.name === 'AbortError') {
          this.wrong = 'closed';
          return null;
        }
      }
    }
    this.#address ??= URL.createObjectURL(this.#copy);
    el('a', { href: this.#address, download: NAME }).click();
    this.state = 'asked';
    this.times += 1;
    return null;
  }

  async #write(handle) {
    let file;
    try {
      await this.#copy.stream().pipeTo(await handle.createWritable());
      file = await handle.getFile();
    } catch {
      this.wrong = 'unsaved';
      return;
    }
    await this.check(file);
  }

  /** Compares a file with what was read from the board. */
  async check(file) {
    this.found = file.size;
    if (file.size !== this.size) {
      this.wrong = 'size';
      return;
    }
    let bytes;
    try {
      bytes = new Uint8Array(await file.arrayBuffer());
    } catch {
      this.wrong = 'unreadable';
      return;
    }
    const same = await sha256(bytes) === this.#sha256;
    bytes.fill(0);
    if (same) {
      this.forget();
      this.state = 'verified';
    } else {
      this.wrong = 'content';
    }
  }
}
