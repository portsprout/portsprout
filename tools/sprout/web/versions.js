// The published versions, those for one board, and the question before one replaces another.
import { about, join, lower } from './words.js';

export const RETURNS = 'If the new version cannot be reached, the board goes back to the old one by itself after ten minutes.';
const ASK = { ask: [{ call: 'versions', with: {} }] };
const AGAIN = { label: 'Check again', call: 'versions', with: { now: 'yes' } };
const GITHUB = {
  title: 'What GitHub learns',
  body: [{ kind: 'text', text: 'sprout asks GitHub for the versions while this page is open, at most once an hour, and loads a version when it is installed. GitHub sees the internet address of this computer, and nothing about it or your boards. Start sprout with --offline to use only what is here.' }],
};

/** How old the list is */
function age({ checked, offline, looking }) {
  if (looking) return 'Asking GitHub for new ones.';
  const when = checked ? `Checked ${about(checked)} ago.` : 'Not checked yet.';
  return offline ? `${when} sprout was started with --offline and does not ask GitHub.` : when;
}

export function published({ boards, versions }) {
  const { list, checked, problem, offline } = versions;
  const empty = { kind: 'text', text: checked ? 'No version is published yet.' : 'No version is known.' };
  const row = ({ name, date, trial, services, page }) => {
    const on = boards.filter((b) => b.version === name).map((b) => b.name);
    return {
      name,
      date: `${date}${trial ? ', pre-release' : ''}`,
      where: on.length ? `On ${join(on)}` : 'On none of your boards',
      services: `For ${services}`,
      link: page,
    };
  };
  return {
    ...ASK,
    key: 'published',
    layout: 'plain',
    at: '/versions',
    title: 'Versions.',
    text: age(versions),
    notice: problem,
    releases: list.map(row),
    body: list.length ? [] : [empty],
    actions: offline ? [] : [AGAIN],
    more: [GITHUB],
  };
}

function versionsFor({ versions }, board, base) {
  const rows = board.choices.map(({ id, name, place, sign, word }) => ({ name, note: place, sign, word, go: `${base}/versions/${id}` }));
  const none = { kind: 'text', text: board.uptime === null ? 'The board does not answer.' : 'There is no version for it.' };
  return {
    ...ASK,
    key: `versions ${board.address}`,
    title: `Versions for ${board.name}.`,
    text: `${board.version ? `It runs ${lower(board.version)}. ` : ''}${age(versions)}`,
    body: [
      ...(versions.problem ? [{ kind: 'message', text: versions.problem }] : []),
      rows.length ? { kind: 'rows', list: rows } : none,
    ],
    actions: versions.offline ? [] : [AGAIN],
    more: [GITHUB],
  };
}

const BUTTONS = {
  '': { label: 'Install', kind: 'main' },
  older: { label: 'Install the older version', kind: 'danger' },
  loss: { label: 'Install it anyway', kind: 'danger' },
};

function question(board, choice, base, busy) {
  const { address, ready } = board;
  const { id, name, asks: agreed, possible, notes, page } = choice;
  const update = !agreed && id === ready?.id;
  const install = {
    ...(update ? { label: 'Update', kind: 'main' } : BUTTONS[agreed.split(' ')[0]]),
    call: 'update', with: { address, version: id, agreed }, then: base,
  };
  const title = update ? `Update ${board.name}?`
    : agreed.startsWith('older') ? `Go back to ${lower(name)}?` : `Install it on ${board.name}?`;
  return {
    key: `version ${address} ${id}`,
    back: { label: `Versions for ${board.name}`, go: `${base}/versions` },
    title: possible ? title : `${name}.`,
    text: possible ? `${name} replaces ${lower(board.version)}. ${notes}` : notes,
    body: possible ? [
      { kind: 'text', text: `Wi-Fi networks, computers and the identity of the board stay. ${RETURNS}` },
      ...(busy ? [{ kind: 'message', text: 'Another update is running. Wait until it has ended.' }] : []),
    ] : [],
    actions: [
      ...(possible && !busy ? [install] : []),
      { label: 'Other versions', go: `${base}/versions` },
      ...(page ? [{ label: 'What is new', kind: 'plain', link: page }] : []),
    ],
  };
}

/** `id`: a version, or nothing for all of them. */
export function versionPage(state, board, base, id) {
  const choice = board.choices.find((c) => c.id === id);
  return choice ? question(board, choice, base, state.busy) : versionsFor(state, board, base);
}
