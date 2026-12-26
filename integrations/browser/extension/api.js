// The Seedpipe server's REST API (docs/http-api.md).
import { language, t } from './i18n.js';
import { carriedMarks, magnetHash, normalHash, playlistFrom, sitePattern } from './torrent.js';

/** Chrome stops a service worker whose fetch has no answer after 30 s. */
const TIMEOUT_MS = 28_000;
/** The server gives up on a magnet's metadata after 60 s. */
const METADATA_MS = 75_000;

export class Failure extends Error {
  constructor(message, { code, status } = {}) {
    super(message);
    this.code = code;
    this.status = status;
  }
}

export const hasAccess = (url) => chrome.permissions.contains({ origins: [sitePattern(url)] });

/** Call `path` on a profile's server; its JSON answer, or a Failure that says what to do. */
export async function call(profile, path, { method = 'GET', json, body, headers = {} } = {}) {
  if (!(await hasAccess(profile.server))) throw new Failure(t('errorNoAccess', profile.server), { code: 'no-access' });
  let response;
  try {
    response = await fetch(profile.server + path, {
      method,
      headers: {
        'Accept-Language': language,
        ...(profile.token && { Authorization: `Bearer ${profile.token}` }),
        ...(json && { 'Content-Type': 'application/json' }),
        ...headers,
      },
      body: json ? JSON.stringify(json) : body,
      cache: 'no-store',
      credentials: 'omit',
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
  } catch {
    throw new Failure(t('errorUnreachable', profile.server), { code: 'unreachable' });
  }
  if (response.ok) return { status: response.status, data: response.status === 204 ? null : await response.json().catch(() => null) };
  const problem = await response.json().catch(() => ({}));
  const code = /^urn:seedpipe:problem:(.+)$/.exec(problem.type)?.[1];
  let message = problem.detail || t('errorStatus', response.status);
  if (response.status === 401) message = t(profile.token ? 'errorToken' : 'errorNeedsToken');
  if (code === 'cross-site-request') message = t('errorOpenServer');
  throw new Failure(message, { code, status: response.status });
}

/**
 * Add a link, or the bytes of a .torrent file. Returns the server's summary.
 * A magnet's metadata can take a minute: short waits, retried, keep the
 * service worker alive and let `waiting` show how many peers were found.
 */
export async function addTorrent(profile, { link, file, details = {}, temporary = false }, waiting = () => {}) {
  const fields = { ...details, ...(profile.category !== 'none' && { category: profile.category }) };
  if (file) return addFile(profile, file, fields, temporary);
  const hash = magnetHash(link) ?? normalHash(link);
  const deadline = Date.now() + METADATA_MS;
  let waited = false;
  for (;;) {
    try {
      const { status, data } = await call(profile, '/api/v1/torrents', {
        method: 'POST',
        json: { link, ...fields, wait_seconds: 5, ...(temporary && { temporary }) },
      });
      // A wait of ours may have registered it between two calls.
      return { ...data, created: status === 201 || waited };
    } catch (error) {
      if (error.code !== 'torrent-unavailable' || Date.now() > deadline) throw error;
      waited = true;
      const job = hash && (await call(profile, `/api/v1/adds/${hash}`).catch(() => null));
      waiting(job?.data?.peers_found ?? 0);
      await new Promise((done) => setTimeout(done, 500));
    }
  }
}

async function addFile(profile, file, fields, temporary) {
  const send = async (extra) => {
    const form = new FormData();
    for (const [name, value] of Object.entries({ ...fields, ...extra })) form.set(name, value);
    form.set('torrent', new Blob([file], { type: 'application/x-bittorrent' }), 'upload.torrent');
    const { status, data } = await call(profile, '/api/v1/torrents', { method: 'POST', body: form });
    return { ...data, created: status === 201 };
  };
  if (!temporary) return send({});
  try {
    return await send({ temporary: 'true' });
  } catch (error) {
    // Servers before 1.4 refuse the field: the torrent is kept there.
    if (error.code !== 'invalid-torrent') throw error;
    return send({});
  }
}

/**
 * Give `added`, the release that replaces `torrent`, what it lacks of
 * `details` and of the old one's progress; repeating it is safe. Returns the
 * new torrent as the server now has it, and the files whose progress has
 * nowhere to go.
 */
export async function carryOver(profile, torrent, added, details) {
  const path = `/api/v1/torrents/${added.info_hash}`;
  const filesOf = async (hash) => (await call(profile, `/api/v1/torrents/${hash}/files`)).data;
  // An add ignores the details when the torrent is already there.
  const lacking = Object.entries(details).filter(([name, value]) => value !== 'none' && (added[name] ?? 'none') === 'none');
  if (lacking.length) await call(profile, path, { method: 'PATCH', json: Object.fromEntries(lacking) });
  const { marks, lost } = carriedMarks(await filesOf(torrent.info_hash), await filesOf(added.info_hash));
  const positions = marks.filter((mark) => !mark.watched).length;
  for (const [at, { index, watched, ...position }] of marks.entries()) {
    // The server dates positions in whole seconds, and Play starts at the newest.
    if (positions > 1 && at === marks.length - 1) await new Promise((done) => setTimeout(done, 1100));
    if (watched) await call(profile, `${path}/files/${index}/watched`, { method: 'PUT' });
    else await call(profile, `${path}/files/${index}/resume`, { method: 'PUT', json: position });
  }
  return { torrent: (await call(profile, path)).data, lost };
}

/**
 * Signed links for where a registered torrent is best started. The server
 * picks the file by the rule the TV app, the web console and the CLI share,
 * and buffers it for whoever plays it with `buffer`: the console's page does,
 * a player waits for `prebuffered` instead.
 */
export async function play(profile, infoHash, buffer) {
  const { data } = await call(profile, '/api/v1/play', {
    method: 'POST',
    json: { link: infoHash, wait_seconds: 20, ...(!buffer && { prebuffer_seconds: 0 }) },
  });
  return data;
}

/** The playlist from the played file and its resume position on, as text: a player starts with its first entry. */
export async function playlist(profile, played) {
  const { pathname, search } = new URL(played.playlist, profile.server);
  const response = await fetch(profile.server + pathname + search, { credentials: 'omit', cache: 'no-store', signal: AbortSignal.timeout(TIMEOUT_MS) }).catch(() => null);
  if (!response?.ok) throw new Failure(t('errorStatus', response?.status ?? '-'));
  return playlistFrom(await response.text(), played.info_hash, played.file_index, played.resume_position_ms);
}

/**
 * Buffer where the player starts and wait until that is ready; a slow swarm
 * plays after 90 s as it is. The session is this browser's own, so another
 * viewer of the file does not move it; the shared one when the torrent has no
 * room for one more.
 */
export async function prebuffered(profile, played, progress) {
  const shared = `/api/v1/torrents/${played.info_hash}/files/${played.file_index}/prebuffer`;
  const start = async (own) => (await call(profile, shared, { method: 'POST', json: { start_bytes: played.start_bytes, ...own } })).data;
  const deadline = Date.now() + 90_000;
  let state = await start({ new_session: true }).catch((error) => {
    if (error.status !== 503) throw error;
    return start();
  });
  const path = `${shared}/${state.session_id}`;
  while (state && !state.ready && Date.now() < deadline) {
    progress(state);
    await new Promise((done) => setTimeout(done, 1000));
    state = (await call(profile, path).catch(() => null))?.data;
  }
}
