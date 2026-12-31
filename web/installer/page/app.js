// Shows the page for the state of the installation and passes on what a person decides.
import { Flow } from './flow.js';
import { list, load } from './images.js';
import { broken, pageFor, unsupported } from './pages.js';
import { Rules } from './rules.js';
import { corner, el, morph, render, revealErrors } from './view.js';
import { show } from './way.js';

const container = document.querySelector('main');
let flow = null;
let instead = null;
let shown = null;
let message = '';

function draw() {
  const page = instead ?? pageFor(flow);
  if (page.key !== shown) message = '';
  const body = [...(page.body ?? [])];
  if (message) body.push({ kind: 'status', text: message });
  const made = render({ ...page, body }, press, false);
  if (page.key === shown) {
    morph(container.firstElementChild, made);
  } else {
    container.replaceChildren(made);
    if (shown !== null) scrollTo(0, 0);
    // Screen readers read the new page. The first one starts at the top.
    if (shown !== null) container.querySelector('h1').focus({ preventScroll: true });
    shown = page.key;
  }
  morph(document.getElementById('corner'), corner(page, press, false));
  document.title = `${page.title.replace(/\.$/, '')} – Portsprout`;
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
  try {
    await navigator.clipboard.writeText(words);
    message = 'Copied.';
  } catch {
    message = 'The browser did not copy it. Select the text instead.';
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
  if (action.download) {
    el('a', { href: action.download, download: action.name }).click();
    message = `Your browser saves it as ${action.name}.`;
    return draw();
  }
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
