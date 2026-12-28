#!/usr/bin/env node
// A stand-in for the TV, to try the app on a computer: serves the page with a
// Luna bridge and runs the service as webOS does, started by a call and gone
// five idle seconds later.
//
//   packaging/webos/test/tv.js APP_DIR SERVICE_DIR    then open the address it prints
//
// APP_DIR is the package's: build.sh adds qr.js to it. SERVICE_DIR needs
// bin/seedpipe: unpack the .ipk (`ar x`, then data.tar.gz), or put a build for
// this computer there. TV_NODE is the Node.js that runs the service; LG's older
// TVs have 0.12.2.
'use strict';

const { spawn } = require('child_process');
const fs = require('fs');
const http = require('http');
const path = require('path');

const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.png': 'image/png' };
const BRIDGE = `<script>
window.PalmServiceBridge = function () {
  var bridge = this;
  this.call = function (uri, parameters) {
    var xhr = new XMLHttpRequest();
    xhr.open('POST', '/luna?' + uri.replace('luna://', ''));
    xhr.onload = function () { bridge.onservicecallback(xhr.responseText); };
    xhr.send(parameters);
  };
};
</script>`;

function tv(app, service) {
  let running = null;
  let calls = 0;
  const waiting = new Map();

  function start() {
    const child = spawn(process.env.TV_NODE || process.execPath, ['service.js'], {
      cwd: service,
      env: { ...process.env, NODE_PATH: path.join(__dirname, 'modules') },
      stdio: ['pipe', 'pipe', 'inherit'],
    });
    let rest = '';
    child.stdout.on('data', (part) => {
      const lines = (rest + part).split('\n');
      rest = lines.pop();
      for (const line of lines) {
        const { id, answer } = JSON.parse(line);
        waiting.get(id)(answer);
        waiting.delete(id);
      }
    });
    child.on('exit', (code) => {
      running = null;
      if (code) for (const answer of waiting.values()) answer({ returnValue: false, errorText: `service exit ${code}` });
    });
    return child;
  }

  // Call one of the service's methods, as the page or a test.
  function call(method, payload = {}) {
    running ??= start();
    const id = ++calls;
    return new Promise((resolve) => {
      waiting.set(id, resolve);
      running.stdin.write(JSON.stringify({ id, method, payload }) + '\n');
    });
  }

  const server = http.createServer(async (request, response) => {
    if (request.url.startsWith('/luna?')) {
      let body = '';
      for await (const part of request) body += part;
      const [name, method] = request.url.slice(6).split('/');
      const answer = name === 'io.seedpipe.webos.service'
        ? await call(method, JSON.parse(body))
        : { returnValue: true, modelName: 'TEST', firmwareVersion: '0', sdkVersion: '0', boardType: 'PC' };
      return response.end(JSON.stringify(answer));
    }
    // The app's own files and no others, whatever is asked for.
    const file = fs.readdirSync(app).find((name) => '/' + name === (request.url === '/' ? '/index.html' : request.url));
    if (!file) return response.writeHead(404).end();
    let body = fs.readFileSync(path.join(app, file));
    if (file.endsWith('.html')) body = String(body).replace('<head>', '<head>' + BRIDGE);
    response.writeHead(200, { 'Content-Type': TYPES[path.extname(file)] || 'text/plain' }).end(body);
  });

  return { call, server, serviceRuns: () => running !== null };
}

module.exports = tv;

if (require.main === module) {
  const [app, service] = process.argv.slice(2).map((dir) => path.resolve(dir));
  if (!service) {
    console.error('Usage: tv.js APP_DIR SERVICE_DIR');
    process.exit(2);
  }
  const { server } = tv(app, service);
  server.listen(8099, '127.0.0.1', () => console.log('http://127.0.0.1:8099'));
}
