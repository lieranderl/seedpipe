// Stands in for the TV's `webos-service` module: calls come in on stdin and
// answers leave on stdout, one JSON a line. Like the real one it ends the
// process after five seconds without an unanswered call.
'use strict';

var methods = {};
var open = 0;
var timer = null;

function idle() {
  clearTimeout(timer);
  if (!open) timer = setTimeout(function () { process.exit(0); }, 5000);
}

function handle(line) {
  var call = JSON.parse(line);
  open++;
  clearTimeout(timer);
  methods[call.method]({
    payload: call.payload,
    respond: function (answer) {
      process.stdout.write(JSON.stringify({ id: call.id, answer: answer }) + '\n');
      open--;
      idle();
    }
  });
}

module.exports = function Service() {
  this.register = function (name, run) { methods[name] = run; };
  var rest = '';
  process.stdin.setEncoding('utf8');
  process.stdin.on('data', function (part) {
    var lines = (rest + part).split('\n');
    rest = lines.pop();
    lines.forEach(handle);
  });
  idle();
};
