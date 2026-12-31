// The drawing: which part of the way is shown, and the state of each part.
const VIEWS = {
  plug: [-136, 65, 1090, 270],
  cable: [-136, 65, 1090, 270],
  wifi: [640, 65, 800, 270],
  tunnel: [645, 65, 1300, 270],
  all: [300, 65, 1640, 270],
};
/** What a view shows although nothing is said about it. */
const PALE = {
  plug: [],
  cable: [],
  wifi: ['wifi'],
  tunnel: ['wifi', 'net', 'vpn', 'you'],
  all: ['wifi', 'net', 'vpn', 'you'],
};
const scene = document.getElementById('scene');
const svg = document.getElementById('way');
let at = VIEWS.plug;
let shown = '';
let frame = 0;

/**
 * `way`: a view, words for the size and the source of power, a state for each part and
 * a text for people who do not see it, such as `plug tall cable=on board=busy|The text`.
 * A part is on, off, busy, back, broken or idle.
 */
export function show(way) {
  if (way === shown) return;
  const first = shown === '';
  shown = way;
  scene.hidden = !way;
  if (!way) return;
  const [words, label] = way.split('|');
  const [view, ...rest] = words.split(' ');
  const states = new Map(rest.filter((w) => w.includes('=')).map((w) => w.split('=')));
  scene.className = [view, ...rest.filter((w) => !w.includes('='))].join(' ');
  svg.setAttribute('aria-label', label);
  svg.dataset.from = rest.includes('charger') ? 'charger' : 'laptop';
  const start = rest.includes('charger') ? 440 : 20;
  document.getElementById('lead').setAttribute('d', `M${start} 200H572`);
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
