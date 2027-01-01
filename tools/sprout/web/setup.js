// The guide through an installation. sprout describes each page, this adds what the
// buttons do in the browser.
export const START = { call: 'setup', then: '/setup' };
const LEAVE = { label: 'Close', call: 'leave', then: '/' };
/** What was typed, the focus and the place on the page stay when only the reason or the
 * progress changes. */
const SAME = {
  search: 'search', reading: 'search', writing: 'install', starting: 'install', refused: 'refused', online: 'online',
};

function action({ label, kind, answer, file, link, copy, board }, page) {
  const base = { label, kind: kind ?? undefined };
  if (link) return { ...base, link };
  if (copy) return { ...base, copy };
  if (board) return { ...base, call: 'leave', then: `/board/${encodeURIComponent(board)}` };
  if (answer === 'leave') return { ...LEAVE, ...base };
  return { ...base, file: file && 'text', call: 'answer', with: { page, answer } };
}

/** The page of the guide, or the one that starts it. */
export function setupPage({ setup }) {
  if (!setup) {
    return {
      key: 'setup',
      layout: 'task',
      step: 1,
      close: { go: '/' },
      title: 'Set up a board.',
      text: 'Connect it to this computer with a USB cable that carries data.',
      actions: [{ label: 'Connect the board', kind: 'main', ...START }],
      way: 'plug|A USB-C plug next to an ESP32-C3 board',
    };
  }
  const { page, busy } = setup;
  return {
    ...page,
    key: `setup ${SAME[page.id] ?? `${page.id} ${page.title}`}`,
    layout: 'task',
    bare: busy,
    close: LEAVE,
    others: page.id === 'firmware' && 'More choices',
    actions: page.actions.map((a) => action(a, page.id)),
  };
}
