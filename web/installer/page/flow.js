// The installation: what is known, what was answered and what follows from it. pages.js
// has the words. The order of the questions and the meaning of the reports are those of
// tools/sprout/src/app.rs.
import { Backup } from './backup.js';
import { BLOCK, Board, choose, converse, Fault } from './board.js';
import { compare, ImageProblem, isRelease } from './images.js';

/** The rules read this much from the start of the flash. */
const HEAD = 2 * BLOCK;
/** Where the space of the programs ends. */
const SCAN = 4 << 20;
const LONGEST_FILE = 64 * 1024;
const SILENT_AFTER = 10_000;
const SLOW_AFTER = 60_000;

const wipe = (bytes) => bytes?.fill(0);

export class Flow {
  #board = null;
  #passphrase = null;
  #left = null;
  #stopping = false;
  #hangUp = null;

  /** `list` and `load`: see images.js. `changed`: draws the page. */
  constructor({ rules, list, load, changed }) {
    Object.assign(this, { rules, list, load, changed, images: null, problem: null });
    this.#clear();
    this.screen = 'start';
  }

  #clear() {
    wipe(this.#passphrase);
    this.#passphrase = null;
    this.#stopping = false;
    this.rules.forgetTunnel();
    this.forgetBackup();
    Object.assign(this, {
      found: null, flash: 0, release: null, wanted: null, about: {}, plan: null, done: 0,
      notice: '', agreed: false, network: 'keep', leftovers: 'keep', tunnel: null, ssid: '',
      skipped: false, incomplete: false, from: '', installed: false, asking: false, report: null, link: '',
      key: '', address: '', signal: null, started: false, gone: false, fault: null,
    });
  }

  show(screen, more = {}) {
    Object.assign(this, { screen, notice: '', since: performance.now() }, more);
    this.changed();
  }

  get waited() {
    return performance.now() - this.since;
  }

  get silent() {
    return this.waited > SILENT_AFTER;
  }

  get slow() {
    return this.waited > SLOW_AFTER;
  }

  /** The board must not be left alone. */
  get busy() {
    return ['checking', 'saving', 'install'].includes(this.screen);
  }

  /** The page has a value that would have to be entered again. */
  get typed() {
    return Boolean(this.#passphrase);
  }

  // The versions.

  async loadList() {
    this.problem = null;
    this.changed();
    try {
      this.images = await this.list(this.rules);
    } catch (e) {
      if (!(e instanceof ImageProblem)) throw e;
      this.problem = e;
    }
    this.changed();
  }

  /** The board refuses updates with a lower security version than its own. */
  #accepts({ security }) {
    return (security ?? -1) >= Number(this.found.security ?? -1);
  }

  /** The services that this board can get, each with its versions and the one to install. */
  get services() {
    return this.rules.services().flatMap((service) => {
      const versions = this.images.filter((i) => i.project === service.project
        && this.#accepts(i));
      if (versions.length === 0) return [];
      const newest = versions.find((i) => i.version && !i.early) ?? versions[0];
      const chosen = versions.includes(this.release) ? this.release : newest;
      return [{ ...service, versions, newest, chosen }];
    });
  }

  /** How many versions of a service the board would refuse. */
  refused(project) {
    return this.images.filter((i) => i.project === project && !this.#accepts(i)).length;
  }

  /** The board has a newer version. Unknown if one of the two has no number. */
  get older() {
    const on = this.found.version;
    return Boolean(this.release?.version) && isRelease(on ?? '')
      && compare(this.release.version, on) < 0;
  }

  // What the board and the answers mean.

  get peer() {
    return this.release?.access === 'peer';
  }

  get keeps() {
    return this.network === 'keep' && this.about.network !== undefined;
  }

  get networkName() {
    return this.keeps ? this.about.network : this.ssid;
  }

  get erases() {
    return (this.agreed && this.about.replaced !== undefined)
      || (this.network === 'over' && this.about.network !== undefined)
      || (this.leftovers === 'erase' && this.#leftovers);
  }

  get #leftovers() {
    return ['other', 'unreadable'].includes(this.about.settings)
      && this.about.replaced === undefined;
  }

  get #questions() {
    return [
      'found',
      'service',
      this.about.replaced !== undefined && 'replace',
      this.about.network !== undefined && 'network',
      !this.keeps && this.peer && 'tunnel',
      !this.keeps && 'wifi',
      this.#leftovers && 'leftovers',
      'review',
    ].filter(Boolean);
  }

  #next(screen) {
    const all = this.#questions;
    const next = all[all.indexOf(screen) + 1];
    if (next === 'review') this.#prepare();
    else this.show(next);
  }

  back() {
    if (['versions', 'loading', 'unloaded'].includes(this.screen)) {
      this.show('service');
      return;
    }
    const all = this.#questions;
    const at = all.indexOf(this.screen === 'tunnel-good' ? 'tunnel' : this.screen);
    this.show(all[Math.max(0, at - 1)]);
  }

  #prepare() {
    const plan = this.rules.plan(this.release.number, this.erases);
    if (plan.error) this.show('service', { notice: plan.error });
    else this.show('review', { plan: { ...plan, steps: Number(plan.steps) }, done: 0 });
  }

  // The board.

  async connect() {
    let port;
    try {
      port = await choose();
    } catch (e) {
      this.#fail(e, 'connect');
      return;
    }
    if (!port) {
      this.show('nothing');
      return;
    }
    await this.#leave('checking');
    this.#board = new Board(port);
    try {
      await this.#board.connect();
      await this.#examine();
      this.show('found');
    } catch (e) {
      await this.#board.restart();
      this.#fail(e, 'connect');
    }
  }

  async #examine() {
    const board = this.#board;
    const head = new Uint8Array(HEAD);
    const used = [];
    for (let at = 0; at < HEAD; at += BLOCK) {
      const block = await board.read(at, BLOCK);
      used.push(block.some((b) => b !== 0xff));
      head.set(block, at);
      wipe(block);
    }
    for (let at = HEAD; at < Math.min(board.flash, SCAN); at += BLOCK) {
      used.push(!await board.isBlank(at));
    }
    let found = this.rules.examine(board.flash, head, used);
    wipe(head);
    while (found.read) {
      const [at, size] = found.read.split(' ').map(Number);
      found = this.rules.application(at, await board.read(at, size));
    }
    this.found = found;
    this.flash = board.flash;
  }

  /** Starts the program on the board, forgets everything and shows a page. */
  async #leave(screen) {
    const [board, hangUp] = [this.#board, this.#hangUp];
    this.#board = null;
    this.#hangUp = null;
    this.#clear();
    this.show(screen);
    // The next connection waits until the port is free.
    const before = this.#left;
    this.#left = (async () => {
      await before;
      await hangUp?.();
      await board?.restart();
    })();
    await this.#left;
  }

  cancel() {
    return this.#leave('start');
  }

  finish() {
    return this.#leave('finished');
  }

  help() {
    this.show('help');
  }

  // The backup.

  /** What is known: none, skipped, or the state of the backup, held, asked or verified. */
  get saved() {
    return this.backup?.state ?? (this.skipped ? 'skipped' : 'none');
  }

  /** Reads the board. Only a complete copy becomes a backup. */
  async save() {
    const before = this.screen;
    if (before !== 'backup') this.from = before;
    this.#stopping = false;
    this.show('saving', { saving: 0 });
    const bytes = new Uint8Array(this.flash);
    try {
      for (let at = 0; at < this.flash; at += BLOCK) {
        const block = await this.#board.read(at, BLOCK);
        bytes.set(block, at);
        wipe(block);
        if (this.#stopping) throw new Fault('stopped');
        this.saving = at + BLOCK;
        this.changed();
      }
      const backup = await Backup.of(bytes);
      this.forgetBackup();
      this.show('backup', { backup });
    } catch (e) {
      if (e.kind === 'stopped') this.show(before);
      else this.#fail(e, 'connect', { incomplete: true });
    } finally {
      wipe(bytes);
    }
  }

  /** Back to a backup that was not checked. */
  unchecked() {
    this.show('backup', { from: this.screen });
  }

  /** Has the browser save the backup. */
  saveFile() {
    return this.#attempt(() => this.backup.save());
  }

  checkFile({ file }) {
    return this.#attempt(() => this.backup.check(file));
  }

  /** The old problem goes first, so that the same one is announced again. */
  async #attempt(action) {
    this.backup.wrong = '';
    this.changed();
    await action();
    this.changed();
  }

  forgetBackup() {
    this.backup?.forget();
    this.backup = null;
  }

  /** After the backup. The page does not keep a copy that can contain passwords. */
  proceed() {
    if (this.saved === 'held') {
      this.forgetBackup();
      this.skipped = true;
    } else {
      this.backup.forget();
    }
    if (this.from === 'found') this.#next('found');
    else this.show(this.from);
  }

  /** On without a backup. */
  skip() {
    this.skipped = true;
    this.#next('found');
  }

  // The answers.

  start() {
    this.#next('found');
  }

  service({ at }) {
    return this.#take(this.services[Number(at)].chosen);
  }

  /** `at`: the service whose versions are shown. */
  versions({ at }) {
    this.show('versions', { wanted: this.services[Number(at)] });
  }

  version({ at }) {
    return this.#take(this.wanted.versions[Number(at)]);
  }

  loadAgain() {
    return this.#take(this.wanted);
  }

  async #take(release) {
    this.show('loading', { wanted: release });
    // Another page can have come when the files are here.
    const waits = () => this.screen === 'loading' && this.wanted === release;
    try {
      await this.load(this.rules, release);
    } catch (e) {
      if (!(e instanceof ImageProblem)) throw e;
      if (waits()) this.show('unloaded', { unloaded: e });
      return;
    }
    if (waits()) this.#use(release);
  }

  #use(release) {
    const about = this.rules.settings(release.number);
    const { error } = about.error ? about : this.rules.plan(release.number, true);
    if (error) {
      this.show('service', { notice: error });
      return;
    }
    if (this.release?.project !== release.project) {
      this.rules.forgetTunnel();
      Object.assign(this, { tunnel: null, agreed: false, network: 'keep', leftovers: 'keep' });
    }
    Object.assign(this, { release, about });
    this.#next('service');
  }

  agree() {
    this.agreed = true;
    this.#next('replace');
  }

  /** `at`: a place in the list of `networkChoices`. */
  keep({ at }) {
    this.network = this.networkChoices[Number(at)];
    this.#next('network');
  }

  /** A WireGuard board only forgets its network together with its key. */
  get networkChoices() {
    return this.peer ? ['keep', 'over'] : ['keep', 'new', 'over'];
  }

  async file({ file }) {
    if (file.size > LONGEST_FILE) {
      this.show('tunnel', { notice: 'long' });
      return;
    }
    const bytes = new Uint8Array(await file.arrayBuffer());
    const tunnel = this.rules.tunnel(bytes);
    wipe(bytes);
    if (tunnel.error) this.show('tunnel', { tunnel: null, notice: 'file', wrong: tunnel });
    else this.show('tunnel-good', { tunnel });
  }

  tunnelGood() {
    if (this.installed) this.show('wifi');
    else this.#next('tunnel');
  }

  otherFile() {
    this.show('tunnel');
  }

  /** An empty password keeps the one that was entered before. */
  wifi({ name = this.ssid, passphrase }) {
    const bytes = new TextEncoder().encode(passphrase);
    this.ssid = name;
    const size = new TextEncoder().encode(name).length;
    const again = bytes.length === 0 && this.#passphrase;
    const wrong = (size === 0 && 'name')
      || (/\p{Cc}/u.test(name) && 'odd-name')
      || (size > 32 && 'long-name')
      || (!again && bytes.length < 8 && 'short')
      || (bytes.length > 63 && 'long');
    if (wrong) {
      wipe(bytes);
      Object.assign(this, { notice: wrong });
      this.changed();
      return;
    }
    if (!again) {
      wipe(this.#passphrase);
      this.#passphrase = bytes;
    }
    if (this.installed) this.#talk();
    else this.#next('wifi');
  }

  /** Only the password was wrong. */
  retry({ passphrase }) {
    const name = this.networkName;
    this.network = 'new';
    this.wifi({ name, passphrase });
  }

  leftover({ at }) {
    this.leftovers = ['keep', 'erase'][Number(at)];
    this.#next('leftovers');
  }

  // The installation.

  /** The slot is not complete yet, so that the board loses nothing if it stops here. */
  get canStop() {
    return !this.#stopping && this.rules.step(this.done).area === 'slot';
  }

  /** Bytes of the image that are on the board. */
  get written() {
    return Number(this.rules.after(this.done).written);
  }

  /** What an interruption at this place means. */
  get after() {
    const { previous, settings } = this.rules.after(this.done);
    return { previous: previous === '1', settings: settings === '1' };
  }

  async install() {
    const again = this.screen !== 'review';
    this.#stopping = false;
    this.show('install', { done: 0, asking: false });
    try {
      if (again || !this.#board.connected) this.#board = await this.#board.reconnect();
      let harmless = true;
      for (let i = 0; i < this.plan.steps; i += 1) {
        const { area, do: what, offset, size } = this.rules.step(i);
        if (harmless && this.#stopping) throw new Fault('stopped');
        harmless &&= area === 'slot';
        if (what === 'write') await this.#board.write(Number(offset), this.rules.data(i));
        else await this.#board.erase(Number(offset), Number(size));
        this.done = i + 1;
        if (!this.canStop) this.asking = false;
        this.changed();
      }
    } catch (e) {
      this.#fail(e, 'install');
      return;
    }
    this.installed = true;
    await this.#start();
  }

  /** The question whether to stop. Writing goes on meanwhile. */
  ask() {
    this.asking = this.canStop;
    this.changed();
  }

  go() {
    this.asking = false;
    this.changed();
  }

  stop() {
    this.asking = false;
    this.#stopping = true;
    this.changed();
  }

  // The start of the program.

  async #start() {
    if (!this.#talk()) return;
    const { port } = this.#board;
    await this.#board.restart();
    this.#hangUp = converse(port, {
      heard: (bytes) => this.#heard(bytes),
      opened: () => this.rules.reopened(),
      gone: (gone) => {
        this.gone = gone;
        this.changed();
      },
    });
  }

  /** Has the network and the tunnel ready for the board. Only the rules keep them then. */
  #talk() {
    const name = this.keeps ? '' : this.ssid;
    const passphrase = this.keeps ? new Uint8Array() : this.#passphrase;
    const { error } = this.rules.talk(this.release.number, name, passphrase);
    if (error) {
      this.enterAgain();
      return false;
    }
    if (!this.keeps) this.network = 'new';
    wipe(this.#passphrase);
    this.#passphrase = null;
    this.show('starting', { report: null });
    return true;
  }

  /** Asks for the network again, and for the tunnel, which the board got only once. */
  enterAgain(notice = '') {
    this.network = 'new';
    this.show(this.peer ? 'tunnel' : 'wifi', { tunnel: null, notice });
  }

  #heard(bytes) {
    const { reports, answer } = this.rules.heard(bytes);
    for (const [name, value] of reports) this.#report(name, value);
    return answer;
  }

  #report(name, value) {
    if (!['starting', 'login', 'key', 'online'].includes(this.screen)) return;
    const { screen, report } = this;
    if (name === 'stranger') {
      this.#fail(new Fault('stranger', value), 'connect');
    } else if (name === 'ready' && this.keeps) {
      this.enterAgain('no-network');
    } else if (name === 'needs-configuration' && this.peer) {
      this.enterAgain('no-tunnel');
    } else if (name === 'key') {
      // The peer of a board that keeps its key probably answers at once.
      const patient = this.keeps && !this.silent;
      const connecting = screen === 'starting' && report?.name === 'connecting';
      if ((connecting && !patient) || (screen === 'key' && value !== this.key)) {
        this.show('key', { key: value });
      }
    } else if (name === 'failed') {
      // The board reports this until it restarts for a new network.
      if (screen !== 'starting' || report || this.waited > 3000) {
        this.#fail(new Fault('failed'), 'enter');
      }
    } else if (name === 'login') {
      if (value.startsWith('https://')) this.show('login', { link: value });
    } else if (name === 'online' && !value.startsWith('0.0.0.0 ')) {
      const [address, signal] = value.split(' ');
      const same = screen === 'online' && address === this.address && signal === this.signal;
      if (!same) this.show('online', { address, signal });
    } else if (screen === 'login' && ['needs-login', 'waiting', 'wifi-down'].includes(name)) {
      // The board sends the link once. It stays valid while the board waits.
    } else if (screen === 'key' && ['connecting', 'waiting', 'wifi-down'].includes(name)) {
      // The key has to stay readable until the peer has it.
    } else if (screen !== 'starting' || report?.name !== name || report.value !== value) {
      // The reason is more useful than "waiting", which follows it.
      if (screen === 'starting' && report?.name === 'wifi-down' && name === 'waiting') return;
      this.show('starting', { report: { name, value } });
    }
  }

  /** `again`: what the button of the page does, connect, install or enter. */
  #fail(fault, again, more) {
    if (!(fault instanceof Fault)) throw fault;
    this.show('trouble', { fault, again, ...more });
  }
}
