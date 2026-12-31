// Asks sprout for the state, shows the page for it and sends what a person decides.
import { call, forgetKey, hasKey, Locked, takeKey } from './api.js';
import { pageFor } from './boards.js';
import { morph, render } from './view.js';
import { show } from './way.js';

const main = document.querySelector('main');
let state = null;
let shown = null;
let problem = '';
let pending = false;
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
  return state && pageFor(location.hash.slice(1), state);
}

function draw() {
  const now = page();
  if (!now) return;
  if (now.key !== shown) problem = '';
  const body = [...(now.body ?? [])];
  if (problem) body.push({ kind: 'problem', text: problem });
  const made = render({ ...now, body }, press, pending);
  if (now.key === shown) {
    morph(main.firstElementChild, made);
  } else {
    main.replaceChildren(made);
    if (shown !== null) scrollTo(0, 0);
    main.querySelector('h1').focus({ preventScroll: true });
    shown = now.key;
  }
  document.title = `${now.title.replace(/\.$/, '')} – Portsprout`;
  show(now.way);
}

async function press(action) {
  if (pending) return;
  if (action.go) {
    location.hash = action.go;
    return;
  }
  const fields = { ...action.with };
  for (const input of main.querySelectorAll('input')) {
    if (input.type !== 'radio' || input.checked) fields[input.name] = input.value;
  }
  problem = '';
  if (action.unlock) {
    if (!takeKey(fields.key)) problem = 'This is not the address from the file.';
    draw();
    await refresh();
    return;
  }
  pending = true;
  draw();
  try {
    await call(action.call, fields);
    if (action.then) location.hash = action.then;
  } catch (e) {
    fail(e);
  }
  pending = false;
  await refresh();
}

function fail(error) {
  if (error instanceof Locked) {
    forgetKey();
  } else if (error instanceof TypeError) {
    // Nothing answers.
    failures += 1;
  } else {
    problem = error.message;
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
  setTimeout(watch, state?.busy ? 300 : 1000);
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
