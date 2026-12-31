// The firmware next to the page. Every file is loaded and checked before a board is touched,
// so that the installation also works offline.
const MANIFEST = 'manifest.json';

/** `kind`: none, offline or damaged. */
export class ImageProblem extends Error {
  constructor(kind, detail) {
    super(detail);
    this.kind = kind;
  }
}

async function get(path) {
  let response;
  try {
    response = await fetch(path, { cache: 'no-cache' });
  } catch {
    throw new ImageProblem('offline', `${path}: no answer`);
  }
  if (response.status === 404 && path === MANIFEST) throw new ImageProblem('none', '');
  if (!response.ok) throw new ImageProblem('offline', `${path}: status ${response.status}`);
  try {
    return new Uint8Array(await response.arrayBuffer());
  } catch {
    throw new ImageProblem('offline', `${path}: interrupted`);
  }
}

async function file({ path, size, sha256 }) {
  // The files stand next to the page. A manifest cannot name another place.
  if (!/^images\/[\w.-]+$/.test(path)) throw new ImageProblem('damaged', 'manifest: path');
  const bytes = await get(path);
  const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
  const found = Array.from(hash, (b) => b.toString(16).padStart(2, '0')).join('');
  if (bytes.length !== size || found !== sha256) {
    throw new ImageProblem('damaged', `${path}: the SHA-256 differs from the manifest`);
  }
  return bytes;
}

/** Returns what the rules say about each image, with its checksum. */
export async function load(rules) {
  const text = new TextDecoder().decode(await get(MANIFEST));
  let images;
  try {
    ({ images } = JSON.parse(text));
  } catch {
    throw new ImageProblem('damaged', 'manifest: no JSON');
  }
  if (!Array.isArray(images)) throw new ImageProblem('damaged', 'manifest: no list');
  if (images.length === 0) throw new ImageProblem('none', '');
  return Promise.all(images.map(async ({ bootloader, table, image }) => {
    const parts = await Promise.all([bootloader, table, image].map((f) => file(f ?? {})));
    const release = rules.release(...parts);
    if (release.error) throw new ImageProblem('damaged', `${image.path}: ${release.error}`);
    return { ...release, number: Number(release.number), sha256: image.sha256 };
  }));
}
