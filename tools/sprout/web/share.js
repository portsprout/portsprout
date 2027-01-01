// The services of one device on the LAN that others in the VPN reach through a board.
// sprout and the board decide what is allowed. This only shows it.
import { leave, YOU, stopOf } from './board.js';
import { join } from './words.js';

const CONSOLE = 'https://login.tailscale.com/admin/machines';
const KINDS = {
  'home-assistant': { name: 'Home Assistant', port: '8123', icon: 'home', about: 'Its page and its app.', others: 'Others see its sign-in page. Its own accounts decide what they can do.' },
  web: { name: 'Web interface', port: '443', icon: 'page', about: 'The page of a device, such as its settings.', others: 'If the page has no password of its own, everybody who is admitted can use all of it.', hint: 'Often 443, or 80 if the address starts with http.' },
  storage: { name: 'Network storage', port: '445', icon: 'disk', about: 'Shared folders of a NAS or a computer (SMB).', others: 'The accounts on the device decide who reads and changes files.' },
  printer: { name: 'Printer', port: '631', icon: 'print', about: 'A printer on the network (IPP).', others: 'Others can print without a password, and often see the state of the printer.' },
  camera: { name: 'Camera', port: '554', icon: 'camera', about: 'The picture of a network camera (RTSP).', others: 'Some cameras show the picture without a password. Set one first.' },
  custom: { name: 'Custom service', port: '', icon: 'port', about: 'Any other port, TCP or UDP.', others: 'What others can do there depends on the device.', hint: 'Such as 22. For UDP, write udp:53.' },
};
const ASKING = { kind: 'status', text: 'Asking the board.', waiting: true };

/** Whether the board can share something now */
export const shares = (board) => board.shares && board.uptime !== null && !board.updating;
export const question = (board) => ({ call: 'access', with: { address: board.address }, every: 15, keep: true });
const plan = (board) => ({ call: 'plan', with: { address: board.address } });
const nameOf = (service) => service.name || service.place;
const iconOf = ({ port }) => (Object.values(KINDS).find((k) => k.port === port) ?? KINDS.custom).icon;
const STORES = 'The board stores it. If it has to restart, this takes about half a minute.';

/** A change of what is shared. What only closes is done at once, and `asks` is the page
 * for the question about everything else. */
const change = (board, base, what, more, asks = `${base}/services/confirm`) => ({
  call: 'share', with: { address: board.address, do: what, ...more }, asks, again: question(board), wait: STORES,
});

/** The services at the end of the line, and what has to be done before they are open */
export function branches(board, base, { known, turning, pending }) {
  if (!shares(board)) return { ports: [] };
  const answer = known(question(board));
  const closed = { name: 'Shared services', icon: 'port', lit: false };
  if (!answer) return { ports: [{ ...closed, note: 'Asking the board', busy: true }] };
  if (answer.error) return { ports: [{ ...closed, note: 'Not known now', badge: 'warn' }] };
  const { route, sign, room } = answer;
  const ports = (route?.services ?? []).map((service) => {
    const { id } = service;
    const name = nameOf(service);
    // None is on while all are turned off together.
    const on = answer.on && service.on;
    const open = on && sign === 'ok';
    const asks = turning === id;
    const does = { on: `turn ${id}`, agree: `agree ${id}` };
    const busy = Object.values(does).includes(pending);
    const closing = { ...change(board, base, 'disable', { service: id }), does: does.on };
    const opening = { ...change(board, base, 'enable', { service: id }, `${base}/services/on/${id}`), does: does.on };
    return {
      id: `port-${id}`,
      name,
      note: busy ? (on ? 'Closing' : 'One moment') : open ? service.place : on ? 'Closed for now' : 'Turned off',
      icon: iconOf(service),
      lit: open,
      busy,
      opens: `more ${id}`,
      turn: {
        id: `turn-${id}`, name: `Share ${name}`, on, action: on ? closing : asks ? { go: base, does: does.on } : opening,
      },
      panel: asks && !on && confirmation(board, base, known(plan(board)), { does: does.agree, focus: `turn-${id}` }, `Share ${name}`),
      about: {
        body: [{ kind: 'fact', name: 'Address', value: service.at, code: true, copy: service.at }],
        actions: [{ label: 'Remove', name: `Remove ${name}`, ...change(board, base, 'remove', { service: id }) }],
        small: true,
      },
    };
  });
  if (room) ports.push({ bud: true, icon: 'add', lit: false, name: 'Add a service', note: !route && 'Reach one device on its network', go: `${base}/services/add` });
  return { ports, advice: advice(board, base, answer) };
}

function advice(board, base, { elsewhere, approval, on, sign, summary }) {
  if (elsewhere) return { text: summary, actions: [{ label: 'Share on this network', ...change(board, base, 'on') }] };
  if (approval) return { text: summary, actions: [{ label: 'Open the admin console', link: CONSOLE }] };
  return on && sign !== 'ok' ? { text: summary, actions: [] } : undefined;
}

const agreeing = (board, base, { id }) => ({
  call: 'agree', with: { address: board.address, id }, then: base, again: question(board), wait: STORES,
});

/** The question next to a switch. `more`: what else its button needs */
function confirmation(board, base, answer, more, label) {
  const cancel = { label: 'Cancel', go: base };
  if (!answer) return { label, body: [ASKING], actions: [cancel] };
  if (answer.error) return { label, body: [{ kind: 'text', text: answer.error }], actions: [cancel] };
  const { route, warnings, conditions } = answer;
  const on = join(route.services.filter((s) => s.on).map((s) => (s.name ? `${s.name} (${s.place})` : s.place)));
  return {
    label,
    body: [
      { kind: 'text', text: `Through ${board.name} others in your VPN can then reach ${on} on ${route.host}.` },
      ...warnings.map((text) => ({ kind: 'warning', text })),
      { kind: 'note', text: conditions },
    ],
    actions: [{ label: 'Share', kind: 'main', ...agreeing(board, base, answer), ...more }, cancel],
  };
}

/** What is known about all services together, and what can be done with them */
export function servicesBlock(board, base, { known, waiting }) {
  const answer = known(question(board));
  const block = { title: 'Shared services', live: true };
  if (!answer) return [{ ...block, text: 'Asking the board.' }];
  if (answer.error) return [{ ...block, text: answer.error }];
  const { route, on, empty, summary, evidence, sign } = answer;
  const actions = [];
  if (route && on) {
    actions.push({ label: 'Check them from here', kind: 'plain', go: `${base}/services/check` });
    actions.push({ label: 'Turn all off', kind: 'plain', ...change(board, base, 'off') });
  } else if (route && !answer.elsewhere) {
    actions.push({ label: 'Turn on again', kind: 'plain', ...change(board, base, 'on') });
  }
  if (!empty) actions.push({ label: 'Remove all', kind: 'plain', ...change(board, base, 'clear') });
  const home = route && on && sign === 'ok' && `On any other network than ${route.network} they stay closed.`;
  return [{
    ...block,
    text: waiting || [summary, home, evidence].filter(Boolean).join(' '),
    actions,
    more: route && on ? [{
      title: 'How others use them',
      body: [{ kind: 'text', text: `They turn on their VPN and use the address of the device, ${route.host}, as if they were there. On Linux, Tailscale has to accept routes first.` }],
    }] : [],
  }];
}

function add(board, base) {
  return {
    key: `services ${board.address} add`,
    title: 'What do you want to reach?',
    text: `One device on the network of ${board.name}, and only the services that you add.`,
    body: [{ kind: 'rows', list: Object.entries(KINDS).map(([id, { name, icon, about }]) => ({ name, icon, note: about, go: `${base}/services/add/${id}` })) }],
  };
}

/** The line to something that is not shared yet */
const ahead = (board, name, icon, lit = false) => ({
  stops: [YOU, { ...stopOf(board), fill: lit ? 1 : 0 }, { name, icon, lit }],
});

function service(board, base, id, known) {
  const { name, port, icon, others, hint } = KINDS[id];
  const custom = id === 'custom';
  const answer = known(question(board));
  return {
    key: `services ${board.address} add ${id}`,
    back: { label: 'Add a service', go: `${base}/services/add` },
    title: custom ? 'Which service?' : `Where is ${id === 'home-assistant' ? name : `the ${name.toLowerCase()}`}?`,
    text: others,
    // The device that is shared already is the likely one.
    ask: [{ ...question(board), every: undefined }],
    body: !answer ? [ASKING] : [
      ...(answer.error ? [{ kind: 'problem', text: answer.error }] : []),
      { kind: 'field', name: 'host', label: 'Address of the device', value: answer.route?.host, mono: true, longest: 15, hint: 'Its IPv4 address on the Wi-Fi network of the board. The router lists it. Let the router always give it the same one.' },
      { kind: 'field', name: 'port', label: 'Port', value: port, mono: true, longest: 9, hint },
      { kind: 'field', name: 'name', label: custom ? 'Name (optional)' : 'Name', value: custom ? '' : name, longest: 16 },
    ],
    actions: answer ? [
      { label: 'Continue', kind: 'main', call: 'share', with: { address: board.address, do: 'allow' }, asks: `${base}/services/confirm`, wait: 'Asking the board.' },
    ] : [],
    line: ahead(board, custom ? 'The service' : name, icon),
  };
}

function confirm(board, base, { known, pending }) {
  const page = {
    key: `services ${board.address} confirm`,
    title: 'Share this?',
    ask: [plan(board)],
    line: ahead(board, 'The device', 'port', Boolean(pending)),
  };
  const back = { label: 'Cancel', go: base };
  const answer = known(plan(board));
  if (!answer) return { ...page, body: [{ ...ASKING, text: 'Preparing the question.' }] };
  if (answer.error) return { ...page, title: 'Nothing to confirm.', text: answer.error, actions: [leave(board)] };
  const { route, conditions, warnings } = answer;
  const agree = agreeing(board, base, answer);
  if (!route) {
    return {
      ...page,
      title: 'Remove all services?',
      text: `${board.name} forgets the device, its services and the network. Nothing can be reached any more.`,
      actions: [{ label: 'Remove all', kind: 'danger', ...agree }, { ...back, label: 'Keep them' }],
      line: ahead(board, 'The device', 'port'),
    };
  }
  const on = route.services.filter((s) => s.on);
  const only = on.length === 1;
  return {
    ...page,
    title: only ? `Share ${nameOf(on[0])}?` : 'Share these?',
    text: `Through ${board.name} others in your VPN can then reach:`,
    body: [
      { kind: 'fact', name: 'Device', value: route.host, code: true },
      ...on.map((s) => ({ kind: 'fact', name: s.name || 'Service', value: s.place })),
      ...warnings.map((text) => ({ kind: 'warning', text })),
      { kind: 'text', text: conditions },
    ],
    actions: [{ label: 'Share', kind: 'main', ...agree }, back],
    line: ahead(board, only ? nameOf(on[0]) : route.host, only ? iconOf(on[0]) : 'port', Boolean(pending)),
  };
}

function check(board, base, known) {
  const ask = { call: 'verify', with: { address: board.address } };
  const page = {
    key: `services ${board.address} check`,
    title: 'What this computer reaches.',
    text: 'It connects to each shared TCP port and to one that is not shared. The board counts what passes.',
    ask: [ask],
  };
  const answer = known(ask);
  if (!answer) return { ...page, body: [{ ...ASKING, text: 'Trying. This can take a minute.' }] };
  if (answer.error) return { ...page, body: [{ kind: 'problem', text: answer.error }], actions: [leave(board)] };
  const signs = { true: ['ok', 'As expected'], false: ['bad', 'Not as expected'], null: ['no', 'Not shown'] };
  return {
    ...page,
    body: [
      ...answer.found.map(({ good, text }) => ({ kind: 'fact', name: signs[good][1], sign: signs[good][0], value: text })),
      { kind: 'note', text: 'Other devices on that network cannot be tried from here. The board offers one address only.' },
    ],
    actions: [{ label: 'Done', kind: 'main', go: base }],
  };
}

/** `rest`: the parts of the path after `services`. Nothing if they belong to the page of
 * the board. */
export function servicesPage(board, base, [page, id], now) {
  if (page === 'add') {
    return Object.hasOwn(KINDS, id ?? '') ? service(board, base, id, now.known) : add(board, base);
  }
  if (page === 'confirm') return confirm(board, base, now);
  return page === 'check' ? check(board, base, now.known) : undefined;
}

/** The question for a service that is turned on, when it is asked on the page of the board */
export const turned = (board, [page, id]) => (page === 'on' && id ? { turning: id, plan: plan(board) } : {});
