/*
 * Checks the Seedpipe browser extension without a browser:
 *
 *     node integrations/browser/test.js
 *
 * Plain Node, no packages. What needs Chrome is in README.md.
 */
import assert from 'node:assert/strict';
import { readFileSync, readdirSync, existsSync } from 'node:fs';
import { carriedMarks, cleanDetails, isTorrentFile, linkIn, magnetHash, normalHash, playlistFrom, serverOrigin, sitePattern } from './extension/torrent.js';

const root = new URL('./extension/', import.meta.url);
const read = (name) => readFileSync(new URL(name, root), 'utf8');
const bytes = (text) => new TextEncoder().encode(text);
const HASH = '0123456789abcdef0123456789abcdef01234567';

// Links. The base32 form is the same hash (RFC 4648).
assert.equal(normalHash('AERUKZ4JVPG66AJDIVTYTK6N54ASGRLH'), HASH);
assert.equal(magnetHash(`magnet:?dn=a&xt=urn:btih:${HASH.toUpperCase()}`), HASH);
assert.equal(magnetHash('magnet:?xt=urn:btmh:1220aa'), null);
assert.equal(magnetHash(`https://a.example/?xt=urn:btih:${HASH}`), null);
assert.equal(linkIn(`see ${HASH}, it is good`), HASH);
assert.equal(linkIn(`x magnet:?xt=urn:btih:${HASH}&dn=b y`), `magnet:?xt=urn:btih:${HASH}&dn=b`);
assert.equal(linkIn(' https://a.example/f.torrent '), 'https://a.example/f.torrent');
assert.equal(linkIn(`${HASH}00`), null, 'a longer digest is not an info hash');
assert.equal(linkIn('javascript:alert(1)'), null);

// Files: a sign-in page is not a torrent.
assert.ok(isTorrentFile(bytes('d8:announce3:abc4:infod6:lengthi1eee')));
assert.ok(!isTorrentFile(bytes('<!doctype html><p>4:infod')));
assert.ok(!isTorrentFile(new Uint8Array()));

// Addresses.
assert.equal(serverOrigin('192.168.1.50:7373'), 'http://192.168.1.50:7373');
assert.equal(serverOrigin('https://tv.example/ui/'), 'https://tv.example');
assert.equal(serverOrigin('http://me:secret@tv.example'), null);
assert.equal(serverOrigin('ftp://tv.example'), null);
assert.equal(serverOrigin(''), null);
assert.equal(sitePattern('http://127.0.0.1:7373'), 'http://127.0.0.1/*');

// Details are cut to the server's limits (api.rs, `normalize_details`).
const long = cleanDetails({ title: `a\u0000\n b${'я'.repeat(400)}` }).title;
assert.ok(long.startsWith('a bя') && bytes(long).length <= 512 && !long.includes('\uFFFD'));
assert.deepEqual(cleanDetails({ title: ' ', poster_url: 'data:image/png,x', description_url: 'https://u:p@a.example/' }), {});
assert.deepEqual(cleanDetails({ description_url: 'https://a.example/t?id=1#c' }), { description_url: 'https://a.example/t?id=1' });

// Marks follow a file by path, then by a name only it has. Progress that cannot move is named.
const file = (index, path, more = {}) => ({ index, path: path.split('/'), bytes: 900, watched: false, ...more });
const stopped = (ms, at, more = {}) => ({ resume_offset: 40, resume_position_ms: ms, resume_at: at, resume_estimated: false, resume_finished: false, resume_in_progress: true, ...more });
assert.deepEqual(
  carriedMarks(
    [
      file(0, 'Old/e1.mkv', { watched: true }),
      file(1, 'Old/e2.mkv', stopped(5, 2, { resume_duration_ms: 9 })),
      file(2, 'Old/e3.mkv', stopped(25_000, 1, { resume_estimated: true, duration_ms: 80_000 })),
      file(3, 'a/x.mkv', { watched: true }),
      file(4, 'b/x.mkv'),
      file(5, 'Old/e4.mkv', stopped(undefined, 3)),
    ],
    [file(1, 'Old/e1.mkv'), file(2, 'New/e2.mkv'), file(3, 'New/e3.mkv'), file(4, 'c/x.mkv'), file(5, 'Old/e4.mkv')],
  ),
  {
    // The latest position goes last, and an estimate starts where clients would have started it.
    marks: [
      { index: 1, watched: true },
      { index: 3, position_ms: 15_000, duration_ms: 80_000 },
      { index: 2, position_ms: 5, duration_ms: 9 },
    ],
    lost: ['x.mkv', 'e4.mkv'],
  },
);
// One episode, before and after.
const carried = (before, after = {}) => carriedMarks([file(0, 'S/e.mkv', before)], [file(0, 'S/e.mkv', after)]);
const nothing = { marks: [], lost: [] };
const peek = stopped(3, 1, { resume_in_progress: false });
const atEnd = stopped(99, 1, { resume_finished: true, resume_in_progress: false });
const position = (ms) => ({ index: 0, position_ms: ms, duration_ms: undefined });
assert.deepEqual(carried({ watched: true }, stopped(7, 1)), nothing, 'the new release is being watched');
assert.deepEqual(carried(stopped(5, 2), stopped(7, 1)), nothing, 'the new release has its own position');
assert.deepEqual(carried(stopped(5, 1), { watched: true }), nothing, 'the new release was watched to the end');
assert.deepEqual(carried(stopped(5, 1), atEnd), nothing, 'the new release was played to the end');
assert.deepEqual(carried(stopped(5, 1), peek), { marks: [position(5)], lost: [] }, 'a peek at the new release is no progress');
assert.deepEqual(carried(peek), nothing, 'a peek at the old one neither');
assert.deepEqual(carried({ watched: true, ...stopped(5, 1) }), { marks: [{ index: 0, watched: true }, position(5)], lost: [] }, 'a second viewing');
assert.deepEqual(carried({ watched: true, ...stopped(5, 1) }, { watched: true }), { marks: [position(5)], lost: [] }, 'its position is still to come');
assert.deepEqual(carried({ watched: true, ...stopped(undefined, 1) }), { marks: [{ index: 0, watched: true }], lost: ['e.mkv'] });
assert.deepEqual(carried({ watched: true, ...atEnd }), { marks: [{ index: 0, watched: true }], lost: [] }, 'a mark at the end is no second viewing');
assert.deepEqual(carried(atEnd), { marks: [{ index: 0, watched: true }], lost: [] });
assert.deepEqual(carried(stopped(4000, 1, { resume_estimated: true })), { marks: [position(1)], lost: [] }, 'still a position');

const m3u = `#EXTM3U\n#EXTINF:-1,one\nhttp://h/stream/${HASH}/1?p=1\n#EXTINF:-1,two\n#EXTVLCOPT:x\nhttp://h/stream/${HASH}/11?p=1\n`;
assert.equal(playlistFrom(m3u, HASH, 11), `#EXTM3U\n#EXTINF:-1,two\n#EXTVLCOPT:x\nhttp://h/stream/${HASH}/11?p=1\n`);
assert.equal(playlistFrom(m3u, HASH, 1), m3u);
assert.equal(playlistFrom(m3u, HASH, 2, 5000), m3u);
assert.equal(playlistFrom(m3u, HASH, 1, 61_900), m3u.replace('one\n', 'one\n#EXTVLCOPT:start-time=61\n'));
assert.equal(playlistFrom(m3u, HASH, 11, 999), playlistFrom(m3u, HASH, 11));

// The manifest asks for little up front, and every file it or a page names exists.
const manifest = JSON.parse(read('manifest.json'));
assert.deepEqual(manifest.permissions, ['activeTab', 'contextMenus', 'scripting', 'storage']);
assert.equal(manifest.host_permissions, undefined);
assert.equal(manifest.content_scripts, undefined);
const files = readdirSync(root, { recursive: true }).filter((name) => /\.\w+$/.test(name));
const pages = files.filter((name) => name.endsWith('.html'));
const scripts = files.filter((name) => name.endsWith('.js'));
for (const name of [...Object.values(manifest.icons), ...Object.values(manifest.action.default_icon), manifest.options_page, manifest.action.default_popup, manifest.background.service_worker]) {
  assert.ok(existsSync(new URL(name, root)), name);
}

// No markup is built from text, and no code comes from elsewhere.
for (const name of scripts) assert.doesNotMatch(read(name), /innerHTML|outerHTML|insertAdjacentHTML|document\.write|\beval\(|new Function/, name);
for (const name of pages) assert.doesNotMatch(read(name), /(?:src|href)="https?:/, name);

// Each shipped catalog must have the same keys and substitutions as English.
const en = JSON.parse(read('_locales/en/messages.json'));
const values = (text) => [...new Set(text.match(/\$\d+/g))].sort();
const locales = readdirSync(new URL('_locales/', root), { withFileTypes: true })
  .filter((entry) => entry.isDirectory()).map((entry) => entry.name);
assert.deepEqual(locales.sort(), ['en', 'fr', 'ru', 'uk', 'zh_CN']);
// Belarusian is a packaged override, outside the set accepted by Chrome.
locales.push('be');
for (const locale of locales) {
  const tag = locale === 'zh_CN' ? 'zh-Hans' : locale;
  assert.ok(read('options.html').includes(`value="${tag}" lang="${tag}"`), locale);
  const messages = JSON.parse(read(locale === 'be' ? 'locales/be.json' : `_locales/${locale}/messages.json`));
  assert.deepEqual(Object.keys(messages).sort(), Object.keys(en).sort(), locale);
  for (const [key, { message }] of Object.entries(messages)) {
    assert.ok(message.trim(), `${locale}: ${key}`);
    assert.deepEqual(values(message), values(en[key].message), `${locale}: ${key}`);
  }
  assert.ok(messages.description.message.length <= 132, locale);
}
const source = [...scripts, ...pages, 'manifest.json'].map(read).join('\n');
const used = new Set([...source.matchAll(/(?:\bt\(|\? |: |data-t(?:-\w+)?=|__MSG_)['"]?([a-z]\w+?)(?:['"]|__)/g)].map(([, key]) => key));
for (const action of ['add', 'play', 'temporary']) used.add(`action_${action}`);
for (const key of Object.keys(en)) assert.ok(used.has(key), `${key} is not used`);
for (const [, key] of source.matchAll(/(?:\bt\(|data-t(?:-\w+)?=)['"](\w+)['"]/g)) assert.ok(en[key], `${key} has no text`);

// The popup and worker share a language preference. Chrome still localizes
// the manifest, while a manual selection must use only bundled catalogs.
const { loadLanguage, t } = await import('./extension/i18n.js');
const { call } = await import('./extension/api.js');
let saved = '';
let browser = 'uk-UA';
globalThis.chrome = {
  storage: { local: { get: async () => ({ language: saved }) } },
  i18n: { getUILanguage: () => browser, getMessage: () => 'from Chrome' },
  runtime: { getURL: (file) => file },
  permissions: { contains: async () => true },
};
const originalFetch = globalThis.fetch;
let sent;
try {
  globalThis.fetch = async (url, options) => {
    if (url === 'http://localhost/api/v1/status') {
      sent = options.headers['Accept-Language'];
      return { ok: true, status: 204 };
    }
    return { json: async () => JSON.parse(read(url)) };
  };
  assert.equal(await loadLanguage(), '');
  assert.equal(t('settings'), 'from Chrome');
  for (const [locale, title] of [['uk', 'Налаштування'], ['be', 'Налады'], ['en', 'Settings'], ['ru', 'Настройки'], ['fr', 'Paramètres'], ['zh-Hans', '设置']]) {
    saved = locale;
    assert.equal(await loadLanguage(), locale);
    assert.equal(t('settings'), title);
    assert.ok(t('updateConfirm', '$2 & $&', 'release').includes('$2 & $&'));
    assert.ok(t('updateConfirm', 'old', 'release').includes('release'));
    await call({ server: 'http://localhost' }, '/api/v1/status');
    assert.equal(sent, locale);
  }
  saved = '../invalid';
  assert.equal(await loadLanguage(), '');
  assert.equal(t('settings'), 'from Chrome');
  browser = 'be-BY';
  await loadLanguage();
  assert.equal(t('settings'), 'Налады');
  browser = 'zh-CN';
  await loadLanguage();
  assert.equal(t('settings'), '设置');
  browser = 'zh-TW';
  await loadLanguage();
  assert.equal(t('settings'), 'from Chrome');
} finally {
  globalThis.fetch = originalFetch;
  delete globalThis.chrome;
}

// Downloads stop at their limit, whatever size the server says they have.
Uint8Array.prototype.toBase64 ??= function toBase64() { return Buffer.from(this).toString('base64'); }; // Node before 25.
Uint8Array.fromBase64 ??= (text) => new Uint8Array(Buffer.from(text, 'base64'));
await import('./extension/page.js?test');
const { download, read: readUpTo } = globalThis.seedpipePage;
const TORRENT = 'd8:announce3:abc4:infod6:lengthi1eee';
/** An answer in parts, and how far it was read; without `parts` it never ends. */
function answer(parts, headers = {}, status = 200) {
  const seen = { bytes: 0, cancelled: false };
  const queue = parts?.map(bytes);
  const body = new ReadableStream({
    pull(stream) {
      const part = queue ? queue.shift() : new Uint8Array(64 * 1024);
      if (!part) return stream.close();
      seen.bytes += part.length;
      return stream.enqueue(part);
    },
    cancel() { seen.cancelled = true; },
  }, { highWaterMark: 0 });
  return { seen, response: new Response(body, { status, headers }) };
}
{
  const LIMIT = 1024 * 1024;
  const downloaded = (response) => {
    globalThis.fetch = async (_, { credentials, signal }) => {
      assert.ok(credentials === 'include' && signal);
      return response;
    };
    return download('https://a.example/f.torrent', LIMIT);
  };
  try {
    assert.deepEqual(await downloaded(answer([TORRENT.slice(0, 9), TORRENT.slice(9)]).response), { base64: btoa(TORRENT) });
    assert.deepEqual(await downloaded(new Response(null, { status: 204 })), { base64: '' });
    assert.deepEqual(await downloaded(answer(['no'], {}, 404).response), { error: 'status' });
    assert.equal((await readUpTo(answer(['a'.repeat(LIMIT - 1), 'b']).response, LIMIT)).length, LIMIT, 'the limit itself fits');
    assert.equal(await readUpTo(answer(['a'.repeat(LIMIT), 'b']).response, LIMIT), null);
    for (const said of [{}, { 'content-length': '10' }]) {
      const { seen, response } = answer(null, said);
      assert.deepEqual(await downloaded(response), { error: 'large' });
      assert.ok(seen.cancelled && seen.bytes <= LIMIT + 64 * 1024, `read ${seen.bytes} bytes`);
    }
    const { seen, response } = answer(null, { 'content-length': String(LIMIT + 1) });
    assert.deepEqual(await downloaded(response), { error: 'large' });
    assert.ok(seen.cancelled && seen.bytes === 0, 'its size is enough to refuse it');
    const cut = new ReadableStream({ pull(stream) { stream.error(new Error('gone')); } });
    assert.deepEqual(await downloaded(new Response(cut)), { error: 'blocked' });
  } finally {
    globalThis.fetch = originalFetch;
  }
}

// The worker sends a file it could download, says when one is too large, and leaves the rest to the server.
{
  const on = {};
  const event = (name) => ({ addListener: (listener) => { on[name] = listener; } });
  let inTab;
  let allowed;
  let tracker;
  let sent;
  globalThis.chrome = {
    storage: {
      local: { setAccessLevel() {}, get: async () => ({ profiles: [{ id: 'p', name: 'tv', server: 'http://tv', token: '', category: 'none' }], active: 'p' }) },
      session: { set: async () => {} },
      onChanged: event('changed'),
    },
    runtime: { id: 'seedpipe', getURL: (name) => `chrome://seedpipe/${name}`, onInstalled: event('installed'), onStartup: event('startup'), onMessage: event('message') },
    permissions: { contains: async ({ origins }) => allowed || origins[0] === 'http://tv/*', onAdded: event('added'), onRemoved: event('removed') },
    contextMenus: { onClicked: event('menu') },
    i18n: { getUILanguage: () => 'en', getMessage: (key) => key },
    scripting: { executeScript: async ({ args }) => [{ result: args?.[0] === 'download' ? inTab : undefined }] },
  };
  globalThis.fetch = async (url, { body } = {}) => {
    if (url.startsWith('https://tracker.example/')) return tracker.response;
    sent = body;
    return Response.json({ info_hash: HASH, name: 'one' }, { status: 201 });
  };
  delete globalThis.seedpipePage;
  try {
    await import('./extension/background.js');
    const add = async (more) => {
      sent = undefined;
      tracker = answer(more.parts);
      ({ inTab, allowed } = { allowed: true, ...more });
      const job = { action: 'add', link: 'https://tracker.example/f.torrent', tabId: 1 };
      const { text } = await new Promise((done) => on.message({ type: 'run', job }, { id: 'seedpipe', url: 'chrome://seedpipe/popup.html' }, done));
      return { text, read: tracker.seen.bytes };
    };
    assert.deepEqual(await add({ inTab: { error: 'large' } }), { text: 'errorLarge', read: 0 }, 'not asked for twice');
    assert.equal(sent, undefined);
    const { text, read: got } = await add({ inTab: { error: 'blocked' } });
    assert.equal(text, 'errorLarge');
    assert.ok(tracker.seen.cancelled && got <= 16 * 1024 * 1024 + 64 * 1024 && sent === undefined, `read ${got} bytes`);
    assert.equal((await add({ inTab: { base64: btoa(TORRENT) } })).text, 'added');
    assert.equal(await sent.get('torrent').text(), TORRENT);
    assert.equal((await add({ parts: [TORRENT] })).text, 'added');
    assert.equal(await sent.get('torrent').text(), TORRENT);
    assert.equal((await add({ parts: [TORRENT, 'x'.repeat(15 * 1024 * 1024)] })).text, 'added', 'a large one below the limit');
    assert.equal((await add({ parts: ['<p>Sign in'] })).text, 'errorNotTorrent');
    assert.equal((await add({ allowed: false })).text, 'added');
    assert.equal(JSON.parse(sent).link, 'https://tracker.example/f.torrent', 'the server downloads it');
  } finally {
    globalThis.fetch = originalFetch;
    delete globalThis.chrome;
  }
}

// The page that updates a torrent, against a server that keeps what it is told: the old release goes only
// once the new one has its details and progress and is on disk.
{
  const NEW = 'f'.repeat(40);
  const nodes = {};
  const made = [];
  const node = () => ({ append() {}, setAttribute() {} });
  let server;
  let tracker;
  let clock = 0;
  const globals = {
    chrome: {
      storage: { local: { get: async () => ({ profiles: [{ id: 'p', name: '', server: 'http://tv', token: '', category: 'none' }], active: 'p' }) } },
      i18n: { getUILanguage: () => 'en', getMessage: (key, values) => (key === 'pageFailed' ? `${key}: ${values}` : key) },
      runtime: { getURL: (name) => name },
      permissions: { contains: async () => true, request: async () => true },
    },
    document: { documentElement: {}, querySelectorAll: () => [], getElementById: (id) => (nodes[id] ??= node()), createElement: (tag) => made[made.push(Object.assign(node(), { tag })) - 1] },
    DOMParser: class { parseFromString() {} },
    seedpipePage: { read: readUpTo, magnets: () => [`magnet:?xt=urn:btih:${NEW}`], details: () => ({ title: 'New title' }) },
    confirm: () => true,
    setTimeout: (done, ms) => { clock += ms; done(); },
    fetch: async (url, { method = 'GET', body } = {}) => {
      const answer = (data, status = 200) => new Response(status === 204 ? null : JSON.stringify(data), { status });
      if (url.startsWith('https://tracker.example/')) return tracker?.response ?? new Response('<p>');
      const [, hash, at, action] = /^http:\/\/tv\/api\/v1\/torrents(?:\?.*|\/(\w+)(?:\/files(?:\/(\d+)\/(\w+))?)?)?$/.exec(url);
      if (method !== 'GET') server.log.push(`${method} ${action ?? (hash === NEW ? 'new' : hash ? 'old' : '')}`.trim());
      if (server.fail === server.log.at(-1) && method !== 'GET') {
        server.fail = null;
        return answer({ type: 'urn:seedpipe:problem:resume-not-saved', detail: 'no' }, 503);
      }
      const torrent = server.torrents[hash ?? NEW];
      const sent = method === 'GET' || !body ? {} : JSON.parse(body);
      if (method === 'DELETE') delete server.torrents[hash];
      if (method === 'PATCH') Object.assign(torrent, sent);
      if (action === 'watched') torrent.files[at] = file(Number(at), torrent.files[at].path.join('/'), { watched: true });
      if (action === 'resume') Object.assign(torrent.files[at], stopped(sent.position_ms, Math.floor(clock / 1000)));
      if (action || method === 'DELETE') return answer(null, 204);
      if (/\/files$/.test(url)) return answer(torrent.files);
      const { files: _, ...summary } = torrent;
      return answer(!hash && method === 'GET' ? [server.torrents[HASH]] : summary);
    },
  };
  const real = Object.fromEntries(Object.keys(globals).map((name) => [name, globalThis[name]]));
  Object.assign(globalThis, globals);
  try {
    const old = { info_hash: HASH, name: 'old', title: 'Old title', category: 'series', poster_url: 'https://a.example/p.jpg', description_url: 'https://tracker.example/1', persisted: true };
    const open = async (files, more = {}) => {
      made.length = 0;
      server = { log: [], fail: null, torrents: { [HASH]: { ...old, files }, [NEW]: { info_hash: NEW, name: 'new', category: 'none', persisted: true, files: files.map(({ index, path }) => file(index, path.join('/'))), ...more } } };
      await import(`./extension/updates.js?${Math.random()}`);
      await nodes.check.onclick();
      const button = made.find(({ tag }) => tag === 'button');
      return { button, said: () => made.filter(({ tag }) => tag === 'div')[1].textContent };
    };
    const files = () => [file(0, 'S/e1.mkv', { watched: true, ...stopped(5, 30) }), file(1, 'S/e2.mkv', stopped(6, 10)), file(2, 'S/e3.mkv', stopped(7, 20))];

    // Everything arrives, in an order that keeps the episode stopped last the newest, and only then the old one goes.
    let page = await open(files());
    await page.button.onclick();
    assert.equal(page.said(), 'updated');
    assert.deepEqual(server.log, ['POST', 'PATCH new', 'PUT watched', 'PUT resume', 'PUT resume', 'PUT resume', 'DELETE old']);
    let { files: got, ...summary } = server.torrents[NEW];
    assert.deepEqual(summary, { info_hash: NEW, name: 'new', title: 'New title', category: 'series', poster_url: old.poster_url, description_url: old.description_url, persisted: true });
    assert.deepEqual(got.map((one) => [one.watched, one.resume_position_ms]), [[true, 5], [false, 6], [false, 7]]);
    assert.ok(got[0].resume_at > got[1].resume_at && got[0].resume_at > got[2].resume_at, 'Play starts at the newest position');

    // Details of its own stay.
    page = await open([file(0, 'S/e1.mkv')], { title: 'Mine', category: 'movie', poster_url: 'https://a.example/q.jpg', description_url: 'https://tracker.example/2' });
    await page.button.onclick();
    assert.deepEqual(server.log, ['POST', 'DELETE old']);
    assert.equal(server.torrents[NEW].title, 'Mine');

    // Cut off half-way both stay, and Update again finishes.
    page = await open(files());
    server.fail = 'PUT resume';
    await page.button.onclick();
    assert.equal(page.said(), 'updateFailed');
    assert.ok(server.torrents[HASH] && server.torrents[NEW] && !page.button.hidden && !page.button.disabled);
    await page.button.onclick();
    assert.equal(page.said(), 'updated');
    assert.deepEqual(server.torrents[NEW].files.map((one) => [one.watched, one.resume_position_ms]), [[true, 5], [false, 6], [false, 7]]);
    assert.equal(server.torrents[HASH], undefined);

    // A new torrent the server could not save does not cost the old one; one without a state folder never says.
    page = await open([file(0, 'S/e1.mkv')], { persisted: false });
    await page.button.onclick();
    assert.equal(page.said(), 'updatedBoth');
    assert.ok(server.torrents[HASH] && !page.button.hidden && !page.button.disabled);
    server.torrents[NEW].persisted = true;
    await page.button.onclick();
    assert.equal(server.torrents[HASH], undefined);
    page = await open([file(0, 'S/e1.mkv')], { persisted: undefined });
    await page.button.onclick();
    assert.equal(page.said(), 'updated');

    // A long page is read. One without an end is given up at its limit, and offers nothing.
    tracker = answer(['a'.repeat(7 * 1024 * 1024)]);
    page = await open([file(0, 'S/e1.mkv')]);
    assert.equal(page.said(), 'updateFound');
    tracker = answer();
    page = await open([file(0, 'S/e1.mkv')]);
    assert.equal(page.said(), 'pageFailed: pageLarge');
    assert.ok(tracker.seen.cancelled && tracker.seen.bytes <= 8 * 1024 * 1024 + 64 * 1024 && page.button.hidden, `read ${tracker.seen.bytes} bytes`);
  } finally {
    Object.assign(globalThis, real);
  }
}

console.log('browser extension: ok');
