// The boards that this computer knows. Every page is a description that view.js draws.
import { boardPage, isWeak, pathOf, stopOf, YOU } from './board.js';
import { setupPage, START } from './setup.js';
import { question, shares } from './share.js';
import { published, RETURNS } from './versions.js';
import { about, count, join, lower } from './words.js';

const LIST = { label: 'Your boards', go: '/' };
/** The boards that get their update without a further question */
const together = (boards) => boards.filter((b) => b.ready && !b.left_out);
const isSilent = (board) => board.sign === 'bad' && !board.updating;

/** What the list says about a board */
function stateOf(board) {
  if (board.updating) {
    if (board.sent !== null) return `Updating, ${board.sent} %`;
    return { Downloading: 'Getting the update', Starting: 'Starting the update' }[board.state] ?? board.state;
  }
  if (board.state === 'No answer') {
    return `Does not answer.${board.answered ? ` Last seen ${about(board.answered)} ago` : ''}`;
  }
  if (board.sign === 'ok' || board.sign === 'ready') return `Connected${isWeak(board) ? ', weak Wi-Fi' : ''}`;
  return board.state;
}

function summary(boards) {
  const names = (list) => (list.length > 3 ? `${count(list.length)} boards` : join(list.map((b) => b.name)));
  const going = boards.filter((b) => b.updating);
  const silent = boards.filter(isSilent);
  if (going.length) return `Updating ${names(going)}.`;
  if (silent.length) return `${names(silent)} ${silent.length > 1 ? 'do' : 'does'} not answer.`;
  if (boards.some((b) => b.sign === 'wait')) return boards.length > 1 ? 'Asking the boards.' : 'Asking the board.';
  const off = boards.filter((b) => b.sign === 'warn');
  if (off.length) return `${names(off)} ${off.length > 1 ? 'have' : 'has'} no connection.`;
  return boards.length > 1 ? `All ${count(boards.length).toLowerCase()} are connected.` : `${boards[0].name} is connected.`;
}

/** The first of the two things below the line: what there is to update */
function updates({ boards, busy, versions }) {
  const all = together(boards);
  const ready = boards.filter((b) => b.ready);
  const see = { label: 'See all versions', go: '/versions' };
  if (busy) {
    return { title: 'An update is running.', text: 'You can leave this page open or come back later. Boards are updated one after the other.', actions: [see] };
  }
  if (ready.length) {
    const names = new Set(ready.map((b) => b.ready.name));
    const [first] = all.length ? all : ready;
    return {
      title: names.size === 1 ? `${ready[0].ready.name} is ready.` : 'Updates are ready.',
      text: [
        all.length && `${join(all.map((b) => b.name))} can get it now.`,
        all.length < ready.length && `${join(ready.filter((b) => b.left_out).map((b) => b.name))} needs a decision first.`,
      ].filter(Boolean).join(' '),
      actions: [all.length > 1
        ? { label: `Update ${count(all.length).toLowerCase()} boards`, go: '/update' }
        : { label: `Update ${first.name}`, go: pathOf(first, `/versions/${first.ready.id}`) }],
    };
  }
  const { checked, offline, problem } = versions;
  const text = problem || (checked ? `sprout asked GitHub ${about(checked)} ago.`
    : offline ? 'sprout was started with --offline and does not ask GitHub.'
      : 'sprout has not asked GitHub yet.');
  return { title: 'No update is waiting.', text, actions: [see] };
}

function list(state) {
  const { boards, notice, setup } = state;
  const start = { lit: false, bud: true, icon: 'add' };
  const row = (board) => ({
    ...stopOf(board),
    id: `board-${board.address}`,
    name: board.name,
    note: stateOf(board),
    go: pathOf(board),
    tag: board.ready && !state.busy && 'Update ready',
    badge: isSilent(board) ? 'bad' : (board.sign === 'warn' || isWeak(board)) && 'warn',
  });
  return {
    key: 'list',
    layout: 'home',
    at: '/',
    title: 'Your boards.',
    text: summary(boards),
    notice,
    // The services are there when a person opens a board.
    ahead: boards.filter(shares).map(question),
    line: {
      stops: [YOU],
      portsName: 'Boards',
      ports: [...boards.map(row), setup
        ? { ...start, name: 'Continue the setup', note: 'It goes on where you left it', go: '/setup' }
        : { ...start, name: 'Set up a board', note: 'With a USB cable, in a few minutes', action: START }],
    },
    blocks: [updates(state), {
      title: 'A board that runs already?',
      text: 'Add one that was set up on another computer. It has to allow this one.',
      actions: [{ label: 'Add a running board', go: '/add' }],
    }],
  };
}

function none({ notice, setup }) {
  return {
    key: 'none',
    layout: 'task',
    at: '/',
    title: 'Plug in your first board.',
    text: 'Connect it to this computer with a USB cable that carries data. The guide puts Portsprout on it and connects it to your network.',
    body: notice ? [{ kind: 'message', text: notice }] : [],
    actions: [
      setup ? { label: 'Continue the setup', kind: 'main', go: '/setup' } : { label: 'Set up a board', kind: 'main', ...START },
      { label: 'Add a running board', go: '/add' },
    ],
    way: 'plug|A USB-C plug next to an ESP32-C3 board',
  };
}

function updateAll({ boards }) {
  const all = together(boards);
  const out = boards.filter((b) => b.left_out);
  const name = all.length < 4 ? join(all.map((b) => b.name)) : `${count(all.length)} boards`;
  return {
    key: 'update all',
    layout: 'task',
    back: LIST,
    close: LIST,
    title: all.length > 1 ? `Update ${count(all.length).toLowerCase()} boards?` : `Update ${name}?`,
    text: all.length > 1
      ? `${join(all.map((b) => b.name))}, one after the other. If one fails, the rest keep their version.`
      : `${all[0].ready.name} replaces ${lower(all[0].version)}.`,
    body: [
      { kind: 'text', text: RETURNS },
      ...out.map((b) => ({ kind: 'message', text: `${b.name} is left out. ${b.left_out}` })),
    ],
    actions: [
      { label: 'Update', kind: 'main', call: 'update', then: '/' },
      { label: 'Not now', go: '/' },
    ],
    line: { stops: [YOU, { ...stopOf(all[0]), name }] },
  };
}

function add() {
  return {
    key: 'add',
    layout: 'task',
    back: LIST,
    close: LIST,
    title: 'Add a running board.',
    text: 'Give its tunnel address, or its name in your VPN.',
    body: [{ kind: 'field', name: 'name', label: 'Address or name', longest: 255, hint: 'Such as 192.0.2.44 or garage' }],
    actions: [{ label: 'Add', kind: 'main', call: 'add', then: '/' }],
    line: { stops: [YOU, { name: 'The board', board: true, led: 'off', lit: false }] },
  };
}

/** The page for a path such as `/board/192.0.2.17/rename`, or the list. `now.known`: the
 * last answer to a question. `now.waiting` and `now.pending`: what goes on. */
export function pageFor(path, state, now) {
  const [, place, address, ...rest] = path.split('/');
  if (place === 'setup') return setupPage(state);
  if (place === 'add') return add();
  if (place === 'versions') return published(state);
  if (place === 'update' && together(state.boards).length && !state.busy) return updateAll(state);
  const board = place === 'board'
    && state.boards.find((b) => encodeURIComponent(b.address) === address);
  if (board) return boardPage(state, board, rest, now);
  return state.boards.length ? list(state) : none(state);
}
