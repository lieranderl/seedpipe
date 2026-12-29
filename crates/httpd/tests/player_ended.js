// What the web player reports when the browser says that a file ended, whether
// Play all goes on, and what it does once it is too far behind (player.js):
//   node crates/httpd/tests/player_ended.js
"use strict";
const assert = require("assert");
const fs = require("fs");
const path = require("path");
const vm = require("vm");

const source = fs.readFileSync(path.join(__dirname, "..", "src/web_ui/assets/player.js"), "utf8");
const settle = () => new Promise((resolve) => setImmediate(resolve));

function element(extra = {}) {
  const listeners = {};
  return {
    dataset: {}, style: { setProperty() {} }, options: [], tagName: "DIV", hidden: false, value: "", textContent: "",
    classList: { add() {}, remove() {}, toggle() {} },
    addEventListener(type, listener) { (listeners[type] ||= []).push(listener); },
    fire(type) { for (const listener of listeners[type] || []) listener({}); },
    querySelector: () => element(), querySelectorAll: () => [], getAttribute: () => null,
    setAttribute() {}, removeAttribute() {}, append() {}, add() {},
    replaceChildren(...children) { this.textContent = children.map((c) => c.textContent ?? c).join(""); },
    ...extra,
  };
}

// Start an HLS file whose header says `duration` seconds.
async function play(duration) {
  const posts = [];
  const visited = [];
  const timers = [];
  const starts = [];
  const closed = [];
  const events = {};
  const streams = [];
  const plays = [];
  const media = element({
    tagName: "VIDEO", seekable: { length: 0 }, readyState: 4, currentTime: 0, volume: 1, paused: false, ended: false,
    defaultPlaybackRate: 1, buffered: [], load() {}, play: async () => { plays.push(1); }, pause() {},
  });
  const classes = new Set();
  const classList = { add: (name) => classes.add(name), remove: (name) => classes.delete(name), toggle() {} };
  const parts = { stage: element({ querySelector: () => media, classList }) };
  const page = element({
    dataset: { startMs: "0", file: "0", playerRoute: "/player", hlsStart: "/hls", next: "/next", playAll: "" },
    querySelector: (name) => (parts[name] ||= element()),
  });
  parts["[data-stage]"] = parts.stage;
  const answer = (status, body) => ({ status, ok: status < 300, redirected: false, json: async () => body });
  class Hls {
    static isSupported() { return true; }
    static Events = { ERROR: "error", LEVEL_UPDATED: "updated" };
    static ErrorDetails = {};
    constructor() { streams.push(this); }
    on(type, listener) { events[type] = listener; }
    loadSource() {} attachMedia() {} destroy() {}
  }
  const window = element({ Hls });
  vm.runInNewContext(source, {
    window, Hls, Intl, AbortController,
    document: element({
      documentElement: { lang: "en" }, querySelector: () => page, createElement: () => element(),
    }),
    localStorage: { getItem: () => null, setItem() {} },
    location: { assign: (url) => visited.push(url) },
    matchMedia: () => element({ matches: false }),
    setInterval() {}, clearInterval() {}, clearTimeout() {},
    setTimeout: (run, delay) => timers.push({ run, delay }),
    async fetch(url, options = {}) {
      if (url === "/player/position") posts.push(JSON.parse(options.body));
      if (url === "/hls") {
        starts.push(JSON.parse(options.body).start_ms);
        return answer(202, { url: "/session" });
      }
      if (url === "/session" && options.method === "DELETE") closed.push(url);
      if (url === "/session") {
        return answer(200, { state: "ready", start_ms: 0, duration_ms: duration * 1000, stream: "/stream" });
      }
      return answer(404);
    },
  });
  for (let i = 0; i < 5; ++i) await settle();
  media.fire("canplay");
  media.fire("playing");
  return { media, posts, visited, timers, classes, parts, starts, closed, plays, events, streams };
}

// Play it until it ends at `at`.
async function end(at, duration) {
  const { media, posts, visited, timers, classes, parts } = await play(duration);
  for (const { run, delay } of timers) if (delay === 2600) run();
  assert(classes.has("is-idle"), "the controls hide during playback");
  media.currentTime = at;
  media.ended = media.paused = true;
  media.fire("ended");
  await settle();
  assert(!classes.has("is-idle"), "Retry or Replay is in sight");
  for (const { run, delay } of timers) if (delay === 5000) run();
  return { last: posts.at(-1), next: visited.length > 0, status: parts["[data-player-status]"].textContent };
}

(async () => {
  const film = 6000;
  for (const [at, duration, watched] of [
    [film, film, true],
    [film - 0.06, film, true], // the header rounds up
    [film - 4, film, true], // the header claims more than the tracks hold
    [40, 42, true],
    [18, 100, false], // the stream broke off
    [film - 600, film, false],
    [film - 121, film, false],
  ]) {
    const name = `ended at ${at} of ${duration}`;
    const { last, next, status } = await end(at, duration);
    const want = { position_ms: Math.round(1000 * (watched ? duration : at)), duration_ms: duration * 1000 };
    assert.deepStrictEqual(last, want, name);
    assert.strictEqual(next, watched, name);
    assert.strictEqual(status.startsWith("Browser playback stopped."), !watched, name);
  }
  // Without a duration the end is taken at its word.
  const { last, next } = await end(18, 0);
  assert.deepStrictEqual(last, { position_ms: 18000, duration_ms: null });
  assert.strictEqual(next, true);
  // The oldest segment left is at `from` when the player stands at 38 s.
  const behind = [
    [2, 72, true], [3, 72, true], [4, 72, false], [2, 30, false],
    // hls.js skips from a quarter of a second on.
    [2, 38.5, true], [2, 38.2, false],
    // The conversion is finished, and with it the updates: the player runs dry.
    [2, 72, true, "waiting"], [2, 30, false, "waiting"],
  ];
  for (const [readyState, from, again, event] of behind) {
    const { media, starts, events, streams } = await play(film);
    media.currentTime = 38;
    media.readyState = readyState;
    const details = { fragmentStart: from };
    streams[0].latestLevelDetails = details;
    if (event) media.fire(event);
    else events.updated("updated", { details });
    for (let i = 0; i < 5; ++i) await settle();
    assert.deepStrictEqual(starts, again ? [0, 38000] : [0], `ready ${readyState}, from ${from}, ${event}`);
  }
  // Paused, it gives its place up at once, as after a long pause.
  {
    const { media, starts, closed, events } = await play(film);
    media.currentTime = 38;
    media.readyState = 2;
    media.paused = true;
    events.updated("updated", { details: { fragmentStart: 72 } });
    for (let i = 0; i < 5; ++i) await settle();
    assert.deepStrictEqual([starts, closed], [[0], ["/session"]]);
    media.fire("waiting");
    for (let i = 0; i < 5; ++i) await settle();
    assert.deepStrictEqual(starts, [0]);
  }
  // Pause and Play while it waits for data: it is to play, also after the restart.
  const { media, starts, plays, events } = await play(film);
  media.currentTime = 38;
  media.readyState = 2;
  media.paused = true;
  media.fire("pause");
  media.paused = false;
  media.fire("play");
  events.updated("updated", { details: { fragmentStart: 72 } });
  for (let i = 0; i < 5; ++i) await settle();
  assert.deepStrictEqual(starts, [0, 38000]);
  const before = plays.length;
  media.fire("canplay");
  assert.strictEqual(plays.length, before + 1);
  console.log("player ended: 18 cases pass");
})().catch((error) => {
  console.error(error);
  process.exit(1);
});
