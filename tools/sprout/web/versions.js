// The versions that a board can get, and the question before one replaces another.
import { el, sign } from './view.js';

export const RETURNS = 'If the new version cannot be reached, the board returns to the previous one after ten minutes.';
const lower = (name) => name[0].toLowerCase() + name.slice(1);

function row(choice, base) {
  return el('li', null, el('a', { href: `#${base}/versions/${choice.id}` },
    el('span', null, el('b', null, choice.name), el('span.note', null, choice.place)),
    choice.sign ? sign(choice.sign, choice.word) : el('span', null, choice.word),
    sign('next', '').firstChild));
}

export function versions(board, base) {
  const rows = board.choices.map((c) => row(c, base));
  return {
    key: `versions ${board.address}`,
    title: `Versions for ${board.name}.`,
    text: `It runs ${lower(board.version)}.`,
    body: [rows.length
      ? { kind: 'node', node: el('ul.boards', null, rows) }
      : { kind: 'text', text: 'This computer has no version for it.' }],
    actions: [{ label: 'Back', go: base }],
    wide: true,
  };
}

const BUTTONS = {
  '': { label: 'Install', kind: 'main' },
  older: { label: 'Install the older version', kind: 'danger' },
  loss: { label: 'Install it anyway', kind: 'danger' },
};

/** `busy`: another board gets an update. */
export function version(board, choice, base, busy) {
  const { address, ready } = board;
  const agreed = choice.asks;
  const button = agreed || choice.id !== ready?.id
    ? BUTTONS[agreed.split(' ')[0]] : { label: 'Update', kind: 'main' };
  const install = {
    ...button, call: 'update', with: { address, version: choice.id, agreed }, then: base,
  };
  const replaces = `${choice.name} replaces ${lower(board.version)}.`;
  return {
    key: `version ${address} ${choice.id}`,
    title: choice.possible ? `Install it on ${board.name}?` : `${choice.name}.`,
    text: choice.possible ? `${replaces} ${choice.notes}` : choice.notes,
    body: choice.possible ? [
      { kind: 'text', text: `Wi-Fi networks, computers and the identity of the board stay. ${RETURNS}` },
      ...(busy ? [{ kind: 'status', text: 'Another update is running. Wait until it has ended.' }] : []),
    ] : [],
    actions: [...(choice.possible && !busy ? [install] : []), { label: 'Back', go: `${base}/versions` }],
  };
}
