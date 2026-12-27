#!/usr/bin/env node
// Which of the package's two servers the service starts, with shell scripts in
// their place. ES5, so that old Node.js versions can run it too:
//
//   packaging/webos/test/choose.js
'use strict';

var assert = require('assert');
var childProcess = require('child_process');
var fs = require('fs');
var os = require('os');
var path = require('path');
var service = path.join(__dirname, '..', 'service');

// What a server's client does when asked for a page of a named host.
var CLIENT = 'echo "seedpipe: cannot reach the daemon at http://x/: ';
var FINDS = CLIENT + 'tcp connect error: Connection refused (os error 111)" >&2; exit 69';
var ANSWERED = 'echo "seedpipe: 400 Bad Request: x" >&2; exit 1';
var SILENT = CLIENT + 'operation timed out" >&2; exit 69';
var FINDS_NOT = CLIENT + 'dns error: error resolving DNS: Try again" >&2; exit 69';
var CRASHES = 'kill -SEGV $$';

var root = fs.mkdtempSync ? fs.mkdtempSync(path.join(os.tmpdir(), 'seedpipe-choose-')) :
  path.join(os.tmpdir(), 'seedpipe-choose-' + process.pid);
var bin = path.join(root, 'package', 'bin');
var folders = [path.join(root, 'one'), path.join(root, 'two')];
childProcess.spawnSync('mkdir', ['-p', bin]);

var engine = require(path.join(service, 'engine.js'))({
  packageDir: path.join(root, 'package'), dataDirs: folders, port: 7399
});

function server(name, client, inPackage) {
  fs.writeFileSync(path.join(bin, name), [
    '#!/bin/sh',
    inPackage === false ? 'case "$0" in */package/*) echo no >&2; exit 126;; esac' : '',
    'case "$1" in',
    '--version) echo "seedpipe 0";;',
    'status) ' + client + ';;',
    'serve) while :; do sleep 1; done;;',
    'esac', ''
  ].join('\n'));
}

function copies() {
  return folders.reduce(function (all, dir) {
    return all.concat(['seedpipe', 'seedpipe-static'].map(function (name) {
      return path.join(dir, name);
    }).filter(fs.existsSync));
  }, []).map(function (file) { return path.relative(root, file); });
}

// [what, client of the first, client of the second, the one to start, the copies]
var CASES = [
  ['both good', ANSWERED, FINDS, 'package/bin/seedpipe'],
  ['only the second finds names', FINDS_NOT, FINDS, 'package/bin/seedpipe-static'],
  ['no network: the one that did before', FINDS_NOT, FINDS_NOT, 'package/bin/seedpipe-static'],
  ['the first is good again', FINDS, FINDS_NOT, 'package/bin/seedpipe'],
  ['the second only gets no answer', FINDS_NOT, SILENT, 'package/bin/seedpipe-static'],
  ['the first crashes', CRASHES, FINDS, 'package/bin/seedpipe-static'],
  ['only copies run', FINDS, FINDS, 'one/seedpipe-static', ['one/seedpipe-static']],
  ['only copies run, without a network', FINDS_NOT, FINDS_NOT, 'one/seedpipe-static', ['one/seedpipe-static']],
  ['copies are not needed any more', FINDS, FINDS_NOT, 'package/bin/seedpipe']
];

(function next() {
  var test = CASES.shift();
  if (!test) {
    childProcess.spawnSync('rm', ['-r', root]);
    console.log('ok');
    return;
  }
  console.log(test[0]);
  server('seedpipe', test[1], !test[4]);
  server('seedpipe-static', test[2], !test[4]);
  engine.start(function (answer) {
    assert.equal(answer.state, 'starting', JSON.stringify(answer));
    var run = JSON.parse(fs.readFileSync(path.join(folders[0], 'run.json'), 'utf8'));
    assert.equal(path.relative(root, run.file), test[3]);
    assert.deepEqual(copies(), test[4] || []);
    engine.stop(function (answer) {
      assert.equal(answer.state, 'stopped', JSON.stringify(answer));
      next();
    });
  });
  // The page may be opened again meanwhile.
  engine.status(function (answer) { assert.equal(answer.state, 'starting'); });
})();
