// Everything that the page says to sprout on this computer.

/** The secret of this start. It leaves the address bar and lives as long as the tab. */
let key = sessionStorage.getItem('key') ?? '';

/** sprout did not accept the key. */
export class Locked extends Error {}

export const hasKey = () => key !== '';

export function takeKey(text) {
  const found = /[0-9a-f]{64}/.exec(text);
  if (!found) return false;
  [key] = found;
  sessionStorage.setItem('key', key);
  return true;
}

export function forgetKey() {
  key = '';
  sessionStorage.removeItem('key');
}

/** `fields`: texts for a change, or nothing for a question. */
export async function call(name, fields) {
  const headers = { 'X-Sprout-Key': key };
  if (fields) headers['Content-Type'] = 'application/json';
  const options = { headers, method: fields ? 'POST' : 'GET', body: fields && JSON.stringify(fields) };
  const response = await fetch(`/api/${name}`, options);
  if (response.status === 403) throw new Locked();
  if (!response.headers.get('Content-Type').startsWith('application/json')) {
    throw new Error('sprout did not understand this page. Load it again.');
  }
  const answer = await response.json();
  if (!response.ok) throw new Error(answer.error);
  return answer;
}
