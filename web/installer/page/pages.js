// The words: one page for each state of the installation, laid out by view.js.
const DEVICE = 'USB JTAG/serial debug unit';
const SOURCE = 'https://github.com/portsprout/portsprout/tree/main/tools/sprout#readme';
/** Below this signal strength large packets are lost, see docs/benchmarks/air-tailscale.md. */
const WEAK = -70;
const BOARD = 'cable=on board=on';
const ONLINE = `${BOARD} wifi=on net=on`;
const WAY = {
  plug: 'plug tall|A USB-C plug next to an ESP32-C3 board',
  ready: `plug tall ${BOARD}|The board is connected`,
  odd: 'plug tall cable=on board=broken|The board does not work with this page',
  cable: `cable ${BOARD}|The computer is connected to the board`,
  cut: 'cable cable=broken board=on|The cable is interrupted',
  blocked: 'cable cable=broken|The way from the computer to the board is blocked',
  router: `wifi ${BOARD}|From the board to a Wi-Fi router. Not connected yet.`,
  tunnel: `tunnel ${BOARD}|From the board to your own device. The way is not open yet.`,
};
const EXAMPLE = `[Interface]
Address = 198.51.100.2/32

[Peer]
PublicKey = <public key of the server>
PresharedKey = <from wg genpsk>
Endpoint = vpn.example.com:51820
AllowedIPs = 198.51.100.1/32
PersistentKeepalive = 25`;

const text = (t) => ({ kind: 'text', text: t });
const note = (t) => ({ kind: 'note', text: t });
const problem = (t) => ({ kind: 'problem', text: t });
const status = (t) => ({ kind: 'status', text: t });
const waiting = (t) => ({ kind: 'status', text: t, waiting: true });
const steps = (...list) => ({ kind: 'steps', list });
const fact = (name, value, sign, more) => ({ kind: 'fact', name, value, sign, note: more });
const details = (...body) => [{ title: 'Details', body }];
const main = (label, call) => ({ label, kind: 'main', call });
const other = (label, call) => ({ label, call });
const danger = (label, call) => ({ label, kind: 'danger', call });
const BACK = other('Back', 'back');
const AGAIN = main('Connect device', 'connect');

const HELP = steps(
  'Try another cable. Many USB cables only charge and carry no data.',
  'Plug it straight into the computer, not into a hub.',
  'Hold the button marked BOOT, press RST once, then let go of BOOT.',
);
const kilobytes = (n) => Math.ceil(Number(n) / 1024).toLocaleString('en');
const megabytes = (n) => Number(n) >> 20;

/** `here`: what this browser can do, `works`, `insecure` or `none`. */
export function unsupported(here) {
  const insecure = here === 'insecure';
  return {
    key: here,
    title: insecure ? 'Open this page over HTTPS.' : 'This browser cannot install Portsprout.',
    text: insecure
      ? 'The browser gives access to USB devices only to pages with a secure address.'
      : 'It has no access to USB devices. Open this page in Chrome, Edge or Firefox on a '
        + 'computer with Windows, macOS or Linux.',
    actions: [
      { label: 'Copy the address', kind: 'main', copy: location.href },
      { label: 'Use sprout instead', link: SOURCE },
    ],
    more: details(
      text('Needed: Web Serial. It is in Chrome and Edge from version 89 and in Firefox from '
        + 'version 151. Safari does not have it.'),
      text('sprout installs Portsprout from a terminal on macOS or Linux, and does not need a '
        + 'browser.'),
    ),
    way: WAY.blocked,
  };
}

/** Something that must not happen. The board is in an unknown state. */
export function broken(error, writing) {
  return {
    key: 'broken',
    title: 'This page has stopped working.',
    text: writing
      ? 'The installation is not complete, and the board may not start. Load the page again '
        + 'and install once more.'
      : 'Load it again and start over. If the board does nothing, press its button marked RST.',
    actions: [main('Load the page again', 'reload')],
    more: details({ kind: 'code', text: String(error) }),
    way: '',
  };
}

const NO_IMAGES = {
  none: ['There is no software to install here yet.',
    'Nobody has put a Portsprout image next to this page. You can build one yourself and '
    + 'install it with sprout.'],
  offline: ['The software could not be downloaded.',
    'Check that this computer is online. Nothing on the board was changed.'],
  damaged: ['The downloaded software is damaged.',
    'It cannot be installed, and nothing on the board was changed. If this happens again, do '
    + 'not install it from this address.'],
};

function noImages({ kind, message }) {
  const [title, words] = NO_IMAGES[kind];
  return {
    title,
    text: words,
    actions: kind === 'none'
      ? [{ label: 'Read about sprout', kind: 'main', link: SOURCE }]
      : [main('Download again', 'loadImages')],
    more: message ? details({ kind: 'code', text: message }) : [],
    way: WAY.plug,
  };
}

function imageError(error) {
  const [name, a, b] = error.split(' ');
  const words = {
    'too-large': `The image has ${kilobytes(a)} KB, but the board has only ${kilobytes(b)} KB `
      + 'for it.',
    'flash-too-small': `The board has ${megabytes(a)} MB of flash memory. This software needs `
      + `${megabytes(b)} MB.`,
    'other-layout': 'The image does not fit the layout of the board.',
  };
  return words[name] ?? `This image cannot be installed (${name}).`;
}

const PASSWORD = {
  short: 'A Wi-Fi password has at least 8 characters.',
  long: 'A Wi-Fi password has at most 63 characters.',
};
const NAME = {
  name: 'Enter the name of the network.',
  'long-name': 'The name of a network has at most 32 bytes.',
};

function password(f, error) {
  return {
    kind: 'field',
    name: 'passphrase',
    label: 'Password',
    type: 'password',
    placeholder: f.typed ? 'Entered already' : undefined,
    error,
  };
}

function facts(f) {
  const { program, service, build, name } = f.found;
  const holds = {
    nothing: f.found.blank === '1' ? 'Nothing' : 'No program',
    portsprout: `Portsprout with ${service}, build ${build}`,
    other: name ? `Another program, ${name}` : 'Another program',
  };
  return [
    fact('Chip', 'ESP32-C3'),
    fact('Flash memory', `${megabytes(f.flash)} MB`),
    fact('On the board', holds[program]),
  ];
}

const PAGES = {
  start: () => ({
    step: 1,
    title: 'Let’s set up your Portsprout.',
    text: 'Connect your board to this computer with a USB data cable.',
    body: [note(`Your browser will ask which device to use. Choose “${DEVICE}”.`)],
    actions: [AGAIN, { label: 'I need help connecting', kind: 'plain', call: 'help' }],
    way: WAY.plug,
  }),

  help: () => ({
    step: 1,
    title: 'If your board is not in the list',
    body: [HELP, note('On Linux, your account also needs access to serial ports, often through '
      + 'the group dialout or uucp.')],
    actions: [AGAIN, other('Back', 'cancel')],
    way: WAY.plug,
  }),

  nothing: () => ({
    step: 1,
    title: 'No device was chosen.',
    text: `Choose “${DEVICE}” in the list from your browser. This page only sees the device that `
      + 'you choose.',
    actions: [AGAIN, other('It is not in the list', 'help')],
    way: WAY.plug,
  }),

  checking: () => ({
    step: 1,
    title: 'Looking at your board.',
    text: 'This takes a few seconds. The program on the board pauses meanwhile.',
    way: 'plug tall cable=busy board=busy|The cable is in the board',
  }),

  found(f) {
    const { program, blank } = f.found;
    const save = f.saved ? [] : [other('Save a backup', 'save')];
    const base = { step: 1, more: details(...facts(f)), way: WAY.ready };
    if (blank === '1') {
      return {
        ...base,
        title: 'Portsprout Air detected',
        text: 'Your board is ready.',
        actions: [main('Continue', 'start')],
      };
    }
    if (program === 'portsprout') {
      return {
        ...base,
        title: 'This board already runs Portsprout.',
        text: 'You can install it again and keep its settings, or set it up anew.',
        actions: [main('Continue', 'start'), ...save],
      };
    }
    const lead = 'A backup lets you put it back later. It can contain passwords and private '
      + 'keys, so keep the file to yourself.';
    return {
      ...base,
      title: program === 'other'
        ? 'This board has another program.' : 'This board holds data, but no program.',
      text: `Installing Portsprout replaces it. ${f.saved ? 'You have a backup.' : lead}`,
      actions: f.saved
        ? [main('Continue', 'start')]
        : [main('Save a backup', 'save'), other('Continue without one', 'start')],
    };
  },

  saving: (f) => ({
    step: 1,
    title: 'Saving a backup.',
    text: 'Keep your device connected.',
    body: [
      { kind: 'meter', label: 'Saving a backup', done: f.saving, total: f.flash },
      status(`${kilobytes(f.saving)} of ${kilobytes(f.flash)} KB`),
    ],
    actions: [other('Stop', 'stop')],
    way: 'cable cable=back board=busy|The board sends its contents to the computer',
  }),

  saved: (f) => ({
    step: 1,
    title: 'The backup is ready.',
    text: 'Save the file where only you can read it. It can contain passwords and private keys. '
      + 'This page forgets it when you continue.',
    actions: [
      { label: 'Save the file', kind: 'main', download: f.backup, name: 'portsprout-backup.bin' },
      other('Continue', 'proceed'),
    ],
    more: [{
      title: 'How to put it back',
      body: [{
        kind: 'code',
        text: 'esptool --chip esp32c3 --port "$PORT" write-flash 0 portsprout-backup.bin',
      }],
    }],
    way: WAY.cable,
  }),

  service(f) {
    if (!f.releases) {
      return {
        key: 'loading', step: 2, title: 'Loading the software.', way: WAY.tunnel,
      };
    }
    const words = {
      login: ['Sign in and connect your devices with a few clicks.',
        'Recommended. You need a Tailscale account.'],
      peer: ['Connect to an existing WireGuard server.',
        'Experimental. You need a file from the server.'],
    };
    const chosen = f.release ?? f.releases.find((r) => r.name === f.found.service)
      ?? f.releases.find((r) => r.access === 'login') ?? f.releases[0];
    return {
      step: 2,
      title: 'How would you like to connect?',
      body: [
        ...f.releases.map((r) => {
          const [about, more] = words[r.access];
          return { kind: 'choice', name: r.name, text: about, note: more, on: r === chosen };
        }),
        ...(f.notice ? [problem(imageError(f.notice))] : []),
      ],
      actions: [main('Continue', 'service'), BACK],
      way: WAY.tunnel,
    };
  },

  replace(f) {
    const old = f.about.replaced;
    return {
      step: 2,
      title: `Change to ${f.release.name}?`,
      text: `This removes the board’s ${old} identity and its Wi-Fi network. You set it up again `
        + `afterwards. ${f.saved ? 'You have a backup.' : 'Only a backup can bring them back.'}`,
      actions: [
        danger(`Change to ${f.release.name}`, 'agree'),
        other(`Keep ${old}`, 'back'),
        ...(f.saved ? [] : [other('Save a backup', 'save')]),
      ],
      way: `tunnel ${ONLINE} vpn=broken|The tunnel will be closed`,
    };
  },

  network(f) {
    const same = f.peer ? 'It keeps its key and its tunnel.' : 'It stays the same device.';
    const words = {
      keep: ['Keep', `Stays on ${f.about.network}.`, same],
      new: ['Change', 'Replaces the stored network.', same],
      over: ['Start over', 'Erases all settings on the board.', f.peer
        ? 'The server needs its new public key.' : 'It joins as a new device.'],
    };
    return {
      step: f.peer ? 2 : 3,
      title: 'Which network should the board use?',
      body: f.networkChoices.map((c) => {
        const [name, about, more] = words[c];
        return { kind: 'choice', name, text: about, note: more, on: c === f.network };
      }),
      actions: [main('Continue', 'keep'), BACK],
      way: WAY.router,
    };
  },

  tunnel(f) {
    const { error, line } = f.wrong ?? {};
    const reasons = {
      'no-tunnel': 'The board has no tunnel yet.',
      'no-network': 'The board has no stored network after all.',
      long: 'This file is too long for a tunnel.',
      file: line ? `Line ${line}: ${error}` : error,
    };
    return {
      step: f.installed ? 5 : 2,
      title: f.notice === 'file' && line
        ? 'Change one line in the file.' : 'Add your WireGuard file.',
      text: 'Choose the file from your server. Your board makes its own private key, so the file '
        + 'must not contain one.',
      body: [
        ...(f.notice ? [problem(reasons[f.notice])] : []),
        ...(f.installed ? [text('The board starts over for this and gets a new public key.')] : []),
      ],
      actions: [
        { label: f.notice === 'file' ? 'Choose the file again' : 'Choose file', kind: 'main',
          call: 'file', file: true },
        ...(f.installed ? [] : [BACK]),
      ],
      more: [{
        title: 'What the file must contain',
        body: [{ kind: 'code', text: EXAMPLE },
          text('One server, IPv4 only, and always a preshared key. Leave out PrivateKey, DNS and '
            + 'ListenPort. The page names a line that has to change.'),
          text('The file stays on this computer. The page keeps what the board needs until the '
            + 'board has it.')],
      }],
      way: WAY.tunnel,
    };
  },

  'tunnel-good': (f) => ({
    step: f.installed ? 5 : 2,
    title: 'Your file works.',
    body: [
      { ...fact('Server', f.tunnel.server), code: true },
      { ...fact('Board address', f.tunnel.address), code: true },
      { ...fact('Can reach', f.tunnel.reaches), code: true },
    ],
    actions: [main('Continue', 'tunnelGood'), other('Choose another file', 'otherFile')],
    way: WAY.tunnel,
  }),

  wifi(f) {
    const reasons = { 'no-network': 'The board has no stored network after all.' };
    return {
      step: f.installed ? 5 : 3,
      title: 'Connect to your Wi-Fi.',
      text: 'Enter the network your Portsprout will use.',
      body: [
        ...(reasons[f.notice] ? [problem(reasons[f.notice])] : []),
        { kind: 'field', name: 'name', label: 'Network name', value: f.ssid, error: NAME[f.notice] },
        password(f, PASSWORD[f.notice]),
      ],
      actions: [main('Continue', 'wifi'), ...(f.installed ? [] : [BACK])],
      more: [{
        title: 'Which networks work, and where the password goes',
        body: [text('The board uses 2.4 GHz Wi-Fi with WPA2 or newer. Networks that open a '
          + 'sign-in page do not work. The password goes over the cable to the board, which '
          + 'stores it unencrypted. It is not sent anywhere else and this page does not keep it.')],
      }],
      way: WAY.router,
    };
  },

  leftovers(f) {
    const readable = f.about.settings === 'other';
    return {
      step: 4,
      title: readable
        ? 'Another program left settings on the board.'
        : 'The settings on the board are not readable.',
      text: readable
        ? 'Portsprout can start with a clean settings area, or keep them next to its own.'
        : 'Portsprout may not start with them. Erase them, unless you need them.',
      body: [
        { kind: 'choice', name: 'Keep them', text: 'Nothing is erased.', on: f.leftovers === 'keep' },
        { kind: 'choice', name: 'Erase them', text: 'Clears the settings area.',
          on: f.leftovers === 'erase' },
      ],
      actions: [main('Continue', 'leftover'), BACK],
      way: WAY.cable,
    };
  },

  review(f) {
    const { release, plan } = f;
    const settings = (f.erases && 'All settings on the board are erased.')
      || (f.keeps && 'They stay as they are.')
      || 'The board stores its network when it starts.';
    return {
      step: 4,
      title: 'Ready to install.',
      body: [
        fact('Device', 'Portsprout Air'),
        fact('Connects with', release.name),
        fact('Wi-Fi', f.networkName),
      ],
      actions: [main('Install Portsprout', 'install'), BACK],
      more: details(
        fact('Software', `Build ${release.build}, ${kilobytes(release.size)} KB`),
        fact('Checksum', 'Correct', 'ok', 'The file is the one that this page lists (SHA-256).'),
        fact('Signature', 'Not signed', 'no', 'Nobody has vouched for who made the file.'),
        fact('Written to', `Slot ${plan.slot}. ${plan.previous === '1'
          ? 'The previous version stays in the other slot.'
          : 'This replaces what is on the board.'}`),
        fact('Settings', settings),
        fact('Updates', 'Over USB only. This page does not register a computer that may manage '
          + 'the board over the network. sprout can.'),
        note('The image contains proprietary radio libraries of Espressif.'),
      ),
      way: WAY.cable,
    };
  },

  install(f) {
    if (f.asking) {
      return {
        key: 'stop',
        step: 4,
        title: 'Stop the installation?',
        text: f.after.previous
          ? 'The previous version stays on the board.'
          : 'The board may not start until you install Portsprout again. Nothing else is affected.',
        actions: [main('Keep installing', 'go'), other('Stop', 'stop')],
        way: WAY.cable,
      };
    }
    const { size } = f.plan;
    return {
      step: 4,
      title: 'Installing Portsprout.',
      text: 'Keep your device connected.',
      body: [
        { kind: 'meter', label: 'Installing Portsprout', done: f.written, total: Number(size) },
        status(f.canStop
          ? `${kilobytes(f.written)} of ${kilobytes(size)} KB written and compared`
          : 'Almost done. This takes some seconds and cannot be stopped.'),
      ],
      actions: f.canStop ? [other('Stop', 'ask')] : [],
      way: 'cable cable=busy board=busy|The computer writes to the board',
    };
  },

  starting(f) {
    const { name, value } = f.report ?? { name: 'ready' };
    const network = f.networkName;
    const step = 5;
    const joining = `wifi ${BOARD} wifi=busy|The board is joining the Wi-Fi network`;
    const tunnel = (state) => `tunnel ${ONLINE} vpn=${state}|The board is on Wi-Fi`;
    const minute = 'This can take a minute.';
    const slow = f.slow ? [status('This takes longer than usual. Check with another device that '
      + 'this Wi-Fi network has internet access.')] : [];
    if (name === 'ready') {
      return {
        step,
        title: 'Starting your Portsprout.',
        text: 'This takes some seconds.',
        body: f.silent && !f.gone
          ? [status('Nothing heard yet. Press the button marked RST on the board.')] : [],
        way: 'plug tall cable=on board=busy|The board starts',
      };
    }
    if (name === 'wifi-down') return refused(f, Number(value));
    if (name === 'waiting') {
      return { step, title: `Joining ${network}.`, text: minute, way: joining };
    }
    if (name === 'reconnecting') {
      return {
        step, title: 'The board lost its connection.', text: 'It tries again.', way: tunnel('busy'),
      };
    }
    if (name === 'error') {
      return {
        step,
        title: f.peer ? 'The board cannot write to its flash.'
          : `${f.release.name} stopped with an error.`,
        text: f.peer ? 'It connects only when this works. If it does not, use another board.'
          : 'Press the button marked RST on the board.',
        way: tunnel('broken'),
      };
    }
    if (name === 'refused') {
      return {
        step,
        title: `${f.release.name} refused the board.`,
        text: 'Check in the admin console that it is approved and not expired.',
        way: tunnel('broken'),
      };
    }
    return {
      step,
      title: f.peer ? 'Connecting to the server.' : `Connecting to ${f.release.name}.`,
      text: minute,
      body: slow,
      way: tunnel('busy'),
    };
  },

  login: (f) => ({
    step: 5,
    title: 'Sign in to Tailscale.',
    text: 'Add your Portsprout to your Tailscale network.',
    body: [waiting('Waiting for you to sign in. This page continues by itself.')],
    actions: [
      { label: 'Open Tailscale', kind: 'main', link: f.link },
      { label: 'Copy the link', copy: f.link },
    ],
    more: details(
      text('Whoever opens the link decides which network the board joins. Do not share it. If your '
        + 'network has device approval, an administrator must approve the board in the Tailscale '
        + 'console.'),
      { kind: 'code', text: f.link },
    ),
    way: `tunnel ${ONLINE} vpn=busy|The board is on Wi-Fi. The tunnel to your device is not open `
      + 'yet.',
  }),

  key(f) {
    const lines = ['[Peer]', `PublicKey = ${f.key}`];
    if (f.tunnel) {
      lines.push('PresharedKey = <the same as in your file>', `AllowedIPs = ${f.tunnel.address}/32`);
    }
    const code = lines.join('\n');
    return {
      step: 5,
      title: f.tunnel ? 'Connect your WireGuard server.' : 'The server does not answer yet.',
      text: f.tunnel
        ? 'Add this to the server’s configuration. The board connects by itself when the server '
          + 'knows it.'
        : 'Check that the server is reachable and knows this key.',
      body: [{ kind: 'code', text: code }, waiting('Waiting for the server to answer.')],
      actions: [{ label: 'Copy', kind: 'main', copy: code }],
      way: `tunnel ${ONLINE} vpn=busy|The board is on Wi-Fi. The server does not answer yet.`,
    };
  },

  online(f) {
    const weak = f.signal !== '' && Number(f.signal) < WEAK;
    const place = 'any USB power supply within range of this Wi-Fi network.';
    const see = f.peer
      ? 'check that it answers through the tunnel.' : 'check that it appears in Tailscale.';
    return {
      // A start from stored settings has been seen only if the board kept them.
      title: f.keeps ? 'You’re connected.' : 'Your Portsprout is online.',
      text: f.keeps
        ? `Your Portsprout is ready. You can now connect it to ${place}`
        : `It should also start by itself, but this has not been tried yet. Connect it to ${place} `
          + `Then ${see}`,
      body: [
        fact('Portsprout', 'Installed', 'ok'),
        fact('Wi-Fi', `Connected to ${f.networkName}`, weak ? 'warn' : 'ok', weak
          ? `The signal is weak, −${Math.abs(f.signal)} dBm. Updates and large files may fail. `
            + `−${-WEAK} dBm or better is recommended.` : undefined),
        fact(f.release.name, f.peer ? 'The server answers' : 'Signed in', 'ok'),
        fact('From your devices', 'Not tried yet', 'no', f.peer
          ? `Its address in the tunnel is ${f.address}.`
          : `Open Tailscale on another device. The board has the address ${f.address}.`),
        ...(f.tunnel ? [note('You can delete the file with the preshared key.')] : []),
      ],
      actions: [main('Finish', 'finish'), other('Set up another', 'cancel')],
      way: `all low ${ONLINE} vpn=on|The way from the board into the VPN is open`,
    };
  },

  finished: () => ({
    title: 'You can unplug the board.',
    text: 'This page no longer uses it, and has forgotten what you entered.',
    actions: [other('Set up another', 'cancel')],
    way: 'plug|A USB-C plug next to an ESP32-C3 board',
  }),

  trouble: (f) => TROUBLE[f.fault.kind](f),
};

function refused(f, reason) {
  const missing = reason === 201 || (reason >= 210 && reason <= 212);
  const wrong = [2, 14, 15, 202, 204].includes(reason);
  const name = f.networkName;
  const base = {
    key: 'refused',
    step: 5,
    more: details(text(`Reason ${reason} from the board.`)),
    way: `wifi ${BOARD} wifi=broken|The way stops between the board and the Wi-Fi`,
  };
  if (missing) {
    return {
      ...base,
      title: `The board cannot find ${name}.`,
      text: 'Check the name. If it is right, move the board closer to the router or turn on 2.4 GHz '
        + 'with WPA2 there. The board keeps trying.',
      actions: [main('Change the network', 'enterAgain')],
    };
  }
  const title = `The board could not join ${name}.`;
  const lead = wrong ? 'The password is probably wrong.' : 'It keeps trying.';
  if (f.peer) {
    return {
      ...base,
      title,
      text: `${lead} Portsprout is installed, but the board needs the file and the network again.`,
      actions: [main('Enter them again', 'enterAgain')],
    };
  }
  return {
    ...base,
    title,
    text: `${lead} Portsprout is installed, so you only need to enter it again.`,
    body: [password(f, PASSWORD[f.notice])],
    actions: [main('Try again', 'retry'), other('Use another network', 'enterAgain')],
  };
}

const UNTOUCHED = 'Nothing on the board was changed.';

function consequence(f) {
  const { previous, settings } = f.after;
  const start = previous
    ? 'The previous version still starts.' : 'The board may not start until this is done.';
  if (f.about.settings === 'empty') return start;
  return `${start} Its settings are ${settings ? 'intact' : 'erased'}.`;
}

function trouble(f, page) {
  const writing = f.again === 'install';
  return {
    step: writing ? 4 : 1,
    text: writing ? consequence(f) : UNTOUCHED,
    actions: [main(writing ? 'Continue installing' : 'Try again', f.again)],
    more: details(
      ...(writing ? [text(`Written and compared: ${kilobytes(f.written)} of `
        + `${kilobytes(f.plan.size)} KB. Your answers are still on this page. The installation `
        + 'writes everything again.')] : []),
      ...(f.fault.message ? [{ kind: 'code', text: f.fault.message }] : []),
    ),
    way: writing ? WAY.cut : WAY.odd,
    ...page,
  };
}

const TROUBLE = {
  busy: (f) => trouble(f, {
    title: 'Another program is using the board.',
    body: [text('Close it and try again. It is often a serial monitor, sprout, or this page in '
      + 'another tab. On Linux, your account also needs access to serial ports, often through the '
      + 'group dialout or uucp.')],
    way: WAY.blocked,
  }),
  'no-answer': (f) => trouble(f, { title: 'The board does not answer.', body: [HELP] }),
  lost: (f) => trouble(f, {
    title: f.again === 'install' ? 'The installation stopped.' : 'The board stopped answering.',
    body: [text('Push the cable in at both ends. If the board does not answer again, hold the '
      + 'button marked BOOT, press RST once, then let go of BOOT.')],
    way: WAY.cut,
  }),
  stopped: (f) => trouble(f, { title: 'You stopped the installation.', way: WAY.cable }),
  mismatch: (f) => trouble(f, {
    title: 'The board does not hold what was written.',
    body: [text('Try once more. If this repeats, use another board.')],
    way: WAY.odd,
  }),
  'other-board': (f) => trouble(f, {
    title: 'This is a different board.',
    body: [text('Connect the first board again. This one was not changed.')],
    way: WAY.odd,
  }),
  'other-chip': (f) => trouble(f, {
    title: 'This board is not supported.',
    text: `Portsprout Air needs a board with an ESP32-C3. ${UNTOUCHED}`,
    actions: [main('Connect another board', 'connect')],
    more: f.fault.message ? details(text(`Found: ${f.fault.message}.`)) : [],
  }),
  locked: (f) => trouble(f, {
    title: 'This board is locked.',
    text: `It accepts only signed or encrypted programs. ${UNTOUCHED}`,
    actions: [main('Connect another board', 'connect')],
    more: details(text('Secure boot, flash encryption or the secure download mode is on.')),
  }),
  small: (f) => trouble(f, {
    title: 'This board has too little memory.',
    text: `Portsprout Air needs 4 MB and this board has ${f.fault.message}. ${UNTOUCHED}`,
    actions: [main('Connect another board', 'connect')],
    more: [],
  }),
  stranger: (f) => trouble(f, {
    step: 5,
    title: 'The board runs a version that this page does not know.',
    text: 'The page and the image next to it do not belong together.',
    actions: [main('Start over', 'connect')],
    way: WAY.cable,
  }),
  failed: (f) => trouble(f, {
    step: 5,
    title: f.peer
      ? 'The board could not store or use its settings.' : 'The board could not start its network.',
    text: 'Portsprout is installed.',
    actions: [main(f.peer ? 'Enter the file and the network again' : 'Enter the network again',
      'enterAgain')],
    way: `wifi ${BOARD} wifi=broken|The way stops at the board`,
  }),
};

const EARLY = ['start', 'help', 'nothing', 'found', 'service', 'finished'];
const LEAVE = ['found', 'saved', 'service', 'replace', 'network', 'tunnel', 'tunnel-good', 'wifi',
  'leftovers', 'review', 'starting', 'login', 'key', 'trouble'];

/** The page for the state of the installation. */
export function pageFor(f) {
  const early = f.problem && EARLY.includes(f.screen);
  const page = early ? noImages(f.problem) : PAGES[f.screen](f);
  const body = [...(page.body ?? [])];
  let { way } = page;
  if (f.gone && ['starting', 'login', 'key', 'online'].includes(f.screen)) {
    body.push(status(f.screen === 'online' ? 'The cable was removed.'
      : 'The cable was removed. The page continues when the board is back.'));
    way = way.replace(/cable=\w+ board=\w+/, 'cable=off board=off');
  }
  const corner = LEAVE.includes(f.screen) && !early
    ? [{ label: f.installed ? 'Close' : 'Cancel', call: f.installed ? 'finish' : 'cancel' }] : [];
  const kind = f.screen === 'trouble' ? ` ${f.fault.kind}` : '';
  const key = early ? f.problem.kind : f.screen + kind;
  return { key, corner, ...page, body, way };
}
