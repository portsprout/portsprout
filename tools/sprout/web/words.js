// Numbers, times and lists in words
const COUNT = ['No', 'One', 'Two', 'Three', 'Four', 'Five', 'Six', 'Seven', 'Eight', 'Nine'];
const UNITS = { min: 'minute', h: 'hour', d: 'day' };

export const count = (n) => COUNT[n] ?? String(n);

export const join = (list) => (list.length < 2 ? list.join('')
  : `${list.slice(0, -1).join(', ')} and ${list.at(-1)}`);

/** The first part of a time such as `12 d 4 h` */
export function about(span) {
  const [n, unit] = span.split(' ');
  return UNITS[unit] ? `${n} ${UNITS[unit]}${n === '1' ? '' : 's'}` : 'a moment';
}

/** For the middle of a sentence */
export const lower = (name) => name.charAt(0).toLowerCase() + name.slice(1);
