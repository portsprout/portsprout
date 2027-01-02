// One board: the line from this computer to what it shares, and what can be changed.
import { joining, movePage, movingLine } from './move.js';
import { branches, question, servicesBlock, servicesPage, shares, turned } from './share.js';
import { RETURNS, versionPage } from './versions.js';
import { about, join } from './words.js';

export const pathOf = (board, page = '') => `/board/${encodeURIComponent(board.address)}${page}`;
export const YOU = { name: 'This computer', icon: 'laptop', lit: true };
/** For a page on which nothing can be done now */
export const leave = (board) => ({ label: `Back to ${board.name}`, go: pathOf(board) });
const LIST = { label: 'Your boards', go: '/' };
const SIGNAL = ['', 'Weak signal', 'Weak signal', 'Fair signal', 'Good signal'];

/** Whether the signal is weak. It is not known before the board has answered. */
export const isWeak = ({ bars }) => bars !== null && bars < 3;

/** A board as a stop of a line */
export function stopOf(board) {
  const lit = board.sign !== 'bad' && board.sign !== 'wait';
  const led = board.updating && board.sent === null ? 'busy' : lit || board.updating ? 'on' : 'off';
  return { name: board.name, board: true, lit: lit || board.updating, led };
}

function lineOf(board, now) {
  const { updating, sent, uptime, sign } = board;
  const on = uptime !== null;
  const silent = !on && !updating;
  // An update runs through the line to the board.
  const fill = (i) => (on ? 1 : sent === null ? 0 : Math.max(0, Math.min(1, (sent / 100) * 3 - i)));
  const own = updating ? 'Sends the update' : on ? 'Reaches it' : sign === 'wait' ? 'Asks it' : 'Gets no answer';
  const ports = branches(board, pathOf(board), now);
  return {
    stops: [
      { ...YOU, value: own, lit: !silent, fill: fill(0) },
      { name: board.service || 'VPN', icon: 'lock', value: board.address, copy: board.address, lit: !silent, fill: fill(1) },
      { name: 'Wi-Fi', icon: 'wifi', value: on ? SIGNAL[board.bars] : 'Not known now', lit: !silent, badge: isWeak(board) && 'warn', fill: fill(2) },
      { ...stopOf(board), value: board.version || 'Version not known', badge: board.sign === 'bad' && !updating ? 'bad' : board.sign === 'warn' && 'warn', fill: ports.ports.some((p) => p.lit) ? 1 : 0 },
    ],
    portsName: 'Shared services',
    ...ports,
  };
}

function title({ name, updating, sign, state }) {
  if (updating) return `Updating ${name}.`;
  if (state === 'Update failed') return `The update of ${name} failed.`;
  const end = { ok: 'is connected', ready: 'is connected', warn: 'has no connection' }[sign];
  if (end) return `${name} ${end}.`;
  return sign === 'wait' ? `Asking ${name}.` : `${name} does not answer.`;
}

function text(board) {
  const { updating, sent, state, uptime, answered, sign } = board;
  if (updating) {
    if (sent !== null) return `Sending it, ${sent} %. Everything works meanwhile.`;
    return state === 'Restarting' ? 'It restarts and is away for about half a minute.'
      : `${state === 'Downloading' ? 'Getting the new version' : 'Starting the update'}.`;
  }
  if (sign === 'wait') return 'This takes a moment.';
  if (state === 'Update failed') return 'sprout asks it what it runs now.';
  if (uptime === null) return `${answered ? `Last seen ${about(answered)} ago. ` : ''}Check that it has power, and that the VPN of this computer is on.`;
  if (sign === 'warn') return 'It answers this computer, and says that it is not online.';
  if (isWeak(board)) return 'Its Wi-Fi signal is weak, so large files may fail. Move it closer to the router.';
  return `Running for ${about(uptime)}.`;
}

function software(board, busy) {
  const { version, ready, newest, uptime, updating } = board;
  if (updating) return { title: 'If something goes wrong', text: RETURNS };
  const actions = [];
  let note = 'sprout compares it when the board answers.';
  if (uptime !== null) {
    note = newest ? `The newest version is ${newest}.` : 'No other version is published for it.';
    if (version === `Version ${newest}`) note = 'The newest version.';
    if (ready) note = `${ready.name} can replace it.`;
    if (ready && !busy) actions.push({ label: 'Update', go: pathOf(board, `/versions/${ready.id}`) });
    actions.push({ label: 'All versions', kind: 'plain', go: pathOf(board, '/versions') });
  }
  const facts = [
    ['Tunnel address', board.address, true],
    ['Connection', board.service],
    ['Tunnel', board.tunnel],
    ['Accepts', board.accepts],
    ['Build', board.build, true],
    ['Signal', board.signal],
    ['Running for', uptime],
    ['Free memory', board.free !== null && `${board.free} KB, ${board.lowest} KB at the lowest`],
    ['Last answer', board.answered && `${board.answered} ago`],
  ];
  return {
    title: version || 'Version not known',
    text: note,
    actions,
    more: [{
      title: 'Technical details',
      body: facts.filter(([, value]) => value).map(([name, value, code]) => ({ kind: 'fact', name, value, code })),
    }],
  };
}

function changes(board) {
  const row = (name, note, page) => ({ name, note, go: pathOf(board, page) });
  const on = board.uptime !== null;
  return {
    title: `Change ${board.name}`,
    rows: [
      ...(on ? [
        row('Take it to another place', 'Give it the Wi-Fi there first', '/move'),
        row('Wi-Fi networks', board.networks.length ? `Added from here: ${join(board.networks)}` : 'Add one, or change a password', '/networks'),
        row('Computers that manage it', 'Who can update and change it', '/managers'),
        row('Install from a file', 'For an image on this computer', '/file'),
      ] : []),
      row('Rename', 'In the list on this computer', '/rename'),
      row('Remove from the list', 'The board keeps running', '/forget'),
    ],
  };
}

function one(state, board, now) {
  const sharing = shares(board);
  const known = sharing ? now.known(question(board)) : undefined;
  return {
    key: `board ${board.address}`,
    layout: 'one',
    back: LIST,
    quiet: board.uptime === null && !board.updating,
    title: title(board),
    text: text(board),
    notice: state.notice,
    line: lineOf(board, now),
    ask: sharing ? [question(board), ...(now.plan ? [now.plan] : [])] : [],
    later: sharing && !known,
    blocks: [software(board, state.busy), ...(sharing ? servicesBlock(board, pathOf(board), now) : [])],
    list: board.updating ? undefined : changes(board),
  };
}

function rename(board) {
  return {
    key: 'rename',
    title: 'Give it a name.',
    text: 'Where is it, or what is it for? Only the list on this computer changes.',
    body: [{ kind: 'field', name: 'name', label: 'Name', value: board.name, longest: 24 }],
    actions: [{ label: 'Save', kind: 'main', call: 'rename', with: { address: board.address }, then: pathOf(board) }],
  };
}

function forget(board) {
  return {
    key: 'forget',
    title: `Remove ${board.name} from the list?`,
    text: 'Only the list on this computer changes. The board keeps running with all its settings.',
    actions: [
      { label: 'Remove', kind: 'danger', call: 'forget', with: { address: board.address }, then: '/' },
      { label: 'Keep', go: pathOf(board) },
    ],
    line: { stops: [{ ...YOU, fill: 0 }, { ...stopOf(board), lit: false }] },
  };
}

function networks(board, notice) {
  const { body, action, more } = joining(board);
  return {
    key: `networks ${board.address}`,
    title: 'Wi-Fi networks.',
    text: 'Add a network, or change the password of one that the board knows. It keeps four at most and uses this one from its next start on.',
    body: [...notice, ...body],
    actions: [action],
    more,
    ...movingLine('on'),
  };
}

function managers(board, notice, known) {
  const address = { address: board.address };
  const ask = { call: 'managers', with: address };
  const answer = known(ask);
  const page = {
    key: `managers ${board.address}`,
    title: 'Who may manage it?',
    text: `These computers can update ${board.name}, add networks and share services. All others can only use what it shares.`,
    ask: [ask],
  };
  if (!answer) return { ...page, body: [{ kind: 'status', text: 'Asking the board.', waiting: true }] };
  if (answer.error) return { ...page, body: [{ kind: 'problem', text: answer.error }], actions: [leave(board)] };
  return {
    ...page,
    body: [...notice, { kind: 'field', name: 'list', label: 'Tunnel addresses', value: answer.managers.join(', '), mono: true, hint: 'Up to four, with commas between them. This computer has to be among them.' }],
    actions: [{ label: 'Save', kind: 'main', call: 'managers', with: address, wait: 'Asking the board.' }],
  };
}

function file(board, busy) {
  const choose = { label: 'Choose a file', kind: 'main', call: 'install', with: { address: board.address }, file: 'image', then: pathOf(board, '/versions/file') };
  return {
    key: `file ${board.address}`,
    title: 'Install from a file.',
    text: `Choose an image for ${board.service || 'the same service'}. The next page says how it differs from the version on the board, before anything is installed.`,
    body: [
      { kind: 'text', text: 'The board checks that the image is complete. It checks who made it only if its version requires signatures.' },
      ...(busy ? [{ kind: 'message', text: 'Another update is running. Wait until it has ended.' }] : []),
    ],
    actions: [busy ? leave(board) : choose],
    more: [{
      title: 'What needs the cable',
      body: [{ kind: 'text', text: 'A backup, another connection such as WireGuard instead of Tailscale, and erased settings. Connect the board to this computer and set it up again.' }],
    }],
  };
}

/** `rest`: the parts of the path after the address. `now`: see `pageFor`. */
export function boardPage(state, board, [page, ...rest], now) {
  const { known } = now;
  const on = board.uptime !== null;
  const notice = state.notice ? [{ kind: 'message', text: state.notice }] : [];
  const base = pathOf(board);
  const back = { label: board.name, go: base };
  const pages = {
    rename: () => rename(board),
    forget: () => !board.updating && forget(board),
    versions: () => !board.updating && versionPage(state, board, base, rest[0]),
    networks: () => on && networks(board, notice),
    managers: () => on && managers(board, notice, known),
    file: () => on && file(board, state.busy),
    move: () => on && movePage(board, base, rest[0]),
    services: () => on && shares(board) && servicesPage(board, base, rest, now),
  };
  const made = Object.hasOwn(pages, page ?? '') && pages[page]();
  if (!made) return one(state, board, { ...now, ...(page === 'services' && turned(board, rest)) });
  const line = made.way ? undefined : { stops: [YOU, stopOf(board)] };
  return { layout: 'task', back, close: back, line, ...made };
}
