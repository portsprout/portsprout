// What only some people need: details of one board, and what changes it from here.
import { el } from './view.js';

const TABS = [['', 'Overview'], ['/network', 'Networks'], ['/managers', 'Computers'], ['/maintenance', 'Maintenance']];

function overview(board) {
  const facts = [
    ['Address', board.address, true],
    ['Connection', board.service],
    ['State', board.state],
    ['Build', board.build, true],
    ['On this computer', board.ready && `Build ${board.ready}`],
    ['Signal', board.signal && `${board.signal}${board.weak ? ', weak' : ''}`],
    ['Running for', board.uptime],
    ['Free memory', board.free !== null && `${board.free} KB, ${board.lowest} KB at the lowest`],
    ['Last answer', board.answered && `${board.answered} ago`],
  ];
  return {
    body: facts.filter(([, value]) => value)
      .map(([name, value, code]) => (
        { kind: 'fact', name, value, code, copy: name === 'Address' && value })),
  };
}

function network(board, address) {
  const known = board.networks.length
    ? [{ kind: 'fact', name: 'From this computer', value: board.networks.join(', ') }] : [];
  return {
    body: [
      { kind: 'text', text: 'Add a network, or change the password of one that the board knows. It keeps four at most and uses this one from its next start on.' },
      ...known,
      { kind: 'field', name: 'name', label: 'Network name' },
      { kind: 'field', name: 'passphrase', label: 'Password', type: 'password' },
    ],
    actions: [{ label: 'Add network', kind: 'main', call: 'add-wifi', with: address, wait: 'Asking the board.', clear: true }],
    more: [{ title: 'Where the password goes', body: [{ kind: 'text', text: 'To sprout on this computer and through the tunnel to the board, which stores it unencrypted. This page and sprout do not keep it.' }] }],
  };
}

function managers(board, address, extra) {
  const ask = { call: 'managers', with: address };
  const text = { kind: 'text', text: 'These computers can update the board and add networks. Up to four, and this one has to be among them.' };
  if (!extra) return { ask, body: [text, { kind: 'status', text: 'Asking the board.', waiting: true }] };
  if (extra.error) return { ask, body: [text, { kind: 'problem', text: extra.error }] };
  return {
    ask,
    body: [text, { kind: 'field', name: 'list', label: 'Tunnel addresses', value: extra.managers.join(', '), mono: true, hint: 'With commas between them.' }],
    actions: [{ label: 'Save', kind: 'main', call: 'managers', with: address, wait: 'Asking the board.' }],
  };
}

function maintenance(board, address, base, busy) {
  const file = { label: 'Choose an image', call: 'install', with: address, file: 'image', then: base };
  return {
    body: [
      { kind: 'text', text: 'Install an image of the same service from a file. The board checks that it is complete. It checks who made it only if its version requires signatures. If the new version cannot be reached, the board returns to the previous one after ten minutes.' },
    ],
    actions: [
      ...(busy ? [] : [file]),
      { label: 'Rename', kind: 'plain', go: `${base}/rename` },
      { label: 'Remove from the list', kind: 'plain', go: `${base}/forget` },
    ],
    more: [{
      title: 'What needs the cable',
      body: [
        { kind: 'text', text: 'A backup, another connection such as WireGuard instead of Tailscale, and erased settings. Connect the board to this computer and set it up again.' },
      ],
    }],
  };
}

/** `tab`: the last part of the path. `extra`: what the board answered to `ask`. */
export function advanced(state, board, base, tab, extra) {
  const address = { address: board.address };
  const at = TABS.some(([path]) => path === `/${tab}`) ? `/${tab}` : '';
  const page = {
    '': overview,
    '/network': network,
    '/managers': managers,
    '/maintenance': () => maintenance(board, address, base, state.busy),
  }[at](board, address, extra);
  const nav = el('nav', { 'aria-label': board.name }, TABS.map(([path, name]) => el('a', {
    href: `#${base}/advanced${path}`, 'aria-current': path === at && 'page',
  }, name)));
  const notice = state.notice ? [{ kind: 'message', text: state.notice }] : [];
  return {
    ...page,
    key: `advanced ${board.address}${at}`,
    title: `${board.name}.`,
    body: [{ kind: 'node', node: nav }, ...notice, ...page.body],
    corner: [{ label: 'Basic', go: base }],
    wide: true,
  };
}
