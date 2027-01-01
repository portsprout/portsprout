// The drawing of the guide: which part of the way is shown, and the state of each part.
// What a view has to show. The drawing goes on outside of it if there is room.
const VIEWS = {
  plug: [470, 52, 480, 296],
  wifi: [676, 52, 820, 296],
  tunnel: [676, 52, 1450, 296],
};
/** What a view shows although nothing is said about it. */
const PALE = { plug: [], wifi: ['wifi'], tunnel: ['wifi', 'net', 'vpn', 'you'] };
const scene = document.getElementById('scene');
const svg = document.getElementById('way');
let at = VIEWS.plug;
let shown = '';
let frame = 0;

/**
 * `way`: a view, words for the source of power, a state for each part and a text for
 * people who do not see it, such as `plug cable=on board=busy|The text`.
 * A part is on, off, busy, back, broken or idle.
 */
export function show(way = '') {
  if (way === shown) return;
  const first = shown === '';
  shown = way;
  scene.hidden = !way;
  if (!way) return;
  const [words, label] = way.split('|');
  const [view, ...rest] = words.split(' ');
  const states = new Map(rest.filter((w) => w.includes('=')).map((w) => w.split('=')));
  svg.setAttribute('aria-label', label);
  const charger = rest.includes('charger');
  svg.dataset.from = charger ? 'charger' : 'laptop';
  // The cable comes from outside if the computer is at its other end.
  document.getElementById('lead').setAttribute('d', `M${charger ? 440 : -900} 200H572`);
  for (const part of svg.querySelectorAll('[data-part]')) {
    const name = part.dataset.part;
    const always = name === 'cable' || name === 'board' || PALE[view].includes(name);
    part.dataset.state = states.get(name) ?? (always ? 'off' : 'hide');
  }
  move(VIEWS[view], first);
}

function move(to, now) {
  cancelAnimationFrame(frame);
  const from = at;
  const put = (box) => {
    at = box;
    svg.setAttribute('viewBox', box.join(' '));
  };
  if (now || matchMedia('(prefers-reduced-motion: reduce)').matches) return put(to);
  const start = performance.now();
  const step = (time) => {
    const done = Math.min(1, Math.max(0, time - start) / 900);
    const eased = 1 - (1 - done) ** 4;
    put(from.map((a, i) => a + (to[i] - a) * eased));
    if (done < 1) frame = requestAnimationFrame(step);
  };
  frame = requestAnimationFrame(step);
}
