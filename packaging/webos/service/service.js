// The app's Luna service. webOS starts it for a call and stops it a few
// seconds after the last answer; the server is a process of its own and stays.
// ES5 and Node 0.12 only: the TVs up to webOS 4 have nothing newer.
'use strict';

var Service = require('webos-service');
var engine = require('./engine')({
  packageDir: __dirname,
  // Only the tests set it.
  dataDirs: process.env.SEEDPIPE_WEBOS_DIRS && process.env.SEEDPIPE_WEBOS_DIRS.split(':')
});

var service = new Service('io.seedpipe.webos.service');

function method(name, run) {
  service.register(name, function (message) {
    run(message.payload || {}, function (answer) {
      answer.returnValue = !answer.error;
      message.respond(answer);
    });
  });
}

method('start', function (_, done) { engine.start(done); });
method('stop', function (_, done) { engine.stop(done); });
method('status', function (_, done) { engine.status(done); });
method('answer', function (payload, done) { engine.answer(payload.id, payload.allow === true, done); });
method('pair', function (_, done) { engine.pair(done); });
method('report', function (payload, done) { engine.report(payload.tv, done); });
