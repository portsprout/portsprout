// Shows the page for the state of the installation and passes on what a person decides.
import { Flow } from './flow.js';
import { list, load } from './images.js';
import { broken, pageFor, unsupported } from './pages.js';
import { Rules } from './rules.js';
import { corner, el, morph, picture, render, revealErrors } from './view.js';
import { show } from './way.js';

const container = document.querySelector('main');
let flow = null;
let instead = null;
let shown = null;
/** Whether a text was copied, and what did not work */
let copied = false;
let problem = '';

function draw() {
  const page = { layout: 'task', bare: true, ...(instead ?? pageFor(flow)) };
  if (page.key !== shown) {
    copied = false;
    problem = '';
  }
  const how = { press, problem, said: copied && 'Copied.' };
  const made = render(page, how);
  const old = document.getElementById('page');
  document.body.className = 'is-task';
  document.getElementById('picture').hidden = false;
  if (page.key === shown) {
    morph(old, made);
  } else {
    old.replaceWith(made);
    if (shown !== null) scrollTo(0, 0);
    // Screen readers read the new page. The first one starts at the top.
    if (shown !== null) container.querySelector('h1').focus({ preventScroll: true });
    shown = page.key;
  }
  morph(document.getElementById('stops'), picture(page, how));
  morph(document.getElementById('corner'), corner(page, how));
  document.title = `${page.title.replace(/[.?]$/, '')} – Portsprout`;
  show(page.way);
}

function chooseFile() {
  const input = el('input', { type: 'file' });
  return new Promise((resolve) => {
    input.onchange = () => resolve(input.files[0]);
    input.oncancel = () => resolve();
    input.click();
  });
}

async function copy(words) {
  problem = '';
  try {
    await navigator.clipboard.writeText(words);
    copied = true;
  } catch {
    copied = false;
    problem = 'The browser did not copy it. Select the text instead.';
  }
  draw();
}

function fields() {
  const inputs = [...container.querySelectorAll('input')];
  const chosen = inputs.filter((i) => i.type !== 'radio' || i.checked);
  return Object.fromEntries(chosen.map((i) => [i.name, i.value]));
}

async function press(action) {
  if (action.copy) return copy(action.copy);
  if (action.call === 'reload') return location.reload();
  const values = fields();
  if (action.file) {
    values.file = await chooseFile();
    if (!values.file) return undefined;
  }
  try {
    await flow[action.call](values);
    revealErrors(container);
  } catch (e) {
    fail(e);
  }
  return undefined;
}

function fail(error) {
  instead ??= broken(error, flow?.screen === 'install');
  draw();
}

document.addEventListener('click', (e) => {
  const button = e.target.closest('button');
  button?.press?.(button);
});
document.addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && e.target.matches('input')) {
    container.querySelector('.button.main')?.click();
  }
});
addEventListener('beforeunload', (e) => {
  if (flow?.busy && !instead) e.preventDefault();
});
addEventListener('unhandledrejection', (e) => fail(e.reason));

if (!isSecureContext) instead = unsupported('insecure');
else if (!('serial' in navigator)) instead = unsupported('none');
if (instead) {
  draw();
} else {
  try {
    // The browser would load a font at its first use, when it may be offline.
    await Promise.allSettled(Array.from(document.fonts, (font) => font.load()));
    const source = await fetch('rules.wasm');
    if (!source.ok) throw new Error(`rules.wasm: status ${source.status}`);
    const rules = await Rules.load(await source.arrayBuffer());
    flow = new Flow({ rules, list, load, changed: draw });
    await flow.loadList();
    // Some pages say more after a while.
    setInterval(() => {
      if (['starting', 'key'].includes(flow.screen)) draw();
    }, 1000);
  } catch (e) {
    fail(e);
  }
}
