// Turns the description of a page into elements. Texts from boards and networks only
// ever become text nodes and attribute values.
const ICONS = {
  ok: 'M4 12 10 18 20 6',
  no: 'M5 12H19',
  bad: 'M6 6 18 18M18 6 6 18',
  warn: 'M12 3 22 20H2ZM12 10V14M12 17v.2',
  wait: 'M12 3A9 9 0 1 1 3 12M12 7V12L15 14',
  ready: 'M12 20V5M6 11 12 5 18 11',
  next: 'M9 5 16 12 9 19',
  back: 'M15 5 8 12 15 19',
  copy: 'M9 9H20V20H9ZM5 15H4V4H15V5',
  add: 'M12 5V19M5 12H19',
  laptop: 'M5 5H19V15H5ZM2 19H22',
  lock: 'M6 11H18V20H6ZM8.5 11V8A3.5 3.5 0 0 1 15.5 8V11',
  wifi: 'M3 9A13 13 0 0 1 21 9M6 12.5A8.5 8.5 0 0 1 18 12.5M9 16A4.2 4.2 0 0 1 15 16M12 19.4V19.6',
  home: 'M4 11 12 4 20 11V20H14V14H10V20H4Z',
  page: 'M3 5H21V19H3ZM3 9H21M6 7H6.2',
  disk: 'M4 4H20V11H4ZM4 13H20V20H4ZM7 7.5H7.2M7 16.5H7.2',
  print: 'M7 8V3H17V8M7 17H4V8H20V17H17M7 14H17V21H7Z',
  camera: 'M3 6H16V18H3ZM16 10 21 7V17L16 14',
  port: 'M5 5H19V15L15 19H9L5 15ZM9 5V9M12 5V9M15 5V9',
};
const PROPERTIES = ['press', 'does', 'vars'];

/** `vars`: values for the style sheet. The policy of the page forbids a style attribute. */
export function el(name, attributes, ...children) {
  const [tag, ...classes] = name.split('.');
  const made = document.createElement(tag);
  if (classes.length) made.className = classes.join(' ');
  for (const [key, value] of Object.entries(attributes ?? {})) {
    if (PROPERTIES.includes(key)) made[key] = value;
    else if (value === true) made.setAttribute(key, '');
    else if (value !== undefined && value !== null && value !== false) {
      made.setAttribute(key, value);
    }
  }
  adjust(made, made.vars);
  made.append(...children.flat(2).filter((c) => c !== undefined && c !== null && c !== false));
  return made;
}

function adjust(element, vars = {}) {
  for (const [name, value] of Object.entries(vars)) element.style.setProperty(name, value);
}

const named = (tag, ...classes) => [tag, ...classes.filter(Boolean)].join('.');

function icon(name, ...classes) {
  const space = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(space, 'svg');
  const path = document.createElementNS(space, 'path');
  svg.setAttribute('class', ['icon', ...classes].join(' '));
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('aria-hidden', 'true');
  path.setAttribute('d', ICONS[name]);
  svg.append(path);
  return svg;
}

const sign = (name, text) => el(`span.sign.${name}`, null, icon(name), el('span', null, text));

/** Copies a text that stands before it, and says so for a moment. */
function copying(text, { press, copied }) {
  const done = copied === text;
  const action = { copy: text, beside: true };
  return el('span.copying', null,
    el('button', { type: 'button', 'aria-label': `Copy ${text}`, press: () => press(action) },
      icon(done ? 'ok' : 'copy')),
    el('span', { role: 'status' }, done && 'Copied'));
}

/** Tells one action from another. */
export const does = (action) => action.does ?? JSON.stringify([action.call, action.with, action.file]);

/** What leads to another page is a link, so that it works while an answer is awaited. */
function button(action, { press, pending }, small) {
  const { label, kind, link, go, name: said } = action;
  const look = kind === 'plain' ? ['plain'] : ['button', kind, small && 'small'];
  if (link) {
    // Only sprout itself gives links: to a login, a console and the page of a release.
    const safe = link.startsWith('https://') ? link : undefined;
    return el(named('a', ...look), { href: safe, target: '_blank', rel: 'noopener noreferrer' }, label);
  }
  if (go) return el(named('a', ...look), { href: `#${go}`, 'aria-label': said }, label);
  const id = does(action);
  // A button that is disabled would lose the keyboard.
  return el(named('button', ...look, pending === id && 'busy'), {
    type: 'button',
    id: action.id,
    'aria-disabled': pending && !action.toggle && !action.copy ? 'true' : undefined,
    'aria-label': said,
    does: id,
    press: () => press(action),
  }, label);
}

const buttons = (actions, how, small) => actions.map((a) => button(a, how, small));

/** An address breaks before its port, if at all. */
const address = (text) => text.split(/(?=:)/).flatMap((part) => [el('wbr'), part]).slice(1);

/** `item`: a name, a value and what goes with it. `copy`: the text for a button. */
function fact(item, how) {
  const copy = item.copy && copying(item.copy, how);
  const value = item.code ? el('code', null, address(item.value)) : item.value;
  return el('div', null, el('dt', null, item.name), el('dd', null,
    item.sign ? sign(item.sign, value) : value,
    !item.note && copy,
    item.note && el('span.note', null, item.note, copy)));
}

function choice(item, number) {
  const box = { type: 'radio', name: 'at', value: number, checked: item.on };
  return el('label.choice', null, el('input', box), el('span', null,
    el('b', null, item.name), el('span', null, item.text),
    item.note && el('span.note', null, item.note)));
}

function field(item) {
  const hidden = item.type === 'password';
  const id = `field-${item.name}`;
  const about = [item.hint && `${id}-hint`, item.error && `${id}-error`].filter(Boolean);
  const box = el(named('input', item.mono && 'mono', hidden && 'long'), {
    id,
    name: item.name,
    type: item.type ?? 'text',
    value: item.value,
    placeholder: item.placeholder,
    maxlength: item.longest,
    autocomplete: 'off',
    autocapitalize: 'none',
    spellcheck: 'false',
    'aria-invalid': item.error ? 'true' : undefined,
    'aria-describedby': about.length ? about.join(' ') : undefined,
  });
  return el('div.entry', null,
    el('label', { for: id }, item.label),
    el('div.box', null, box, hidden && visibility(id)),
    item.hint && el('span.note', { id: `${id}-hint` }, item.hint),
    item.error && el('span.problem', { id: `${id}-error` }, icon('warn'), el('span', null, item.error)));
}

/** Shows or hides the password of a field. The button says what it would do. */
function visibility(id) {
  const made = el('button.plain', { type: 'button' });
  const name = (button, type) => {
    const word = type === 'text' ? 'Hide' : 'Show';
    button.textContent = word;
    button.setAttribute('aria-label', `${word} password`);
  };
  made.press = (button) => {
    const input = document.getElementById(id);
    input.type = input.type === 'text' ? 'password' : 'text';
    name(button, input.type);
  };
  // The field on the page keeps its type, and a new description does not know it.
  made.follow = () => name(made, document.getElementById(id).type);
  name(made, 'password');
  return made;
}

const more = (item, how) => el('details', { open: item.open },
  el('summary', null, icon('next'), item.title),
  el('div.inside', null, items(item.body, how)));

/** Lines that lead somewhere */
function rows(list) {
  return el('ul.rows', null, list.map((r) => {
    const place = r.link
      ? { href: r.link.startsWith('https://') ? r.link : undefined, target: '_blank', rel: 'noopener noreferrer' }
      : { href: `#${r.go}` };
    return el('li', null, el('a.row', place,
      r.icon && el('span.glyph', null, icon(r.icon)),
      el('span', null, el('b', null, r.name), r.note && el('span.note', null, r.note)),
      r.word && el('span.word', null, r.sign ? sign(r.sign, r.word) : r.word),
      icon('next')));
  }));
}

const SIGNS = { done: 'ok', now: 'wait', later: 'no' };
const phases = (list) => el('ol.phases', null, list.map((p) => el(`li.phase.${p.state}`,
  { 'aria-current': p.state === 'now' ? 'step' : undefined },
  icon(SIGNS[p.state]),
  el('div', null, p.name, el('span.note', { role: 'status' }, p.note)))));

const KINDS = {
  text: (i) => el('p', null, i.text),
  note: (i) => el('p.note', null, i.text),
  message: (i) => el('p.message', { role: 'status' }, i.text),
  warning: (i) => el('p.message', null, i.text),
  problem: (i) => el('p.problem', { role: 'alert' }, icon('warn'), el('span', null, i.text)),
  status: (i) => el('p', { role: 'status' }, i.waiting ? sign('wait', i.text) : i.text),
  steps: (i) => el(named('ol', 'list', i.counted && 'counted'), null, i.list.map((t) => el('li', null, t))),
  code: (i) => el('pre', { tabindex: 0 }, i.text),
  meter: (i) => el('progress', { max: i.total, value: i.done, 'aria-label': i.label }),
  phases: (i) => phases(i.list),
  rows: (i) => rows(i.list),
  field,
  more,
};

/** Facts and choices that follow each other form one list. `how`: see `render`. */
function items(list, how, others) {
  const out = [];
  let open = null;
  const choices = list.filter((i) => i.kind === 'choice');
  for (const item of list) {
    const row = item.kind === 'fact' ? 'DL' : item.kind === 'choice' ? 'FIELDSET' : null;
    if (!row) {
      out.push(KINDS[item.kind](item, how));
      open = null;
      continue;
    }
    if (open?.nodeName !== row) {
      open = row === 'DL' ? el('dl') : el('fieldset', null, el('legend.unseen', null, 'Choose one'));
      out.push(open);
    }
    if (row === 'DL') {
      open.append(fact(item, how));
      continue;
    }
    const option = choice(item, choices.indexOf(item));
    // The last one is for a few people. It stays in the group and keeps its number.
    if (others && item === choices.at(-1)) {
      open.append(el('details.others', { open: item.on },
        el('summary', null, icon('next'), el('span', null, others,
          el('span.selected', null, `, ${item.name}`))), option));
    } else {
      open.append(option);
    }
  }
  return out;
}

function art(led) {
  const made = document.getElementById('board').content.firstElementChild.cloneNode(true);
  made.setAttribute('class', `board led-${led}`);
  return made;
}

/** The picture of a place on the line, with what is wrong there */
const spot = (shape, s) => el(named('span', shape, s.board && 'art'), null,
  s.board ? art(s.led) : icon(s.icon),
  s.badge && el(named('span', 'badge', s.badge), null, icon(s.badge)));

/** `fill`: how far the thread has come after this stop, from 0 to 1 */
function stop(s, i, all, how) {
  const last = i === all.length - 1;
  return el(named('li', 'stop', s.lit ? 'lit' : 'dim', last && 'last'),
    { vars: { '--fill': s.fill ?? (s.lit ? 1 : 0), '--i': i } },
    el('span.seg', null, el('i')),
    spot('disc', s),
    el('span.what', null, el('b', null, s.name),
      s.value && el('span.value', null, s.value, s.copy && copying(s.copy, how))));
}

/** A place that branches off. `go` leads to its page, `opens` shows more about it. */
function port(p, i, all, how) {
  const open = Boolean(p.opens) && how.opened === p.opens;
  const what = [spot('node', p), el('span.what', null, el('b', null, p.name),
    p.note && el('span.say', null, p.note),
    p.tag && el('span.tag', null, icon('ready'), el('span', null, p.tag)))];
  let tell = el('div.tell', null, what);
  if (p.go) tell = el('a.tell', { href: `#${p.go}` }, what, !p.bud && icon('next', 'go'));
  if (p.opens || p.action) {
    const action = p.action ?? { toggle: p.opens };
    tell = el('button.tell', {
      type: 'button',
      'aria-expanded': p.opens ? String(open) : undefined,
      'aria-disabled': p.action && how.pending ? 'true' : undefined,
      does: p.opens ?? does(action),
      press: () => how.press(action),
    }, what);
  }
  const turn = p.turn && el('button.switch', {
    type: 'button',
    id: p.turn.id,
    role: 'switch',
    'aria-checked': String(p.turn.on),
    'aria-label': p.turn.name,
    'aria-disabled': how.pending ? 'true' : undefined,
    does: p.turn.action.does,
    press: () => how.press(p.turn.action),
  }, el('span.slot', null, el('i'), el('span.knob')));
  const classes = [p.lit ? 'lit' : 'dim', p.bud && 'bud', p.busy && 'busy', i === 0 && 'first',
    i === all.length - 1 && 'last', all.slice(i + 1).some((o) => o.lit) && 'on'];
  return el(named('li', 'port', ...classes), { id: p.id },
    el('span.bend', null, el('i')), el('span.bus', null, el('i')),
    el('div.portrow', null, tell, turn),
    p.panel && panel(p.panel, how),
    open && !p.panel && panel(p.about, how));
}

const panel = ({ label, body = [], actions = [], small }, how) => el('div.panel',
  { role: label && 'group', 'aria-label': label },
  items(body, how),
  actions.length > 0 && el('div.pair', null, buttons(actions, how, small)));

/** The line from this computer, and what branches off at its end. */
export function line({ stops, ports = [], portsName, advice }, how) {
  const path = `From ${stops.map((s) => s.name).join(' to ')}`;
  return el(named('div', 'line', how.alone ? 'alone' : 'with', !ports.length && 'ends'), null,
    el('ol.stops', { 'aria-label': path }, stops.map((s, i) => stop(s, i, stops, how))),
    ports.length > 0 && el('div', null,
      el('ul.ports', { 'aria-label': portsName }, ports.map((p, i) => port(p, i, ports, how))),
      advice && el('div.advice.message', { role: 'status' }, el('p', null, advice.text),
        el('div.pair', null, buttons(advice.actions, how, true)))));
}

const block = (b, how) => el('section.block', null,
  el('h2', null, b.title),
  el('p', b.live ? { role: 'status' } : null, b.text),
  b.actions?.length > 0 && el('div.pair', null, buttons(b.actions, how, true)),
  (b.more ?? []).map((item) => more(item, how)));

const release = (r, how) => el('li.release', null,
  el('div', null, el('h2', null, r.name), el('p.note', null, r.date)),
  el('div', null, el('p', null, r.where), el('p.note', null, r.services),
    button({ label: 'What is new', name: `What is new in ${r.name}`, kind: 'plain', link: r.link }, how)));

const heading = (page) => [
  page.back && el('a.up', { href: `#${page.back.go}` }, icon('back'), el('span', null, page.back.label)),
  el('h1', { tabindex: -1 }, joined(page.title)),
  // Read aloud when it changes while the page stays.
  page.text && el('p.lead', { 'aria-live': 'polite' }, joined(page.text)),
];
/** A word joiner keeps the parts of Wi-Fi and of a version on one line. */
const joined = (text) => text.replace(/\b(Wi|\w*\d)-(?=\w)/g, '$&\u2060');

/**
 * `how.press`: what an action does. `how.pending`: what goes on, as in `does`, or nothing.
 * `how.waiting`: what the page says meanwhile. `how.problem`: why something did not work.
 * `how.copied`: the text that was copied a moment ago, if the button next to it says so, and
 * `how.said` if not. `how.opened`: see `port`.
 */
export function render(page, how) {
  return page.layout === 'task' ? form(page, how) : overview(page, how);
}

/** A page with the line as its picture */
function overview(page, how) {
  const { blocks = [], list, releases, more: others = [] } = page;
  return el('div', { id: 'page' },
    el(named('div', 'field', page.quiet && 'quiet'), null,
      el('div.intro', null, heading(page),
        page.notice && el('p.message', { role: 'status' }, page.notice),
        how.problem && el('div.message', null, KINDS.problem({ text: how.problem })),
        el('p.unseen', { role: 'status' }, how.waiting)),
      page.line && line(page.line, how)),
    el(named('div', 'under', page.later && 'later'), null,
      releases && el('div', null,
        el('ul.releases', null, releases.map((r) => release(r, how))),
        items(page.body ?? [], how),
        page.actions?.length > 0 && el('div.pair', null, buttons(page.actions, how)),
        others.map((item) => more(item, how))),
      blocks.length > 0 && el('div.blocks', null, blocks.map((b) => block(b, how))),
      list && el('section.change', null, el('h2', null, list.title), rows(list.rows))));
}

/** A page with one thing to do. Its picture is not part of it, see `picture`. */
function form(page, how) {
  const actions = page.actions ?? [];
  const body = items(page.body ?? [], how, page.others);
  if (how.problem) body.push(KINDS.problem({ text: how.problem }));
  return el('div.form', { id: 'page' },
    page.step && el('div.steps', null, el('span', null, `Step ${page.step} of 5`),
      el('span.gauge', { 'aria-hidden': 'true' }, el('i', { vars: { '--share': page.step / 5 } }))),
    heading(page),
    body.length > 0 && el('div.body', null, body),
    (page.more ?? []).map((item) => more(item, how)),
    el('div.push'),
    (actions.length > 0 || how.waiting) && el('div.actions', null, buttons(actions, how),
      el('span.reply', { role: 'status' }, how.waiting ? sign('wait', how.waiting)
        : how.said && sign('ok', how.said))));
}

/** The stops next to a form, or nothing */
export const picture = (page, how) => el('div', { id: 'stops' },
  page.line && line(page.line, { ...how, alone: true }));

const PAGES = [['Boards', '/'], ['Versions', '/versions']];

/** What the top of a page offers: the way out of a task, or the other pages. */
export function corner(page, how) {
  if (page.bare) return el('div', { id: 'corner' });
  if (page.close) {
    const inside = [icon('bad'), el('span', null, page.close.word ?? 'Close')];
    const { go } = page.close;
    return el('div', { id: 'corner' }, go
      ? el('a', { href: `#${go}` }, inside)
      : el('button', {
        type: 'button',
        'aria-disabled': how.pending ? 'true' : undefined,
        does: does(page.close),
        press: () => how.press(page.close),
      }, inside));
  }
  return el('nav', { id: 'corner', 'aria-label': 'Pages' }, PAGES.map(([name, go]) => el('a',
    { href: `#${go}`, 'aria-current': page.at === go ? 'page' : undefined }, name)));
}

/** Opens what hides a field with an error and goes to the first one. For the moment after
 * an answer only: at any other time a person may be somewhere else. */
export function revealErrors(root) {
  const wrong = [...root.querySelectorAll('[aria-invalid="true"]')];
  for (const field of wrong) {
    for (let e = field.closest('details'); e; e = e.parentElement.closest('details')) {
      e.open = true;
    }
  }
  wrong[0]?.focus();
}

/** Makes `old` equal to `now` and keeps what a person has typed, opened or focused. A button
 * that does something else is another one, so that a second press cannot hit it. */
export function morph(old, now) {
  if (old.nodeName !== now.nodeName || old.id !== now.id || old.does !== now.does) {
    old.replaceWith(now);
    return;
  }
  if (old.nodeType === Node.TEXT_NODE) {
    if (old.data !== now.data) old.data = now.data;
    return;
  }
  now.follow?.();
  const kept = { DETAILS: ['open'], INPUT: ['type', 'value', 'checked'] }[old.nodeName] ?? [];
  kept.push('style');
  for (const { name } of [...old.attributes]) {
    if (!now.hasAttribute(name) && !kept.includes(name)) old.removeAttribute(name);
  }
  for (const { name, value } of now.attributes) {
    if (old.getAttribute(name) !== value && !kept.includes(name)) old.setAttribute(name, value);
  }
  adjust(old, now.vars);
  old.press = now.press;
  const [was, is] = [[...old.childNodes], [...now.childNodes]];
  is.forEach((child, i) => (was[i] ? morph(was[i], child) : old.append(child)));
  was.slice(is.length).forEach((child) => child.remove());
}
