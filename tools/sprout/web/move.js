// A Wi-Fi network for a board that is connected, and how to take the board there.

/** What a page needs to give a board one more network. `then`: the page after it */
export function joining(board, then) {
  const known = board.networks.length
    ? [{ kind: 'fact', name: 'Added from this computer', value: board.networks.join(', ') }] : [];
  return {
    body: [
      ...known,
      { kind: 'field', name: 'name', label: 'Network name' },
      { kind: 'field', name: 'passphrase', label: 'Password', type: 'password' },
    ],
    action: { label: 'Add network', kind: 'main', call: 'add-wifi', with: { address: board.address }, wait: 'Asking the board.', clear: true, then },
    more: [{ title: 'Where the password goes', body: [{ kind: 'text', text: 'To sprout on this computer and through the tunnel to the board, which stores it unencrypted. This page and sprout do not keep it.' }] }],
  };
}

function prepare(board, base) {
  const { body, action, more } = joining(board, `${base}/move/ready`);
  return {
    key: `move ${board.address}`,
    title: `Take ${board.name} to another place.`,
    text: 'First give it the Wi-Fi of that place, while it is still connected here.',
    body: [
      ...body,
      { kind: 'note', text: 'It needs a 2.4 GHz network with a password. Networks with a sign-in page, as in many hotels, do not work.' },
    ],
    actions: [
      action,
      { label: 'It knows the Wi-Fi there', kind: 'plain', go: `${base}/move/ready` },
    ],
    more,
  };
}

function ready(board, base) {
  const steps = [
    `Unplug ${board.name} here and plug it in there. It joins the network by itself.`,
    'Its tunnel address stays the same. So does who can manage it.',
  ];
  if (board.shares) steps.push('Shared services stay closed there until you share them on that network.');
  const cable = board.service === 'WireGuard' ? ' It then gets a new key, which the other side has to know.' : '';
  return {
    key: `move ${board.address} ready`,
    title: `${board.name} can move.`,
    body: steps.map((text) => ({ kind: 'text', text })),
    actions: [{ label: 'Done', kind: 'main', go: base }],
    more: [{
      title: 'If it does not connect there',
      body: [
        { kind: 'text', text: 'The name or the password of the network may be wrong: the board cannot try them before it is there. Nothing else is lost.' },
        { kind: 'text', text: `Plug it in here again, and it joins this network as before. Or connect it to a computer with the cable and set it up with the new network.${cable}` },
      ],
    }],
  };
}

export function movePage(board, base, step) {
  return step === 'ready'
    ? { ...ready(board, base), back: { label: 'Network', go: `${base}/move` } }
    : { ...prepare(board, base), back: { label: board.name, go: base } };
}
