// The boards that this computer knows. Every page is a description that view.js draws.
import { advanced } from './advanced.js';
import { movePage } from './move.js';
import { INTRO, setupPage } from './setup.js';
import { servicesPage, shared } from './share.js';
import { published, RETURNS, versionPage } from './versions.js';
import { el, sign } from './view.js';

export const pathOf = (board, page = '') => `/board/${encodeURIComponent(board.address)}${page}`;
/** The boards that get their update without a further question */
const together = (boards) => boards.filter((b) => b.ready && !b.left_out).length;
const VERSIONS = { corner: [{ label: 'Versions', go: '/versions' }] };
const LIST = { label: 'Your boards', go: '/' };
const plural = (n, one, many) => (n === 1 ? one : `${n} ${many}`);

const OPEN = 'cable=on board=on wifi=on net=on vpn=on you=on';
const WAYS = {
  open: `all low charger ${OPEN}|The way from the board to this computer is open`,
  silent: 'all low charger cable=idle board=idle|The board does not answer',
  asking: 'all low charger cable=idle board=idle|This computer asks the board',
  sending: `all low charger ${OPEN.replace('vpn=on you=on', 'vpn=back you=back')}|`
    + 'This computer sends the update through the tunnel',
  restarting: 'all low charger cable=on board=busy|The board restarts',
};

function wayOf(board) {
  if (board.sent !== null) return WAYS.sending;
  if (board.updating) return WAYS.restarting;
  return { ok: WAYS.open, ready: WAYS.open, warn: WAYS.open, wait: WAYS.asking }[board.sign]
    ?? WAYS.silent;
}

function row(board) {
  const about = board.sent !== null
    ? el('progress', { max: 100, value: board.sent, 'aria-label': `Update of ${board.name}` })
    : board.signal && `Signal ${board.signal}${board.weak ? ', weak' : ''}`;
  const state = sign(board.sign, board.state);
  if (about) {
    const signal = board.weak ? 'small.weak' : 'small';
    state.lastChild.append(typeof about === 'string' ? el(signal, null, about) : about);
  }
  return el('li', null, el('a', { href: `#${pathOf(board)}` },
    el('span', null, el('b', null, board.name), el('span.note', null, [board.service, board.version].filter(Boolean).join(' · '))),
    state, sign('next', '').firstChild));
}

function list({ boards, notice, busy, setup }) {
  const ready = boards.filter((b) => b.ready).length;
  const start = { label: setup ? 'Continue the setup' : 'Set up a board', go: '/setup' };
  const add = { label: 'Add a board that runs', go: '/add' };
  const message = notice ? [{ kind: 'message', text: notice }] : [];
  if (!boards.length) {
    const actions = setup ? [{ ...start, kind: 'main' }] : INTRO.actions;
    return { ...INTRO, ...VERSIONS, key: 'none', body: message, actions: [...actions, add] };
  }
  const all = together(boards);
  const update = { label: `Update ${all} boards`, kind: 'main', go: '/update' };
  return {
    ...VERSIONS,
    key: 'list',
    title: 'Your boards.',
    text: ready ? `An update is ready for ${plural(ready, 'one board', 'boards')}.` : undefined,
    body: [...message, { kind: 'node', node: el('ul.boards', null, boards.map(row)) }],
    actions: [...(all > 1 && !busy ? [update] : []), start, add],
    way: '',
    wide: true,
  };
}

function title(board) {
  if (board.updating) return `Updating ${board.name}.`;
  const end = { ok: 'is connected', ready: 'is connected', warn: 'has no connection' }[board.sign];
  if (end) return `${board.name} ${end}.`;
  return board.sign === 'wait' ? `Asking ${board.name}.` : `${board.name} does not answer.`;
}

function one({ notice, busy }, board, extra) {
  const { uptime } = board;
  const silent = uptime === null && !board.updating && board.sign !== 'wait';
  const body = [];
  if (notice) body.push({ kind: 'message', text: notice });
  if (board.updating) {
    if (board.sent !== null) {
      body.push({ kind: 'meter', label: 'Sending the update', done: board.sent, total: 100 });
    }
    body.push({ kind: 'status', text: board.state });
  } else {
    if (uptime !== null) {
      const weak = board.weak ? ', weak. Move the board closer to the router.' : '';
      body.push({ kind: 'fact', name: 'Wi-Fi', sign: board.weak ? 'warn' : 'ok', value: 'Connected', note: `Signal ${board.signal}${weak}` });
    }
    const known = uptime === null ? { value: board.address } : { sign: 'ok', value: 'Connected', note: board.address };
    body.push({ kind: 'fact', name: board.service || 'Address', copy: board.address, ...known });
    if (board.version) {
      const { ready, newest, version } = board;
      let note = newest && `The newest version is ${newest}.`;
      if (version === `Version ${newest}`) note = 'The newest version.';
      if (ready) note = `${ready.name} can replace it.`;
      body.push({ kind: 'fact', name: 'Software', sign: board.ready ? 'ready' : undefined, value: board.version, note });
    }
    if (board.answered) {
      body.push({ kind: 'note', text: silent ? `Last answer ${board.answered} ago.` : `Running for ${uptime}. Read through the tunnel ${board.answered} ago.` });
    }
  }
  const services = shared(board, pathOf(board), extra);
  const at = body.findLastIndex((i) => i.kind === 'fact') + 1;
  body.splice(at, 0, ...services.facts);
  const actions = [...services.actions];
  if (board.ready && !busy) {
    const first = !actions.some((a) => a.kind === 'main');
    actions.push({ label: 'Update', kind: first ? 'main' : undefined, go: pathOf(board, `/versions/${board.ready.id}`) });
  }
  if (uptime !== null) {
    actions.push({ label: 'Versions', kind: 'plain', go: pathOf(board, '/versions') });
    actions.push({ label: 'Take it to another place', kind: 'plain', go: pathOf(board, '/move') });
  }
  if (!board.updating) {
    actions.push({ label: 'Rename', kind: 'plain', go: pathOf(board, '/rename') });
    actions.push({ label: 'Remove from the list', kind: 'plain', go: pathOf(board, '/forget') });
  }
  let text;
  if (silent) text = 'Is it powered, and is the VPN of this computer on?';
  if (board.updating) text = 'It is offline for about half a minute when it restarts.';
  return {
    key: `board ${board.address} ${board.updating}`,
    ask: services.ask,
    back: LIST,
    title: title(board),
    text,
    body,
    actions,
    way: wayOf(board),
    corner: [{ label: 'Advanced', go: pathOf(board, '/advanced') }],
  };
}


function updateAll(count, boards) {
  const out = boards.filter((b) => b.left_out);
  return {
    key: 'update all',
    title: `Update ${count} boards?`,
    text: `One after the other. If one fails, the rest keep their version. ${RETURNS}`,
    body: out.map((b) => ({ kind: 'text', text: `${b.name} is left out. ${b.left_out}` })),
    actions: [
      { label: 'Update', kind: 'main', call: 'update', then: '/' },
      { label: 'Not now', go: '/' },
    ],
    way: WAYS.open,
  };
}

function rename(board) {
  const back = pathOf(board);
  return {
    key: 'rename',
    title: `A name for ${board.name}.`,
    text: 'Only the list on this computer changes.',
    body: [{ kind: 'field', name: 'name', label: 'Name', value: board.name, longest: 24 }],
    actions: [
      { label: 'Save', kind: 'main', call: 'rename', with: { address: board.address }, then: back },
      { label: 'Cancel', go: back },
    ],
    way: wayOf(board),
  };
}

function forget(board) {
  return {
    key: 'forget',
    title: `Remove ${board.name} from the list?`,
    text: 'Only the list on this computer changes. The board keeps running with its settings.',
    actions: [
      { label: 'Remove', kind: 'danger', call: 'forget', with: { address: board.address }, then: '/' },
      { label: 'Keep', go: pathOf(board) },
    ],
    way: wayOf(board),
  };
}

function add() {
  return {
    key: 'add',
    title: 'Which board?',
    text: 'Give the tunnel address of a board that already runs, or its name in the tailnet.',
    body: [{ kind: 'field', name: 'name', label: 'Address or name', mono: true, longest: 255 }],
    actions: [
      { label: 'Add', kind: 'main', call: 'add', then: '/' },
      { label: 'Cancel', go: '/' },
    ],
    way: 'all low charger cable=idle board=idle|This computer looks for the board',
  };
}

/**
 * The page for a path such as `/board/192.0.2.17/rename`, or the list. `extra`: the answer
 * to the question of the page.
 */
export function pageFor(path, state, extra) {
  const [, place, address, page, tab, ...rest] = path.split('/');
  const ready = together(state.boards);
  if (place === 'setup') return setupPage(state);
  if (place === 'add') return add();
  if (place === 'versions') return published(state);
  if (place === 'update' && ready && !state.busy) return updateAll(ready, state.boards);
  const board = place === 'board'
    && state.boards.find((b) => encodeURIComponent(b.address) === address);
  if (!board) return list(state);
  if (page === 'versions' && !board.updating) {
    return { ...versionPage(state, board, pathOf(board), tab), way: wayOf(board) };
  }
  if (page === 'rename') return rename(board);
  if (page === 'forget' && !board.updating) return forget(board);
  if (page === 'advanced') {
    return { ...advanced(state, board, pathOf(board), tab, extra), back: LIST, way: wayOf(board) };
  }
  if (page === 'move') {
    return { ...movePage(board, pathOf(board), tab), way: wayOf(board) };
  }
  if (page === 'services' && !board.updating) {
    return { ...servicesPage(board, pathOf(board), [tab, ...rest], extra), way: wayOf(board) };
  }
  return one(state, board, extra);
}
