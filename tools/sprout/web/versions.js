// The published versions, those for one board, and the question before one replaces another.
import { el, sign } from './view.js';

export const RETURNS = 'If the new version cannot be reached, the board returns to the previous one after ten minutes.';
const lower = (name) => name[0].toLowerCase() + name.slice(1);
const next = () => sign('next', '').firstChild;
const list = (rows) => ({ kind: 'node', node: el('ul.boards', null, rows) });
const ASK = { ask: { call: 'versions', with: {} } };
const AGAIN = { label: 'Check again', kind: 'plain', call: 'versions', with: { now: 'yes' } };
const GITHUB = {
  title: 'What GitHub learns',
  body: [{ kind: 'text', text: 'sprout asks GitHub for the versions while this list is open, at most once an hour, and loads a version when it is installed. GitHub sees the internet address of this computer, and nothing about it or your boards. Start sprout with --offline to use only what is here.' }],
};

/** How old the list is, and what is wrong with it */
function age({ checked, problem, offline, looking }) {
  if (looking) return [{ kind: 'status', text: 'Asking GitHub.', waiting: true }];
  const when = [
    checked ? `Checked ${checked} ago.` : !problem && 'Not checked yet.',
    offline && 'sprout was started with --offline and does not ask GitHub.',
  ].filter(Boolean).join(' ');
  return [
    ...(problem ? [{ kind: 'message', text: problem }] : []),
    ...(when ? [{ kind: 'note', text: when }] : []),
  ];
}

function row(choice, base) {
  return el('li', null, el('a', { href: `#${base}/versions/${choice.id}` },
    el('span', null, el('b', null, choice.name), el('span.note', null, choice.place)),
    choice.sign ? sign(choice.sign, choice.word) : el('span', null, choice.word),
    next()));
}

/** A row leads to the page of the release. */
function release({ name, date, trial, services, page }) {
  const link = { target: '_blank', rel: 'noopener noreferrer', href: page.startsWith('https://') ? page : undefined };
  return el('li', null, el('a', link,
    el('span', null, el('b', null, name), el('span.note', null, services)),
    el('span', null, date, trial && ', pre-release'), next()));
}

export function published({ versions }) {
  const { list: all, checked } = versions;
  const empty = { kind: 'text', text: checked ? 'No version is published yet.' : 'No version is known.' };
  return {
    ...ASK,
    key: 'published',
    title: 'Versions.',
    text: all.length ? 'Each line opens its page on GitHub. To install one, choose a board in your list.' : '',
    body: [all.length ? list(all.map(release)) : empty, ...age(versions)],
    actions: [{ label: 'Your boards', go: '/' }, ...(versions.offline ? [] : [AGAIN])],
    more: [GITHUB],
    way: '',
    wide: true,
  };
}

function versionsFor({ versions }, board, base) {
  const rows = board.choices.map((c) => row(c, base));
  const none = { kind: 'text', text: board.uptime === null ? 'The board does not answer.' : 'There is no version for it.' };
  return {
    ...ASK,
    key: `versions ${board.address}`,
    title: `Versions for ${board.name}.`,
    text: board.version && `It runs ${lower(board.version)}.`,
    body: [rows.length ? list(rows) : none, ...age(versions)],
    actions: [{ label: 'Back', go: base }, ...(versions.offline ? [] : [AGAIN])],
    more: [GITHUB],
    wide: true,
  };
}

const BUTTONS = {
  '': { label: 'Install', kind: 'main' },
  older: { label: 'Install the older version', kind: 'danger' },
  loss: { label: 'Install it anyway', kind: 'danger' },
};

function question(board, choice, base, busy) {
  const { address, ready } = board;
  const agreed = choice.asks;
  const button = agreed || choice.id !== ready?.id
    ? BUTTONS[agreed.split(' ')[0]] : { label: 'Update', kind: 'main' };
  const install = {
    ...button, call: 'update', with: { address, version: choice.id, agreed }, then: base,
  };
  const replaces = `${choice.name} replaces ${lower(board.version)}.`;
  const news = { label: 'What is new', kind: 'plain', link: choice.page };
  return {
    key: `version ${address} ${choice.id}`,
    title: choice.possible ? `Install it on ${board.name}?` : `${choice.name}.`,
    text: choice.possible ? `${replaces} ${choice.notes}` : choice.notes,
    body: choice.possible ? [
      { kind: 'text', text: `Wi-Fi networks, computers and the identity of the board stay. ${RETURNS}` },
      ...(busy ? [{ kind: 'status', text: 'Another update is running. Wait until it has ended.' }] : []),
    ] : [],
    actions: [
      ...(choice.possible && !busy ? [install] : []),
      { label: 'Back', go: `${base}/versions` },
      ...(choice.page ? [news] : []),
    ],
  };
}

/** `id`: a version, or nothing for all of them. */
export function versionPage(state, board, base, id) {
  const choice = board.choices.find((c) => c.id === id);
  return choice ? question(board, choice, base, state.busy) : versionsFor(state, board, base);
}
