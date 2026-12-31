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
};

export function el(name, attributes, ...children) {
  const [tag, ...classes] = name.split('.');
  const made = document.createElement(tag);
  if (classes.length) made.className = classes.join(' ');
  for (const [key, value] of Object.entries(attributes ?? {})) {
    if (key === 'press' || key === 'does') made[key] = value;
    else if (value === true) made.setAttribute(key, '');
    else if (value !== undefined && value !== null && value !== false) {
      made.setAttribute(key, value);
    }
  }
  made.append(...children.flat(2).filter((c) => c !== undefined && c !== null && c !== false));
  return made;
}

function icon(name) {
  const space = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(space, 'svg');
  const path = document.createElementNS(space, 'path');
  svg.setAttribute('class', `icon ${name}`);
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('aria-hidden', 'true');
  path.setAttribute('d', ICONS[name]);
  path.setAttribute('pathLength', '1');
  svg.append(path);
  return svg;
}

export function sign(name, text, note) {
  return el('span.sign', null, icon(name), el('span', null, text, note && el('small', null, note)));
}

/** Copies a text that stands before it, and says so for a moment. */
function copying(text, { press, copied }) {
  const done = copied === text;
  const action = { copy: text, beside: true };
  return el('span.copying', null,
    el('button', { type: 'button', 'aria-label': `Copy ${text}`, press: () => press(action) },
      icon(done ? 'ok' : 'copy')),
    el('span', { role: 'status' }, done && 'Copied'));
}

/** `item`: a label, a value and what goes with it. `copy`: the text for a button. */
function fact(item, how) {
  const button = item.copy && copying(item.copy, how);
  const value = item.sign
    ? sign(item.sign, item.value, item.note && [item.note, button])
    : [item.code ? el('code', null, item.value) : item.value, button,
      item.note && el('small.note', null, item.note)];
  return el('div', null, el('dt', null, item.name), el('dd', null, value));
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
  const box = el(`input${item.mono ? '.mono' : ''}${hidden ? '.long' : ''}`, {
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
  return el('div.field', null,
    el('label', { for: id }, item.label),
    el('div', null, box, hidden && visibility(id)),
    item.hint && el('span.note', { id: `${id}-hint` }, item.hint),
    item.error && el('span.problem', { id: `${id}-error` }, icon('warn'), item.error));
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

function more(item, how) {
  return el('details', { open: item.open }, el('summary', null, icon('next'), item.title),
    el('div', null, items(item.body, how)));
}

/** Lines with a state and buttons, or lines that lead to a page. */
function rows(item, how) {
  const about = (r) => el('span', null, el('b', null, r.name),
    (r.note || r.copy) && el('span.note', null, r.note, r.copy && [r.note && ', ', r.copy, copying(r.copy, how)]));
  return el('ul.boards', null, item.list.map((r) => el('li', null, r.go
    ? el('a.lone', { href: `#${r.go}` }, about(r), sign('next', '').firstChild)
    : el('div', null, about(r), sign(r.sign, r.value), el('span.does', null,
      r.actions.map((a) => button({ ...a, kind: 'plain' }, how.press, how.busy)))))));
}

const KINDS = {
  text: (i) => el('p', null, i.text),
  note: (i) => el('p.note', null, i.text),
  message: (i) => el('p.message', { role: 'status' }, i.text),
  warning: (i) => el('p.message', null, i.text),
  problem: (i) => el('p.problem', { role: 'alert' }, icon('warn'), i.text),
  status: (i) => el('p', { role: 'status' }, i.waiting ? sign('wait', i.text) : i.text),
  steps: (i) => el('ol', null, i.list.map((t) => el('li', null, t))),
  code: (i) => el('pre', { tabindex: 0 }, i.text),
  meter: (i) => el('progress', { max: i.total, value: i.done, 'aria-label': i.label }),
  field,
  more,
  node: (i) => i.node,
  rows,
  link: (i) => el('p', null, el('a', { href: `#${i.go}` }, i.text)),
};

/** Facts and choices that follow each other form one list. `how`: see `render`. */
function items(list, how, firmware = false) {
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
      open = row === 'DL' ? el('dl') : el('fieldset', null, el('legend', null, 'Choose one'));
      out.push(open);
    }
    if (row === 'DL') {
      open.append(fact(item, how));
      continue;
    }
    const option = choice(item, choices.indexOf(item));
    // The guide puts the local image last. Keep its radio in the same group
    // and preserve its original index when the disclosure is closed.
    if (firmware && item === choices.at(-1)) {
      open.append(el('details.custom', { open: item.on },
        el('summary', null, icon('next'), 'Advanced',
          el('span.selected', null, ' · ', item.name)), option));
    } else {
      open.append(option);
    }
  }
  return out;
}

function button(action, press, busy) {
  const { label, kind, link, name: said } = action;
  const name = kind === 'plain' ? 'plain' : `button${kind ? `.${kind}` : ''}`;
  const does = action.does ?? JSON.stringify([action.call, action.with, action.go, action.file]);
  if (link) {
    // Only sprout's own guide gives links, and only to the login of the service.
    const safe = link.startsWith('https://') ? link : undefined;
    return el(`a.${name}`, { href: safe, target: '_blank', rel: 'noopener noreferrer' }, label);
  }
  return el(`button.${name}`, { type: 'button', disabled: busy, 'aria-label': said, does, press: () => press(action) }, label);
}

/** `press`: what an action does. `busy`: an action goes on. `page.copied`: the text that
 * was copied a moment ago. */
export function render(page, press, busy) {
  const actions = page.actions ?? [];
  const how = { press, copied: page.copied, busy };
  const body = items(page.body ?? [], how, page.id === 'firmware');
  return el(`div${page.wide ? '.wide' : ''}`, null,
    page.step && steps(page.step),
    page.back && el('a.up', { href: `#${page.back.go}` }, icon('back'), page.back.label),
    el('h1', { tabindex: -1 }, page.title),
    // A word joiner keeps the two parts on one line.
    // Read aloud when it changes while the page stays.
    page.text && el('p.lead', { 'aria-live': 'polite' }, page.text.replaceAll('Wi-Fi', 'Wi-\u2060Fi')),
    body.length > 0 && el('div.body', null, body),
    actions.length > 0 && el('div.actions', null, actions.map((a) => button(a, press, busy))),
    (page.more ?? []).map((item) => more(item, how)));
}

function steps(current) {
  const count = 5;
  const bars = Array.from({ length: count }, (_, i) =>
    el(i < current ? 'span.filled' : 'span'));
  return el('div.steps', null, `Step ${current} of ${count}`,
    el('span.track', { 'aria-hidden': 'true' }, bars));
}

/** The way out, at the top of the page. */
export function corner({ corner: actions = [] }, press, busy) {
  return el('div', { id: 'corner' },
    actions.map((a) => button({ ...a, kind: 'plain' }, press, busy)));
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
  for (const { name } of [...old.attributes]) {
    if (!now.hasAttribute(name) && !kept.includes(name)) old.removeAttribute(name);
  }
  for (const { name, value } of now.attributes) {
    if (old.getAttribute(name) !== value && !kept.includes(name)) old.setAttribute(name, value);
  }
  old.press = now.press;
  const [was, is] = [[...old.childNodes], [...now.childNodes]];
  is.forEach((child, i) => (was[i] ? morph(was[i], child) : old.append(child)));
  was.slice(is.length).forEach((child) => child.remove());
}
