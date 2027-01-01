# Seedpipe for Lampa

`seedpipe.js` is a [Lampa](https://github.com/yumata/lampa) plugin that plays
torrents from Lampa's search results through a seedpipe server, using
seedpipe's own `/api/v1`. Setup and behaviour are in
[docs/lampa.md](../../docs/lampa.md); seedpipe serves this file at
`/seedpipe.js` (cargo feature `lampa`, on by default, and in the TV app).

For Android playback on loopback, the plugin checks `HEAD /seedpipe.js`
without a token. If the service is down, Lampa's `AndroidJS.openBrowser`
sends `ACTION_VIEW` for `seedpipe://start`. The TV app's `WakeActivity`
starts the service, as `seedpipe://connect` does, and returns to Lampa. The
plugin waits for the server before sending the torrent over the usual API.

Without a token (or when the server refuses it) the plugin sends
`POST /api/v1/access/ask`, shows the returned number and polls
`POST /api/v1/access/claim` until the request is allowed in Seedpipe, then
keeps the token. The request itself is kept in Lampa's storage until it is
answered or its five minutes are over: a TV short of memory closes Lampa while
the user answers in the Seedpipe app, so the plugin collects the answer when
Lampa starts again, or goes on waiting with the same number. On loopback in the Android app it also opens
`seedpipe://connect`, whose `ConnectActivity` shows the question over Lampa.
Lampa pauses its page while covered, so the plugin asks first and opens second.
A server without these routes (404) is used as before, with the typed token.

It is plain ES5 with the jQuery Lampa provides, so it runs on the old browser
engines in TVs: edit it here and rebuild, and the server serves the new
version. The build embeds it gzipped and replaces `'@SEEDPIPE_VERSION@'` with
the server's version, so that placeholder must appear exactly once.

What it hooks in Lampa: `Lampa.Torrent.start`, `.opened` and `.back` (search
results), the `torrent` listener's long-press menu, `Lampa.Component` and
`Lampa.Menu` (the library, as Lampa's Torrents page or its own Seedpipe page),
`Lampa.SettingsApi` (its settings), `Lampa.Loading` (buffer progress),
`Lampa.Player.play` and `.playlist` (with `torrent_hash`, so the player chosen
for torrents is used), Lampa's `torrent_server_other` setting (the stream's
origin, written before each playback when empty or last written by the plugin,
which `seedpipe_server_other` remembers: with `torrent_hash`, Lampa then counts
the video as a torrent and plays no advert), `Lampa.Timeline` (progress, kept in step with
seedpipe's resume marks), `Lampa.PlayerVideo` (a film goes on from its place
instead of showing its start first: see below) and `Lampa.Plugins` (keeps a
loopback plugin address on `http`).

Lampa's own player opens a film at 0 and jumps at its first `timeupdate`
(`src/interaction/player/timeline.js` there). For its files the plugin sets the
place earlier: with `webapis.avplay.seekTo` between Samsung's `open` and
`prepareAsync`, for which it wraps `prepareAsync` for one call, and at
`loadedmetadata` for a `<video>`. On LG, Lampa opens each film a second time
after it has read the tracks, and `reset_continue` tells of that. Until the
player tells a time, `timeline.stop_recording` keeps Lampa from jumping and
from saving a time, and a black element covers the picture. If the first time
is not the place, the plugin jumps as Lampa does.
