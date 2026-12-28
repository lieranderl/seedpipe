// The app's only page: starts the server when opened, shows how it is and
// where to reach it. ES5, as webOS 3 and 4 need.
(function () {
  'use strict';

  var TEXT = {
    en: {
      checking: 'Checking…',
      stopped: 'Stopped',
      starting: 'Starting…',
      stopping: 'Stopping…',
      running: 'Running',
      crashed: 'The server went away by itself',
      crashedNote: 'The TV may have closed it to free memory.',
      crashedBefore: 'Last time the server went away by itself. The TV may have closed it to free memory.',
      stuck: 'The server does not answer',
      foreign: 'Another program uses port 7373',
      foreignNote: 'If this is an earlier installation of Seedpipe, unplug the TV for 10 seconds and open the app again.',
      failed: 'The server did not start',
      service: 'The TV did not start the app\'s service',
      'no-folder': 'The TV lets the app write to none of its folders.',
      full: 'The TV\'s storage is full. Delete apps you do not need, then start the server again.',
      forgets: 'The app can not keep its data on this TV: after it is switched off, the torrents and Lampa\'s access are gone. If the TV\'s storage is full, delete apps you do not need, then switch the TV off and on.',
      'no-exec': 'The TV does not let the app run the server.',
      'no-cpu': 'This TV\'s processor can not run the server.',
      launch: 'The server stopped right after its start.',
      start: 'Start',
      stop: 'Stop',
      report: 'Report',
      newCode: 'New code',
      scan: 'Point your phone\'s camera here to open the web console',
      codeNote: 'One-time code for one phone or computer. For another, select New code.',
      lampa: 'Plugin address for Lampa on this TV',
      lampaElse: 'If it does not work: ',
      console: 'Web console, from a phone or computer on the same network',
      noNetwork: 'no network',
      token: 'Token to sign in to the console',
      memory: 'Memory used by the server',
      megabytes: ' MB',
      here: 'this TV',
      ask: '{name} asks for access.\nFrom: {from}\nIt can then manage torrents and settings. Allow it only if you asked for it and it shows the number {code}.',
      allow: 'Allow',
      deny: 'Don\'t allow',
      hint: 'You can leave this app: the server goes on. After the TV was switched off, open the app again.',
      collecting: 'Collecting, up to a minute…',
      reportHint: 'Up and Down scroll, Back closes. Take a photo of every screen',
      reportFile: ', or copy the file ',
      support: 'Support Seedpipe',
      supportWhy: 'Seedpipe is free. Donations pay for development time and test devices.',
      supportScan: 'Open your phone camera and point it at the code.',
      yoomoney: 'Russian bank cards and ЮMoney wallets, in roubles.',
      kofi: 'Does not take Russian bank cards.',
      crypto: 'Crypto',
      cryptoHint: 'USDT, USDC or BTC. Opens the page with the addresses.',
      done: 'Done'
    },
    ru: {
      checking: 'Проверяем…',
      stopped: 'Остановлен',
      starting: 'Запускается…',
      stopping: 'Останавливается…',
      running: 'Работает',
      crashed: 'Сервер остановился сам',
      crashedNote: 'Возможно, телевизор закрыл его, чтобы освободить память.',
      crashedBefore: 'В прошлый раз сервер остановился сам. Возможно, телевизор закрыл его, чтобы освободить память.',
      stuck: 'Сервер не отвечает',
      foreign: 'Порт 7373 занят другой программой',
      foreignNote: 'Если это прежняя установка Seedpipe, выключите телевизор из розетки на 10 секунд и откройте приложение снова.',
      failed: 'Сервер не запустился',
      service: 'Телевизор не запустил службу приложения',
      'no-folder': 'Телевизор не даёт приложению записывать ни в одну из папок.',
      full: 'На телевизоре закончилось место. Удалите ненужные приложения и запустите сервер снова.',
      forgets: 'Приложение не может сохранить данные на этом телевизоре: после выключения торренты и доступ для Lampa пропадут. Если на телевизоре закончилось место, удалите ненужные приложения, затем выключите и включите телевизор.',
      'no-exec': 'Телевизор не даёт приложению запустить сервер.',
      'no-cpu': 'Процессор этого телевизора не может выполнять программу сервера.',
      launch: 'Сервер остановился сразу после запуска.',
      start: 'Запустить',
      stop: 'Остановить',
      report: 'Отчёт',
      newCode: 'Новый код',
      scan: 'Наведите камеру телефона: откроется веб-консоль',
      codeNote: 'Одноразовый код для одного телефона или компьютера. Для другого выберите «Новый код».',
      lampa: 'Адрес плагина для Lampa на этом телевизоре',
      lampaElse: 'Если не работает: ',
      console: 'Веб-консоль: откройте на телефоне или компьютере в той же сети',
      noNetwork: 'нет сети',
      token: 'Токен для входа в консоль',
      memory: 'Сервер занимает в памяти',
      megabytes: ' МБ',
      here: 'этот телевизор',
      ask: '{name} просит доступ.\nОткуда: {from}\nПриложение сможет управлять торрентами и настройками. Разрешайте, только если вы сами это начали и приложение показывает число {code}.',
      allow: 'Разрешить',
      deny: 'Не разрешать',
      hint: 'Приложение можно закрыть: сервер продолжит работать. После выключения телевизора откройте приложение снова.',
      collecting: 'Собираем, до минуты…',
      reportHint: 'Вверх и вниз — прокрутка, «Назад» — закрыть. Сфотографируйте все экраны',
      reportFile: ' или скопируйте файл ',
      support: 'Поддержать Seedpipe',
      supportWhy: 'Seedpipe бесплатен. Пожертвования идут на время разработки и тестовые устройства.',
      supportScan: 'Откройте камеру телефона и наведите её на код.',
      yoomoney: 'Карты российских банков и кошельки ЮMoney, в рублях.',
      kofi: 'Не принимает карты российских банков.',
      crypto: 'Криптовалюта',
      cryptoHint: 'USDT, USDC или BTC. Откроется страница с адресами.',
      done: 'Готово'
    }
  };
  var SERVICE = 'luna://io.seedpipe.webos.service/';
  var BACK = 461;
  var CODE_AGE = 270000; // milliseconds until a new code is asked for
  var CODE_LIFE = 295000; // the server takes one for five minutes

  var language = /^ru/i.test(navigator.language || '') ? 'ru' : 'en';
  var text = TEXT[language];
  // The ways to donate, as in the Android TV app: the likeliest to work for the
  // reader first. Crypto goes by the README: an installed app keeps what it was
  // built with, and a transfer to an address no longer in use is lost.
  var METHODS = [
    { name: 'Ko-fi', hint: text.kofi, url: 'https://ko-fi.com/Y7A52CL4UC' },
    { name: 'ЮMoney', hint: text.yoomoney, url: 'https://yoomoney.ru/fundraise/1M7MNPHO2G2.261217' },
    { name: text.crypto, hint: text.cryptoHint, url: 'https://github.com/lieranderl/seedpipe#support-the-project' }
  ];
  if (language === 'ru') METHODS.unshift(METHODS.splice(1, 1)[0]);
  var tv = '';
  var last = ''; // the state on the screen
  var busy = false; // a start or stop is under way
  var asking = false; // a status is
  var wanted = true; // until the Stop button
  var fresh = true; // just opened: start the server if it does not run
  var tries = 3; // the service may not be up yet when the page is
  var note = '';
  var request = null;
  var asked = 0; // when it came
  var running = false;
  var pair = null; // the code on the screen: when it came, and for which address
  var pairing = false; // one is being asked for
  var refused = 0; // when none came; the token is on the screen instead
  var bridges = [];

  function id(name) { return document.getElementById(name); }

  function show(name, visible) { id(name).hidden = !visible; }

  function say(name, value) {
    if (id(name).textContent !== value) id(name).textContent = value;
  }

  // --- The TV --------------------------------------------------------------

  function luna(uri, parameters, seconds, done) {
    var Bridge = window.WebOSServiceBridge || window.PalmServiceBridge;
    if (!Bridge) return done({ returnValue: false, errorText: 'no service bridge' });
    var bridge = new Bridge();
    var timer = setTimeout(function () { finish({ returnValue: false, errorText: 'no answer' }); }, seconds * 1000);
    bridges.push(bridge); // kept from the garbage collector until it answers
    function finish(answer) {
      if (bridges.indexOf(bridge) === -1) return;
      bridges.splice(bridges.indexOf(bridge), 1);
      clearTimeout(timer);
      done(answer);
    }
    bridge.onservicecallback = function (message) {
      var answer;
      try { answer = JSON.parse(message); } catch (e) { answer = { returnValue: false, errorText: String(message) }; }
      finish(answer);
    };
    bridge.call(uri, JSON.stringify(parameters));
  }

  function service(method, parameters, seconds, done) {
    luna(SERVICE + method, parameters, seconds, function (answer) {
      // An answer of the bus instead of the service has no state.
      if (!answer.state && answer.errorText) answer = { state: 'service', detail: answer.errorText };
      done(answer);
    });
  }

  // --- The page ------------------------------------------------------------

  function visibleButtons() {
    return [].filter.call(document.querySelectorAll('button'), function (button) {
      return button.offsetParent !== null && !button.disabled;
    });
  }

  function focusSomething() {
    // While a start or stop is under way a second OK must not press the next button.
    if (busy) return;
    var buttons = visibleButtons();
    if (!buttons.length || buttons.indexOf(document.activeElement) !== -1) return;
    // Never the Stop button: OK pressed once too often would stop the server.
    if (id('toggle').textContent === text.stop && !request) buttons[buttons.indexOf(id('toggle')) + 1].focus();
    else buttons[0].focus();
  }

  function draw(answer) {
    var state = answer.state;
    var changed = state !== last;
    last = state;
    running = state === 'running';
    var details = [];
    if (state === 'failed') details.push(text[answer.error] || answer.error);
    if (state === 'crashed') details.push(text.crashedNote);
    if (state === 'foreign') details.push(text.foreignNote);
    if (running && /^\/tmp\//.test(answer.dataDir)) details.push(text.forgets);
    else if (running && note) details.push(note);
    if (answer.detail) details.push(answer.detail);
    if (answer.log) details.push(answer.log);
    say('state', text[state] || state);
    say('note', details.join('\n'));
    if (running) {
      // 127.0.0.1 never changes, the router can give the TV another address.
      var plugin = ':' + answer.port + '/seedpipe.js';
      var lan = answer.lan && answer.lan[0];
      say('lampa', 'http://127.0.0.1' + plugin + (lan ? '\n' + text.lampaElse + 'http://' + lan + plugin : ''));
      say('console', (answer.lan || []).map(function (address) {
        return 'http://' + address + ':' + answer.port + '/ui';
      }).join('   ') || text.noNetwork);
      say('token', answer.token);
      say('memory', answer.memoryMb ? answer.memoryMb + text.megabytes : '?');
    }
    var first = running && answer.requests && answer.requests[0];
    // The number on the screen and the request the button answers must match,
    // so a new request takes the place of the old one as a whole.
    if ((first && first.id) !== (request && request.id)) {
      request = first || null;
      if (request) {
        // The name is only what the asker says; where it is, the server saw.
        var here = request.local || (answer.lan || []).indexOf(request.address) !== -1;
        var values = {
          name: request.name,
          from: [here ? text.here : request.address, request.origin].filter(Boolean).join(', '),
          code: request.code
        };
        asked = Date.now();
        say('ask', text.ask.replace(/\{(\w+)\}/g, function (_, key) { return values[key]; }));
      }
      show('request', !!request);
      show('support', !request);
      if (request) {
        closeSupport(); // Lampa does not wait long for an answer
        id('deny').focus();
      }
    }
    show('facts', running && !request);
    keepCode(running && answer.lan && answer.lan[0]);
    show('tokenLabel', !!refused);
    show('token', !!refused);
    say('toggle', running || state === 'stuck' ? text.stop : text.start);
    id('toggle').disabled = busy || state === 'starting' || state === 'stopping' || state === 'foreign' || state === 'checking';
    show('hint', running);
    if (changed && id('toggle').textContent === text.start && !id('toggle').disabled) id('toggle').focus();
    if (changed && running && !request) id('newCode').focus(); // harmless, and what a new user needs
    focusSomething();
  }

  // --- The code a phone signs in with ----------------------------------------

  // At every look at the server. `address`: the TV's own in the home network. A
  // server that was started again does not know the codes from before.
  function keepCode(address) {
    if (!address) refused = 0;
    dropCode(address);
    if (address && !(pair && recent(pair.at, CODE_AGE)) && !recent(refused, 10000)) askCode(address);
    show('newCode', !!address && !request);
  }

  // Off the screen with a code that no longer works, or leads elsewhere.
  function dropCode(address) {
    if (pair && !(pair.address === address && recent(pair.at, CODE_LIFE))) pair = null;
    show('pair', !!address && !request && !refused);
    showCode();
  }

  // Its place stays while one is asked for: the buttons are below it.
  function showCode() {
    id('pair').style.visibility = pair ? 'visible' : 'hidden';
  }

  // Less than `age` ago. The TV may set its clock back meanwhile.
  function recent(time, age) {
    var passed = Date.now() - time;
    return passed >= 0 && passed < age;
  }

  function askCode(address) {
    if (pairing) return;
    pairing = true;
    service('pair', {}, 20, function (answer) {
      pairing = false;
      if (!running) return;
      pair = answer.qr ? { address: address, at: Date.now() } : null;
      refused = pair ? 0 : Date.now();
      if (pair) {
        say('code', answer.code);
        paint('qr', answer.qr);
      }
      dropCode(address);
    });
  }

  function paint(canvas, rows) {
    var context = id(canvas).getContext('2d');
    var side = id(canvas).width;
    var size = side / (rows.length + 8); // of a square; four of them are the white margin
    context.fillStyle = '#fff';
    context.fillRect(0, 0, side, side);
    context.fillStyle = '#000';
    rows.forEach(function (row, y) {
      for (var x = 0; x < row.length; x++) {
        if (row.charAt(x) === '1') context.fillRect((x + 4) * size, (y + 4) * size, size, size);
      }
    });
  }

  function start() {
    busy = wanted = true;
    draw({ state: 'starting' });
    service('start', {}, 90, function (answer) {
      busy = false;
      if (answer.crashed) note = text.crashedBefore;
      // The next status would take a lost service's message off the screen.
      if (answer.state === 'service') answer = { state: 'failed', error: 'service', detail: answer.detail };
      draw(answer);
      if (answer.state !== 'failed') poll();
    });
  }

  function stop() {
    busy = true;
    wanted = false;
    note = '';
    draw({ state: 'stopping' });
    service('stop', {}, 40, function (answer) {
      busy = false;
      draw(answer);
    });
  }

  function poll() {
    if (busy || asking || document.hidden) return;
    asking = true;
    service('status', {}, 20, function (answer) {
      asking = false;
      if (busy) return;
      if (answer.state === 'service') {
        // Asked again after 2 seconds; said only when it stays so.
        if (tries > 0) tries -= 1; else draw(answer);
        return;
      }
      tries = 3;
      var starts = fresh && (answer.state === 'stopped' || answer.state === 'crashed' || answer.outdated);
      fresh = false;
      if (starts) start(); else draw(answer);
    });
  }

  function decide(allow) {
    if (!request) return;
    var answered = request.id;
    service('answer', { id: answered, allow: allow }, 20, poll);
  }

  // --- The report ----------------------------------------------------------

  // Whether a page on this TV gets through to the server, as Lampa must.
  function reach(done) {
    var xhr = new XMLHttpRequest();
    var over = false;
    function finish(result) {
      if (over) return;
      over = true;
      done(result);
    }
    xhr.open('GET', 'http://127.0.0.1:7373/api/v1/status');
    xhr.timeout = 5000;
    xhr.onload = function () { finish('HTTP ' + xhr.status); };
    xhr.onerror = function () { finish('no connection'); };
    xhr.ontimeout = function () { finish('no answer'); };
    xhr.send();
  }

  function report() {
    show('main', false);
    show('reportView', true);
    say('reportHint', text.collecting);
    say('reportText', '');
    reach(function (reached) {
      service('report', { tv: tv + ', page reaches server: ' + reached }, 90, function (answer) {
        say('reportHint', text.reportHint + (answer.file ? text.reportFile + answer.file : '') + '.');
        say('reportText', answer.text || (tv + '\n' + (answer.detail || JSON.stringify(answer))));
        id('reportText').scrollTop = 0;
      });
    });
  }

  function closeReport() {
    if (pair) dropCode(pair.address);
    show('reportView', false);
    show('main', true);
    id('report').focus();
    if (last !== 'failed') poll(); // the reason stays on the screen
  }

  // --- The ways to donate --------------------------------------------------

  var methods = METHODS.map(function (method) {
    var row = document.createElement('button');
    [method.name, method.hint].forEach(function (line) {
      row.appendChild(document.createElement('span')).textContent = line;
    });
    row.addEventListener('focus', function () { select(method); });
    return id('methods').appendChild(row);
  });

  // The code and the address together; Done leaves them as they are.
  function select(method) {
    methods.forEach(function (row, i) { row.className = METHODS[i] === method ? 'selected' : ''; });
    paint('supportQr', qr(method.url));
    say('supportAddress', method.url);
  }

  function support() {
    show('main', false);
    show('supportView', true);
    methods[0].focus();
  }

  function closeSupport() {
    if (id('supportView').hidden) return;
    show('supportView', false);
    show('main', true);
    id('support').focus();
  }

  // --- The remote ----------------------------------------------------------

  function leave() {
    var system = window.webOSSystem || window.PalmSystem;
    if (system && system.platformBack) system.platformBack();
    else window.close();
  }

  document.addEventListener('keydown', function (event) {
    var inReport = !id('reportView').hidden;
    var step = { 37: -1, 38: -1, 39: 1, 40: 1 }[event.keyCode];
    if ((event.keyCode === 13 || event.keyCode === BACK) && event.repeat) {
      event.preventDefault(); // OK or Back held too long is one press
    } else if (request && !inReport && recent(asked, 700)) {
      event.preventDefault(); // meant for what the request has just taken the place of
    } else if (event.keyCode === BACK) {
      event.preventDefault();
      if (inReport) closeReport(); else if (!id('supportView').hidden) closeSupport(); else leave();
    } else if (step && inReport) {
      event.preventDefault();
      id('reportText').scrollTop += step * 600;
    } else if (step) {
      event.preventDefault();
      var buttons = visibleButtons();
      var next = buttons[buttons.indexOf(document.activeElement) + step];
      if (next) next.focus();
    }
  });

  id('toggle').addEventListener('click', function () {
    if (id('toggle').textContent === text.stop) stop(); else start();
  });
  id('newCode').addEventListener('click', function () {
    pair = null;
    refused = 0;
    poll();
  });
  id('report').addEventListener('click', report);
  id('support').addEventListener('click', support);
  id('done').addEventListener('click', closeSupport);
  // A click beside the buttons keeps the focus, and with it the code.
  id('supportView').addEventListener('mousedown', function (event) {
    if (!visibleButtons().some(function (button) { return button.contains(event.target); })) event.preventDefault();
  });
  id('allow').addEventListener('click', function () { decide(true); });
  id('deny').addEventListener('click', function () { decide(false); });
  // The page can outlive the server: the TV may keep it over a night off. It can
  // also load before it is shown, and must then still start the server.
  document.addEventListener('visibilitychange', function () {
    fresh = wanted;
    pair = null; // it may have run out meanwhile
    showCode();
    closeSupport(); // the app opens on how the server is
    poll();
  });
  setInterval(function () {
    if (id('reportView').hidden && (running || last === 'stuck' || last === 'service' || id('toggle').disabled)) poll();
  }, 2000);

  document.documentElement.lang = language;
  ['allow', 'deny', 'report', 'newCode', 'scan', 'codeNote', 'hint', 'support', 'supportWhy', 'supportScan', 'done'].forEach(function (name) {
    say(name, text[name]);
  });
  say('supportTitle', text.support);
  say('lampaLabel', text.lampa);
  say('consoleLabel', text.console);
  say('tokenLabel', text.token);
  say('memoryLabel', text.memory);
  draw({ state: 'checking' });

  luna('luna://com.webos.service.tv.systemproperty/getSystemInfo', {
    keys: ['modelName', 'firmwareVersion', 'sdkVersion', 'boardType']
  }, 5, function (answer) {
    tv = answer.returnValue === false ? '?' :
      [answer.modelName, 'webOS ' + answer.sdkVersion, 'firmware ' + answer.firmwareVersion, answer.boardType].join(', ');
    tv += ', Chrome ' + ((/Chrom\w*\/([\d.]+)/.exec(navigator.userAgent) || [])[1] || '?') + ', page ' + location.protocol;
  });
  poll();
})();
