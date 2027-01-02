// Asks sprout for the state, shows the page for it and sends what a person decides.
import { call, forgetKey, hasKey, Locked, takeKey } from './api.js';
import { pageFor } from './boards.js';
import { corner, does, morph, picture, render, revealErrors } from './view.js';
import { show } from './way.js';

const LONGEST = { text: 64 * 1024, image: 4 * 1024 * 1024 };
const main = document.querySelector('main');
let state = null;
let shown = null;
let problem = '';
/** What sprout answered to the questions of the pages, by question: `answer` and `at` */
const answers = new Map();
/** The questions without an answer yet, and those that the page has asked since it came */
const open = new Map();
const asked = new Set();
/** The action that goes on, as in `does`, and what the page says meanwhile */
let pending = '';
let waiting = '';
/** The part of the page that was opened by hand */
let opened = '';
/** The text that was copied, and whether a button next to it says so */
let copied = '';
let beside = false;
let forget = 0;
let failures = 0;

const LOCKED = {
  key: 'locked',
  layout: 'task',
  bare: true,
  title: 'Open this page from sprout.',
  text: 'It needs the key of this start. Open the file that sprout names in the terminal.',
  more: [{
    title: 'The browser cannot open the file',
    body: [
      { kind: 'text', text: 'Copy the address from the file and put it in here. It contains the key.' },
      { kind: 'field', name: 'key', label: 'Address', type: 'password' },
    ],
  }],
  actions: [{ label: 'Continue', kind: 'main', unlock: true }],
  way: 'plug cable=on board=idle|A board with its cable',
};
const ENDED = {
  key: 'ended',
  layout: 'task',
  bare: true,
  title: 'sprout has stopped.',
  text: 'Your boards keep running. To manage them, run sprout web again and open the page that it shows.',
  way: 'plug cable=on board=idle|A board with its cable',
};

const idOf = ({ call: name, with: fields }) => JSON.stringify([name, fields]);
const known = (question) => answers.get(idOf(question))?.answer;

function page() {
  if (!hasKey()) return LOCKED;
  if (failures > 1) return ENDED;
  return state && pageFor(location.hash.slice(1), state, { known, waiting, pending });
}

/** Another page asks anew. Only some answers are good enough until the next one. */
function turn() {
  asked.clear();
  for (const [id, { answer, keep }] of answers) if (!keep || answer.error) answers.delete(id);
}

function draw() {
  let now = page();
  if (!now) return;
  if (now.key !== shown) {
    problem = '';
    copied = '';
    opened = '';
    turn();
    now = page();
  }
  // A change can restart the board, which does not answer meanwhile.
  if (!pending) {
    for (const question of now.ask ?? []) if (due(question)) ask(question);
    for (const question of now.ahead ?? []) if (!known(question) && due(question)) ask(question);
  }
  const how = { press, pending, waiting, problem, opened, copied: beside ? copied : '' };
  if (copied && !beside) how.said = 'Copied.';
  const made = render(now, how);
  const old = document.getElementById('page');
  document.body.className = `is-${now.layout}`;
  document.getElementById('picture').hidden = now.layout !== 'task';
  if (now.key === shown) {
    morph(old, made);
  } else {
    old.replaceWith(made);
    if (shown !== null) scrollTo(0, 0);
    main.querySelector('h1').focus({ preventScroll: true });
    shown = now.key;
  }
  morph(document.getElementById('stops'), picture(now.layout === 'task' ? now : {}, how));
  morph(document.getElementById('corner'), corner(now, how));
  document.title = `${now.title.replace(/[.?]$/, '')} – Portsprout`;
  show(now.way);
}

function due(question) {
  const id = idOf(question);
  if (open.has(id)) return false;
  const { at } = answers.get(id) ?? {};
  return !asked.has(id) || (question.every && Date.now() - at > question.every * 1000);
}

async function ask(question) {
  const id = idOf(question);
  const turn = {};
  open.set(id, turn);
  asked.add(id);
  let answer;
  try {
    answer = await call(question.call, question.with);
  } catch (e) {
    answer = { error: e.message };
  }
  if (open.get(id) !== turn) return;
  open.delete(id);
  if (asked.has(id) || question.keep) keep(question, answer);
  draw();
}

const keep = (question, answer) => answers.set(idOf(question), { answer, at: Date.now(), keep: question.keep });

/** The bytes as Base64 */
function encoded(file) {
  const reader = new FileReader();
  return new Promise((resolve, reject) => {
    reader.onload = () => resolve(reader.result.split(',')[1] ?? '');
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
}

function chooseFile() {
  const input = document.createElement('input');
  input.type = 'file';
  return new Promise((resolve) => {
    input.onchange = () => resolve(input.files[0]);
    input.oncancel = () => resolve();
    input.click();
  });
}

async function copy(action) {
  problem = '';
  clearTimeout(forget);
  try {
    await navigator.clipboard.writeText(action.copy);
    copied = action.copy;
    beside = Boolean(action.beside);
    forget = setTimeout(() => { copied = ''; draw(); }, 2000);
  } catch {
    copied = '';
    problem = 'The browser did not copy it. Select the text instead.';
  }
  draw();
}

/** Opens one part of the page, or closes it. */
function toggle(part) {
  opened = opened === part ? '' : part;
  draw();
}

async function press(action) {
  if (action.toggle) {
    toggle(action.toggle);
    return;
  }
  if (action.copy) {
    await copy(action);
    return;
  }
  if (pending) return;
  if (action.go) {
    location.hash = action.go;
    return;
  }
  const from = document.activeElement;
  const fields = { ...action.with };
  for (const input of main.querySelectorAll('input')) {
    if (input.type !== 'radio' || input.checked) fields[input.name] = input.value;
  }
  problem = '';
  if (action.file) {
    const file = await chooseFile();
    if (!file) return;
    if (file.size > LONGEST[action.file]) {
      problem = 'This file is too long.';
      draw();
      return;
    }
    fields.file = action.file === 'image' ? await encoded(file) : await file.text();
  }
  if (action.unlock) {
    if (!takeKey(fields.key)) problem = 'This is not the address from the file.';
    draw();
    await refresh();
    return;
  }
  let done = false;
  // A person can go to another page before the answer.
  const at = location.hash;
  const title = main.querySelector('h1').textContent;
  // An answer from before the action would be out of date.
  for (const id of open.keys()) asked.delete(id);
  open.clear();
  pending = does(action);
  waiting = action.wait ?? '';
  draw();
  try {
    const answer = await call(action.call, fields);
    if (action.again && !answer.asks) keep(action.again, answer);
    if (location.hash === at) {
      done = true;
      if (action.clear) shown = null;
      const next = answer.asks ? action.asks : action.then;
      if (next) location.hash = next;
    }
  } catch (e) {
    fail(e, location.hash === at ? '' : `${title} `);
  }
  pending = '';
  waiting = '';
  await refresh();
  // What was pressed can be gone, and the keyboard needs another place.
  if (document.activeElement === document.body) {
    const other = action.focus && document.getElementById(action.focus);
    (from.isConnected ? from : other || main.querySelector('h1')).focus({ preventScroll: true });
  }
  if (done) revealErrors(main);
}

/** `where`: the page that the error belongs to, unless it is still there */
function fail(error, where = '') {
  if (error instanceof Locked) {
    forgetKey();
  } else if (error instanceof TypeError) {
    // Nothing answers.
    failures += 1;
  } else {
    problem = where + error.message;
  }
}

async function refresh() {
  if (hasKey()) {
    try {
      state = await call('state');
      failures = 0;
    } catch (e) {
      fail(e);
    }
  }
  draw();
}

async function watch() {
  await refresh();
  setTimeout(watch, state?.busy || state?.setup ? 300 : 1000);
}

document.addEventListener('click', (e) => {
  const button = e.target.closest('button');
  button?.press?.(button);
});
document.addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && e.target.matches('input')) main.querySelector('.button.main')?.click();
});
addEventListener('hashchange', () => {
  if (takeKey(location.hash)) history.replaceState(null, '', '/#/');
  turn();
  draw();
});

if (takeKey(location.hash)) history.replaceState(null, '', '/#/');
watch();
