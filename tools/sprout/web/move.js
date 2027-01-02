// A Wi-Fi network for a board that is connected, and how to take the board there.

/** What a page needs to give a board one more network. `then`: the page after it */
export function joining(board, then) {
  const known = board.networks.length
    ? [{ kind: 'fact', name: 'Added from here', value: board.networks.join(', ') }] : [];
  return {
    body: [
      ...known,
      { kind: 'field', name: 'name', label: 'Network name', hint: '2.4 GHz with a password. Networks with a sign-in page, as in many hotels, do not work.' },
      { kind: 'field', name: 'passphrase', label: 'Password', type: 'password' },
    ],
    action: { label: 'Add the network', kind: 'main', call: 'add-wifi', with: { address: board.address }, wait: 'Asking the board.', clear: true, then },
    more: [{ title: 'Where the password goes', body: [{ kind: 'text', text: 'To sprout on this computer and through the tunnel to the board, which stores it unencrypted. This page and sprout do not keep it.' }] }],
  };
}

/** The picture of a board and a router. `state`: of the way between them */
export const movingLine = (state) => ({ way: `wifi charger cable=on board=on wifi=${state}|The board and a Wi-Fi router` });

function prepare(board, base) {
  const { body, action, more } = joining(board, `${base}/move/ready`);
  return {
    key: `move ${board.address}`,
    title: 'Which Wi-Fi is there?',
    text: `Tell ${board.name} while it is still connected here. Then you can carry it over.`,
    body,
    actions: [
      { ...action, label: 'Continue' },
      { label: 'It knows the Wi-Fi there', go: `${base}/move/ready` },
    ],
    more,
    ...movingLine('busy'),
  };
}

function ready(board, base) {
  const cable = board.service === 'WireGuard' ? ' It then gets a new key, which the other side has to know.' : '';
  const closed = 'Shared services stay closed there until you share them on that network.';
  return {
    key: `move ${board.address} ready`,
    back: { label: 'The Wi-Fi there', go: `${base}/move` },
    title: `${board.name} is ready to move.`,
    text: 'Unplug it here and plug it in there. It joins the Wi-Fi by itself and keeps its tunnel address. Who can manage it stays the same as well.',
    body: board.shares ? [{ kind: 'text', text: closed }] : [],
    actions: [{ label: 'Done', kind: 'main', go: base }],
    more: [{
      title: 'If it does not connect there',
      body: [
        { kind: 'text', text: 'The name or the password of the network may be wrong: the board cannot try them before it is there. Nothing else is lost.' },
        { kind: 'text', text: `Plug it in here again, and it joins this network as before. Or connect it to a computer with the cable and set it up with the new network.${cable}` },
      ],
    }],
    ...movingLine('on'),
  };
}

export const movePage = (board, base, step) => (step === 'ready' ? ready(board, base) : prepare(board, base));
