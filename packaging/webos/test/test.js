#!/usr/bin/env node
// Runs the service as webOS would and takes the server through a TV's day:
// start, app closed, Lampa asks for access, report, killed, stop, app removed.
//
//   packaging/webos/test/test.js SERVICE_DIR
//
// SERVICE_DIR and TV_NODE are as for tv.js. Port 7373 must be free.
'use strict';

const assert = require('assert');
const crypto = require('crypto');
const fs = require('fs');
const http = require('http');
const os = require('os');
const path = require('path');
const tv = require('./tv.js');

if (!process.argv[2]) {
  console.error('Usage: test.js SERVICE_DIR');
  process.exit(2);
}
const base = 'http://127.0.0.1:7373';
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'seedpipe-webos-'));
const data = path.join(dir, 'data');
// A copy, to remove as the TV removes an app.
const service = path.join(dir, 'service');
fs.cpSync(process.argv[2], service, { recursive: true });
process.env.SEEDPIPE_WEBOS_DIRS = ['/proc/seedpipe', data].join(':');

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const post = (target, body) => fetch(base + target, {
  method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body),
}).then((response) => response.json());

async function main() {
  const { call, serviceRuns } = tv('', service);
  const qr = require(path.join(service, 'qr.js'));
  const run = () => JSON.parse(fs.readFileSync(path.join(data, 'run.json'), 'utf8'));
  const parent = (pid) => Number(/^PPid:\s*(\d+)/m.exec(fs.readFileSync(`/proc/${pid}/status`, 'utf8'))[1]);

  async function until(state) {
    let now;
    for (let i = 0; i < 60; i++) {
      now = await call('status');
      if (now.state === state) return now;
      await sleep(500);
    }
    throw new Error(`${now.state} instead of ${state}: ${JSON.stringify(now)}`);
  }

  console.log('another program on the port');
  const other = http.createServer((_, response) => response.end('hello'));
  await new Promise((resolve) => other.listen(7373, '127.0.0.1', resolve));
  assert.equal((await call('status')).state, 'foreign');
  assert.equal((await call('start')).state, 'foreign');
  assert.equal((await call('stop')).state, 'foreign');
  other.closeAllConnections();
  await new Promise((resolve) => other.close(resolve));

  console.log('start');
  assert.equal((await call('status')).state, 'stopped');
  const started = await call('start');
  assert.equal(started.state, 'starting', JSON.stringify(started));
  const first = await until('running');
  assert.match(first.token, /^[0-9A-Z]{4}-[0-9A-Z]{4}$/);
  assert.equal(first.dataDir, data);
  const config = path.join(data, 'config.json');
  assert.equal(fs.statSync(config).mode & 0o777, 0o600);
  // On, and not greyed out in the web console.
  const ports = async () => {
    const response = await fetch(base + '/api/v1/settings', { headers: { 'X-Seedpipe-Token': first.token } });
    const { running, locked } = await response.json();
    return [running.upnp, running.natpmp, locked.includes('upnp'), locked.includes('natpmp')];
  };
  assert.deepEqual(await ports(), [true, true, false, false]);

  console.log('the server outlives the service');
  assert.equal(serviceRuns(), true);
  for (let pid = parent(run().pid); pid > 1; pid = parent(pid)) {
    assert.ok(!fs.readFileSync(`/proc/${pid}/cmdline`, 'utf8').includes('service.js'), 'the service is its ancestor');
  }
  await sleep(7000);
  assert.equal(serviceRuns(), false);
  assert.equal((await fetch(base + '/healthz')).status, 200);
  assert.equal((await call('start')).state, 'running');

  console.log('Lampa');
  const plugin = await fetch(base + '/seedpipe.js');
  assert.equal(plugin.status, 200);
  // The second address on the screen, for a TV that keeps Lampa from the first.
  if (first.lan[0]) assert.equal((await fetch(`http://${first.lan[0]}:7373/seedpipe.js`)).status, 200);
  const asked = await post('/api/v1/access/ask', { name: 'Lampa' });
  const [request] = (await call('status')).requests;
  assert.equal(request.name, 'Lampa');
  assert.equal(request.code, asked.code);
  assert.equal((await call('answer', { id: request.id, allow: true })).returnValue, true);
  const claimed = await post('/api/v1/access/claim', { secret: asked.secret });
  assert.deepEqual([claimed.status, claimed.token], ['allowed', first.token]);
  // A page in the .ipk has the origin `null`.
  const page = await fetch(base + '/api/v1/torrents', { headers: { Origin: 'null', 'X-Seedpipe-Token': claimed.token } });
  assert.equal(page.status, 200);
  assert.equal(page.headers.get('access-control-allow-origin'), 'null');
  assert.equal((await fetch(base + '/api/v1/torrents')).status, 401);

  assert.equal((await fetch(base + '/dlna/device.xml')).status, 404);

  console.log('a phone');
  const pair = await call('pair');
  const [address] = first.lan;
  if (address) {
    assert.match(pair.code, /^[0-9A-Z]{4}-[0-9A-Z]{4}$/);
    assert.equal(pair.url, `http://${address}:7373/ui#code=${pair.code}`);
    assert.deepEqual(pair.qr, qr(pair.url));
    const redeem = () => fetch(`http://${address}:7373/api/v1/pairing/redeem`, {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ code: pair.code }),
    });
    assert.equal((await (await redeem()).json()).token, first.token);
    assert.equal((await redeem()).ok, false, 'the code worked twice');
  } else {
    console.log('  only half of it: this computer has no network address');
    assert.equal(pair.qr, undefined);
  }
  // The same squares as from the library that `seedpipe pair` draws with.
  const drawn = qr('http://192.168.100.100:7373/ui#code=ABCD-EFGH').join('');
  assert.equal(crypto.createHash('sha1').update(drawn).digest('hex'), '3e91e76bfec4d31b444ae84020abe6de0cc4c51f');
  assert.deepEqual([qr('x'.repeat(62)).length, qr('x'.repeat(63))], [33, null]);

  console.log('a film that nobody has');
  // Private, so without the DHT: peers there claim to have any torrent.
  const headers = { 'X-Seedpipe-Token': first.token, 'Content-Type': 'application/x-bittorrent' };
  const film = `d4:infod6:lengthi1e4:name4:Film12:piece lengthi16384e6:pieces20:${'x'.repeat(20)}7:privatei1eee`;
  const { info_hash: hash } = await (await fetch(base + '/api/v1/torrents', { method: 'POST', headers, body: film })).json();
  // The server gives up after 30 s.
  await assert.rejects(fetch(`${base}/stream/${hash}/0`, { headers }).then((response) => response.text()));
  assert.ok((await fetch(`${base}/api/v1/torrents/${hash}`, { method: 'DELETE', headers })).ok);

  console.log('report');
  fs.appendFileSync(path.join(data, 'seedpipe.log'), [
    'WARN slow torrent=Some Film (2024) file=0 peer=203.0.113.9:6881',
    `WARN could not save info_hash=${'dd82'.repeat(10)} error=full`,
    '2026-12-27T00:55:19.8Z  WARN no name retry_in=1.5s addr="a"',
    '2026-12-27T00:55:26.3Z  WARN no name retry_in=2.7s addr="a"',
    '2026-12-27T00:56:01.0Z  WARN stuck holders=0 stream=1',
    '2026-12-27T00:56:32.0Z  WARN stuck holders=0 stream=22',
    '2026-12-27T00:57:03.0Z  WARN stuck holders=1 stream=22', '',
  ].join('\n'));
  const { text, file } = await call('report', { tv: 'TEST' });
  console.log(text.replace(/^/gm, '  | '));
  assert.equal(fs.readFileSync(file, 'utf8'), text);
  assert.ok(text.includes('State: running') && !text.includes(first.token) && !text.includes(pair.code || first.token));
  assert.ok(text.includes('WARN slow torrent=… file=0 peer=x.x.x.x:6881'));
  assert.ok(text.includes('WARN could not save info_hash=… error=full'));
  assert.ok(text.includes('\n(2 times) 2026-12-27T00:55:26.3Z  WARN no name') && !text.includes('00:55:19.8Z'));
  // A player that tries again is a new stream each time.
  assert.ok(text.includes('\n(2 times) 2026-12-27T00:56:32.0Z  WARN stuck holders=0 stream=22'));
  assert.ok(text.includes('\n2026-12-27T00:57:03.0Z  WARN stuck holders=1 stream=22'));
  assert.ok(text.includes('stream_stall_failures_total{cause="no_holder"} 1'));
  assert.ok(text.includes('stream_watchdog_escalations_total{level="3"} 1'));
  assert.match(text, /asked directly: .*127\.0\.0\.1: A .*; AAAA /);

  console.log('a server of another package');
  const old = run();
  fs.writeFileSync(path.join(data, 'run.json'), JSON.stringify({ ...old, build: '0' }));
  // With the settings that it made up to 1.7.0.
  const made = JSON.parse(fs.readFileSync(config));
  fs.writeFileSync(config, JSON.stringify({ ...made, no_upnp: true, no_natpmp: true }));
  assert.equal((await call('status')).outdated, true);
  assert.equal((await call('start')).state, 'starting');
  const renewed = await until('running');
  assert.deepEqual([renewed.outdated, renewed.token, run().pid === old.pid], [false, first.token, false]);
  assert.deepEqual(await ports(), [true, true, false, false]);
  assert.deepEqual(JSON.parse(fs.readFileSync(config)), made);
  assert.equal(fs.statSync(config).mode & 0o777, 0o600);

  console.log('a long log');
  const log = path.join(data, 'seedpipe.log');
  fs.appendFileSync(log, 'x'.repeat(1000001) + '\n');
  assert.equal((await call('status')).state, 'running');
  assert.ok(fs.statSync(log).size < 1000 && fs.statSync(log + '.old').size > 1000000);

  console.log('killed, as by a TV short of memory');
  fs.appendFileSync(log, 'WARN slow torrent=Some Film (2024) file=0 peer=203.0.113.9:6881\n');
  process.kill(run().pid, 'SIGKILL');
  await until('crashed');
  await sleep(500); // the shell writes how it ended
  assert.match((await call('status')).log, /WARN slow torrent=… file=0 peer=x\.x\.x\.x:6881\n(Killed\n)?--- ended: 137, /);
  assert.equal((await call('start')).crashed, true);
  assert.equal((await until('running')).token, first.token);

  console.log('stop');
  assert.equal((await call('stop')).state, 'stopped');
  await assert.rejects(fetch(base + '/healthz'));
  assert.equal((await call('status')).state, 'stopped');
  assert.match(fs.readFileSync(path.join(data, 'seedpipe.log'), 'utf8'), /--- ended: 0, [^\n]*\n$/);

  console.log('a start that fails');
  const good = fs.readFileSync(config);
  fs.writeFileSync(config, JSON.stringify({ ...JSON.parse(good), listen: 'nowhere' }));
  const failed = await call('start');
  assert.deepEqual([failed.state, failed.error], ['failed', 'launch']);
  assert.match(failed.detail, /--- ended: [1-9]/);
  assert.equal((await call('status')).state, 'stopped');
  fs.writeFileSync(config, good);

  console.log('an update, then the app removed');
  await call('start');
  await until('running');
  fs.renameSync(service, service + '.away');
  await sleep(12000);
  fs.renameSync(service + '.away', service);
  await sleep(6000);
  assert.equal((await fetch(base + '/healthz')).status, 200);
  fs.renameSync(service, service + '.away');
  await sleep(20000);
  assert.equal((await fetch(base + '/healthz')).status, 200);
  await sleep(25000);
  await assert.rejects(fetch(base + '/healthz'));
  assert.match(fs.readFileSync(log, 'utf8'), /--- ended: 0, [^\n]*\n$/);
  fs.renameSync(service + '.away', service);

  console.log('no folder');
  await sleep(6000); // the next service process reads the variable again
  process.env.SEEDPIPE_WEBOS_DIRS = '/proc/seedpipe';
  const refused = await call('start');
  assert.deepEqual([refused.state, refused.error, refused.returnValue], ['failed', 'no-folder', false]);

  fs.rmSync(dir, { recursive: true });
  console.log('ok');
  process.exit(0);
}

main().catch((error) => {
  console.error(error);
  console.error('Data and log are in', data);
  process.exit(1);
});
