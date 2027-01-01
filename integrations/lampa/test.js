/*
 * Checks that seedpipe.js puts no torrent or server text into Lampa's markup
 * as markup. Runs the plugin against a stand-in for Lampa and jQuery whose
 * templates substitute as Lampa's do (String.replace on the raw HTML), with a
 * torrent whose names are hostile.
 *
 *     node integrations/lampa/test.js
 *
 * Plain Node, no packages.
 */
'use strict';

var assert = require('assert');
var fs = require('fs');
var path = require('path');
var vm = require('vm');

var SOURCE = fs.readFileSync(path.join(__dirname, 'seedpipe.js'), 'utf8');
var HOSTILE = '<img src=x onerror=alert(1)>$&';
/** The hostile name as markup that shows it: escaped, `$&` included (else it repeats the placeholder). */
var SHOWN = '&lt;img src=x onerror=alert(1)&gt;&#36;&amp;';

// ----------------------------------------------------------- the stand-in

/** Lampa's templates the plugin uses, as Lampa ships them. */
var TEMPLATES = {
    torrent_file: '<div class="torrent-file selector">\n    <div class="torrent-file__title">{title}<span class="exe">.{exe}</span></div>\n    <div class="torrent-file__size">{size}</div>\n</div>',
    // With data-image for the picture, as the checks look for live <img> tags.
    torrent_file_serial: '<div class="torrent-serial selector layer--visible layer--render">\n    <data-image data-src="{img}" class="torrent-serial__img" />\n    <div class="torrent-serial__content">\n        <div class="torrent-serial__body">\n            <div class="torrent-serial__title">{fname}</div>\n            <div class="torrent-serial__line"><span>#{torrent_serial_season} - <b>{season}</b></span><span>#{torrent_serial_date} - {air_date}</span></div>\n        </div>\n        <div class="torrent-serial__detail">\n            <div class="torrent-serial__size">{size}</div>\n            <div class="torrent-serial__exe">.{exe}</div>\n        </div>\n        <div class="torrent-serial__clear"></div>\n    </div>\n    <div class="torrent-serial__episode">{episode}</div>\n</div>',
    error: '<div class="error">\n    <div class="error__ico"></div>\n    <div class="error__body">\n        <div class="error__title">{title}</div>\n        <div class="error__text">{text}</div>\n    </div>\n</div>',
    selectbox_item: '<div class="selectbox-item selector">\n    <div class="selectbox-item__title">{title}</div>\n    <div class="selectbox-item__subtitle">{subtitle}</div>\n</div>',
    modal_loading: '<div class="modal-loading"></div>'
};

/** Every string that became markup, and every one shown as text. */
var markup = [];
var text = [];
/** The file list's rows, to select one. */
var rows = [];
var player = {};
/** The plugin's listeners: for a new position in Lampa's timeline, and by event of Lampa's player. */
var moved = null;
var playerEvents = {};
/** The same by event of its picture, and that picture's element. */
var videoEvents = {};
var screen = null;
var menuOpen = null;
var testButton = null;
var testField = null;
var prebufferParam = null;
/** What Lampa's loading screen was given as its text, in order. */
var loadingText = [];
// A number saved by an older plugin, which loading turns into its new key.
var store = { seedpipe_url: 'http://tv:7373', seedpipe_token: 'token', seedpipe_prebuffer: '10' };
var routes = {};

function element(html) {
    var el = {
        html: html || '',
        length: 0,
        handlers: {},
        /** What was appended inside it, with the selector of where. */
        held: [],
        append: function () { return el; },
        on: function (event, fn) { el.handlers[event] = fn; return el; },
        attr: function () { return el; },
        toggleClass: function () { return el; },
        toggle: function (shown) { el.shown = shown; return el; },
        // As in jQuery, a class the markup lacks finds nothing, and what is appended to that is lost.
        find: function (selector) {
            var found = element();
            if (selector.charAt(0) === '.' && el.html.indexOf('"' + selector.slice(1) + '"') >= 0) {
                found.length = 1;
                found.append = function (child) { el.held.push([selector, child]); return found; };
            }
            return found;
        },
        first: function () { return el; },
        before: function () { return el; },
        remove: function () { el.gone = true; return el; },
        text: function (value) {
            if (value === undefined) return '';
            el.shows = value;
            text.push(value);
            return el;
        }
    };
    return el;
}

/** Lampa.Template.get: values replaced into the raw HTML, as Lampa does. */
function template(name, vars) {
    var tpl = TEMPLATES[name];
    for (var n in vars) tpl = tpl.replace(new RegExp('{' + n + '}', 'g'), vars[n]);
    markup.push(tpl);
    var el = element(tpl);
    if (name === 'torrent_file' || name === 'torrent_file_serial') rows.push(el);
    return el;
}

/** Lampa.Select: the title as text, each item through a template. */
function select(params) {
    text.push(params.title);
    params.items.forEach(function (item) {
        item.title = String(item.title || '');
        item.title = item.title.charAt(0).toUpperCase() + item.title.slice(1);
        template('selectbox_item', item);
    });
    select.last = params;
}

/** A Lampa listener's `follow`: calling `events[name]` calls every follower, in order. */
function follower(events) {
    return function (event, fn) {
        var before = events[event];
        events[event] = function (data) {
            if (before) before(data);
            fn(data);
        };
    };
}

/** Every element made from markup, to find a row's label. */
var made = [];

function $(selector) {
    var el = element(typeof selector === 'string' && selector.charAt(0) === '<' ? selector : '');
    made.push(el);
    return el;
}

$.ajax = function (options) {
    if (options.headers) assert.strictEqual(options.headers['Accept-Language'], 'zh-Hans');
    var name = options.type + ' ' + options.url.replace(store.seedpipe_url, '');
    var route = routes[name];
    // The buffer a Play opens after its answer: the one the answer in `routes` names.
    if (!route && /^POST .*\/prebuffer(\/s1)?$/.test(name)) {
        route = { json: Object.assign({ session_id: 's1' }, routes['POST /api/v1/play'].json.prebuffer || { ready: true }) };
    }
    assert.ok(route, 'no route for ' + options.type + ' ' + options.url);
    if (route.status) {
        options.error({
            status: route.status,
            responseText: JSON.stringify(route.problem),
            getResponseHeader: function () { return null; }
        });
    } else {
        options.success(JSON.stringify(route.json), 'success', {});
    }
};

var strings = {};
var Lampa = {
    Lang: {
        selected: function (codes) { return codes.indexOf('zh') >= 0; },
        add: function (table) {
            var locales = ['be', 'en', 'fr', 'ru', 'uk', 'zh'];
            for (var key in table) {
                assert.deepStrictEqual(Object.keys(table[key]).sort(), locales, key);
                locales.forEach(function (locale) {
                    assert.ok(table[key][locale].trim(), key + ' ' + locale);
                });
                strings[key] = table[key].en;
            }
        },
        translate: function (key) { return strings[key] || key; }
    },
    Storage: {
        get: function (name, fallback) { return name in store ? store[name] : fallback; },
        field: function (name) { return store[name]; },
        set: function (name, value) { store[name] = value; }
    },
    SettingsApi: {
        addComponent: function () {},
        addParam: function (param) {
            if (param.param.name === 'seedpipe_test') { testButton = param.onChange; testField = param.field; }
            if (param.param.name === 'seedpipe_prebuffer') prebufferParam = param;
        }
    },
    Torrent: { start: function () {}, opened: function () {}, back: function () {} },
    Listener: { follow: function () {} },
    Component: { get: function () { return null; }, add: function () {} },
    Menu: {
        addButton: function (icon, title, onOpen) { menuOpen = onOpen; return element(); },
        render: function () { return element(); }
    },
    Timeline: {
        listener: { follow: function (event, fn) { moved = fn; } },
        view: function (hash) { return { hash: hash, time: 0, percent: 0, duration: 0 }; },
        link: function () { return null; },
        update: function () {},
        render: function () { return element(); }
    },
    Player: {
        listener: { follow: follower(playerEvents) },
        playdata: function () { return player.data; },
        play: function (data) {
            player.data = data;
            text.push(data.title);
            playerEvents.start(data);
        },
        playlist: function (list) { player.playlist = list; },
        callback: function () {},
        runas: function () {}
    },
    PlayerVideo: {
        listener: { follow: follower(videoEvents) },
        video: function () { return screen; },
        render: function () { return element('<div class="player-video__display">'); },
        to: function (time) { screen.calls.push('to ' + time); }
    },
    Utils: {
        hash: function (value) { return String(value); },
        bytesToSize: function (bytes) { return bytes + ' B'; },
        parseTime: function (date) { return { full: 'on ' + date }; }
    },
    Template: { get: template },
    Modal: {
        open: function (params) { text.push(params.title); },
        update: function () {},
        close: function () {},
        scroll: function () { return { render: function () { return element(); } }; },
        title: function (title) { text.push(title); }
    },
    Select: { show: select },
    Noty: { show: function (message) { markup.push(message); } },
    Controller: {
        enabled: function () { return { name: 'content' }; },
        toggle: function () {},
        collectionFocus: function () {}
    },
    Platform: { is: function () { return false; } },
    Loading: {
        start: function (onBack, message, params) {
            if (params) text.push(params.media.title);
            loadingText.push(message);
        },
        stop: function () {},
        setText: function (message) { loadingText.push(message); },
        setProgress: function () {}
    },
    Favorite: { add: function () {} },
    Activity: { active: function () { return {}; } },
    Router: { call: function () {} },
    Background: { change: function () {} }
};

var sandbox = {
    Lampa: Lampa,
    $: $,
    setTimeout: setTimeout,
    clearTimeout: clearTimeout,
    document: { currentScript: null },
    localStorage: { getItem: function () { return null; }, setItem: function () {} },
    appready: true
};
sandbox.window = sandbox;
sandbox.location = { protocol: 'file:', host: '', pathname: '/' };
vm.runInNewContext(SOURCE, sandbox, { filename: 'seedpipe.js' });

// Lampa lists choices in key order: Auto first, then Off and the fixed ones.
assert.deepStrictEqual(Object.keys(prebufferParam.param.values), ['auto', 'off', '5s', '10s', '15s', '20s', '30s', '45s', '60s']);
assert.strictEqual(prebufferParam.param.default, 'auto');
assert.strictEqual(prebufferParam.param.values.auto, 'Auto');
assert.ok(/^How much video to load/.test(prebufferParam.field.description), prebufferParam.field.description);
assert.strictEqual(store.seedpipe_prebuffer, '10s');
delete store.seedpipe_prebuffer;
console.log('ok - buffer before play: Auto first and the default, an older saved number kept');

// ------------------------------------------------------------- the checks

var checks = 0;

/** Run `steps`, then: no tag in what became markup or was shown as text. */
function check(name, steps) {
    markup = [];
    text = [];
    steps();
    assert.ok(markup.length, name + ': nothing rendered');
    markup.forEach(function (html) {
        assert.ok(!/<(img|svg|script|iframe)\b/i.test(html), name + ': a live tag in ' + html);
    });
    text.forEach(function (shown) {
        assert.ok(String(shown).indexOf('<') < 0, name + ': a tag in text ' + shown);
    });
    checks++;
    console.log('ok - ' + name);
}

routes['GET /api/v1/torrents?sort=added&order=desc'] = {
    json: [{ info_hash: 'aa', title: HOSTILE, size_bytes: 1 }]
};
routes['GET /api/v1/torrents/aa'] = { json: { info_hash: 'aa' } };
routes['GET /api/v1/torrents/aa/files'] = {
    json: [
        {
            index: 0, path: ['Show', HOSTILE + '.mkv'], bytes: 1, stream: '/stream/aa/0?k=v',
            subtitles: [{ label: HOSTILE, url: '/subtitles/aa/0/0' }]
        },
        { index: 1, path: ['Show', 'Ocean\'s.Eleven.mkv'], bytes: 2, stream: '/stream/aa/1?k=v' }
    ]
};
routes['POST /api/v1/play'] = {
    json: { url: 'http://tv:7373/stream/aa/0?k=v', playlist: 'http://tv:7373/playlist/aa?k=v', prebuffer: null }
};
routes['POST /api/v1/torrents'] = {
    status: 502, problem: { type: 'urn:seedpipe:problem:torrent-fetch-failed', detail: HOSTILE }
};

check('torrent list (Lampa without pages)', function () {
    menuOpen();
    assert.ok(markup[0].indexOf('selectbox-item__title">' + SHOWN + '<') >= 0, markup[0]);
});

check('file list', function () {
    select.last.onSelect(select.last.items[0]);
    assert.strictEqual(rows.length, 2);
    assert.ok(rows[0].html.indexOf('torrent-file__title">' + SHOWN + '<') >= 0, rows[0].html);
    assert.ok(rows[1].html.indexOf('Ocean&#39;s Eleven') >= 0, rows[1].html);
});

check('player, and its playlist and subtitle menus', function () {
    rows[0].handlers['hover:enter']();
    assert.ok(player.data, 'nothing played');
    assert.strictEqual(player.data.title, '$&');
    assert.strictEqual(player.playlist[1].title, 'Ocean\'s Eleven');
    // Lampa's player lists both through its Select.
    select({ title: 'Playlist', items: player.playlist });
    select({
        title: 'Subtitles',
        items: player.data.subtitles.map(function (sub, p) { return { title: (p + 1) + ' / ' + sub.label }; })
    });
});

check('media details escape embedded track names', function () {
    routes['GET /api/v1/torrents/aa/files/0/info'] = {
        json: { container: 'matroska', tracks: [{ kind: 'audio', codec: 'A_AAC', language: 'rus', name: HOSTILE }] }
    };
    rows[0].handlers['hover:long']();
    select.last.onSelect(select.last.items.find(function (item) { return item.details; }));
    assert.ok(markup.some(function (html) { return html.indexOf('A_AAC · rus · ' + SHOWN) >= 0; }));
});

check('preparing a selected file does not start the player', function () {
    var playRoute = routes['POST /api/v1/play'];
    routes['POST /api/v1/play'] = { json: Object.assign({}, playRoute.json, { prebuffer: { ready: false, percent: 0 } }) };
    routes['GET /api/v1/torrents/aa/files/0/prebuffer/s1'] = { json: { ready: true } };
    var previous = player.data;
    var timer = sandbox.setTimeout;
    var next = null;
    sandbox.setTimeout = function (fn, ms) { if (ms === 1000) next = fn; };
    rows[0].handlers['hover:long']();
    select.last.onSelect(select.last.items.find(function (item) { return item.prepare; }));
    next();
    assert.strictEqual(player.data, previous);
    // Only the row being prepared shows its label: an empty one is a dark stub.
    var labels = made.filter(function (el) { return el.shown !== undefined; });
    assert.ok(labels.length >= 2, 'labels not found');
    labels.forEach(function (label) { assert.strictEqual(label.shown, !!label.shows); });
    assert.deepStrictEqual(labels.filter(function (label) { return label.shown; }).map(function (label) { return label.shows; }), ['Ready to play']);
    sandbox.setTimeout = timer;
    routes['POST /api/v1/play'] = playRoute;
});

(function () {
    var ajax = $.ajax;
    var sent = {};
    $.ajax = function (options) {
        if (options.data) sent[options.url.replace(store.seedpipe_url, '')] = JSON.parse(options.data);
        ajax(options);
    };
    var play = function (choice) {
        if (choice === undefined) delete store.seedpipe_prebuffer;
        else store.seedpipe_prebuffer = choice;
        delete sent[warm];
        rows[0].handlers['hover:enter']();
        // Never with the play itself: that would move the buffer other viewers of the file share.
        assert.strictEqual(sent['/api/v1/play'].prebuffer_seconds, 0);
        return sent[warm] && sent[warm].seconds;
    };
    var warm = '/api/v1/torrents/aa/files/0/prebuffer/s1';
    assert.strictEqual(play(undefined), 'auto');
    assert.strictEqual(play('20s'), 20);
    assert.strictEqual(play('off'), undefined);
    // Prepare asks as Play does, so that Play finds its buffer. With Off it
    // still warms one: Auto's, as the other apps do.
    var playRoute = routes['POST /api/v1/play'];
    routes['POST /api/v1/play'] = { json: Object.assign({}, playRoute.json, { prebuffer: { ready: true } }) };
    var timer = sandbox.setTimeout;
    sandbox.setTimeout = function () {};
    var played = sent['/api/v1/play'];
    rows[0].handlers['hover:long']();
    select.last.onSelect(select.last.items.find(function (item) { return item.prepare; }));
    assert.notStrictEqual(sent['/api/v1/play'], played, 'nothing prepared');
    assert.deepStrictEqual(sent['/api/v1/play'], played);
    assert.strictEqual(sent[warm].seconds, 'auto');
    routes['POST /api/v1/play'] = playRoute;
    sandbox.setTimeout = timer;
    delete store.seedpipe_prebuffer;
    $.ajax = ajax;
    checks++;
    console.log('ok - play buffers with Auto by default, a fixed choice as seconds, not at all with Off');
}());

(function () {
    /** Lampa's Torserver.owns() for the "Other torrent server" setting (lampa-source #439). */
    var owns = function (link) {
        var clean = function (u) { return String(u).trim().replace(/^https?:\/\//i, ''); };
        var other = clean(store.torrent_server_other || '').replace(/\/+$/, '').toLowerCase();
        return Boolean(other) && clean(link).toLowerCase().indexOf(other + '/') === 0;
    };
    /** Plays the first file with Lampa's setting at `other` and what the plugin wrote last at `ours`. */
    var play = function (other, ours) {
        if (other === undefined) delete store.torrent_server_other;
        else store.torrent_server_other = other;
        if (ours === undefined) delete store.seedpipe_server_other;
        else store.seedpipe_server_other = ours;
        player.data = null;
        rows[0].handlers['hover:enter']();
        assert.ok(player.data, 'nothing played');
        return store.torrent_server_other;
    };

    // Empty: filled with the stream's origin, which Lampa then counts as a torrent.
    assert.strictEqual(play(undefined, undefined), 'http://tv:7373');
    assert.strictEqual(store.seedpipe_server_other, 'http://tv:7373');
    assert.ok(owns(player.data.url), player.data.url);
    player.playlist.forEach(function (entry) { assert.ok(owns(entry.url), entry.url); });
    assert.ok(player.data.subtitles.every(function (sub) { return owns(sub.url); }));
    // Cleared by the user: filled again.
    assert.strictEqual(play('', 'http://tv:7373'), 'http://tv:7373');
    // The address the plugin wrote before (the server moved to another port): updated.
    assert.strictEqual(play('http://tv:7374', 'http://tv:7374'), 'http://tv:7373');
    assert.strictEqual(store.seedpipe_server_other, 'http://tv:7373');
    // An address the user typed: kept, whether another server or this one written differently.
    assert.strictEqual(play('http://nas:8091', 'http://tv:7374'), 'http://nas:8091');
    assert.strictEqual(store.seedpipe_server_other, 'http://tv:7374');
    assert.strictEqual(play('http://nas:8091', undefined), 'http://nas:8091');
    assert.strictEqual(play('TV:7373/', undefined), 'TV:7373/');
    assert.strictEqual(store.seedpipe_server_other, undefined);
    assert.ok(owns(player.data.url));

    // A server that names no host: its stream URL is root-relative, so the setting is its address, path included.
    var route = routes['POST /api/v1/play'];
    var url = store.seedpipe_url;
    store.seedpipe_url = 'http://proxy.lan/seedpipe';
    routes['POST /api/v1/play'] = { json: { url: '/stream/aa/0?k=v', playlist: '/playlist/aa?k=v', prebuffer: null } };
    assert.strictEqual(play('http://tv:7373', 'http://tv:7373'), 'http://proxy.lan/seedpipe');
    assert.strictEqual(player.data.url, 'http://proxy.lan/seedpipe/stream/aa/0?k=v');
    assert.ok(owns(player.data.url));
    routes['POST /api/v1/play'] = route;
    store.seedpipe_url = url;
    delete store.torrent_server_other;
    delete store.seedpipe_server_other;
    checks++;
    console.log('ok - playback fills Lampa\'s "Other torrent server" with its own address, never one the user typed');
}());

(function () {
    var playRoute = routes['POST /api/v1/play'];
    var session = '/api/v1/torrents/aa/files/0/prebuffer/s1';
    routes['POST /api/v1/play'] = {
        json: {
            url: 'http://tv:7373/stream/aa/0?k=v', playlist: 'http://tv:7373/playlist/aa?k=v',
            prebuffer: { session_id: 's1', ready: false, auto: true, seconds: null, percent: 0 }
        }
    };
    routes['GET /api/v1/torrents/aa'] = { json: { peers: 1 } };
    routes['GET ' + session] = { json: { ready: false, auto: true, seconds: 12.4, percent: 50, ready_bytes: 1 } };
    var timer = sandbox.setTimeout;
    var next = null;
    sandbox.setTimeout = function (fn, ms) { if (ms === 1000) next = fn; };
    player.data = null;
    loadingText = [];
    rows[0].handlers['hover:enter']();
    assert.strictEqual(loadingText[loadingText.length - 1], 'Auto: measuring');
    next();
    assert.strictEqual(loadingText[loadingText.length - 1], 'Auto: 12 s');
    var shown = loadingText.length;
    next();
    assert.strictEqual(loadingText.length, shown, 'the same choice set again');
    // Another viewer's player ended it: opened again, once.
    var held = routes['GET ' + session];
    routes['GET ' + session] = { status: 404, problem: { type: 'urn:seedpipe:problem:prebuffer-not-found' } };
    next();
    assert.strictEqual(player.data, null, 'played without a buffer');
    routes['GET ' + session] = held;
    held.json.ready = true;
    next();
    assert.ok(player.data, 'nothing played once ready');
    sandbox.setTimeout = timer;
    routes['POST /api/v1/play'] = playRoute;
    checks++;
    console.log('ok - buffering with Auto shows its choice, or that it is measuring');
}());

check('an estimated position starts 10 s earlier, where the server buffers', function () {
    var files = routes['GET /api/v1/torrents/aa/files'];
    var add = routes['POST /api/v1/torrents'];
    var view = Lampa.Timeline.view;
    var stored = Lampa.Timeline.update;
    var updates = 0;
    var file = function (index, bytes, offset, position, duration, more) {
        return Object.assign({
            index: index, path: ['Show.S01E0' + (index + 1) + '.mkv'], bytes: bytes, stream: '/stream/aa/' + index,
            resume_in_progress: true, resume_offset: offset, resume_position_ms: position, duration_ms: duration, resume_estimated: true
        }, more);
    };
    routes['POST /api/v1/torrents'] = { json: { info_hash: 'aa' } };
    routes['GET /api/v1/torrents/aa/files'] = { json: [
        file(0, 1000000, 500000, 1800000, 3600000),
        file(1, 1000000, 400000, 1200000, 3600000, { resume_estimated: false }),
        file(2, 1000000, 100000, 6000, 60000),
        file(3, 1000000, 990000, 3564000, 3600000, { resume_in_progress: false }),
        file(4, 500000000, 5500000, 14520, 1320000)
    ] };
    var open = function () {
        Lampa.Torrent.start({ InfoHash: 'aa' }, { id: 43, title: 'Show' });
        return rows.slice(-5);
    };
    var timeline = function (row) {
        row.handlers['hover:enter']();
        return [player.data.timeline.time, player.data.timeline.percent];
    };
    var shown = open();
    var sent = [];
    var ajax = $.ajax;
    $.ajax = function (options) {
        var body = options.data && JSON.parse(options.data);
        if (/play$/.test(options.url)) sent.push(body.start_ms, body.start_bytes);
        ajax(options);
    };
    assert.deepStrictEqual(shown.map(timeline), [[1790, 50], [1200, 33], [0, 0], [0, 0], [5, 1]]);
    // Lampa opens where the server resumes, which knows the byte.
    assert.deepStrictEqual(sent, new Array(10).fill(undefined));

    // Lampa already has the time as an older plugin stored it, then as this one does.
    [[1800, 1790, 1], [1790, 1790, 0], [2000, 2000, 0]].forEach(function (step) {
        updates = 0;
        Lampa.Timeline.view = function (hash) { return { hash: hash, time: step[0], percent: 50, duration: 3600 }; };
        Lampa.Timeline.update = function () { updates += 1; };
        shown = open();
        assert.strictEqual(updates, step[2]);
        assert.deepStrictEqual(timeline(shown[0]), [step[1], 50]);
        assert.deepStrictEqual(timeline(shown[1]), [step[0], 50]);
    });
    Lampa.Timeline.view = view;
    Lampa.Timeline.update = stored;
    $.ajax = ajax;
    routes['GET /api/v1/torrents/aa/files'] = files;
    routes['POST /api/v1/torrents'] = add;
});

/** Run `steps(open, calls)` on torrent aa: `open(files, views)` lists it, `calls` are the requests with a body or a verb of their own. */
function withTorrent(steps) {
    var kept = Object.assign({}, routes);
    var view = Lampa.Timeline.view;
    var ajax = $.ajax;
    var timer = sandbox.setTimeout;
    var calls = [];
    routes['POST /api/v1/torrents'] = { json: { info_hash: 'aa' } };
    sandbox.setTimeout = function () {};
    $.ajax = function (options) {
        if (options.type !== 'GET') calls.push([options.type, options.url.replace(store.seedpipe_url + '/api/v1', ''), options.data && JSON.parse(options.data)]);
        ajax(options);
    };
    steps(function (files, views, movie) {
        routes['GET /api/v1/torrents/aa/files'] = { json: files.map(function (file, index) {
            return Object.assign({ index: index, path: ['Show.S01E0' + (index + 1) + '.mkv'], bytes: 1000000, stream: '/stream/aa/' + index }, file);
        }) };
        var made = 0;
        Lampa.Timeline.view = function (hash) { return Object.assign({ hash: hash, time: 0, percent: 0, duration: 0 }, views[made++]); };
        rows = [];
        Lampa.Torrent.start({ InfoHash: 'aa' }, movie || { id: 43, title: 'Show' });
        calls.length = 0;
        return rows;
    }, calls);
    routes = kept;
    Lampa.Timeline.view = view;
    $.ajax = ajax;
    sandbox.setTimeout = timer;
}

function choose(row, wanted) {
    row.handlers['hover:long']();
    select.last.onSelect(select.last.items.find(function (item) { return item[wanted]; }));
}

check('a position only Lampa has: the server buffers from there', function () {
    withTorrent(function (open, calls) {
        var startOf = function (row) {
            calls.length = 0;
            row.handlers['hover:enter']();
            var body = calls[0][2];
            return body.start_ms === undefined ? body.start_bytes : [body.start_ms / 1000, body.start_bytes];
        };
        var at = function (time, percent, duration) { return { time: time, percent: percent, duration: duration }; };
        var mark = function (ms, more) { return Object.assign({ resume_in_progress: true, resume_position_ms: ms, duration_ms: 7200000 }, more); };
        var starts = open([
            {}, mark(600000), mark(2400000), mark(2397000), { duration_ms: 6000000 },
            {}, {}, mark(8000), {}, mark(undefined, { duration_ms: undefined }), mark(2400000, { resume_in_progress: false }),
            mark(2394000)
        ], [
            // Nothing on the server, as for a temporary torrent; or an earlier place.
            at(2400, 33, 7200), at(2400, 33, 7200),
            // The same place, or nearly: the server knows the byte.
            at(2400, 33, 7200), at(2400, 33, 7200),
            // This file's own length, not that of the release Lampa saw.
            at(2400, 33, 7200),
            // Left to the server from 90% on; the first 10 s start over.
            at(6400, 89, 7200), at(6480, 90, 7200), at(8, 0, 7200),
            // No length known: no byte to go by, only the time.
            at(2400, 33, 0),
            // A mark without a time, one that is over, and one just too far behind.
            at(2400, 33, 7200), at(2400, 33, 7200), at(2400, 33, 7200)
        ]).map(startOf);
        assert.deepStrictEqual(starts, [
            [2400, 333333], [2400, 333333], undefined, undefined, [2400, 400000],
            [6400, 888888], undefined, [0, 0], [2400, undefined], [2400, 333333], [2400, 333333], [2400, 333333]
        ]);

        // Prepare warms the same place.
        routes['POST /api/v1/play'] = { json: Object.assign({}, routes['POST /api/v1/play'].json, { prebuffer: { ready: true } }) };
        calls.length = 0;
        choose(rows[0], 'prepare');
        assert.strictEqual(calls[0][1], '/play');
        assert.deepStrictEqual([calls[0][2].start_ms, calls[0][2].start_bytes], [2400000, 333333]);
        // With the byte the server answers, which may know better.
        var play = routes['POST /api/v1/play'].json;
        play.start_bytes = 300000;
        play.resume_position_ms = 600000;
        var buffered = function (row) {
            calls.length = 0;
            choose(row, 'prepare');
            assert.match(calls[1].slice(0, 2).join(' '), /^POST \/torrents\/aa\/files\/\d\/prebuffer/);
            return [calls[1][2].start_ms, calls[1][2].start_bytes];
        };
        assert.deepStrictEqual(buffered(rows[1]), [2400000, 300000]);
        // Where the server resumes: at its time, or from the start.
        assert.deepStrictEqual(buffered(rows[2]), [600000, 300000]);
        delete play.resume_position_ms;
        play.start_bytes = 0;
        assert.deepStrictEqual(buffered(rows[3]), [undefined, 0]);

        // Another release's position counts only once confirmed: this one starts where the server says.
        store.seedpipe_movie_positions = [{ key: 'http://tv:7373|tmdb|42', hash: 'bb', time: 2400, duration: 7200 }];
        assert.strictEqual(startOf(open([{ path: ['Film.mkv'] }], [at(2400, 33, 7200)], { id: 42, title: 'Film' })[0]), undefined);
        assert.strictEqual(player.data.timeline.time, 0);
        delete store.seedpipe_movie_positions;
    });
});

check('a server up to 1.7.0 refuses a time: it gets the byte alone', function () {
    withTorrent(function (open, calls) {
        var answer = $.ajax;
        $.ajax = function (options) {
            if (!/"start_ms"/.test(options.data)) return answer(options);
            calls.push('refused');
            options.error({ status: 400, responseText: '{"detail":"unknown field `start_ms`"}', getResponseHeader: function () { return null; } });
        };
        // It answers with the byte it was given.
        routes['POST /api/v1/play'] = { json: Object.assign({}, routes['POST /api/v1/play'].json, { start_bytes: 333333 }) };
        var rows = open([{}], [{ time: 2400, percent: 33, duration: 7200 }]);
        choose(rows[0], 'prepare');
        var sent = calls.map(function (call) { return call === 'refused' ? call : [call[1], call[2].start_ms, call[2].start_bytes]; });
        assert.deepStrictEqual(sent, [
            'refused', ['/play', undefined, 333333],
            'refused', ['/torrents/aa/files/0/prebuffer', undefined, 333333]
        ]);
    });
});

check('played again from the same list: where Lampa stopped, by the server\'s byte once it took the position', function () {
    withTorrent(function (open, calls) {
        var resume = 'PUT /api/v1/torrents/aa/files/0/resume';
        var exact = { resume_in_progress: true, resume_position_ms: 600000, duration_ms: 7200000 };
        var taken = { json: null };
        var round = 0;
        [
            [taken, exact, undefined], [taken, Object.assign({ resume_estimated: true }, exact), undefined], [taken, { duration_ms: 7200000 }, undefined],
            [{ status: 409, problem: {} }, exact, 333333],
            // Nothing known before: the length comes from the player.
            [{ status: 409, problem: {} }, {}, 333333, { time: 0, percent: 0, duration: 0 }]
        ].forEach(function (step) {
            routes[resume] = step[0];
            var hash = 'played' + (++round);
            var row = open([step[1]], [Object.assign({ hash: hash, time: 600, percent: 8, duration: 7200 }, step[3])])[0];
            row.handlers['hover:enter']();
            // The player moves on; an external one leaves the timeline it was given as it was.
            moved({ data: { hash: hash, road: { time: 2400, percent: 33, duration: 7200 } } });
            assert.deepStrictEqual(calls[calls.length - 1], ['PUT', '/torrents/aa/files/0/resume', { position_ms: 2400000, duration_ms: 7200000 }]);
            calls.length = 0;
            row.handlers['hover:enter']();
            assert.strictEqual(calls[0][2].start_bytes, step[2]);
            assert.deepStrictEqual([player.data.timeline.time, player.data.timeline.percent], [2400, 33]);
        });

        // Also after another release's position: that play had a timeline of its own.
        routes[resume] = taken;
        store.seedpipe_movie_positions = [{ key: 'http://tv:7373|tmdb|42', hash: 'bb', time: 3000, duration: 7200 }];
        var film = open([{ path: ['Film.mkv'], duration_ms: 7200000 }], [{ hash: 'film', time: 3000, percent: 42, duration: 7200 }], { id: 42, title: 'Film' })[0];
        film.handlers['hover:enter']();
        assert.strictEqual(player.data.timeline.time, 0);
        moved({ data: { hash: 'film', road: { time: 600, percent: 8, duration: 7200 } } });
        calls.length = 0;
        film.handlers['hover:enter']();
        assert.strictEqual(calls[0][2].start_bytes, undefined);
        assert.strictEqual(player.data.timeline.time, 600);
        delete store.seedpipe_movie_positions;
    });
});

check('a position from elsewhere: not the player\'s own, nor one the server knows the byte of', function () {
    withTorrent(function (open, calls) {
        routes['PUT /api/v1/torrents/aa/files/0/resume'] = routes['PUT /api/v1/torrents/aa/files/1/resume'] = { json: null };
        var row = open([{ resume_in_progress: true, resume_position_ms: 2400000, duration_ms: 7200000 }, {}], [{ hash: 'here', time: 2400, percent: 33, duration: 7200 }])[0];
        row.handlers['hover:enter']();
        // Paused at an hour: Lampa saves what this object holds when it closes.
        var held = player.data.timeline;
        held.time = 3600;
        assert.strictEqual(player.playlist[0].timeline, held, 'back to this episode from the next loses its place');
        moved({ data: { hash: 'here', road: { time: 120, percent: 2, duration: 7200 } } });
        assert.strictEqual(held.time, 3600);
        var next = player.playlist[1].timeline;
        moved({ data: { hash: next.hash, road: { time: 120, percent: 2, duration: 7200 } } });
        assert.strictEqual(next.time, 0);

        // Closed, then watched further from another source: the server's byte is still the old one.
        playerEvents.destroy({});
        row = open([{ resume_in_progress: true, resume_position_ms: 2400000, duration_ms: 7200000 }], [{ hash: 'there', time: 2400, percent: 33, duration: 7200 }])[0];
        moved({ data: { hash: 'there', road: { time: 4800, percent: 67, duration: 7200 } } });
        calls.length = 0;
        row.handlers['hover:enter']();
        assert.deepStrictEqual([calls[0][2].start_ms, calls[0][2].start_bytes], [4800000, 666666]);
        assert.strictEqual(player.data.timeline.time, 4800);
    });
});

(function () {
    var is = Lampa.Platform.is;
    /** Lampa's player with a film that stopped at 40 minutes, up to where it waits for the TV's player. */
    var open = function (view, own, kept) {
        var calls = [];
        var film = { seedpipe: own !== false, timeline: Object.assign({ time: 2400, percent: 33, duration: 7200 }, view) };
        screen = kept || { loaded: [], addEventListener: function (event, fn) { if (event === 'loadedmetadata') screen.loaded.push(fn); } };
        screen.calls = calls;
        screen.currentTime = 0;
        sandbox.webapis = {
            avplay: Object.create({
                prepareAsync: function () { calls.push('prepare'); },
                seekTo: function (ms) { calls.push('seek ' + ms); if (film.refused) throw new Error('InvalidStateError'); }
            })
        };
        film.refused = view && view.refused;
        player.data = film;
        made = [];
        // What Lampa does: its own timeline first, then the plugin's followers.
        film.timeline.continued = false;
        playerEvents.start(film);
        sandbox.webapis.avplay.prepareAsync();
        playerEvents.ready(film);
        return {
            calls: calls,
            view: film.timeline,
            metadata: function () { screen.loaded.forEach(function (fn) { fn(); }); },
            black: function () { return made.some(function (el) { return /background:#000/.test(el.html) && !el.gone; }); },
            tell: function (now) { screen.currentTime = now; videoEvents.timeupdate({ current: now, duration: 7200 }); }
        };
    };
    var flags = function (it) { return [it.view.stop_recording, it.view.continued, it.black()]; };

    store.player_timecode = 'continue';
    store.player = 'tizen';
    Lampa.Platform.is = function (name) { return name === 'tizen'; };

    // Samsung's player takes the place before it loads the film, once.
    var it = open();
    assert.deepStrictEqual(it.calls, ['seek 2400000', 'prepare']);
    assert.ok(!Object.keys(sandbox.webapis.avplay).length, 'the TV\'s player stays changed');
    // Until it tells a time, the picture is black, and Lampa neither jumps nor saves one.
    assert.deepStrictEqual(flags(it), [true, false, true]);
    it.tell(0);
    assert.deepStrictEqual(flags(it), [true, false, true]);
    it.tell(2399);
    assert.deepStrictEqual(flags(it), [false, true, false]);
    assert.strictEqual(it.calls.length, 2, 'jumped once more');

    // It starts in its place: shown before the first time is told.
    it = open();
    screen.currentTime = 2400;
    videoEvents.canplay({});
    assert.deepStrictEqual(flags(it), [true, false, false]);

    // Refused: the film starts at 0, black, and jumps at its first time.
    it = open({ refused: true });
    videoEvents.canplay({});
    it.tell(0.4);
    assert.deepStrictEqual(it.calls, ['seek 2400000', 'prepare', 'to 2400']);
    assert.deepStrictEqual(flags(it), [false, true, true]);
    it.tell(2400);
    assert.deepStrictEqual(flags(it), [false, true, false]);
    // One that never gets there is shown all the same.
    it = open({ refused: true });
    [0.4, 0.9, 1.4, 1.9, 2.4].forEach(function (now) { it.tell(now); });
    assert.deepStrictEqual(it.calls, ['seek 2400000', 'prepare', 'to 2400']);
    assert.deepStrictEqual(flags(it), [false, true, false]);

    // Closed before that: nothing stays held back.
    it = open();
    playerEvents.destroy({});
    assert.deepStrictEqual(flags(it), [false, false, false]);

    // Lampa starts these at 0 or asks first, and other sources' files are its own.
    [[{ time: 9 }], [{ percent: 90 }], [{ time: 7190 }], [{ duration: 0 }], [{}, false]].forEach(function (args) {
        it = open(args[0], args[1]);
        assert.deepStrictEqual(it.calls, ['prepare']);
        assert.deepStrictEqual(flags(it), [undefined, false, false]);
    });
    ['ask', 'again'].forEach(function (choice) {
        store.player_timecode = choice;
        assert.deepStrictEqual(open().calls, ['prepare']);
    });
    store.player_timecode = 'continue';

    // A <video>, as in Lampa's other player on Samsung and on LG: once it knows the film.
    store.player = 'inner';
    it = open();
    assert.deepStrictEqual([it.calls, screen.currentTime], [['prepare'], 0]);
    it.metadata();
    assert.strictEqual(screen.currentTime, 2400);
    // Not there yet while it still loads the place.
    screen.seeking = true;
    videoEvents.canplay({});
    assert.ok(it.black());
    screen.seeking = false;
    it.tell(2400);
    assert.deepStrictEqual(flags(it), [false, true, false]);
    // LG: Lampa opens the film again after it read the tracks, from where it was by then.
    it.view.time = 2401;
    it.view.continued = false;
    screen.currentTime = 0;
    videoEvents.reset_continue({});
    assert.deepStrictEqual(flags(it), [true, false, true]);
    it.metadata();
    assert.strictEqual(screen.currentTime, 2401);
    // In a picture-in-picture window the next episode gets the same <video>: not this place.
    playerEvents.destroy({});
    it = open({ time: 0, percent: 0, duration: 0 }, true, screen);
    it.metadata();
    assert.strictEqual(screen.currentTime, 0);

    playerEvents.destroy({});
    Lampa.Platform.is = is;
    delete store.player_timecode;
    delete store.player;
    delete sandbox.webapis;
    screen = null;
    checks++;
    console.log('ok - a film goes on in its place without showing its start');
}());

check('marks: one request each, and a notice when the server did not take it', function () {
    withTorrent(function (open, calls) {
        var file = '/api/v1/torrents/aa/files/0';
        var full = { status: 503, problem: { type: 'urn:seedpipe:problem:resume-not-saved', detail: 'not saved' } };
        var notices = function (steps) {
            markup = [];
            steps();
            return markup.filter(function (html) { return html === 'not saved'; }).length;
        };
        var answer = function (route) { routes['PUT ' + file + '/watched'] = routes['DELETE ' + file + '/resume'] = routes['PUT ' + file + '/resume'] = route; };
        var play = 0;
        var mark = function () {
            choose(rows[0], 'watched');
            choose(rows[0], 'reset');
        };
        var watch = function () {
            moved({ data: { hash: 'marks' + play, road: { time: 60, duration: 7200 } } });
        };
        var list = function (temporary) {
            routes['POST /api/v1/torrents'] = { json: { info_hash: 'aa', temporary: temporary } };
            open([{}], [{ hash: 'marks' + (++play) }]);
        };
        list();
        rows[0].handlers['hover:enter']();
        var ours = { start: player.data, external: player.playlist[0] };

        list();
        answer({ json: null });
        assert.strictEqual(notices(mark), 0);
        assert.deepStrictEqual(calls.map(function (call) { return call[0] + ' ' + call[1]; }), ['PUT /torrents/aa/files/0/watched', 'DELETE /torrents/aa/files/0/resume']);
        answer(full);
        assert.strictEqual(notices(mark), 2);
        // Positions go every 15 s: one notice until the server takes one again.
        assert.strictEqual(notices(watch), 1);
        list();
        assert.strictEqual(notices(watch), 0);
        answer({ json: null });
        list();
        watch();
        answer(full);
        list();
        assert.strictEqual(notices(watch), 1);
        // Without persistence, and for a temporary torrent, the server keeps none.
        answer({ status: 409, problem: full.problem });
        assert.strictEqual(notices(function () { mark(); list(); watch(); }), 0);
        answer({ json: null });
        list();
        watch();
        store.seedpipe_keep = false;
        list(true);
        answer({ status: 404, problem: full.problem });
        assert.strictEqual(notices(function () { mark(); watch(); }), 0);
        // One the library has stays kept with "Keep torrents" off, and so do its marks.
        answer(full);
        list();
        assert.strictEqual(notices(function () { mark(); watch(); }), 3);
        delete store.seedpipe_keep;
        // The same film from another source: its positions come along, but no notice over it.
        ['start', 'external'].forEach(function (event) {
            answer({ json: null });
            list();
            watch();
            answer(full);
            playerEvents[event]({ url: 'http://online/film', torrent_hash: 'aa' });
            list();
            assert.strictEqual(notices(watch), 0);
            playerEvents[event](ours[event]);
            list();
            assert.strictEqual(notices(watch), 1);
        });
        // Nor once the player closed, when an episode is marked on its card; the player's last position counts.
        answer({ json: null });
        list();
        watch();
        watch();
        answer(full);
        assert.strictEqual(notices(function () { playerEvents.destroy({}); }), 1);
        answer({ json: null });
        list();
        watch();
        answer(full);
        list();
        assert.strictEqual(notices(watch), 0);
        markup.push('');
    });
});

check('preparing: a torrent removed meanwhile, a closed list, a failure', function () {
    withTorrent(function (open, calls) {
        var asked = 'GET /api/v1/torrents/aa';
        var gone = { status: 404, problem: { detail: 'torrent not found' } };
        var notices = function () { return markup.filter(function (html) { return html === 'torrent not found'; }).length; };
        var play = routes['POST /api/v1/play'];
        // A kept one the user removed is not added again, for good, by preparing.
        routes[asked] = gone;
        choose(open([{}], [])[0], 'prepare');
        assert.deepStrictEqual([calls.length, notices()], [0, 1]);
        routes[asked] = { json: {} };
        routes['POST /api/v1/play'] = gone;
        choose(open([{}], [])[0], 'prepare');
        assert.deepStrictEqual([calls.length, notices()], [1, 2]);
        routes['POST /api/v1/play'] = play;

        // Closed while the server is asked for a temporary one: nothing more is sent.
        var ajax = $.ajax;
        var held = null;
        var leave = null;
        var modal = Lampa.Modal.open;
        Lampa.Modal.open = function (params) { leave = params.onBack; };
        store.seedpipe_keep = false;
        [gone, { json: {} }].forEach(function (route) {
            Lampa.Torrent.start({ Link: 'http://indexer/dl/1' }, { id: 43, title: 'Show' });
            routes[asked] = route;
            $.ajax = function (options) { held = function () { ajax(options); }; };
            choose(rows[rows.length - 1], 'prepare');
            leave();
            $.ajax = ajax;
            calls.length = 0;
            held();
            assert.deepStrictEqual(calls, []);
        });
        delete store.seedpipe_keep;
        Lampa.Modal.open = modal;
    });
});

check('a start given up on leaves its buffer to who asked for the file since', function () {
    withTorrent(function (open, calls) {
        var back = null;
        var loading = Lampa.Loading.start;
        var modal = Lampa.Modal.open;
        var leave = null;
        Lampa.Loading.start = function (onBack) { back = onBack; };
        Lampa.Modal.open = function (params) { leave = params.onBack; };
        routes['POST /api/v1/play'] = { json: { url: 'http://tv:7373/stream/aa/0?k=v', playlist: 'http://tv:7373/playlist/aa?k=v', prebuffer: { ready: true } } };
        routes['DELETE /api/v1/torrents/aa/files/0/prebuffer/s1'] = { json: null };
        var cancelled = function (then) {
            var row = open([{}, {}], [])[0];
            var ajax = $.ajax;
            var late = null;
            $.ajax = function (options) {
                if (/play$/.test(options.url)) return ajax(options);
                late = function () { ajax(options); };
            };
            row.handlers['hover:enter']();
            $.ajax = ajax;
            back();
            then(row);
            calls.length = 0;
            late();
            return calls.filter(function (call) { return call[0] === 'DELETE'; }).length;
        };
        assert.strictEqual(cancelled(function () {}), 1);
        assert.strictEqual(cancelled(function (row) { choose(row, 'prepare'); }), 0);
        assert.strictEqual(cancelled(function (row) { choose(row, 'prepare'); leave(); }), 1);
        [0, 1].forEach(function (other) {
            assert.strictEqual(cancelled(function () {
                var ajax = $.ajax;
                $.ajax = function () {};
                rows[other].handlers['hover:enter']();
                $.ajax = ajax;
            }), other);
        });
        Lampa.Loading.start = loading;
        Lampa.Modal.open = modal;
        markup.push('');
    });
});

check('a buffer of our own: kept for the file, opened again once gone, the shared one when there is no room', function () {
    withTorrent(function (open) {
        var path = '/api/v1/torrents/aa/files/0/prebuffer';
        var row = open([{}], [])[0];
        var ajax = $.ajax;
        var posts = [];
        var answers = {};
        $.ajax = function (options) {
            var to = options.url.replace(store.seedpipe_url, '');
            if (options.type !== 'POST' || to.indexOf(path) !== 0) return ajax(options);
            var own = !!JSON.parse(options.data).new_session;
            posts.push(to.slice(path.length) + (own ? ' new' : ''));
            var answer = answers[posts[posts.length - 1]];
            if (typeof answer === 'number') {
                return options.error({ status: answer, responseText: '{}', getResponseHeader: function () { return null; } });
            }
            options.success(JSON.stringify(answer), 'success', {});
        };
        var play = function (given) {
            answers = given;
            posts = [];
            player.data = null;
            row.handlers['hover:enter']();
            assert.ok(player.data, 'nothing played');
            return posts;
        };
        var own = function (id) { return { session_id: id, shared: false, ready: true }; };
        assert.deepStrictEqual(play({ ' new': own(7) }), [' new']);
        assert.deepStrictEqual(play({ '/7': own(7) }), ['/7']);
        assert.deepStrictEqual(play({ '/7': 404, ' new': own(8) }), ['/7', ' new']);
        assert.deepStrictEqual(play({ '/8': 404, ' new': 503, '': { session_id: 1, shared: true, ready: true } }), ['/8', ' new', '']);
        assert.deepStrictEqual(play({ ' new': own(9) }), [' new']);
        $.ajax = ajax;
        markup.push('');
    });
});

check('media details load the header of a Matroska file, by any of its names', function () {
    withTorrent(function (open, calls) {
        var asked = ['mkv', 'mk3d', 'webm', 'mp4'].map(function (ext) {
            routes['GET /api/v1/torrents/aa/files/0/info'] = { json: { tracks: null } };
            routes['POST /api/v1/torrents/aa/files/0/prebuffer'] = { json: { session_id: 's1' } };
            var row = open([{ path: ['Film.' + ext] }], [])[0];
            choose(row, 'details');
            return calls.length;
        });
        assert.deepStrictEqual(asked, [1, 1, 1, 0]);
    });
});

check('every video the server knows is listed', function () {
    withTorrent(function (open) {
        var known = fs.readFileSync(path.join(__dirname, '../../crates/httpd/src/lib.rs'), 'utf8')
            .split('pub fn content_type')[1].split('_ =>')[0].split('\n')
            .filter(function (line) { return /=> "video\//.test(line); })
            .join('').match(/"\w+"/g).map(function (name) { return name.slice(1, -1); });
        assert.ok(known.length > 20, 'no list in lib.rs');
        open(known.map(function (ext) { return { path: ['a.' + ext] }; }), []);
        assert.strictEqual(rows.length, known.length);
    });
});

check('continue a manually selected release after confirming its cut', function () {
    var files = routes['GET /api/v1/torrents/aa/files'];
    var add = routes['POST /api/v1/torrents'];
    routes['POST /api/v1/torrents'] = { json: { info_hash: 'aa' } };
    routes['GET /api/v1/torrents/aa/files'] = { json: [{ index: 0, path: ['Film.mkv'], bytes: 120000 }] };
    routes['GET /api/v1/torrents/aa/files/0/info'] = { json: { duration_ms: 6000000 } };
    store.seedpipe_movie_positions = [{ key: 'http://tv:7373|tmdb|42', hash: 'bb', time: 47 * 60 + 12, duration: 6000 }];
    var calls = [];
    var ajax = $.ajax;
    $.ajax = function (options) {
        if (options.url.indexOf('/api/v1/play') >= 0) calls.push(JSON.parse(options.data));
        ajax(options);
    };
    Lampa.Torrent.start({ InfoHash: 'aa' }, { id: 42, title: 'Film' });
    var row = rows[rows.length - 1];
    row.handlers['hover:long']();
    select.last.onSelect(select.last.items[0]);
    assert.match(select.last.items[0].title, /00:47:12/);
    select.last.onSelect(select.last.items[0]);
    assert.deepStrictEqual([calls[0].start_ms, calls[0].start_bytes], [2832000, 56640]);
    assert.strictEqual(player.data.timeline.time, 2832);
    routes['GET /api/v1/torrents/aa/files/0/info'].json.duration_ms = 6300000;
    row.handlers['hover:long']();
    select.last.onSelect(select.last.items[0]);
    assert.strictEqual(calls.length, 1);
    assert.ok(markup.includes('This release has a different duration'));
    $.ajax = ajax;
    routes['GET /api/v1/torrents/aa/files'] = files;
    routes['POST /api/v1/torrents'] = add;
});

(function () {
    var files = routes['GET /api/v1/torrents/aa/files'];
    var add = routes['POST /api/v1/torrents'];
    routes['POST /api/v1/torrents'] = { json: { info_hash: 'aa' } };
    routes['GET /api/v1/torrents/aa/files'] = { json: [{ index: 0, path: ['Film.mkv'], bytes: 1 }] };
    var ajax = $.ajax;
    var sent = {};
    $.ajax = function (options) {
        if (options.data) sent[options.url.replace(store.seedpipe_url, '')] = JSON.parse(options.data);
        ajax(options);
    };
    var watch = function () {
        sent = {};
        Lampa.Torrent.start({ InfoHash: 'aa' }, { id: 7, title: 'Film' });
        rows[rows.length - 1].handlers['hover:enter']();
        return [sent['/api/v1/torrents'].temporary, sent['/api/v1/play'].temporary];
    };
    assert.deepStrictEqual(watch(), [undefined, undefined]);
    store.seedpipe_keep = false;
    assert.deepStrictEqual(watch(), [true, true]);
    sent = {};
    Lampa.Torrent.start({ MagnetUri: 'magnet:?xt=urn:btih:aa&tr=udp://t' }, { id: 7, title: 'Film' });
    rows[rows.length - 1].handlers['hover:enter']();
    assert.strictEqual(sent['/api/v1/play'].link, 'magnet:?xt=urn:btih:aa&tr=udp://t');
    // A .torrent URL: fetched again only once the temporary torrent is gone.
    var WARM = 'POST /api/v1/torrents/aa/files/0/prebuffer';
    var calls = [];
    var record = $.ajax;
    $.ajax = function (options) {
        calls.push(options.type + ' ' + options.url.replace(store.seedpipe_url, ''));
        record(options);
    };
    routes['GET /api/v1/torrents/aa'] = { json: { info_hash: 'aa' } };
    Lampa.Torrent.start({ Link: 'http://indexer/dl/1' }, { id: 7, title: 'Film' });
    calls = [];
    rows[rows.length - 1].handlers['hover:enter']();
    assert.deepStrictEqual(calls, ['GET /api/v1/torrents/aa', 'POST /api/v1/play', WARM]);
    routes['GET /api/v1/torrents/aa'] = { status: 404, problem: { type: 'urn:seedpipe:problem:not-found' } };
    calls = [];
    sent = {};
    rows[rows.length - 1].handlers['hover:enter']();
    assert.deepStrictEqual(calls, ['GET /api/v1/torrents/aa', 'POST /api/v1/torrents', 'POST /api/v1/play', WARM + '/s1']);
    assert.strictEqual(sent['/api/v1/torrents'].link, 'http://indexer/dl/1');
    assert.strictEqual(sent['/api/v1/torrents'].temporary, true);
    assert.strictEqual(sent['/api/v1/play'].link, 'aa');
    // Prepare brings it back the same way.
    var playRoute = routes['POST /api/v1/play'];
    routes['POST /api/v1/play'] = { json: { prebuffer: { ready: true } } };
    var timer = sandbox.setTimeout;
    sandbox.setTimeout = function () {};
    calls = [];
    choose(rows[rows.length - 1], 'prepare');
    assert.deepStrictEqual(calls, ['GET /api/v1/torrents/aa', 'POST /api/v1/torrents', 'POST /api/v1/play', WARM + '/s1']);
    sandbox.setTimeout = timer;
    routes['POST /api/v1/play'] = playRoute;
    $.ajax = record;
    routes['GET /api/v1/torrents/aa'] = { json: { info_hash: 'aa' } };
    delete store.seedpipe_keep;
    $.ajax = ajax;
    routes['GET /api/v1/torrents/aa/files'] = files;
    routes['POST /api/v1/torrents'] = add;
    checks++;
    console.log('ok - with Keep torrents off, the add and the play are temporary, and a removed one comes back from its link');
}());

check('error from the server', function () {
    Lampa.Torrent.start({ MagnetUri: 'magnet:?xt=urn:btih:bb' }, { title: HOSTILE });
    var shown = markup[markup.length - 1];
    assert.ok(shown.indexOf('error__text">') >= 0 && shown.indexOf(SHOWN) >= 0, shown);
});

check('notices', function () {
    routes['GET /api/v1/torrents?limit=1'] = { status: 500, problem: { detail: HOSTILE } };
    testButton();
    assert.strictEqual(markup[0], SHOWN);
    routes['GET /api/v1/torrents?limit=1'] = { json: [] };
    store.seedpipe_url = 'http://tv:7373/' + HOSTILE;
    testButton();
    assert.ok(markup[1].indexOf(SHOWN) >= 0, markup[1]);
    store.seedpipe_url = 'http://tv:7373';
});

// ------------------------------------------------- the source's call sites

/**
 * Walk `code` from `from`, past string literals, calling `visit(c, i, depth)`
 * for each other character until it returns true; the index it stopped at.
 */
function walk(code, from, visit) {
    var depth = 0;
    for (var i = from; i < code.length; i++) {
        var c = code.charAt(i);
        if (c === '\'' || c === '"') {
            for (i++; i < code.length && code.charAt(i) !== c; i++) if (code.charAt(i) === '\\') i++;
            continue;
        }
        if (c === ')' || c === '}' || c === ']') depth--;
        if (visit(c, i, depth)) return i;
        if (c === '(' || c === '{' || c === '[') depth++;
    }
    return code.length;
}

/** The argument list of each call to `call` in `source`. */
function callArguments(source, call) {
    var found = [];
    var at = source.indexOf(call);
    while (at >= 0) {
        var start = at + call.length;
        var end = walk(source, start, function (c, i, depth) { return depth < 0; });
        found.push(source.slice(start, end));
        at = source.indexOf(call, end);
    }
    return found;
}

/** `list` split at `separator` outside brackets and strings. */
function topLevel(list, separator) {
    var parts = [];
    var from = 0;
    walk(list, 0, function (c, i, depth) {
        if (c === separator && depth === 0) {
            parts.push(list.slice(from, i).trim());
            from = i + 1;
        }
        return false;
    });
    parts.push(list.slice(from).trim());
    return parts;
}

check('older Lampa: the plain list has every kept torrent', function () {
    var path = 'GET /api/v1/torrents?sort=added&order=desc', list = routes[path];
    var many = [];
    for (var i = 0; i < 620; i++) many.push({ info_hash: 'm' + i, title: 'Film ' + i, temporary: i % 10 === 0 });
    routes[path] = { json: many };
    menuOpen();
    assert.strictEqual(select.last.items.length, 558);
    routes[path] = list;
});

// Played from Seedpipe's own page, the player gets the film's full card (logo,
// background), as from the film's page in Lampa. It never waits for it.
(function () {
    var path = 'GET /api/v1/torrents?sort=added&order=desc', list = routes[path];
    var film = { info_hash: 'dd', title: 'Film', description_url: 'https://www.themoviedb.org/movie/42' };
    routes['GET /api/v1/torrents/dd/files'] = {
        json: [{ index: 0, path: ['Film.mkv'], bytes: 1, stream: '/stream/dd/0?k=v' }]
    };
    var asked = [];
    var added = [];
    var answer = null;
    var is = Lampa.Platform.is, add = Lampa.Favorite.add;
    var android = true;
    Lampa.Platform.is = function (name) { return android && name === 'android'; };
    Lampa.Favorite.add = function (where, card) { added.push(card); };
    Lampa.Api = {
        sources: { tmdb: {}, cub: {} },
        full: function (params, done, failed) {
            asked.push([params.method, params.id, params.source]);
            if (answer instanceof Error) throw answer;
            if (answer) done(answer);
            else failed();
        }
    };
    var full = { id: 42, title: 'Film', images: { logos: [{ file_path: '/logo.png' }] } };
    /** Open the torrent, choose its file, and return the card the player got. */
    var played = function (torrent) {
        routes[path] = { json: [torrent || film] };
        rows = [];
        menuOpen();
        select.last.onSelect(select.last.items[0]);
        rows[0].handlers['hover:enter']();
        assert.strictEqual(player.playlist[0].card, player.data.card);
        return player.data.card;
    };
    check('a film from Seedpipe\'s page goes to the player with its full card', function () {
        answer = { movie: full };
        assert.strictEqual(played(), full);
        assert.deepStrictEqual(asked, [['movie', 42, 'tmdb']]);
        played(Object.assign({}, film, { description_url: 'http://lampa/?card=42&media=tv&source=cub' }));
        assert.deepStrictEqual(asked[1], ['tv', 42, 'cub']);
    });
    check('without the full card the player gets the one seedpipe kept', function () {
        [null, {}, { movie: { id: 7, title: 'Another film' } }, new Error('no catalog')].forEach(function (reply) {
            answer = reply;
            var card = played();
            assert.strictEqual(card.id, 42);
            assert.strictEqual(card.seedpipe_partial, true);
        });
        assert.deepStrictEqual(added, [], 'not in Lampa\'s history');
    });
    check('the full card is asked for only where a player can use it', function () {
        asked = [];
        answer = { movie: full };
        played(Object.assign({}, film, { description_url: 'http://lampa/?card=42&media=movie&source=other' }));
        played({ info_hash: 'dd', title: 'Film' });
        android = false;
        played();
        assert.deepStrictEqual(asked, []);
    });
    Lampa.Platform.is = is;
    Lampa.Favorite.add = add;
    delete Lampa.Api;
    routes[path] = list;
}());

// A series lists its episodes as Lampa's own torrent list does; a file whose
// episode the catalog does not know, or an answer that never comes, keeps names.
(function () {
    var list = routes['GET /api/v1/torrents?sort=added&order=desc'];
    routes['GET /api/v1/torrents?sort=added&order=desc'] = {
        json: [{ info_hash: 'cc', title: 'Show', description_url: 'https://www.themoviedb.org/tv/42' }]
    };
    routes['GET /api/v1/torrents/cc/files'] = {
        json: ['Show.S01E01.mkv', 'Show.S01E02.mkv', 'Show.S02E01.mkv'].map(function (name, i) {
            return { index: i, path: ['Show', name], bytes: 1, stream: '/stream/cc/' + i + '?k=v' };
        })
    };
    var asked = [];
    var answer = null;
    var open = function () {
        rows = [];
        menuOpen();
        select.last.onSelect(select.last.items[0]);
        return rows.map(function (row) { return row.html; });
    };
    Lampa.Api = {
        img: function (path, size) { return 'http://image/' + size + path; },
        seasons: function (movie, seasons, done) {
            asked.push([movie.id, Array.from(seasons)]);
            if (answer) done(answer);
        }
    };
    answer = { 1: { episodes: [{ episode_number: 1, name: HOSTILE, still_path: '/a.jpg', air_date: '2020-01-02' }] } };
    check('series rows with the episode\'s picture, name and date', function () {
        var shown = open();
        assert.deepStrictEqual(asked, [[42, [1, 2]]]);
        assert.strictEqual(shown.length, 3);
        assert.ok(shown[0].indexOf('data-src="http://image/w300/a.jpg"') >= 0, shown[0]);
        assert.ok(shown[0].indexOf('torrent-serial__title">' + SHOWN + '<') >= 0, shown[0]);
        assert.ok(shown[0].indexOf(' - on 2020-01-02<') >= 0, shown[0]);
        assert.ok(shown[1].indexOf('torrent-file__title">2 / Show S01E02<') >= 0, shown[1]);
        assert.ok(shown[2].indexOf('torrent-file__title">1 / Show S02E01<') >= 0, shown[2]);
        rows[0].handlers.visible();
    });

    check('the player gets the episodes\' pictures', function () {
        open();
        rows[0].handlers['hover:enter']();
        assert.strictEqual(player.data.thumbnail, 'http://image/w300/a.jpg');
        assert.deepStrictEqual(Array.from(player.playlist, function (one) { return one.thumbnail; }),
            ['http://image/w300/a.jpg', undefined, undefined]);
        assert.strictEqual(player.data.playlist, player.playlist);
    });

    check('the player gets the pictures without the Lampa account\'s email', function () {
        var img = Lampa.Api.img;
        Lampa.Api.img = function (path, size) { return img(path, size) + '?email=user%40example'; };
        open();
        rows[0].handlers['hover:enter']();
        Lampa.Api.img = img;
        assert.strictEqual(player.data.thumbnail, 'http://image/w300/a.jpg');
        assert.strictEqual(player.playlist[0].thumbnail, 'http://image/w300/a.jpg');
    });

    check('an episode\'s row shows how its preparation goes', function () {
        var playRoute = routes['POST /api/v1/play'];
        routes['POST /api/v1/play'] = { json: { prebuffer: { ready: true } } };
        routes['GET /api/v1/torrents/cc'] = { json: { info_hash: 'cc' } };
        var timer = sandbox.setTimeout;
        sandbox.setTimeout = function () {};
        var labels = function () {
            return rows[0].held.filter(function (held) { return held[0] === '.torrent-serial__detail' && held[1].shown; })
                .map(function (held) { return held[1].shows; });
        };
        assert.deepStrictEqual(labels(), []);
        rows[0].handlers['hover:long']();
        select.last.onSelect(select.last.items.find(function (item) { return item.prepare; }));
        assert.deepStrictEqual(labels(), ['Ready to play']);
        sandbox.setTimeout = timer;
        routes['POST /api/v1/play'] = playRoute;
    });

    answer = null;
    var timer = sandbox.setTimeout;
    var late = null;
    sandbox.setTimeout = function (fn) { late = fn; return 0; };
    check('series rows without an answer from the catalog', function () {
        assert.strictEqual(open().length, 0);
        late();
        assert.strictEqual(rows.length, 3);
        assert.ok(rows[0].html.indexOf('torrent-file__title">1 / Show S01E01<') >= 0, rows[0].html);
    });
    sandbox.setTimeout = timer;
    delete Lampa.Api;
    routes['GET /api/v1/torrents?sort=added&order=desc'] = list;
}());

// Every Template.get value and Noty.show message is escaped or a translated
// constant: a guard for call sites the checks above do not reach.
var CONSTANT = /^t\('\w+'\)$/;
var ESCAPED = /^escapeHtml\(/;
var sites = 0;
callArguments(SOURCE, 'Lampa.Template.get(').forEach(function (args) {
    sites++;
    var vars = topLevel(args, ',')[1];
    if (!vars) return;
    topLevel(vars.replace(/^\{|\}$/g, ''), ',').forEach(function (prop) {
        var value = prop.slice(prop.indexOf(':') + 1).trim();
        assert.ok(ESCAPED.test(value), 'Template.get value not escaped: ' + prop);
    });
});
callArguments(SOURCE, 'Lampa.Noty.show(').forEach(function (args) {
    sites++;
    var message = topLevel(args, ',')[0];
    assert.ok(CONSTANT.test(message) || ESCAPED.test(message), 'Noty.show message not escaped: ' + message);
});
assert.ok(sites >= 10, 'call sites not found: ' + sites);
checks++;
console.log('ok - every Template.get value and Noty.show message (' + sites + ' calls) is escaped or constant');

// A call that gets no answer is retried, then explained by whether the server
// answers at all: not running, or running but closed to this page.
(function () {
    var ajax = $.ajax;
    var timer = sandbox.setTimeout;
    var waits;
    var attempts;
    var answers;
    sandbox.setTimeout = function (fn, ms) {
        // The probe's own time limit must not fire here; retries run at once.
        if (ms === 4000) return;
        if (ms >= 1000) waits.push(ms);
        fn();
    };
    $.ajax = function (options) {
        attempts++;
        var answer = answers.shift();
        if (answer === 'pass') return ajax(options);
        options.error({ status: 0, statusText: answer || 'error', responseText: '', getResponseHeader: function () { return null; } });
    };
    var start = function (list, probe) {
        waits = [];
        attempts = 0;
        answers = list;
        markup.length = 0;
        sandbox.fetch = probe && function (url, options) {
            assert.strictEqual(url, 'http://tv:7373/seedpipe.js');
            assert.strictEqual(options.mode, 'no-cors');
            return { then: function (ok, bad) { (probe === 'answers' ? ok : bad)(); } };
        };
        Lampa.Torrent.start({ InfoHash: 'aa' }, { id: 42, title: 'Film' });
    };
    var shown = function () { return markup.join('\n'); };

    check('no answer: retried three times, then "not running" when nothing listens', function () {
        start([], 'refuses');
        assert.strictEqual(attempts, 4);
        assert.deepStrictEqual(waits, [1000, 2000, 3000]);
        assert.ok(shown().indexOf('Seedpipe is not running') >= 0, shown());
    });
    check('no answer, but the server answers a no-cors request: "does not let this page"', function () {
        start([], 'answers');
        assert.ok(shown().indexOf('does not let this page use it') >= 0, shown());
    });
    check('no answer and no fetch to tell why: the general text', function () {
        start([], null);
        assert.ok(shown().indexOf('Seedpipe cannot be reached') >= 0, shown());
    });
    check('an https page and a plain-http server elsewhere: the general text, no probe', function () {
        sandbox.location.protocol = 'https:';
        start([], 'refuses');
        sandbox.location.protocol = 'file:';
        assert.ok(shown().indexOf('Seedpipe cannot be reached') >= 0, shown());
    });
    check('a timeout is not retried', function () {
        start(['timeout'], 'refuses');
        assert.strictEqual(attempts, 1);
        assert.ok(shown().indexOf('Seedpipe cannot be reached') >= 0, shown());
    });
    check('the service comes back during the retries: no error', function () {
        var add = routes['POST /api/v1/torrents'];
        routes['POST /api/v1/torrents'] = { json: { info_hash: 'aa' } };
        start(['error', 'pass', 'pass', 'pass', 'pass'], 'refuses');
        routes['POST /api/v1/torrents'] = add;
        assert.deepStrictEqual(waits, [1000]);
        assert.ok(shown().indexOf('class="error"') < 0, shown());
        assert.ok(shown().indexOf('torrent-file') >= 0, shown());
    });
    $.ajax = ajax;
    sandbox.setTimeout = timer;
    delete sandbox.fetch;
}());

// A local Android playback may wake the engine. Only the API gets the torrent and token.
(function () {
    var ajax = $.ajax, timer = sandbox.setTimeout, platform = Lampa.Platform.is, modal = Lampa.Modal.open;
    var base = store.seedpipe_url, add = routes['POST /api/v1/torrents'];
    var pending, back, calls, probes, failures;
    var local = 'http://127.0.0.1:7373';
    Lampa.Platform.is = function (name) { return name === 'android'; };
    Lampa.Modal.open = function (params) { back = params.onBack; modal(params); };
    sandbox.AndroidJS = { openBrowser: function (url) { calls.push(url); } };
    sandbox.setTimeout = function (fn, ms) { if (ms) pending.push(fn); else fn(); };
    routes['POST /api/v1/torrents'] = { json: { info_hash: 'aa' } };
    $.ajax = function (options) {
        if (options.type === 'HEAD') {
            probes++;
            assert.strictEqual(options.url, local + '/seedpipe.js');
            assert.strictEqual(options.cache, false);
            assert.ok(!options.headers && !options.data);
            if (probes <= failures) return options.error({ status: 0, statusText: 'error' });
            return options.success();
        }
        if (options.type === 'POST') calls.push(JSON.parse(options.data).link);
        ajax(options);
    };
    function start(down, url) {
        calls = [];
        pending = [];
        probes = 0;
        failures = down;
        store.seedpipe_url = url || local;
        Lampa.Torrent.start({ InfoHash: 'aa' }, { title: 'Film' });
    }
    check('cold start: wake once, wait for the service, then add once and list files', function () {
        start(2);
        assert.deepStrictEqual(calls, ['seedpipe://start']);
        pending.shift()();
        assert.deepStrictEqual(calls, ['seedpipe://start']);
        pending.shift()();
        assert.deepStrictEqual(calls, ['seedpipe://start', 'aa']);
        assert.ok(markup.join('').includes('torrent-file'));
    });
    check('Back during startup cancels the add', function () {
        start(1);
        back();
        pending.shift()();
        assert.deepStrictEqual(calls, ['seedpipe://start']);
        assert.strictEqual(probes, 1);
    });
    check('a new selection replaces the one waiting for startup', function () {
        start(1);
        Lampa.Torrent.start({ InfoHash: 'bb' }, { title: 'Another film' });
        pending.shift()();
        assert.deepStrictEqual(calls, ['seedpipe://start', 'bb']);
    });
    check('unavailable app: bounded wait and a manual start hint', function () {
        start(Infinity);
        while (pending.length && probes < 100) pending.shift()();
        assert.deepStrictEqual(calls, ['seedpipe://start']);
        assert.ok(markup.join('').includes('Seedpipe is not running'));
    });
    check('a running server, remote address or absent bridge never launches an app', function () {
        start(0);
        assert.deepStrictEqual(calls, ['aa']);
        start(1, base);
        assert.strictEqual(probes, 0);
        assert.deepStrictEqual(calls, ['aa']);
        delete sandbox.AndroidJS;
        start(1);
        assert.strictEqual(probes, 0);
        assert.deepStrictEqual(calls, ['aa']);
    });
    check('an Android client that refuses the link gives a manual start hint', function () {
        sandbox.AndroidJS = { openBrowser: function () { throw new Error('unsupported'); } };
        start(1);
        assert.deepStrictEqual(calls, []);
        assert.ok(markup.join('').includes('Seedpipe is not running'));
        delete sandbox.AndroidJS;
    });
    store.seedpipe_url = base;
    routes['POST /api/v1/torrents'] = add;
    $.ajax = ajax;
    sandbox.setTimeout = timer;
    Lampa.Platform.is = platform;
    Lampa.Modal.open = modal;
}());

// No token: ask Seedpipe for access, show its number, collect the token, then go on.
(function () {
    var timer = sandbox.setTimeout, ajax = $.ajax, platform = Lampa.Platform.is, modal = Lampa.Modal.open;
    var add = routes['POST /api/v1/torrents'], url = store.seedpipe_url;
    var ask = 'POST /api/v1/access/ask', claim = 'POST /api/v1/access/claim';
    var asked = { json: { secret: 's3cret', code: '42', expires_in_secs: 300 } };
    var pending, back, sent;
    // Only the wait before the next look at the answer.
    sandbox.setTimeout = function (fn, ms) { if (ms === 2000) pending.push(fn); };
    Lampa.Modal.open = function (params) { back = params.onBack; modal(params); };
    $.ajax = function (options) {
        sent.push(options.type + ' ' + options.url.replace(store.seedpipe_url, '') +
            (options.headers && options.headers.Authorization ? ' +token' : ''));
        ajax(options);
    };
    function reset(saved) {
        pending = [];
        sent = [];
        store.seedpipe_token = saved;
        store.seedpipe_request = '';
        routes[ask] = asked;
        routes[claim] = { json: { status: 'pending' } };
        routes['POST /api/v1/torrents'] = { json: { info_hash: 'aa' } };
    }
    function begin(saved) {
        reset(saved);
        Lampa.Torrent.start({ InfoHash: 'aa' }, { title: 'Film' });
    }
    check('no token: ask, show the number, and play on once allowed', function () {
        begin('');
        assert.deepStrictEqual(sent, [ask]);
        assert.ok(text.indexOf('42') >= 0, text.join());
        pending.shift()();
        assert.strictEqual(pending.length, 1, 'still waiting');
        routes[claim] = { json: { status: 'allowed', token: 'given' } };
        pending.shift()();
        assert.strictEqual(store.seedpipe_token, 'given');
        assert.deepStrictEqual(sent.slice(-2), ['POST /api/v1/torrents +token', 'GET /api/v1/torrents/aa/files +token']);
        assert.ok(markup.join('').includes('torrent-file'));
    });
    check('a refusal or an expired request is told, and nothing is saved', function () {
        [[{ json: { status: 'denied' } }, 'not allowed'], [{ status: 404, problem: {} }, 'in time']].forEach(function (end) {
            begin('');
            routes[claim] = end[0];
            pending.shift()();
            assert.strictEqual(store.seedpipe_token, '');
            assert.ok(markup[markup.length - 1].includes(end[1]), markup[markup.length - 1]);
            assert.strictEqual(pending.length, 0);
        });
    });
    check('asking again while the last question waits: wait, then ask afresh', function () {
        var later = [], wait = sandbox.setTimeout;
        sandbox.setTimeout = function (fn, ms) { if (ms === 10000) later.push(fn); else wait(fn, ms); };
        reset('');
        routes[ask] = { status: 429, problem: { type: 'urn:seedpipe:problem:access-request-waiting', detail: 'wait' } };
        Lampa.Torrent.start({ InfoHash: 'aa' }, { title: 'Film' });
        assert.deepStrictEqual(sent, [ask]);
        assert.strictEqual(later.length, 1, 'no error, a second ask is due');
        routes[ask] = asked;
        later.shift()();
        assert.deepStrictEqual(sent, [ask, ask]);
        assert.ok(text.indexOf('42') >= 0, text.join());
        sandbox.setTimeout = wait;
    });
    check('Back stops waiting', function () {
        markup.push('');
        begin('');
        back();
        pending.shift()();
        assert.deepStrictEqual(sent, [ask]);
    });
    check('a refused token asks once, then the error shows', function () {
        begin('old');
        routes['POST /api/v1/torrents'] = { status: 401, problem: {} };
        sent = [];
        Lampa.Torrent.start({ InfoHash: 'aa' }, { title: 'Film' });
        assert.deepStrictEqual(sent, ['POST /api/v1/torrents +token', ask + ' +token']);
        routes[claim] = { json: { status: 'allowed', token: 'new' } };
        pending.pop()();
        assert.strictEqual(store.seedpipe_token, 'new');
        assert.strictEqual(sent.filter(function (call) { return call.indexOf(ask) === 0; }).length, 1);
        assert.ok(markup[markup.length - 1].includes('refused the token'));
    });
    check('Settings > Connect asks too, then says it is connected', function () {
        reset('');
        testButton();
        routes[claim] = { json: { status: 'allowed', token: 'given' } };
        pending.shift()();
        assert.deepStrictEqual(sent.slice(-1), ['GET /api/v1/torrents?limit=1 +token']);
        assert.ok(markup[markup.length - 1].includes('Connected'));
    });
    check('on the same Android TV the question opens over Lampa, after asking', function () {
        store.seedpipe_url = 'http://127.0.0.1:7373';
        routes['HEAD /seedpipe.js'] = { json: null };
        var opened = [];
        Lampa.Platform.is = function (name) { return name === 'android'; };
        sandbox.AndroidJS = { openBrowser: function (link) { opened.push([link, sent[sent.length - 1]]); } };
        begin('');
        assert.ok(sent[0].indexOf('HEAD ') === 0);
        assert.deepStrictEqual(opened, [['seedpipe://connect', ask]]);
        markup.push('');
        delete sandbox.AndroidJS;
        Lampa.Platform.is = platform;
        store.seedpipe_url = url;
    });
    check('cold start without a token: the link that also asks', function () {
        reset('');
        store.seedpipe_url = 'http://127.0.0.1:7373';
        var opened = [], down = true;
        var plain = $.ajax;
        $.ajax = function (options) {
            if (options.type === 'HEAD' && down) return options.error({ status: 0, statusText: 'error' });
            plain(options);
        };
        var wait = sandbox.setTimeout, probes = [];
        sandbox.setTimeout = function (fn, ms) { if (ms === 500) probes.push(fn); else wait(fn, ms); };
        Lampa.Platform.is = function (name) { return name === 'android'; };
        sandbox.AndroidJS = { openBrowser: function (link) { opened.push(link); } };
        Lampa.Torrent.start({ InfoHash: 'aa' }, { title: 'Film' });
        assert.deepStrictEqual(opened, ['seedpipe://connect']);
        assert.deepStrictEqual(sent, [], 'nothing asked of a stopped engine');
        down = false;
        probes.shift()();
        assert.deepStrictEqual(sent.slice(-1), [ask]);
        assert.deepStrictEqual(opened, ['seedpipe://connect', 'seedpipe://connect'], 'now with a request to show');
        markup.push('');
        delete sandbox.AndroidJS;
        Lampa.Platform.is = platform;
        store.seedpipe_url = url;
        sandbox.setTimeout = wait;
        $.ajax = plain;
    });
    // A TV short of memory closes Lampa while the user answers in the Seedpipe app.
    function closedAndOpened(answer) {
        pending = [];
        sent = [];
        text.length = markup.length = 0;
        markup.push('');
        routes[claim] = answer;
        var fresh = {};
        for (var key in sandbox) fresh[key] = sandbox[key];
        fresh.window = fresh;
        fresh.seedpipe_plugin_ready = false;
        vm.runInNewContext(SOURCE, fresh, { filename: 'seedpipe.js' });
    }
    var allowed = { json: { status: 'allowed', token: 'given' } }, waiting = { json: { status: 'pending' } };
    check('allowed while Lampa was closed: collected at its next start', function () {
        begin('');
        closedAndOpened(allowed);
        assert.deepStrictEqual(sent, [claim]);
        assert.strictEqual(store.seedpipe_token, 'given');
        assert.ok(markup.join('').includes('Connected'), markup.join(''));
        closedAndOpened(allowed);
        assert.deepStrictEqual(sent, [], 'collected once');
    });
    check('a refused token is replaced that way too', function () {
        begin('old');
        routes['POST /api/v1/torrents'] = { status: 401, problem: {} };
        Lampa.Torrent.start({ InfoHash: 'aa' }, { title: 'Film' });
        closedAndOpened(allowed);
        assert.strictEqual(store.seedpipe_token, 'given');
    });
    check('opened again before the answer: the same number, not a second request', function () {
        begin('');
        closedAndOpened(waiting);
        assert.deepStrictEqual(sent, [claim]);
        assert.strictEqual(markup.join(''), '', 'nothing to tell yet');
        Lampa.Torrent.start({ InfoHash: 'aa' }, { title: 'Film' });
        assert.deepStrictEqual(sent, [claim, claim]);
        assert.ok(text.indexOf('42') >= 0, text.join());
        routes[claim] = allowed;
        pending.shift()();
        assert.strictEqual(store.seedpipe_token, 'given');
        assert.deepStrictEqual(sent.slice(-1), ['GET /api/v1/torrents/aa/files +token']);
    });
    check('allowed after Back: no second question', function () {
        begin('');
        back();
        routes[claim] = allowed;
        sent = [];
        Lampa.Torrent.start({ InfoHash: 'aa' }, { title: 'Film' });
        assert.strictEqual(sent[0], claim);
        assert.ok(sent.indexOf(ask) < 0, sent.join());
        assert.strictEqual(store.seedpipe_token, 'given');
    });
    check('refused or gone while Lampa was closed: silent at the start, then asked afresh', function () {
        [{ json: { status: 'denied' } }, { status: 404, problem: {} }].forEach(function (answer) {
            begin('');
            closedAndOpened(answer);
            assert.strictEqual(store.seedpipe_token, '');
            assert.strictEqual(markup.join(''), '');
            Lampa.Torrent.start({ InfoHash: 'aa' }, { title: 'Film' });
            assert.deepStrictEqual(sent, [claim, ask]);
        });
        // Gone only by the time the user selects a torrent.
        begin('');
        routes[claim] = { status: 404, problem: {} };
        sent = [];
        Lampa.Torrent.start({ InfoHash: 'aa' }, { title: 'Film' });
        assert.deepStrictEqual(sent, [claim, ask]);
    });
    check('a request goes only to the server it was made to, and not past its time', function () {
        begin('');
        store.seedpipe_url = 'http://other:7373';
        closedAndOpened(allowed);
        assert.deepStrictEqual(sent, []);
        store.seedpipe_url = url;
        store.seedpipe_request.until = Date.now() - 1;
        closedAndOpened(allowed);
        assert.deepStrictEqual(sent, []);
        assert.strictEqual(store.seedpipe_token, '');
    });
    check('a server that takes no requests is used without a token', function () {
        reset('');
        routes[ask] = { status: 404, problem: {} };
        Lampa.Torrent.start({ InfoHash: 'aa' }, { title: 'Film' });
        Lampa.Torrent.start({ InfoHash: 'aa' }, { title: 'Film' });
        assert.strictEqual(sent.filter(function (call) { return call === ask; }).length, 1);
        assert.ok(markup.join('').includes('torrent-file'));
    });
    check('a server that takes no requests but wants a token: type it, not Connect', function () {
        reset('');
        routes[ask] = { status: 404, problem: {} };
        routes['POST /api/v1/torrents'] = { status: 401, problem: {} };
        markup.length = 0;
        Lampa.Torrent.start({ InfoHash: 'aa' }, { title: 'Film' });
        assert.ok(markup.join('').includes('takes no access requests'), markup.join(''));
    });
    store.seedpipe_request = '';
    store.seedpipe_token = 'token';
    routes['POST /api/v1/torrents'] = add;
    $.ajax = ajax;
    sandbox.setTimeout = timer;
    Lampa.Modal.open = modal;
}());

// The Torrents page without a token. Lampa starts a page right after creating it, and that
// closes whatever modal is open: the question must come after it.
(function () {
    var ajax = $.ajax, modal = Lampa.Modal.open, close = Lampa.Modal.close, active = Lampa.Activity.active;
    var ask = 'POST /api/v1/access/ask', list = 'GET /api/v1/torrents?sort=added&order=desc';
    var url = store.seedpipe_url, open = null, later = [], result = null, handlers = null;
    var pages = {};
    var saved = { Maker: Lampa.Maker, add: Lampa.Component.add };
    Lampa.Modal.open = function (params) { open = params; modal(params); };
    Lampa.Modal.close = function () { open = null; };
    Lampa.Component.add = function (name, page) { pages[name] = page; };
    Lampa.Maker = {
        make: function () { return { use: function (h) { if (h.onCreate) handlers = h; } }; },
        module: function () { return { only: function () {} }; }
    };
    routes['GET /api/v1/resume'] = { json: [] };
    var fresh = {};
    for (var key in sandbox) fresh[key] = sandbox[key];
    fresh.window = fresh;
    fresh.seedpipe_plugin_ready = false;
    fresh.setTimeout = function (fn, ms) { later.push([fn, ms]); };
    vm.runInNewContext(SOURCE, fresh, { filename: 'seedpipe.js' });
    function visit(where) {
        later = [];
        result = null;
        open = null;
        var object = { activity: {} };
        Lampa.Activity.active = function () { return where === 'left' ? { activity: {} } : object; };
        pages.seedpipe(object);
        handlers.onCreate.call({
            build: function (data) { result = data.results.length; },
            empty: function () { result = 0; }
        });
        if (open) open.onBack();
        later.splice(0).forEach(function (timer) { if (!timer[1]) timer[0](); });
    }
    check('the Torrents page asks once Lampa has started it, then lists', function () {
        store.seedpipe_url = 'http://tv:7373';
        store.seedpipe_token = '';
        routes[list] = { json: [{ info_hash: 'aa', title: 'Film' }] };
        routes[ask] = { json: { secret: 's', code: '77', expires_in_secs: 300 } };
        visit();
        assert.ok(open, 'the question stays open');
        assert.ok(text.indexOf('77') >= 0);
        routes['POST /api/v1/access/claim'] = { json: { status: 'allowed', token: 'given' } };
        later.shift()[0]();
        assert.strictEqual(open, null);
        assert.strictEqual(result, 1);
    });
    check('a page the user left asks nothing; a server without a token just lists', function () {
        store.seedpipe_token = '';
        visit('left');
        assert.strictEqual(open, null);
        routes[ask] = { status: 404, problem: {} };
        visit();
        assert.strictEqual(result, 1);
        visit();
        assert.strictEqual(result, 1);
        markup.push('');
    });
    store.seedpipe_token = 'token';
    store.seedpipe_url = url;
    $.ajax = ajax;
    Lampa.Modal.open = modal;
    Lampa.Modal.close = close;
    Lampa.Activity.active = active;
    Lampa.Maker = saved.Maker;
    if (!saved.Maker) delete Lampa.Maker;
    Lampa.Component.add = saved.add;
}());

// Posters: no account email sent, and a page whose cards Lampa loads itself.
(function () {
    var add = routes['POST /api/v1/torrents'];
    routes['POST /api/v1/torrents'] = { json: { info_hash: 'aa' } };
    var ajax = $.ajax;
    var sent = [];
    $.ajax = function (options) {
        if (options.type === 'POST' && /\/torrents$/.test(options.url)) sent.push(JSON.parse(options.data).poster_url);
        ajax(options);
    };
    var image = 'https://imagetmdb.com/t/p/w500/a-B_1.jpg';
    [image + '?email=me%40example.test', image + '?w=1&email=', image, './img/img_broken.svg'].forEach(function (img) {
        Lampa.Torrent.start({ InfoHash: 'aa' }, { id: 7, title: 'Film', img: img });
    });
    assert.deepStrictEqual(sent, [image, image + '?w=1', image, undefined]);
    $.ajax = ajax;
    routes['POST /api/v1/torrents'] = add;

    var posters = {
        'https://image.tmdb.org/t/p/w500/a-B_1.jpg': '/a-B_1.jpg',
        'https://imagetmdb.com/t/p/original/b.png?email=': '/b.png',
        'http://lampa.byskaz.ru/tmdb/img/t/p/w300/c.jpg': '/c.jpg',
        'https://example.test/poster.jpg': undefined
    };
    routes['GET /api/v1/resume'] = { json: [] };
    routes['GET /api/v1/torrents?sort=added&order=desc'] = {
        json: Object.keys(posters).map(function (url, i) { return { info_hash: 'h' + i, title: 'Film', poster_url: url }; })
    };
    var pages = {};
    var built = null;
    var lampa = {
        Maker: {
            make: function () {
                return { use: function (hooks) { hooks.onCreate.call({ build: function (data) { built = data.results; }, empty: function () {} }); } };
            },
            module: function () { return { only: function () { return 0; } }; }
        },
        Component: { get: function () { return null; }, add: function (name, page) { pages[name] = page; } }
    };
    var again = Object.assign({}, sandbox, { seedpipe_plugin_ready: false, Lampa: Object.assign({}, Lampa, lampa) });
    again.window = again;
    vm.runInNewContext(SOURCE, again, { filename: 'seedpipe.js' });
    pages.seedpipe({});
    // Copied: the plugin's arrays come from its own context.
    assert.deepStrictEqual(Array.from(built, function (card) { return card.poster_path; }), Object.values(posters));
    assert.strictEqual(built[0].movie.poster_path, '/a-B_1.jpg');
    checks++;
    console.log('ok - posters: no email sent, TMDB ones load through Lampa');

    // More than a page of the API (500): every kept one shows, the one being watched first and once.
    var many = [];
    for (var i = 0; i < 620; i++) many.push({ info_hash: 'm' + i, title: 'Film ' + i, temporary: i % 10 === 0 });
    routes['GET /api/v1/torrents?sort=added&order=desc'] = { json: many };
    routes['GET /api/v1/resume'] = { json: [{ info_hash: 'm619', file_index: 3 }] };
    pages.seedpipe({});
    assert.strictEqual(built.length, 558);
    assert.strictEqual(built[0].hash, 'm619');
    assert.strictEqual(built[0].file, 3);
    assert.strictEqual(built[557].hash, 'm618');
    checks++;
    console.log('ok - posters: a library longer than one page of the API');
}());

// The raw source holds a placeholder that seedpipe's build fills in; run as
// is, the plugin calls itself "dev" rather than show the placeholder.
assert.ok(/var VERSION = '@SEEDPIPE_VERSION@';/.test(SOURCE), 'version placeholder missing');
assert.strictEqual(testField && testField.description, 'seedpipe dev');
checks++;
console.log('ok - version placeholder, shown as dev when unfilled');

console.log(checks + ' checks passed');
