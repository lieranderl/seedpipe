// Runs the seedpipe executable that comes with the app, without root: finds a
// folder to keep its data in and a place it may be started from, starts it,
// asks it over HTTP how it is, and stops it.
// ES5 and Node 0.12 only: the TVs up to webOS 4 have nothing newer.
'use strict';

var childProcess = require('child_process');
var crypto = require('crypto');
var fs = require('fs');
var http = require('http');
var os = require('os');
var path = require('path');
var netcheck = require('./netcheck');
var qr = require('./qr');

// The server's executables, best first. The first looks names up through the
// TV's own C library, as the TV's programs do. The second needs no library: it
// asks the name server on 127.0.0.1 itself.
var PROGRAMS = ['seedpipe', 'seedpipe-static'];
// A public tracker's web server, to see whether an executable looks names up.
var NAMED = 'http://tracker.opentrackr.org:1337';
// Where data may live, best first. Which of them the TV lets a service write
// to differs between webOS versions; /tmp is lost when the TV is switched off.
var DATA_DIRS = [
  '/media/developer/seedpipe',
  '/media/internal/.seedpipe',
  '/media/developer/temp/seedpipe',
  '/tmp/seedpipe'
];
var PORT = 7373;
var ALPHABET = '0123456789ABCDEFGHJKMNPQRSTVWXYZ';
var LOG_LIMIT = 1000000;
// How long a start may take before a silent process counts as stuck.
var START_SECS = 60;
// Starts the server ($0 with the settings $1 and the log $2) and prints its pid.
// webOS ends a service together with the processes it started itself. The outer
// shell is gone at once, so the server is none of them. The inner one waits and
// logs how the server ended: 137 is a kill, as when the TV needs memory.
// webOS does not end the server with the app it removes. The loop does, once the
// app's file $3 is gone for longer than an update may take. webOS leaves the
// settings: without them too, the server may only have lost sight of both.
// webOS mounts the service's folder for it (seen on webOS 11). A removed folder
// is then still there, but empty, and so is one that an update has replaced: that
// ends the old server too. The app starts the new one when it is opened.
var LAUNCH = [
  '{',
  '"$0" serve --config "$1" </dev/null >>"$2" 2>&1 &',
  'server=$!',
  'echo $server',
  'exec >>"$2" 2>&1',
  '(',
  '  missed=0',
  '  while [ $missed -lt 6 ] && kill -0 $server && sleep 5; do',
  '    if [ -e "$3" ] || [ ! -e "$1" ]; then missed=0; else missed=$((missed + 1)); fi',
  '  done',
  '  [ $missed -lt 6 ] && exit',
  '  echo "--- the app was removed or replaced"',
  '  rm -f "${1%/*}/run.json"',
  '  kill $server; sleep 15; kill -9 $server',
  ') 2>/dev/null &',
  'wait $server',
  'code=$?',
  'echo "--- ended: $code, $(date -u +%Y-%m-%dT%H:%M:%SZ)"',
  '} &'
].join('\n');
var COUNTERS = new RegExp('^seedpipe_(' + [
  'dht_nodes', 'peers', 'peers_discovered_total', 'peer_dials_total', 'inbound_connections_total',
  'magnet_resolutions_total', 'torrents', 'downloaded_bytes_total', 'hash_failures_total',
  'stream_opens_total', 'stream_served_bytes_total', 'stream_failures_total', 'stall_warnings_total',
  'stream_stall_failures_total', 'stream_watchdog_escalations_total',
  'stream_first_byte_seconds_(sum|count)', 'host_memory_available_bytes', 'http_connections_refused_total'
].join('|') + ')[ {]');

module.exports = function (options) {
  var packageDir = options.packageDir;
  var dataDirs = options.dataDirs || DATA_DIRS;
  var port = options.port || PORT;
  var starting = false;

  // --- Small helpers -------------------------------------------------------

  function read(file) {
    try { return fs.readFileSync(file, 'utf8'); } catch (_) { return null; }
  }

  function list(dir) {
    try { return fs.readdirSync(dir); } catch (_) { return []; }
  }

  function readJson(file) {
    try { return JSON.parse(fs.readFileSync(file, 'utf8')); } catch (_) { return null; }
  }

  function writePrivate(file, text) {
    fs.writeFileSync(file + '.new', text, { mode: 384 }); // 0600
    fs.renameSync(file + '.new', file);
  }

  // The service's own, which may say where the TV's libraries are, and more.
  function environment(dir) {
    var all = {};
    Object.keys(process.env).forEach(function (name) { all[name] = process.env[name]; });
    all.PATH = (all.PATH ? all.PATH + ':' : '') + '/usr/bin:/bin:/usr/sbin:/sbin';
    all.HOME = dir;
    all.TMPDIR = dir;
    // Older TVs have outdated root certificates.
    all.SSL_CERT_FILE = path.join(packageDir, 'cacert.pem');
    // The TV may end the server, or lose power, in the middle of a film: at most
    // these minutes of it are then forgotten. Not in config.json, which an
    // installed app keeps.
    all.SEEDPIPE_SAVE_EVERY = '5';
    return all;
  }

  // Differs after every start of the TV: a pid from before it means nothing.
  function bootId() {
    return (read('/proc/sys/kernel/random/boot_id') || '').trim();
  }

  function runFile(dir) {
    return path.join(dir, 'run.json');
  }

  function remove(file) {
    try { fs.unlinkSync(file); } catch (_) { /* none */ }
  }

  // --- Folders and the executable ------------------------------------------

  // Null when `dir` takes files, else what went wrong.
  function refusal(dir) {
    var probe = path.join(dir, '.probe');
    try {
      if (!fs.existsSync(dir)) fs.mkdirSync(dir, 493); // 0755
      fs.writeFileSync(probe, 'x');
      fs.unlinkSync(probe);
      // Settings another user left here (webOS can renumber an app's user)
      // are as good as none.
      var config = path.join(dir, 'config.json');
      if (fs.existsSync(config)) fs.closeSync(fs.openSync(config, 'r+'));
      return null;
    } catch (e) {
      remove(probe);
      return e.code || String(e);
    }
  }

  // The folder a start has used, or null: the one the server runs in, else the
  // first with settings. They differ once the first is full. Only reads: the
  // app asks for the status every few seconds.
  function usedDir() {
    var used = dataDirs.filter(function (dir) { return settings(dir, false); });
    return used.filter(function (dir) { return alive(readJson(runFile(dir))); })[0] || used[0] || null;
  }

  // The folder to use: the one used before if it still takes files, else the
  // first that does, or null. Null too when the one used before is full: in
  // another folder the user would find an empty library and a new token.
  // `tried` collects every result.
  function dataDir(tried) {
    var used = usedDir();
    var chosen = null;
    var full = false;
    dataDirs.forEach(function (dir) {
      var problem = refusal(dir);
      tried.push(dir + ': ' + (problem || 'ok'));
      if (!problem && (!chosen || dir === used)) chosen = dir;
      if (problem === 'ENOSPC' && dir === used) full = true;
    });
    if (full) chosen = null;
    dataDirs.forEach(function (dir) {
      try { if (dir !== chosen) fs.rmdirSync(dir); } catch (_) { /* not empty, or not there */ }
    });
    return chosen;
  }

  // Run `file --version`: done(problem, version).
  function tryRun(file, dir, done) {
    try {
      childProcess.execFile(file, ['--version'], { timeout: 20000, env: environment(dir) }, function (e, out, err) {
        if (!e) return done(null, String(out).trim());
        done(e.signal || (typeof e.code === 'string' ? e.code : 'exit ' + e.code + ' ' + String(err).trim().slice(0, 200)));
      });
    } catch (e) { // Node 0.12 throws some spawn errors
      done(e.code || String(e));
    }
  }

  // Whether the server in `file` looks names up on this TV: done(grade, words),
  // 2 when it does, 1 when it seems to, 0 when not. Its client asks for a page,
  // and an answer or a refused connection means that it found the name. So does
  // giving up by itself: a lookup that hangs would keep it from ending.
  function tryNames(file, dir, done) {
    try {
      childProcess.execFile(file, ['status', '--server', NAMED], { timeout: 8000, env: environment(dir) }, function (e, _, err) {
        var said = String(err).split('\n')[0].replace(/^\w+: (cannot reach .*? at \S+: )?/, '').slice(0, 200);
        if (!e || /^\d{3} |tcp connect error/.test(said)) return done(2, 'ok');
        if (e.killed) return done(0, 'no answer');
        if (e.signal || !said || /dns error/.test(said)) return done(0, said || e.signal || 'exit ' + e.code);
        done(1, 'seem ok, ' + said);
      });
    } catch (e) { // Node 0.12 throws some spawn errors
      done(0, e.code || String(e));
    }
  }

  function makeExecutable(file) {
    try { fs.chmodSync(file, 493); } catch (_) { /* tried as it is */ } // 0755
  }

  function copy(from, to) {
    var buffer = fs.readFileSync(from);
    try {
      if (fs.readFileSync(to).equals(buffer)) return;
    } catch (_) { /* no copy yet */ }
    try {
      fs.writeFileSync(to + '.new', buffer);
      makeExecutable(to + '.new');
      fs.renameSync(to + '.new', to);
    } catch (e) {
      remove(to + '.new'); // half a copy would fill the folder
      throw e;
    }
  }

  // An executable that runs, where the TV lets it: in the app's own folder, else
  // a copy in a data folder. Of two that run, the one that looks names up; when
  // neither does, as without a network, the one that did before, else the first.
  // With `all`, both are tried even if the first is good. done(file, version),
  // or done(null).
  function executable(dir, tried, all, done) {
    var memory = path.join(dir, 'finds-names');
    var before = read(memory);
    var shipped = PROGRAMS.slice().sort(function (a, b) {
      return (b === before) - (a === before) || PROGRAMS.indexOf(a) - PROGRAMS.indexOf(b);
    }).map(function (name) {
      return path.join(packageDir, 'bin', name);
    }).filter(fs.existsSync);
    var places = shipped.map(function (file) { return { file: file }; });
    var folders = dataDirs.slice();
    var best = null;

    function finish() {
      if (!best) return done(null);
      // Copies are large, and /tmp may be memory.
      dataDirs.forEach(function (d) {
        PROGRAMS.forEach(function (name) {
          if (path.join(d, name) !== best.file) remove(path.join(d, name));
        });
      });
      var name = path.basename(best.file);
      try {
        if (best.grade && name !== before) fs.writeFileSync(memory, name);
      } catch (_) { /* it is asked again next time */ }
      done(best.file, best.version);
    }

    (function next() {
      while (!places.length && !best && folders.length) {
        var d = folders.shift();
        if (!refusal(d)) {
          places = shipped.map(function (from) { return { file: path.join(d, path.basename(from)), from: from }; });
        }
      }
      var place = places.shift();
      if (!place) return finish();
      var file = place.file;
      try {
        if (place.from) copy(place.from, file); else makeExecutable(file);
      } catch (e) {
        tried.push(file + ': copy ' + (e.code || e));
        return next();
      }
      tryRun(file, dir, function (problem, version) {
        if (problem) {
          tried.push(file + ': ' + problem);
          if (place.from) remove(file);
          return next();
        }
        var began = Date.now();
        tryNames(file, dir, function (grade, words) {
          tried.push(file + ': ok, names ' + words + ', ' + (Date.now() - began) + ' ms');
          if (!best || grade > best.grade) best = { file: file, version: version, grade: grade };
          if (grade === 2 && !all) places = [];
          next();
        });
      });
    })();
  }

  // The name of this package, as "1.7.0 (0123456789ab)", like `seedpipe --version`.
  function build() {
    var json = readJson(path.join(packageDir, 'build.json')) || {};
    return json.version + ' (' + json.build + ')';
  }

  function newToken() {
    var bytes = crypto.randomBytes(8);
    var token = '';
    for (var i = 0; i < 8; i++) token += (i === 4 ? '-' : '') + ALPHABET.charAt(bytes[i] & 31);
    return token;
  }

  // Up to 1.7.0 these settings turned UPnP and NAT-PMP off. What they say is fixed
  // in the web console, so an update takes it out: both are then on, as on Android
  // TV, and can be switched off there.
  function unlock(file, config) {
    if (!('no_upnp' in config || 'no_natpmp' in config)) return;
    delete config.no_upnp;
    delete config.no_natpmp;
    try {
      writePrivate(file, JSON.stringify(config, null, 2) + '\n');
    } catch (_) {
      remove(file + '.new'); // the old settings do as well, until the next start
    }
  }

  // The server's settings, made at the first start and kept after that.
  function settings(dir, create) {
    var file = path.join(dir, 'config.json');
    var config = readJson(file);
    if (config && config.token) {
      if (create) unlock(file, config);
      return config;
    }
    if (!create) return null;
    config = {
      listen: '0.0.0.0:' + port,
      lan_control: true,
      web_ui: true,
      token: newToken(),
      // Lampa's page on the TV has an origin of its own.
      cors_origins: ['*'],
      state_dir: path.join(dir, 'state'),
      profile: 'tv',
      cache_burst: 'off',
      // The server refuses DLNA to its own device, so it is no use to this TV,
      // and it shows the library to the whole network without a token.
      dlna: false
    };
    writePrivate(file, JSON.stringify(config, null, 2) + '\n');
    return config;
  }

  // --- The running server --------------------------------------------------

  // done(problem, status code, body)
  function call(method, target, token, done) {
    var finished = false;
    function finish(problem, code, body) {
      if (finished) return;
      finished = true;
      done(problem, code, body);
    }
    var request = http.request({
      host: '127.0.0.1',
      port: port,
      method: method,
      path: target,
      agent: false,
      headers: { 'X-Seedpipe-Token': token || '', 'Content-Length': 0 }
    }, function (response) {
      var body = '';
      response.setEncoding('utf8');
      response.on('data', function (part) { body += part; });
      response.on('end', function () { finish(null, response.statusCode, body); });
      response.on('error', function (e) { finish(e.code || String(e)); });
    });
    request.setTimeout(5000, function () {
      finish('ETIMEDOUT');
      request.abort();
    });
    request.on('error', function (e) { finish(e.code || String(e)); });
    request.end();
  }

  function parse(body) {
    try { return JSON.parse(body); } catch (_) { return null; }
  }

  // The process of the last start, if it is still there.
  function alive(run) {
    if (!run || !run.pid || run.boot !== bootId()) return false;
    var command = read('/proc/' + run.pid + '/cmdline');
    if (command !== null) return command.indexOf('seedpipe') !== -1 && command.indexOf('--config') !== -1;
    try {
      process.kill(run.pid, 0);
      return true;
    } catch (e) {
      return e.code === 'EPERM';
    }
  }

  function memoryMb(run) {
    var match = /VmRSS:\s*(\d+)/.exec((run && read('/proc/' + run.pid + '/status')) || '');
    return match ? Math.round(match[1] / 1024) : null;
  }

  // The TV's addresses in the home network. First the one of the interface with
  // the default route: the QR code leads to it, and a cable without a network
  // has an address too.
  function lanAddresses() {
    var found = [];
    var all = {};
    try { all = os.networkInterfaces(); } catch (_) { /* not for this app */ }
    var out = (/^(\S+)\t0{8}\t/m.exec(read('/proc/net/route') || '') || [])[1];
    Object.keys(all).sort(function (a, b) { return (b === out) - (a === out); }).forEach(function (name) {
      all[name].forEach(function (a) {
        if (!a.internal && (a.family === 'IPv4' || a.family === 4)) found.push(a.address);
      });
    });
    return found;
  }

  // Starts a long log over, with the old one beside it. A running server goes on
  // in the same file: it only ever appends.
  function trimLog(dir) {
    var log = path.join(dir, 'seedpipe.log');
    try {
      if (fs.statSync(log).size <= LOG_LIMIT) return;
      try {
        fs.writeFileSync(log + '.old', fs.readFileSync(log), { mode: 384 }); // 0600
      } catch (_) { /* a full TV: better none than no room for the library */ }
      fs.truncateSync(log, 0);
    } catch (_) { /* no log yet */ }
  }

  // The log's last lines, without what is nobody else's business: people post
  // photos of them. A line that came back, but for its time and its stream (a player
  // that tries again is a new one), is there once, where it was last, with how
  // many times.
  function logTail(dir, lines, token) {
    var text = read(path.join(dir, 'seedpipe.log')) || '';
    if (token) text = text.split(token).join('XXXX-XXXX');
    var last = [];
    var seen = Object.create(null);
    text.trim().split('\n').reverse().forEach(function (line) {
      var key = line.replace(/^\d{4}-\S+Z\s+/, '').replace(/ retry_in=\S+| stream=\d+/g, '');
      if (seen[key]) {
        seen[key].times += 1;
      } else if (last.length < lines) {
        seen[key] = { line: line, times: 1 };
        last.unshift(seen[key]);
      }
    });
    return anonymous(last.map(function (entry) {
      return (entry.times > 1 ? '(' + entry.times + ' times) ' : '') + entry.line;
    }).join('\n'));
  }

  // `state` is stopped, starting, running, stuck (its process does not
  // answer), crashed (it went away by itself) or foreign (another server has
  // the port).
  function status(done) {
    look(function (answer) {
      if (starting && /stopped|crashed/.test(answer.state)) answer = { state: 'starting', port: port };
      done(answer);
    });
  }

  // The same, blind to a start that is still looking for an executable.
  function look(done) {
    var dir = usedDir();
    var config = dir && settings(dir, false);
    var run = dir && readJson(runFile(dir));
    call('GET', '/api/v1/status', config && config.token, function (problem, code, body) {
      var answer = { port: port, dataDir: dir };
      if (!problem && code === 200 && config) {
        trimLog(dir);
        answer.state = 'running';
        answer.token = config.token;
        answer.lan = lanAddresses();
        answer.memoryMb = alive(run) ? memoryMb(run) : null;
        answer.server = parse(body);
        // Started by another package: the app was updated since.
        answer.outdated = !!(run && run.build !== build());
        return call('GET', '/api/v1/access/requests', config.token, function (problem, code, body) {
          answer.requests = (!problem && code === 200 && parse(body)) || [];
          done(answer);
        });
      }
      if (!problem) {
        answer.state = 'foreign';
      } else if (alive(run)) {
        var age = Date.now() / 1000 - run.at;
        answer.state = age >= 0 && age < START_SECS ? 'starting' : 'stuck';
      } else if (run && run.boot === bootId()) {
        answer.state = 'crashed';
        answer.log = logTail(dir, 3, config && config.token);
      } else {
        answer.state = 'stopped';
      }
      done(answer);
    });
  }

  function start(done) {
    if (starting) return done({ state: 'starting' });
    starting = true;
    function finish(answer) {
      starting = false;
      if (answer.state === 'failed' && /ENOSPC|No space left/.test(answer.detail)) answer.error = 'full';
      done(answer);
    }
    function fail(error, tried) {
      finish({ state: 'failed', error: error, detail: (tried || []).join('\n') });
    }
    look(function (now) {
      if (now.outdated) {
        return stop(function (stopped) {
          starting = false;
          if (stopped.state === 'stopped') start(done); else done(stopped);
        });
      }
      if (now.state !== 'stopped' && now.state !== 'crashed') return finish(now);
      var tried = [];
      var dir = dataDir(tried);
      if (!dir) return fail('no-folder', tried);
      tried = [];
      executable(dir, tried, false, function (file, version) {
        if (!file) return fail(/ENOEXEC|SIGILL/.test(tried.join()) ? 'no-cpu' : 'no-exec', tried);
        try {
          launch(dir, file, version, now.state === 'crashed', finish);
        } catch (e) {
          fail('launch', [String(e)]);
        }
      });
    });
  }

  function launch(dir, file, version, crashed, done) {
    var config = settings(dir, true);
    if (!fs.existsSync(config.state_dir)) fs.mkdirSync(config.state_dir, 448); // 0700
    var log = path.join(dir, 'seedpipe.log');
    trimLog(dir);
    // What another folder tells about its last start is over.
    dataDirs.forEach(function (other) { remove(runFile(other)); });
    var out = fs.openSync(log, 'a', 384); // 0600
    if (crashed) fs.writeSync(out, '--- the server had gone away by itself\n');
    fs.writeSync(out, '--- start: ' + version + ', ' + new Date().toISOString() + '\n');
    var shell;
    try {
      shell = childProcess.spawn('/bin/sh', ['-c', LAUNCH, file, path.join(dir, 'config.json'), log, __filename], {
        cwd: dir,
        detached: true, // a session of its own
        env: environment(dir),
        stdio: ['ignore', 'pipe', out]
      });
    } finally {
      fs.closeSync(out);
    }
    var over = false;
    function finish(answer) {
      if (over) return;
      over = true;
      done(answer);
    }
    function failed(detail) {
      remove(runFile(dir));
      finish({ state: 'failed', error: 'launch', detail: detail });
    }
    var printed = '';
    shell.on('error', function (e) { failed('/bin/sh: ' + (e.code || e)); });
    shell.stdout.on('data', function (part) { printed += part; });
    shell.on('close', function () {
      if (over) return;
      var run = {
        pid: parseInt(printed, 10),
        boot: bootId(),
        at: Math.round(Date.now() / 1000),
        file: file,
        version: version,
        build: build()
      };
      if (!run.pid) return failed(logTail(dir, 3, config.token));
      try {
        writePrivate(runFile(dir), JSON.stringify(run) + '\n');
      } catch (e) {
        try { process.kill(run.pid, 'SIGTERM'); } catch (_) { /* gone */ }
        return failed(String(e));
      }
      // Long enough to see a refused option or a taken port.
      setTimeout(function () {
        if (alive(run)) finish({ state: 'starting', crashed: crashed });
        else failed(logTail(dir, 3, config.token));
      }, 1500);
    });
  }

  function stop(done) {
    var dir = usedDir();
    var config = dir && settings(dir, false);
    var run = dir && readJson(runFile(dir));
    // Not the clock, which the TV may set meanwhile.
    var began = process.uptime();
    var killed = false;

    function signal(name) {
      if (!alive(run)) return;
      try { process.kill(run.pid, name); } catch (_) { /* gone, or not ours */ }
    }

    function check() {
      call('GET', '/healthz', '', function (problem) {
        if (problem && problem !== 'ETIMEDOUT' && !alive(run)) {
          if (dir) remove(runFile(dir));
          return done({ state: 'stopped' });
        }
        // The server may take 5 seconds to stop, and the app waits 40.
        var waited = process.uptime() - began;
        if (waited > 25) return done({ state: 'stuck', error: 'stop' });
        if (waited > 15 && !killed) {
          killed = true;
          signal('SIGKILL');
        }
        setTimeout(check, 1000);
      });
    }

    call('POST', '/api/v1/shutdown', config && config.token, function (problem, code) {
      if (!problem && code !== 202 && !alive(run)) return done({ state: 'foreign', error: 'foreign' });
      if (problem || code !== 202) signal('SIGTERM');
      check();
    });
  }

  // Let the app with this access request in, or refuse it.
  function answer(id, allow, done) {
    var dir = usedDir();
    var config = dir && settings(dir, false);
    var target = '/api/v1/access/requests/' + encodeURIComponent(String(id));
    call(allow ? 'POST' : 'DELETE', allow ? target + '/allow' : target, config && config.token, function (problem, code) {
      done(!problem && code === 204 ? {} : { error: problem || 'HTTP ' + code });
    });
  }

  // What signs one phone in to the web console: done({ code, url, qr }), with
  // the QR code's rows, or without them when no phone could use it. The code
  // works once and for five minutes, and a new one ends the one before. The
  // token stays out of it: people post photos of this screen.
  function pair(done) {
    var dir = usedDir();
    var config = dir && settings(dir, false);
    var address = lanAddresses()[0];
    if (!config || !address || config.web_ui === false) return done({});
    call('POST', '/api/v1/pairing', config.token, function (problem, status, body) {
      var issued = !problem && status === 201 && parse(body);
      if (!issued || !issued.code) return done({ detail: problem || 'HTTP ' + status });
      // Behind the #, which browsers do not send.
      var url = 'http://' + address + ':' + port + '/ui#code=' + issued.code;
      done({ code: issued.code, url: url, qr: qr(url) });
    });
  }

  // --- The report a tester sends back --------------------------------------

  function firstLine(file, name) {
    var match = new RegExp('^' + name + '\\s*:\\s*(.*)$', 'm').exec(read(file) || '');
    return match ? match[1].trim() : '?';
  }

  // The report goes to a public forum: take out what tells the torrents and
  // every address that is not of a home network.
  function anonymous(text) {
    return text
      .replace(/\btorrent=.*?(?= [a-z_]+=|$)/gm, 'torrent=…')
      .replace(/\b[0-9a-f]{40}\b/gi, '…')
      .replace(/\b\d{1,3}(\.\d{1,3}){3}\b/g, function (address) {
        return /^(0|10|127|169\.254|192\.168|172\.(1[6-9]|2\d|3[01]))\./.test(address) ? address : 'x.x.x.x';
      })
      .replace(/\b[0-9a-f]{1,4}(:[0-9a-f]{0,4}){3,7}/gi, 'x:x');
  }

  // done(text), after `millis` at the latest.
  function limited(millis, run, done) {
    var over = false;
    function finish(text) {
      if (over) return;
      over = true;
      clearTimeout(timer);
      done(text);
    }
    var timer = setTimeout(function () { finish('no answer'); }, millis);
    try { run(finish); } catch (e) { finish(String(e)); }
  }

  // The server's counters, without those still at zero: how many peers it
  // found and reached, and what a stream did. They name no torrent.
  function readCounters(token, done) {
    call('GET', '/metrics', token, function (problem, code, body) {
      if (problem || code !== 200) return done(problem || 'HTTP ' + code);
      done(body.split('\n').filter(function (line) {
        return COUNTERS.test(line) && !/ 0(\.0*)?$/.test(line);
      }).map(function (line) {
        return line.replace('seedpipe_', '');
      }).join('; ') || 'all zero');
    });
  }

  // done({ text, file }): what there is to know about this TV and the server,
  // also saved next to its data.
  function report(tv, done) {
    var dirs = [];
    var writable = dataDir(dirs);
    var dir = usedDir() || writable;
    var config = dir && settings(dir, false);
    var token = config && config.token;
    var run = dir && readJson(runFile(dir));
    var tried = [];
    var found = {};

    var steps = [
      function (next) { status(function (now) { found.now = now; next(); }); },
      function (next) { readCounters(token, function (counters) { found.counters = counters; next(); }); },
      function (next) {
        executable(dir || '/', tried, true, function (file, version) { found.version = version; next(); });
      },
      function (next) {
        limited(5000, function (say) {
          childProcess.execFile('uname', ['-m'], function (e, out) { say(e ? '?' : String(out).trim()); });
        }, function (result) { found.machine = result; next(); });
      },
      // By Node, not by the server: it can differ, so see dht_nodes too.
      function (next) { netcheck(function (lines) { found.net = lines; next(); }); }
    ];
    (function step() {
      var next = steps.shift();
      if (next) return next(step);
      var text;
      try { text = describe(); } catch (e) { text = (e.stack || e) + '\n' + dirs.concat(tried).join('\n') + '\n'; }
      if (token) text = text.split(token).join('XXXX-XXXX');
      var saved = writable && path.join(writable, 'report.txt');
      try { if (saved) fs.writeFileSync(saved, text); } catch (_) { saved = null; }
      done({ text: text, file: saved });
    })();

    function describe() {
      var lines = [];
      function add(title, value) { lines.push(title + ': ' + value); }
      var resolv = read('/etc/resolv.conf');
      var server = found.now.server;

      add('Seedpipe', (found.version || 'does not run') + ', webOS package ' + build());
      add('TV', tv || '?');
      add('System', os.type() + ' ' + os.release() + ' ' + found.machine + ', node ' + process.version + ' ' +
        process.arch + ', uid ' + process.getuid() + ' gid ' + process.getgid() + ', boot id ' + (bootId() ? 'ok' : 'missing'));
      add('CPU', firstLine('/proc/cpuinfo', '(?:model name|Processor)') + ' x' + (os.cpus() || []).length + ', ' +
        firstLine('/proc/cpuinfo', 'Features'));
      add('RAM', firstLine('/proc/meminfo', 'MemTotal') + ', available ' + firstLine('/proc/meminfo', 'MemAvailable') +
        ', swap ' + firstLine('/proc/meminfo', 'SwapTotal'));
      add('Folders', '\n  ' + dirs.join('\n  '));
      add('Mounts', '\n  ' + (read('/proc/mounts') || '').split('\n').filter(function (line) {
        return / \/(media\/\S*|tmp|var) /.test(line);
      }).join('\n  '));
      add('Runs from', '\n  ' + tried.join('\n  '));
      add('Libraries', list('/lib').concat(list('/lib64')).filter(function (name) {
        return /^ld-/.test(name);
      }).join(', ') + ', float ' + ((process.config || {}).variables || {}).arm_float_abi);
      add('Network', anonymous([
        'address ' + (lanAddresses().join(', ') || 'none') + ', resolv.conf ' + (resolv === null ? 'missing' :
          (resolv.match(/^nameserver.*$/mg) || ['without servers']).join(', ')) + ', nscd ' +
          (fs.existsSync('/var/run/nscd/socket') ? 'yes' : 'no')
      ].concat(found.net).join('\n  ')));
      add('State', found.now.state);
      if (alive(run)) {
        var proc = '/proc/' + run.pid + '/';
        add('Process', 'webOS package ' + run.build + ', ' + run.file + ', memory ' + firstLine(proc + 'status', 'VmRSS') + ', most ' + firstLine(proc + 'status', 'VmHWM') +
          ', oom ' + (read(proc + 'oom_score_adj') || '?').trim() + ', up ' + Math.round(Date.now() / 1000 - run.at) + ' s');
      }
      if (server) {
        add('Server', server.version + ', peer port ' + server.network.bt_port +
          (server.network.bt_port_error ? ' (' + server.network.bt_port_error + ')' : '') +
          ', library ' + server.persistence.status);
        add('Counters', found.counters);
      }
      add('Log', dir ? '\n' + logTail(dir, 25, token) : 'none');
      return lines.join('\n') + '\n';
    }
  }

  return { start: start, stop: stop, status: status, answer: answer, pair: pair, report: report };
};
