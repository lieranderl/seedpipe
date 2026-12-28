#!/usr/bin/env node
// The ways to donate in the LG and Samsung apps lead where the READMEs do, and
// each address fits the QR code that both apps draw:
//
//   packaging/webos/test/support.js
'use strict';

const assert = require('assert');
const fs = require('fs');
const path = require('path');
const root = path.join(__dirname, '../../..');
const read = (file) => fs.readFileSync(path.join(root, file), 'utf8');
const qr = require('../service/qr.js');

const crypto = 'https://github.com/lieranderl/seedpipe#support-the-project';
const readmes = ['README.md', 'README.ru.md'].map(read);
assert.ok(readmes[0].includes('\n## Support the project\n'), 'the heading that the crypto code opens');
for (const app of ['packaging/webos/app/app.js', 'packaging/tizen/app/Support.cs']) {
  const urls = read(app).match(/https:\/\/[^'"]+/g);
  assert.deepEqual([urls.length, urls.filter((url) => url === crypto).length], [3, 1], app);
  for (const url of urls) {
    assert.ok(url === crypto || readmes.every((readme) => readme.includes(`(${url})`)), `${app}: ${url}`);
    assert.equal(qr(url).length, 33, url);
  }
}
console.log('ok');
