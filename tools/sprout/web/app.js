// Asks sprout for the state, shows the page for it and sends what a person decides.
import { call, forgetKey, hasKey, Locked, takeKey } from './api.js';
import { pageFor } from './boards.js';
import { corner, morph, render, revealErrors } from './view.js';
import { show } from './way.js';

const LONGEST = { text: 64 * 1024, image: 4 * 1024 * 1024 };
const main = document.querySelector('main');
let state = null;
let shown = null;
let problem = '';
/** The answer to the question of a page, and where that page is */
let extra = null;
let extraAt = '';
/** The page that asked last, when it had its answer, and the question that has none yet */
let asked = '';
let since = 0;
let turns = 0;
let open = 0;
/** An action goes on, and what the page says meanwhile */
let pending = false;
let waiting = '';
/** The text that was copied, and whether a button next to it says so */
let copied = '';
let beside = false;
let forget = 0;
let failures = 0;

const LOCKED = {
  key: 'locked',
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
  way: '',
};
const ENDED = {
  key: 'ended',
  title: 'sprout has ended.',
  text: 'Run sprout web again to continue. Your boards keep running.',
  way: '',
};

function page() {
  if (!hasKey()) return LOCKED;
  if (failures > 1) return ENDED;
  const at = location.hash;
  return state && pageFor(at.slice(1), state, extraAt === at ? extra : null);
}

function draw() {
  let now = page();
  if (!now) return;
  if (now.key !== shown) {
    problem = '';
    copied = '';
    if (extra) {
      extra = null;
      now = page();
    }
    asked = '';
  }
  const due = asked !== now.key
    || (now.ask?.every && !open && Date.now() - since > now.ask.every * 1000);
  // A change can restart the board, which does not answer meanwhile.
  if (now.ask && due && !pending) {
    asked = now.key;
    ask(now);
  }
  const body = [...(now.body ?? [])];
  if (problem) body.push({ kind: 'problem', text: problem });
  if (copied && !beside) body.push({ kind: 'status', text: 'Copied.' });
  if (waiting) body.push({ kind: 'status', text: waiting, waiting: true });
  const made = render({ ...now, body, copied }, press, pending);
  if (now.key === shown) {
    morph(main.firstElementChild, made);
  } else {
    main.replaceChildren(made);
    if (shown !== null) scrollTo(0, 0);
    main.querySelector('h1').focus({ preventScroll: true });
    shown = now.key;
  }
  morph(document.getElementById('corner'), corner(now, press, pending));
  document.title = `${now.title.replace(/\.$/, '')} – Portsprout`;
  show(now.way);
}

async function ask({ key, ask: { call: name, with: fields } }) {
  turns += 1;
  const turn = turns;
  open = turn;
  const at = location.hash;
  let answer;
  try {
    answer = await call(name, fields);
  } catch (e) {
    answer = { error: e.message };
  }
  if (turn !== turns) return;
  open = 0;
  since = Date.now();
  if (key === shown && !pending) {
    extra = answer;
    extraAt = at;
    draw();
  }
}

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
    if (beside) forget = setTimeout(() => { copied = ''; draw(); }, 2000);
  } catch {
    copied = '';
    problem = 'The browser did not copy it. Select the text instead.';
  }
  draw();
}

async function press(action) {
  if (pending) return;
  if (action.go) {
    location.hash = action.go;
    return;
  }
  if (action.copy) {
    await copy(action);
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
  if (open) asked = '';
  turns += 1;
  open = 0;
  pending = true;
  waiting = action.wait ?? '';
  draw();
  try {
    const answer = await call(action.call, fields);
    if (location.hash === at) {
      done = true;
      if (action.clear) shown = null;
      const next = answer.asks ? action.asks : action.then;
      if (next) {
        location.hash = next;
      } else if (action.again) {
        extra = answer;
        extraAt = at;
        since = Date.now();
      }
    }
  } catch (e) {
    fail(e, location.hash === at ? '' : `${title} `);
    since = 0;
  }
  pending = false;
  waiting = '';
  await refresh();
  // A button that cannot be used loses the focus, and one that is gone cannot get it back.
  if (document.activeElement === document.body) {
    (from.isConnected ? from : main.querySelector('h1')).focus();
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
  draw();
});

if (takeKey(location.hash)) history.replaceState(null, '', '/#/');
watch();
