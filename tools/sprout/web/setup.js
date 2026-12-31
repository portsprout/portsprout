// The guide through an installation. sprout describes each page, this adds what the
// buttons do in the browser.
export const INTRO = {
  key: 'intro',
  step: 1,
  title: 'Let’s set up your Portsprout.',
  text: 'Connect the board to this computer with a USB data cable. The program on a board pauses while it is looked at.',
  actions: [{ label: 'Connect device', kind: 'main', call: 'setup', then: '/setup' }],
  way: 'plug tall|A USB-C plug next to an ESP32-C3 board',
};

const LEAVE = { call: 'leave', then: '/' };

function action({ label, kind, answer, file, link, copy, board }, page) {
  const base = { label, kind: kind ?? undefined };
  if (link) return { ...base, link };
  if (copy) return { ...base, copy };
  if (board) return { ...base, call: 'leave', then: `/board/${encodeURIComponent(board)}` };
  if (answer === 'leave') return { ...base, ...LEAVE };
  return { ...base, file: file && 'text', call: 'answer', with: { page, answer } };
}

/** The page of the guide, or the one that starts it. */
export function setupPage({ setup }) {
  if (!setup) return { ...INTRO, corner: [{ label: 'Your boards', go: '/' }] };
  const { page, busy } = setup;
  const corner = [];
  if (!busy && page.id !== 'online') {
    corner.push({ label: page.step < 5 ? 'Cancel' : 'Close', ...LEAVE });
  }
  return {
    ...page,
    // What was typed and the focus stay when only the reason or the result changes.
    key: ['refused', 'online'].includes(page.id) ? page.id : `${page.id} ${page.title}`,
    actions: page.actions.map((a) => action(a, page.id)),
    corner,
  };
}
