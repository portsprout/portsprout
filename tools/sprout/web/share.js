// The services of one device on the LAN that others in the VPN reach through a board.
// sprout and the board decide what is allowed. This only shows it.
const CONSOLE = 'https://login.tailscale.com/admin/machines';
const PRESETS = {
  'home-assistant': ['Home Assistant', '8123', 'The page and the app of Home Assistant.', 'Others reach its sign-in page. Its own accounts decide what they can do.'],
  web: ['Web interface', '443', 'A page of a device, such as its settings.', 'Others reach the page. If it has no password of its own, they can use all of it.', 'Often 443, or 80 if the address starts with http.'],
  storage: ['Network storage', '445', 'Shared folders of a NAS or a computer (SMB).', 'Others reach the shared folders. The accounts on the device decide who reads and changes files.'],
  printer: ['Printer', '631', 'A network printer (IPP).', 'Others can print, and often see the state of the printer, without a password.'],
  camera: ['Camera', '554', 'The picture of a network camera (RTSP).', 'Others reach the picture. Some cameras show it without a password, so set one first.'],
  custom: ['Custom service', '', 'Any other TCP or UDP port.', 'Others reach this one port. What they can do there depends on the device.', 'Such as 22. For UDP write udp:53.'],
};

const ask = (board) => ({ call: 'access', with: { address: board.address }, every: 15 });
const nameOf = (service) => service.name || service.place;

/** What the page of a board says about its services, and what it offers. */
export function shared(board, base, extra) {
  if (!board.shares || board.uptime === null || board.updating) return { facts: [], actions: [] };
  const name = 'Shared services';
  const add = { label: 'Add a service', kind: 'main', go: `${base}/services/add` };
  const manage = { label: 'Shared services', kind: 'plain', go: `${base}/services` };
  // Both stay from the start, so that nothing moves under the pointer when the answer comes.
  if (!extra) return { ask: ask(board), facts: [{ kind: 'fact', name, sign: 'wait', value: 'Asking the board' }], actions: [add, manage] };
  if (extra.error) return { ask: ask(board), facts: [{ kind: 'fact', name, sign: 'warn', value: 'Not known', note: extra.error }], actions: [] };
  const { route } = extra;
  const on = route?.services.filter((s) => s.on).map(nameOf).join(', ');
  return {
    ask: ask(board),
    facts: [{ kind: 'fact', name, sign: extra.sign, value: extra.word, note: extra.on && `${on} on ${route.host}` }],
    actions: [...(extra.room ? [add] : []), manage],
  };
}

function list(board, base, extra) {
  const page = {
    key: `services ${board.address}`,
    title: `Shared through ${board.name}.`,
    ask: ask(board),
    wide: true,
  };
  if (!extra) return { ...page, body: [{ kind: 'status', text: 'Asking the board.', waiting: true }] };
  if (extra.error) return { ...page, body: [{ kind: 'problem', text: extra.error }] };
  const { route } = extra;
  const change = (what, more) => ({ call: 'share', with: { address: board.address, do: what, ...more }, asks: `${base}/services/confirm`, again: true, wait: 'Asking the board.' });
  // None is on while all are turned off together.
  const on = (service) => extra.on && service.on;
  const row = (service) => ({
    name: nameOf(service),
    note: service.name && service.place,
    copy: service.at,
    ...(on(service) ? { sign: extra.sign, value: 'Turned on' } : { sign: 'no', value: 'Turned off' }),
    actions: [
      { label: on(service) ? 'Turn off' : 'Turn on', name: `Turn ${on(service) ? 'off' : 'on'} ${nameOf(service)}`, does: `switch ${service.id}`, ...change(on(service) ? 'disable' : 'enable', { service: service.id }) },
      { label: 'Remove', name: `Remove ${nameOf(service)}`, ...change('remove', { service: service.id }) },
    ],
  });
  const add = { label: 'Add a service', go: `${base}/services/add` };
  const actions = [];
  if (extra.elsewhere) actions.push({ label: 'Share on this network', ...change('on') });
  else if (extra.approval) actions.push({ label: 'Open the admin console', link: CONSOLE });
  else if (route && !extra.on) actions.push({ label: 'Turn on', ...change('on') });
  if (extra.room) actions.push(add);
  if (actions.length) actions[0] = { ...actions[0], kind: 'main' };
  if (route && extra.on) actions.push({ label: 'Turn all off', kind: 'plain', ...change('off') });
  if (!extra.empty) actions.push({ label: 'Remove all', kind: 'plain', ...change('clear') });
  return {
    ...page,
    text: extra.summary,
    body: route ? [
      { kind: 'fact', name: 'Device', value: route.host },
      { kind: 'fact', name: 'Wi-Fi network', value: route.network, note: 'On any other network the services stay closed.' },
      { kind: 'rows', list: route.services.map(row) },
      ...(extra.evidence ? [{ kind: 'note', text: extra.evidence }] : []),
    ] : [],
    actions,
    more: route && extra.on ? [{
      title: 'Does it work?',
      body: [
        { kind: 'text', text: `Others turn on their VPN and use the address of the device, ${route.host}, as if they were there. On Linux, Tailscale has to accept routes first.` },
        { kind: 'link', text: 'Check from this computer', go: `${base}/services/check` },
      ],
    }] : [],
  };
}

function add(board, base) {
  const row = ([id, [name, , about]]) => ({ name, note: about, go: `${base}/services/add/${id}` });
  return {
    key: `services ${board.address} add`,
    title: 'What do you want to reach?',
    text: `One device on the network of ${board.name}, and only the services that you add.`,
    body: [{ kind: 'rows', list: Object.entries(PRESETS).map(row) }],
  };
}

function preset(board, base, id, extra) {
  const [name, port, , about, hint] = PRESETS[id];
  const custom = id === 'custom';
  return {
    key: `services ${board.address} add ${id}`,
    title: `${name}.`,
    text: about,
    // The device that is shared already is the likely one.
    ask: { ...ask(board), every: undefined },
    body: !extra ? [{ kind: 'status', text: 'Asking the board.', waiting: true }] : [
      ...(extra.error ? [{ kind: 'problem', text: extra.error }] : []),
      { kind: 'field', name: 'host', label: 'Address of the device', value: extra.route?.host, mono: true, longest: 15, hint: 'Its IPv4 address on the Wi-Fi network of the board. The router lists it. Let the router always give it the same one.' },
      { kind: 'field', name: 'port', label: 'Port', value: port, mono: true, longest: 9, hint },
      { kind: 'field', name: 'name', label: 'Name', value: custom ? '' : name, longest: 16, hint: custom ? 'You can leave it empty.' : undefined },
    ],
    actions: extra ? [
      { label: 'Continue', kind: 'main', call: 'share', with: { address: board.address, do: 'allow' }, asks: `${base}/services/confirm`, wait: 'Asking the board.' },
      { label: 'Cancel', go: `${base}/services` },
    ] : [],
  };
}

function confirm(board, base, extra) {
  const page = {
    key: `services ${board.address} confirm`,
    title: 'Share this?',
    ask: { call: 'plan', with: { address: board.address } },
  };
  const back = { label: 'Cancel', go: `${base}/services` };
  if (!extra) return page;
  if (extra.error) return { ...page, title: 'Nothing to confirm.', text: extra.error, actions: [{ ...back, label: 'Shared services' }] };
  const { route, id } = extra;
  const agree = { call: 'agree', with: { address: board.address, id }, then: `${base}/services`, wait: 'The board stores it. If it has to restart, this takes about half a minute.' };
  if (!route) {
    return {
      ...page,
      title: 'Remove all services?',
      text: `${board.name} forgets the device, its services and the network. Nothing can be reached any more.`,
      actions: [{ label: 'Remove all', kind: 'danger', ...agree }, back],
    };
  }
  return {
    ...page,
    text: `Through ${board.name} others in your VPN can then reach:`,
    body: [
      { kind: 'fact', name: 'Device', value: route.host },
      ...route.services.filter((s) => s.on).map((s) => ({ kind: 'fact', name: nameOf(s), value: s.place })),
      ...extra.warnings.map((text) => ({ kind: 'warning', text })),
      { kind: 'text', text: extra.conditions },
    ],
    actions: [{ label: 'Share', kind: 'main', ...agree }, back],
  };
}

function check(board, base, extra) {
  const page = {
    key: `services ${board.address} check`,
    title: 'What this computer reaches.',
    text: 'It connects to each shared TCP port and to one that is not shared. The board counts what passes.',
    ask: { call: 'verify', with: { address: board.address } },
  };
  if (!extra) return { ...page, body: [{ kind: 'status', text: 'Trying. This can take a minute.', waiting: true }] };
  if (extra.error) return { ...page, body: [{ kind: 'problem', text: extra.error }] };
  const signs = { true: ['ok', 'As expected'], false: ['bad', 'Not as expected'], null: ['no', 'Not shown'] };
  return {
    ...page,
    body: [
      ...extra.found.map(({ good, text }) => ({ kind: 'fact', name: signs[good][1], sign: signs[good][0], value: text })),
      { kind: 'note', text: 'Other devices on that network cannot be tried from here. The board offers one address only.' },
    ],
    actions: [{ label: 'Shared services', go: `${base}/services` }],
  };
}

/** `rest`: the parts of the path after `services`. `extra`: the answer to `ask`. */
export function servicesPage(board, base, [page, id], extra) {
  const up = { label: page ? 'Shared services' : board.name, go: page ? `${base}/services` : base };
  if (page === 'add' && Object.hasOwn(PRESETS, id ?? '')) {
    return { ...preset(board, base, id, extra), back: { label: 'Add a service', go: `${base}/services/add` } };
  }
  const pages = { add: () => add(board, base), confirm: () => confirm(board, base, extra), check: () => check(board, base, extra) };
  return { ...(pages[page] ?? (() => list(board, base, extra)))(), back: up };
}
