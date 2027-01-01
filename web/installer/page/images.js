// The versions next to the page. The list is loaded first, and the files of an image when
// it is chosen. build.py writes the list.
const LIST = 'releases.json';
const FORMAT = 1;
const FILE = /^[\w-][\w.-]*$/;
const NUMBER = '(?:0|[1-9]\\d*)';
const IDENTIFIER = `(?:${NUMBER}|\\d*[A-Za-z-][0-9A-Za-z-]*)`;
/** Semantic Versioning without build metadata. */
const VERSION = new RegExp(
  `^${NUMBER}(?:\\.${NUMBER}){2}(?:-${IDENTIFIER}(?:\\.${IDENTIFIER})*)?$`,
);

/** `kind`: none, offline, damaged or unknown, which is a format of a newer page. */
export class ImageProblem extends Error {
  constructor(kind, detail) {
    super(detail);
    this.kind = kind;
  }
}

/** The number of a release. A build from a working tree has "dev" in it. The image has room
 *  for 31 characters, and each of the three numbers fits in 64 bits.
 *  tools/release/examples/versions.json has examples. */
export const isRelease = (version) => VERSION.test(version) && version.length < 32
  && version.split('-')[0].split('.').every((n) => BigInt(n) < 1n << 64n)
  && !version.split(/[.-]/).includes('dev');

/** The precedence of Semantic Versioning, negative if `a` is older. */
export function compare(a, b) {
  const [left, right] = [a, b].map((v) => {
    const [numbers, ...rest] = v.split('-');
    return { numbers: numbers.split('.'), more: rest.length ? rest.join('-').split('.') : [] };
  });
  const one = (x, y) => {
    const [n, m] = [x, y].map((v) => /^\d+$/.test(v));
    if (n && m) return Number(BigInt(x) - BigInt(y));
    if (n !== m) return n ? -1 : 1;
    return x < y ? -1 : Number(x > y);
  };
  const first = left.numbers.map((n, i) => one(n, right.numbers[i])).find((d) => d !== 0);
  if (first) return first;
  // A pre-release is older than its release.
  if (!left.more.length || !right.more.length) return right.more.length - left.more.length;
  const both = Math.min(left.more.length, right.more.length);
  return left.more.slice(0, both).map((v, i) => one(v, right.more[i])).find((d) => d !== 0)
    ?? left.more.length - right.more.length;
}

async function get(path) {
  let response;
  try {
    response = await fetch(path, { cache: 'no-cache' });
  } catch {
    throw new ImageProblem('offline', `${path}: no answer`);
  }
  if (response.status === 404 && path === LIST) throw new ImageProblem('none', '');
  if (!response.ok) throw new ImageProblem('offline', `${path}: status ${response.status}`);
  try {
    return new Uint8Array(await response.arrayBuffer());
  } catch {
    throw new ImageProblem('offline', `${path}: interrupted`);
  }
}

function need(right, what) {
  if (!right) throw new ImageProblem('damaged', `${LIST}: ${what}`);
}

function described(image, folder, services, more) {
  const { service: project, build, security = null } = image;
  need(/^[0-9a-f]{8}$/.test(build), 'build');
  need(security === null || Number.isSafeInteger(security), 'security');
  const files = [image.bootloader, image.table, image.image].map((f) => {
    // The files stand next to the page. The list cannot name another place.
    need(FILE.test(f?.file) && Number.isSafeInteger(f.size), 'file');
    need(/^[0-9a-f]{64}$/.test(f.sha256), 'sha256');
    return { path: `${folder}/${f.file}`, size: f.size, sha256: f.sha256 };
  });
  const service = services.find((s) => s.project === project);
  return service ? [{ ...service, ...more, build, security, files }] : [];
}

/** All images of services that the page knows, newest first, then local builds. */
export async function list(rules) {
  const text = new TextDecoder().decode(await get(LIST));
  let all;
  try {
    all = JSON.parse(text);
  } catch {
    need(false, 'no JSON');
  }
  if (all?.format !== FORMAT) throw new ImageProblem('unknown', `${LIST}: format ${all?.format}`);
  const { releases, local = [] } = all;
  need(Array.isArray(releases) && Array.isArray(local), 'no list');
  const services = rules.services();
  const images = releases.flatMap(({ version, date, notes, images: own }) => {
    need(isRelease(version) && Array.isArray(own) && !Number.isNaN(Date.parse(date)), 'release');
    const more = { version, date, notes, early: version.includes('-') };
    return own.flatMap((i) => described(i, `images/${version}`, services, more));
  });
  images.push(...local.flatMap((i) => described(i, 'images/local', services, { version: '' })));
  if (images.length === 0) throw new ImageProblem('none', '');
  return images;
}

export async function sha256(bytes) {
  const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
  return Array.from(hash, (b) => b.toString(16).padStart(2, '0')).join('');
}

async function file({ path, size, sha256: expected }) {
  const bytes = await get(path);
  if (bytes.length !== size || await sha256(bytes) !== expected) {
    throw new ImageProblem('damaged', `${path}: the SHA-256 differs from the list`);
  }
  return bytes;
}

/** Loads the files of an image and has the rules check them. The image says what it is,
 *  and the list has to agree. */
export async function load(rules, image) {
  if (image.number !== undefined) return;
  const said = rules.release(...await Promise.all(image.files.map(file)));
  const { path } = image.files[2];
  if (said.error) throw new ImageProblem('damaged', `${path}: ${said.error}`);
  const same = said.project === image.project && said.build === image.build
    && (said.security ?? null) === (image.security === null ? null : String(image.security))
    && (!image.version || said.version === image.version);
  if (!same) throw new ImageProblem('damaged', `${path}: it is not what the list says`);
  Object.assign(image, { number: Number(said.number), size: Number(said.size) });
}
