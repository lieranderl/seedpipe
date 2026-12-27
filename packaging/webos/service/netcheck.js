// The report's look at the network, for a server that finds no peers: whether
// names are looked up, by whom, and whether packets come back.
// ES5 and Node 0.12 only: the TVs up to webOS 4 have nothing newer.
'use strict';

var dgram = require('dgram');
var dns = require('dns');
var fs = require('fs');
var net = require('net');

var WAIT = 6000;
var NAMES = ['dht.transmissionbt.com', 'router.bittorrent.com'];
var DHT = [['dht.transmissionbt.com', 6881], ['router.bittorrent.com', 6881], ['dht.libtorrent.org', 25401]];
var TRACKER = ['tracker.opentrackr.org', 1337];

function bytes(text) {
  return Buffer.alloc ? Buffer.from(text, 'binary') : new Buffer(text, 'binary');
}

// run(say) says how it went: done('answer, 12 ms'), or done('no answer').
function timed(run, done) {
  var began = Date.now();
  var over = false;
  function finish(text) {
    if (over) return;
    over = true;
    clearTimeout(timer);
    done(text);
  }
  function say(text) { finish(text + ', ' + (Date.now() - began) + ' ms'); }
  var timer = setTimeout(function () { finish('no answer'); }, WAIT);
  try { run(say); } catch (e) { finish(e.code || String(e)); }
}

// Every run(done) at once; done(their results, in order).
function all(runs, done) {
  var results = [];
  var left = runs.length;
  if (!left) return done(results);
  runs.forEach(function (run, i) {
    run(function (result) {
      results[i] = result;
      left -= 1;
      if (!left) done(results);
    });
  });
}

function question(id, name, type) {
  return bytes('\0' + String.fromCharCode(id) + '\x01\0\0\x01\0\0\0\0\0\0' + name.split('.').map(function (part) {
    return String.fromCharCode(part.length) + part;
  }).join('') + '\0\0' + String.fromCharCode(type) + '\0\x01');
}

// Asks `server` as a static program does: for both kinds of address at once,
// from one socket. Such a program fails when either stays without an answer.
function askBoth(server, name, done) {
  var socket = dgram.createSocket('udp4');
  var answers = {};
  function part(id) {
    return function (done) {
      timed(function (say) { answers[id] = say; }, done);
    };
  }
  socket.on('error', function (e) { [1, 28].forEach(function (id) { answers[id](e.code || String(e)); }); });
  socket.on('message', function (message) {
    var say = answers[message[1]];
    if (say) say('code ' + (message[3] & 15) + ' with ' + message[7]);
  });
  all([part(1), part(28)], function (results) {
    socket.close();
    done(server + ': A ' + results[0] + '; AAAA ' + results[1]);
  });
  [1, 28].forEach(function (type) {
    var packet = question(type, name, type);
    socket.send(packet, 0, packet.length, 53, server, function (e) { if (e) answers[type](e.code || String(e)); });
  });
}

function pingDht(host, port, done) {
  var socket = dgram.createSocket('udp4');
  var packet = bytes('d1:ad2:id20:abcdefghij0123456789e1:q4:ping1:t2:aa1:y1:qe');
  timed(function (say) {
    socket.on('error', function (e) { say(e.code || String(e)); });
    socket.on('message', function () { say('answer'); });
    socket.send(packet, 0, packet.length, port, host, function (e) { if (e) say(e.code || String(e)); });
  }, function (result) {
    socket.close();
    done(host + ' ' + result);
  });
}

function connect(host, port, done) {
  var socket;
  timed(function (say) {
    socket = net.connect({ host: host, port: port }, function () { say('open'); });
    socket.on('error', function (e) { say(e.code || String(e)); });
  }, function (result) {
    if (socket) socket.destroy();
    done(host + ' ' + result);
  });
}

// The IPv4 addresses something listens on for port 53.
function listeners() {
  try {
    return fs.readFileSync('/proc/net/udp', 'utf8').split('\n').map(function (line) {
      var match = /^\s*\d+: ([0-9A-F]{8}):0035 /.exec(line);
      return match && match[1].match(/../g).reverse().map(function (hex) { return parseInt(hex, 16); }).join('.');
    }).filter(Boolean).join(', ') || 'none seen';
  } catch (e) {
    return e.code || String(e);
  }
}

// done(lines)
module.exports = function (done) {
  var servers = [];
  try { servers = dns.getServers(); } catch (_) { /* said below */ }
  var asked = servers.concat('127.0.0.1').filter(function (server, i, list) {
    return net.isIP(server) === 4 && list.indexOf(server) === i;
  }).slice(0, 4);
  all([
    function (done) {
      all(NAMES.map(function (name) {
        return function (done) {
          timed(function (say) {
            dns.lookup(name, function (e, address) { say(e ? e.code : address); });
          }, function (result) { done(name + ' ' + result); });
        };
      }), done);
    },
    function (done) {
      all(asked.map(function (server) { return askBoth.bind(null, server, NAMES[0]); }), done);
    },
    function (done) {
      all(DHT.map(function (node) { return pingDht.bind(null, node[0], node[1]); }), done);
    },
    connect.bind(null, TRACKER[0], TRACKER[1])
  ], function (results) {
    done([
      'names by the TV: ' + results[0].join('; '),
      'name servers: ' + (servers.join(', ') || 'none') + '; listening on port 53: ' + listeners(),
      'asked directly: ' + results[1].join('; '),
      'UDP out, DHT: ' + results[2].join('; '),
      'TCP out: ' + results[3]
    ]);
  });
};
