package io.seedpipe.tv;

import android.net.Uri;
import android.os.SystemClock;
import android.util.Log;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.net.SocketException;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.io.InterruptedIOException;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.IntConsumer;
import javax.net.ssl.SSLException;
import org.json.JSONArray;
import org.json.JSONObject;

final class SeedpipeApi {
    private static final String TAG = "Seedpipe";
    private static final String TORRENTS = "/api/v1/torrents";
    /** Magnets being added, by info hash. */
    private static final String ADDS = "/api/v1/adds/";
    /** Continue watching: files that stopped part-way, newest first. */
    private static final String CONTINUE_WATCHING = "/api/v1/resume?limit=100";
    private static final String STATUS = "/api/v1/status";
    private static final String SETTINGS = "/api/v1/settings";
    /** Apps asking for the token ({@link AccessPrompt}). */
    private static final String ACCESS_REQUESTS = "/api/v1/access/requests";
    private static final String PAIRING = "/api/v1/pairing";
    /** Read timeout for the short status calls polled while buffering. */
    private static final int POLL_TIMEOUT = 5000;
    /** Read timeout for starting a prebuffer: the server may first load a stored torrent (up to 20 s). */
    private static final int PREBUFFER_START_TIMEOUT = 25000;
    /** Read timeout for adding a torrent: the server may first load a stored one, or wait for a magnet's metadata (up to 20 s). */
    private static final int ADD_TIMEOUT = 25000;
    /** Read timeout for a poster search: the server gives TMDB up to 15 s. */
    private static final int POSTERS_TIMEOUT = 20000;
    /** Read timeout for everything else: the server answers at once, so a long wait means it is wedged. */
    private static final int DEFAULT_TIMEOUT = 15000;
    static final String TOO_SLOW = "too_slow";
    /** The connection each thread has open, so {@link #abort} can cut a cancelled request off. */
    private static final ConcurrentHashMap<Thread, HttpURLConnection> OPEN = new ConcurrentHashMap<>();
    private final String origin;
    private final String token;
    private final boolean webConsole;
    private final boolean lanControl;
    private final boolean webApps;
    /** Another server ({@link RemoteServer}), not this device's engine. */
    private final boolean remote;
    /** The prebuffer session this app last used for a file, by the path of the file's shared one: both are paths. */
    private final Map<String, String> buffers = new ConcurrentHashMap<>();
    /** Another server's clock at its last answer (Unix ms) and this device's uptime then, for {@link #now}. */
    private volatile long[] answered;

    /** Another server; an empty {@code token} only asks for access. */
    SeedpipeApi(String origin, String token) {
        this(origin, token, true, true, true, true);
    }

    SeedpipeApi(String origin, String token, boolean webConsole, boolean lanControl, boolean webApps) {
        this(origin, token, webConsole, lanControl, webApps, false);
    }

    private SeedpipeApi(String origin, String token, boolean webConsole, boolean lanControl, boolean webApps, boolean remote) {
        this.remote = remote;
        this.origin = origin;
        this.token = token;
        this.webConsole = webConsole;
        this.lanControl = lanControl;
        this.webApps = webApps;
    }

    /** Whether this engine serves the phone console at /ui. */
    boolean webConsole() { return webConsole; }

    /** Whether this engine's API answers other devices on the network that send the token. */
    boolean lanControl() { return lanControl; }

    /** Whether web pages of any origin (Lampa) may call this engine's API with the token. */
    boolean webApps() { return webApps; }

    /** This server's address on the TV itself, for apps running here. */
    String localOrigin() { return origin; }

    String consoleUrl() { return origin + "/ui"; }

    /** This server's address for other devices on the network, or null offline. */
    String lanOrigin() {
        if (remote) return origin;
        String address = lanAddress();
        return address == null ? null : "http://" + address + ":" + Uri.parse(origin).getPort();
    }

    /** The console address other devices on the network can open, or null offline. */
    String lanConsoleUrl() {
        String lan = lanOrigin();
        return lan == null ? null : lan + "/ui";
    }

    /**
     * The LAN console address that also signs the browser in with the one-time pairing
     * {@code code} (in the fragment, which the browser never sends), or null offline.
     */
    String pairingUrl(String code) {
        String console = lanConsoleUrl();
        return console == null ? null : console + "#code=" + Uri.encode(code);
    }

    /**
     * A new one-time pairing code ({@code POST /api/v1/pairing}): {@code code} ("XXXX-XXXX") and
     * {@code expires_in_secs}. It replaces the last one and works once.
     */
    JSONObject pairingCode() throws Exception {
        // An empty body: some HttpURLConnection versions refuse a POST without one.
        return new JSONObject(request("POST", PAIRING, new byte[0], "application/json", DEFAULT_TIMEOUT));
    }

    /** Asks this server for its token as {@code name}: {@code secret}, {@code code} and {@code expires_in_secs}. */
    JSONObject askAccess(String name) throws Exception {
        return post("/api/v1/access/ask", new JSONObject().put("name", name));
    }

    /** The answer to {@link #askAccess}: {@code status} pending, denied or allowed, then with {@code token}. */
    JSONObject claimAccess(String secret) throws Exception {
        return post("/api/v1/access/claim", new JSONObject().put("secret", secret));
    }

    private JSONObject post(String path, JSONObject body) throws Exception {
        return new JSONObject(request("POST", path, body.toString().getBytes(StandardCharsets.UTF_8), "application/json", POLL_TIMEOUT));
    }

    /** The server answered with an error {@code status}. */
    static final class Refused extends IOException {
        final int status;
        /** To an add: the server still looks for the magnet's metadata ({@link AddWait}). */
        final boolean searching;

        Refused(int status, String message) {
            this(status, message, false);
        }

        Refused(int status, String message, boolean searching) {
            super(message);
            this.status = status;
            this.searching = searching;
        }
    }

    /**
     * This server's engine settings: the shape of {@link SeedpipeService#settingsNative}, plus
     * {@code locked} (fixed by its start options), {@code persisted} and {@code restart_required}.
     */
    JSONObject settings() throws Exception {
        return new JSONObject(request("GET", SETTINGS, null, null, POLL_TIMEOUT));
    }

    /** Saves the settings {@code edits} names (null: the default); the others keep their value. */
    void saveSettings(JSONObject edits) throws Exception {
        request("PATCH", SETTINGS, edits.toString().getBytes(StandardCharsets.UTF_8), "application/json", DEFAULT_TIMEOUT);
    }

    /** Asks this server to restart its engine with the saved settings; it returns at once. */
    void restartEngine() throws Exception {
        request("POST", "/api/v1/restart", new byte[0], "application/json", DEFAULT_TIMEOUT);
    }

    /** The apps waiting to be allowed, oldest first ({@code GET /api/v1/access/requests}). */
    JSONArray accessRequests() throws Exception {
        return new JSONArray(request("GET", ACCESS_REQUESTS, null, null, POLL_TIMEOUT));
    }

    /** Gives the app of a request the token, or refuses it. */
    void answerAccess(String id, boolean allow) throws Exception {
        String path = ACCESS_REQUESTS + "/" + Uri.encode(id);
        if (allow) request("POST", path + "/allow", new byte[0], "application/json", DEFAULT_TIMEOUT);
        else request("DELETE", path, null, null, DEFAULT_TIMEOUT);
    }

    /** This client after the engine turned Web apps or Control from network on by itself. */
    SeedpipeApi opened(boolean lanControl, boolean webApps) {
        return new SeedpipeApi(origin, token, webConsole, lanControl, webApps);
    }

    /** This device's own address on the network, or null offline. */
    static String lanAddress() {
        String fallback = null;
        try {
            for (NetworkInterface face : Collections.list(NetworkInterface.getNetworkInterfaces())) {
                if (!face.isUp() || face.isLoopback()) continue;
                for (InetAddress address : Collections.list(face.getInetAddresses())) {
                    if (!(address instanceof Inet4Address) || address.isLoopbackAddress()) continue;
                    if (address.isSiteLocalAddress()) return address.getHostAddress();
                    if (fallback == null) fallback = address.getHostAddress();
                }
            }
        } catch (SocketException | NullPointerException error) {
            Log.w(TAG, "Listing network interfaces failed", error);
            // No interfaces to report.
        }
        return fallback;
    }

    String managementToken() { return token; }

    JSONArray torrents() throws Exception {
        return new JSONArray(request(TORRENTS, null, null));
    }

    /** The library listing for the periodic refresh, with a short read timeout (the next tick retries). */
    JSONArray torrentsPoll() throws Exception {
        return new JSONArray(request("GET", TORRENTS, null, null, POLL_TIMEOUT));
    }

    /**
     * Files that stopped part-way across the library, newest first ({@code GET /api/v1/resume}),
     * with a short read timeout: it rides along with the library poll.
     */
    JSONArray continueWatching() throws Exception {
        return new JSONArray(request("GET", CONTINUE_WATCHING, null, null, POLL_TIMEOUT));
    }

    /** Removes a torrent from the library ({@code DELETE /api/v1/torrents/{hash}}). */
    void remove(String hash) throws Exception {
        request("DELETE", torrent(hash), null, null, DEFAULT_TIMEOUT);
    }

    /**
     * Edits a torrent's details ({@code PATCH /api/v1/torrents/{hash}}): any of {@code category},
     * {@code title}, {@code original_title} and {@code poster_url}. Omitted fields are kept; null or
     * "" clears a text field. Returns the updated torrent summary.
     */
    JSONObject edit(String hash, JSONObject details) throws Exception {
        return new JSONObject(request("PATCH", torrent(hash), details.toString().getBytes(StandardCharsets.UTF_8),
                "application/json", DEFAULT_TIMEOUT));
    }

    /**
     * The posters TMDB has for a torrent's titles ({@code GET /api/v1/torrents/{hash}/posters}):
     * {@code title}, {@code year}, the {@code poster_url} to save and a smaller
     * {@code thumbnail_url} to show. Empty when it has none; null when the server has no TMDB key.
     */
    JSONArray posters(String hash) throws Exception {
        try {
            return new JSONArray(request("GET", torrent(hash) + "/posters", null, null, POSTERS_TIMEOUT));
        } catch (Refused refused) {
            if (refused.status == 409) return null;
            if (refused.status != 404) throw refused;
            // Another Seedpipe older than this search. A torrent that is gone fails here, saying so.
            summary(hash);
            throw new Refused(404, I18n.t("The Seedpipe in use is too old to search for posters. Update it first."));
        }
    }

    JSONArray files(String hash) throws Exception {
        return new JSONArray(request(torrent(hash) + "/files", null, null));
    }

    JSONObject mediaInfo(String hash, int index) throws Exception {
        return new JSONObject(request("GET", torrent(hash) + "/files/" + index + "/info",
                null, null, POLL_TIMEOUT));
    }

    /** Fetch the beginning briefly without moving an existing playback buffer. */
    JSONObject probeMediaInfo(String hash, int index) throws Exception {
        JSONObject info = mediaInfo(hash, index);
        if (!info.isNull("tracks")) return info;
        String path = prebufferPath(hash, index);
        JSONObject body = new JSONObject().put("seconds", 1).put("new_session", true);
        JSONObject started = new JSONObject(request("POST", path,
                body.toString().getBytes(StandardCharsets.UTF_8), "application/json", PREBUFFER_START_TIMEOUT));
        String session = path + "/" + started.getLong("session_id");
        try {
            for (int attempt = 0; attempt < 12; attempt++) {
                info = mediaInfo(hash, index);
                if (!info.isNull("tracks")) break;
                Thread.sleep(500);
            }
            return info;
        } finally {
            try {
                request("DELETE", session, null, null, POLL_TIMEOUT);
            } catch (IOException ignored) {
                // A failed cleanup is bounded by the server's lease.
            }
        }
    }

    /**
     * Adds a magnet link or info hash; returns the torrent summary. A {@code temporary} one is not
     * kept in the library; one the library has already stays kept. {@code details} are a new
     * torrent's own ({@link LinkDetails}, or empty); one the server has keeps those it has. A
     * poster the server does not take is left out. While the server looks for a magnet's metadata,
     * {@code waiting} gets the seconds so far every {@link AddWait#STEP_SECONDS}.
     */
    JSONObject addLink(String link, boolean temporary, Map<String, String> details, IntConsumer waiting) throws Exception {
        JSONObject payload = new JSONObject(details).put("link", link).put("wait_seconds", AddWait.STEP_SECONDS);
        if (temporary) payload.put("temporary", true);
        byte[] body = payload.toString().getBytes(StandardCharsets.UTF_8);
        var wait = new AddWait(SystemClock.elapsedRealtime());
        while (true) {
            try {
                return new JSONObject(request("POST", TORRENTS, body, "application/json", ADD_TIMEOUT));
            } catch (Refused refused) {
                long now = SystemClock.elapsedRealtime();
                if (!wait.goesOn(refused.status, refused.searching, now)) {
                    return addLink(link, temporary, withoutPoster(details, refused), waiting);
                }
                if (refused.searching) waiting.accept(wait.seconds(now));
            }
        }
    }

    /** Ends the search for the metadata of a magnet with this info {@code hash}; one that is over stays as it ended. */
    void cancelAdd(String hash) throws Exception {
        request("DELETE", ADDS + hash, null, null, POLL_TIMEOUT);
    }

    /**
     * The {@code details} for another try at an add the server {@code refused}: without the
     * poster, whose address may be what it refused. It checks that before it adds anything.
     */
    private static Map<String, String> withoutPoster(Map<String, String> details, Refused refused) throws Refused {
        if (refused.status != 400 || !details.containsKey("poster_url")) throw refused;
        var rest = new java.util.LinkedHashMap<>(details);
        rest.remove("poster_url");
        return rest;
    }

    /** Uploads a .torrent file; returns the torrent summary. The rest as for {@link #addLink}. */
    JSONObject addFile(InputStream input, boolean temporary, Map<String, String> details) throws Exception {
        return addFile(read(input, 16 * 1024 * 1024), temporary, details);
    }

    private JSONObject addFile(byte[] file, boolean temporary, Map<String, String> details) throws Exception {
        if (!temporary && details.isEmpty()) return new JSONObject(request(TORRENTS, file, "application/x-bittorrent"));
        var fields = new java.util.LinkedHashMap<>(details);
        if (temporary) fields.put("temporary", "true");
        String boundary = "seedpipe-" + java.util.UUID.randomUUID();
        try {
            return new JSONObject(request(TORRENTS, addForm(file, fields, boundary), "multipart/form-data; boundary=" + boundary));
        } catch (Refused refused) {
            return addFile(file, temporary, withoutPoster(details, refused));
        }
    }

    /** The add form for a .torrent file with {@code fields}, which a raw upload has no place for. */
    static byte[] addForm(byte[] file, Map<String, String> fields, String boundary) {
        var head = new StringBuilder();
        fields.forEach((name, value) -> head.append("--").append(boundary)
                .append("\r\nContent-Disposition: form-data; name=\"").append(name).append("\"\r\n\r\n").append(value).append("\r\n"));
        head.append("--").append(boundary)
                .append("\r\nContent-Disposition: form-data; name=\"torrent\"; filename=\"a.torrent\"\r\n")
                .append("Content-Type: application/x-bittorrent\r\n\r\n");
        byte[] start = head.toString().getBytes(StandardCharsets.UTF_8);
        byte[] end = ("\r\n--" + boundary + "--\r\n").getBytes(StandardCharsets.UTF_8);
        byte[] form = java.util.Arrays.copyOf(start, start.length + file.length + end.length);
        System.arraycopy(file, 0, form, start.length, file.length);
        System.arraycopy(end, 0, form, start.length + file.length, end.length);
        return form;
    }

    /** One torrent's summary, as the listing gives it. */
    JSONObject summary(String hash) throws Exception {
        return new JSONObject(request(torrent(hash), null, null));
    }

    /**
     * Cuts off the request {@code thread} is making, if any: its connection closes and the call
     * fails at once. With {@link Thread#interrupt} the thread makes no further calls.
     */
    static void abort(Thread thread) {
        HttpURLConnection connection = OPEN.get(thread);
        if (connection != null) connection.disconnect();
    }

    /** Registers another connection {@code thread} has open (the updater's), so {@link #abort} cuts it off too. */
    static void track(Thread thread, HttpURLConnection connection) {
        OPEN.put(thread, connection);
    }

    static void untrack(Thread thread, HttpURLConnection connection) {
        OPEN.remove(thread, connection);
    }

    /**
     * How long a player's links stay valid: the server's longest, for a long pause and for a
     * whole season in one go.
     */
    private static final int LINK_TTL_SECONDS = 43200;

    Uri playback(String hash, int index) throws Exception {
        byte[] payload = new JSONObject().put("file", index).put("ttl_seconds", LINK_TTL_SECONDS)
                .toString().getBytes(StandardCharsets.UTF_8);
        String path = new JSONObject(request(torrent(hash) + "/playback", payload, "application/json"))
                .getString("path");
        return streamUri(path);
    }

    /**
     * The query of a playback link for the whole torrent ({@code playback=...}), which opens any
     * of its files, subtitles included; "" when the server needs none.
     */
    String torrentCredential(String hash) throws Exception {
        byte[] payload = new JSONObject().put("ttl_seconds", LINK_TTL_SECONDS).toString().getBytes(StandardCharsets.UTF_8);
        String path = new JSONObject(request(torrent(hash) + "/playback", payload, "application/json"))
                .getString("path");
        int query = path.indexOf('?');
        return query < 0 ? "" : path.substring(query + 1);
    }

    /**
     * The link to an M3U playlist of {@code files} (indexes) in that order, signed with a
     * {@link #torrentCredential}. Null when VLC cannot use it: a server before 1.6 lists every
     * file whatever was asked, and one with a public origin links there, not to this address.
     */
    Uri playlist(String hash, String credential, List<Integer> files) {
        StringBuilder path = new StringBuilder("/playlist/").append(hash).append(".m3u?files=");
        for (int i = 0; i < files.size(); i++) path.append(i == 0 ? "" : ",").append(files.get(i));
        if (!credential.isEmpty()) path.append('&').append(credential);
        try {
            var listed = new ArrayList<Integer>();
            for (String line : request(path.toString(), null, null).split("\n")) {
                if (line.isEmpty() || line.charAt(0) == '#') continue;
                listed.add(ServerAddress.serves(origin, line) ? LibraryActivity.streamIndex(Uri.parse(line), hash) : -1);
            }
            return listed.equals(files) ? Uri.parse(origin + path) : null;
        } catch (Exception error) {
            Log.w("Seedpipe", "No playlist for VLC", error);
            return null;
        }
    }

    /**
     * Counts a temporary torrent as in use, as a new playback link does, so the server does not
     * remove it. Its summary; null for a torrent the library keeps, which needs no holding.
     */
    JSONObject holdTemporary(String hash) throws Exception {
        // Short waits: the thread that asks also polls the buffering.
        JSONObject summary = new JSONObject(request("GET", torrent(hash), null, null, POLL_TIMEOUT));
        if (!LibraryActivity.temporary(summary)) return null;
        request("POST", torrent(hash) + "/playback", "{}".getBytes(StandardCharsets.UTF_8), "application/json", POLL_TIMEOUT);
        return summary;
    }

    /** The full URL of a stream path the server gave ({@code /stream/...}), with {@code query} if not empty. */
    Uri streamUri(String path, String query) throws IOException {
        return streamUri(query.isEmpty() ? path : path + (path.indexOf('?') < 0 ? "?" : "&") + query);
    }

    private Uri streamUri(String path) throws IOException {
        if (!path.startsWith("/stream/")) throw new IOException("Invalid playback URL");
        return Uri.parse(origin + path);
    }

    /**
     * Starts or refreshes a prebuffer from where playback resumes at {@code startMs}: the server finds
     * the place of that time in the film's index, and goes by {@code startBytes} until then. {@code buffer}
     * is a {@link BufferChoice}, {@link BufferChoice#AUTO} or seconds of playback. Idempotent per
     * file: a repeat call refreshes the server-side lease. The session is this app's own, so another
     * viewer of the file neither moves nor cancels it; while the torrent has no room for one more, it
     * is the shared one. Always sends a JSON body with {@code Content-Type: application/json}, which
     * the server requires.
     */
    Prebuffer prebuffer(String hash, int index, int buffer, long startMs, long startBytes) throws Exception {
        JSONObject body = new JSONObject().put("seconds", BufferChoice.requestValue(buffer));
        if (startBytes > 0) body.put("start_bytes", startBytes);
        if (startMs <= 0) return prebuffer(hash, index, body);
        try {
            return prebuffer(hash, index, new JSONObject(body.toString()).put("start_ms", startMs));
        } catch (Refused unknown) {
            if (unknown.status != 400) throw unknown;
            // An older Seedpipe on another device takes bytes only.
            return prebuffer(hash, index, body);
        }
    }

    private Prebuffer prebuffer(String hash, int index, JSONObject body) throws Exception {
        String shared = prebufferPath(hash, index), own = buffers.get(shared);
        if (own != null && !own.equals(shared)) {
            try {
                return new Prebuffer(postPrebuffer(own, body));
            } catch (Refused ended) {
                if (ended.status != 404) throw ended;
                // It ran out, or a player took it over: open another.
            }
        }
        try {
            JSONObject opened = postPrebuffer(shared, new JSONObject(body.toString()).put("new_session", true));
            buffers.put(shared, shared + "/" + opened.getLong("session_id"));
            return new Prebuffer(opened);
        } catch (Refused full) {
            if (full.status != 503) throw full;
        }
        buffers.put(shared, shared);
        return new Prebuffer(postPrebuffer(shared, body));
    }

    private JSONObject postPrebuffer(String path, JSONObject body) throws Exception {
        return new JSONObject(request("POST", path, body.toString().getBytes(StandardCharsets.UTF_8),
                "application/json", PREBUFFER_START_TIMEOUT));
    }

    /**
     * The progress of this app's running prebuffer; fails with "not found" once its lease has lapsed,
     * or when it has none, as after a cancel: the file's shared one may be another viewer's.
     */
    Prebuffer prebufferStatus(String hash, int index) throws Exception {
        String path = buffers.get(prebufferPath(hash, index));
        if (path == null) throw new Refused(404, I18n.f("Seedpipe returned HTTP %d", 404));
        return new Prebuffer(new JSONObject(request("GET", path, null, null, POLL_TIMEOUT)));
    }

    /** Live telemetry of one torrent: peers, transfer, cache and its streams. */
    JSONObject torrentStatus(String hash) throws Exception {
        return new JSONObject(request("GET", torrent(hash) + "/status", null, null, POLL_TIMEOUT));
    }

    /**
     * The stream of prebuffer session {@code session} in a torrent's telemetry, or null once it
     * ended. By its id: another viewer's stream may be of the same file.
     */
    static JSONObject stream(JSONObject telemetry, long session) {
        JSONArray streams = telemetry.optJSONArray("streams");
        for (int i = 0; streams != null && i < streams.length(); i++) {
            JSONObject stream = streams.optJSONObject(i);
            if (stream != null && stream.optLong("id") == session) return stream;
        }
        return null;
    }

    /** Saves where the player stopped; the server clears the mark near the end. */
    void saveResume(String hash, int index, long positionMs, long durationMs) throws Exception {
        if (index < 0) throw new IOException("Invalid file index");
        JSONObject body = new JSONObject().put("position_ms", Math.max(0, positionMs));
        if (durationMs > 0) body.put("duration_ms", durationMs);
        request("PUT", torrent(hash) + "/files/" + index + "/resume", body.toString().getBytes(StandardCharsets.UTF_8),
                "application/json", POLL_TIMEOUT);
    }

    /** Forgets where a file stopped and that it was watched. */
    void clearResume(String hash, int index) throws Exception {
        if (index < 0) throw new IOException("Invalid file index");
        request("DELETE", torrent(hash) + "/files/" + index + "/resume", null, null, POLL_TIMEOUT);
    }

    /** Marks a file watched (the server drops its resume mark) or unwatched. */
    void setWatched(String hash, int index, boolean watched) throws Exception {
        if (index < 0) throw new IOException("Invalid file index");
        String path = torrent(hash) + "/files/" + index + "/watched";
        // An empty body: some HttpURLConnection versions refuse a PUT without one.
        if (watched) request("PUT", path, new byte[0], "application/json", POLL_TIMEOUT);
        else request("DELETE", path, null, null, POLL_TIMEOUT);
    }

    /** Drops the prebuffer this app started, so the engine stops fetching ahead for this file. */
    void cancelPrebuffer(String hash, int index) throws Exception {
        String path = buffers.remove(prebufferPath(hash, index));
        if (path != null) request("DELETE", path, null, null, POLL_TIMEOUT);
    }

    /**
     * The daemon status snapshot ({@code GET /api/v1/status}), one small request for the service
     * notification (not the whole torrent listing); see {@link #streamsActive},
     * {@link #slowStreams} and {@link #availableVersion}.
     */
    JSONObject status() throws Exception {
        return new JSONObject(request("GET", STATUS, null, null, POLL_TIMEOUT));
    }

    JSONObject networkAccess() throws Exception {
        return new JSONObject(request("/api/v1/network-access", null, null));
    }

    JSONObject saveNetworkAccess(JSONObject settings) throws Exception {
        return new JSONObject(request("PUT", "/api/v1/network-access",
                settings.toString().getBytes(StandardCharsets.UTF_8), "application/json", DEFAULT_TIMEOUT));
    }

    /**
     * How many streams are open ({@code streams.active} of {@code GET /api/v1/status}), on this TV
     * or on other devices through the console: a restart would cut them off.
     */
    int activeStreams() throws Exception {
        return streamsActive(status());
    }

    /** {@code streams.active} from a daemon status snapshot, or 0 when absent. */
    static int streamsActive(JSONObject status) {
        JSONObject streams = status.optJSONObject("streams");
        return streams == null ? 0 : Math.max(0, streams.optInt("active"));
    }

    /** {@code streams.slow} from a daemon status snapshot, or 0 when absent. */
    static int slowStreams(JSONObject status) {
        JSONObject streams = status.optJSONObject("streams");
        return streams == null ? 0 : Math.max(0, streams.optInt("slow"));
    }

    /**
     * The newer release the engine's daily check found ({@code update.latest} of a daemon status
     * snapshot, when {@code update.available}), or null: none, the check is off, or no release
     * version.
     */
    static String availableVersion(JSONObject status) {
        JSONObject update = status.optJSONObject("update");
        if (update == null || !update.optBoolean("available") || update.isNull("latest")) return null;
        String latest = update.optString("latest");
        return Updates.versionCode(latest) > 0 ? latest : null;
    }

    /** The library-row suffix for a torrent summary's health, or "" when it streams fine. */
    static String healthSuffix(JSONObject torrent) {
        return switch (torrent.optString("health")) {
            case TOO_SLOW -> "  ·  " + I18n.t("Slow connection");
            case "marginal" -> "  ·  " + I18n.t("Marginal speed");
            default -> "";
        };
    }

    /** The server's {@code Prebuffer} JSON; unknown rates are -1. */
    static final class Prebuffer {
        /** The session's id, which is also its stream's in {@link #torrentStatus}. */
        final long session;
        final long readyBytes;
        final long targetBytes;
        /** What was asked: the seconds at the media rate, before the memory bound. */
        final long askedBytes;
        /** The cache holds only {@link #targetBytes} of what was asked and cannot grow. */
        final boolean memoryLimited;
        final int percent;
        final boolean ready;
        final String health;
        final long neededBytesPerSec;
        final long downloadBytesPerSec;
        final long etaMillis;
        /** The session sizes itself (Auto). */
        final boolean auto;
        /** Seconds held before ready: what was asked or Auto's choice; -1 while Auto measures. */
        final double seconds;

        Prebuffer(JSONObject json) {
            session = json.optLong("session_id", -1);
            readyBytes = json.optLong("ready_bytes");
            targetBytes = json.optLong("target_bytes");
            askedBytes = json.optLong("asked_bytes", targetBytes);
            memoryLimited = json.optBoolean("memory_limited");
            percent = Math.max(0, Math.min(100, json.optInt("percent")));
            ready = json.optBoolean("ready");
            health = json.optString("health", "unknown");
            neededBytesPerSec = json.isNull("needed_bytes_per_sec") ? -1 : json.optLong("needed_bytes_per_sec", -1);
            downloadBytesPerSec = json.optLong("download_bytes_per_sec");
            etaMillis = json.isNull("eta_ms") ? -1 : json.optLong("eta_ms", -1);
            auto = json.optBoolean("auto");
            seconds = json.isNull("seconds") ? -1 : json.optDouble("seconds", -1);
        }

        boolean tooSlow() { return TOO_SLOW.equals(health); }
    }

    private String prebufferPath(String hash, int index) throws IOException {
        if (index < 0) throw new IOException("Invalid file index");
        return torrent(hash) + "/files/" + index + "/prebuffer";
    }

    private String torrent(String hash) throws IOException {
        if (!hash.matches("[0-9a-f]{40}")) throw new IOException("Invalid torrent hash");
        return TORRENTS + "/" + hash;
    }

    /** The time by the server's clock, which its marks go by, in Unix seconds: another server's may differ from this device's. */
    long now() {
        long[] last = answered;
        return (last == null ? System.currentTimeMillis() : last[0] + SystemClock.elapsedRealtime() - last[1]) / 1000;
    }

    private String request(String path, byte[] body, String mediaType) throws Exception {
        return request(body == null ? "GET" : "POST", path, body, mediaType, DEFAULT_TIMEOUT);
    }

    /** One API call; {@code readTimeout} is in milliseconds. Fails at once on an interrupted thread. */
    private String request(String method, String path, byte[] body, String mediaType, int readTimeout)
            throws Exception {
        Thread thread = Thread.currentThread();
        if (thread.isInterrupted()) throw new InterruptedIOException(I18n.t("Cancelled."));
        HttpURLConnection connection = (HttpURLConnection) new URL(origin + path).openConnection();
        OPEN.put(thread, connection);
        connection.setConnectTimeout(3000);
        connection.setReadTimeout(readTimeout);
        connection.setInstanceFollowRedirects(false);
        if (!token.isEmpty()) connection.setRequestProperty("Authorization", "Bearer " + token);
        // Error details (problem+json) come back in the app's language.
        connection.setRequestProperty("Accept-Language", I18n.acceptLanguage());
        try {
            connection.setRequestMethod(method);
            if (body != null) {
                connection.setDoOutput(true);
                connection.setRequestProperty("Content-Type", mediaType);
                connection.setFixedLengthStreamingMode(body.length);
            }
            if (remote) reach(connection);
            if (body != null) {
                try (var output = connection.getOutputStream()) {
                    output.write(body);
                }
            }
            int status = connection.getResponseCode();
            long date = connection.getDate();
            if (remote && date > 0) answered = new long[]{date, SystemClock.elapsedRealtime()};
            boolean success = status >= 200 && status < 300;
            String response;
            try (InputStream input = success ? connection.getInputStream() : connection.getErrorStream()) {
                response = input == null ? "" : new String(read(input, 16 * 1024 * 1024), StandardCharsets.UTF_8);
            }
            if (!success) {
                String message = I18n.f("Seedpipe returned HTTP %d", status);
                try {
                    message = new JSONObject(response).optString("detail", message);
                } catch (org.json.JSONException ignored) {
                    // The server can return an empty response.
                }
                String job = connection.getHeaderField("Location");
                throw new Refused(status, message, status == 503 && job != null && job.startsWith(ADDS));
            }
            return response;
        } finally {
            OPEN.remove(thread, connection);
            connection.disconnect();
        }
    }

    /** Connects, naming the server when it cannot be reached rather than the socket's error. */
    private void reach(HttpURLConnection connection) throws IOException {
        try {
            connection.connect();
        } catch (SSLException error) {
            Log.w(TAG, "No secure connection to the server", error);
            throw new IOException(I18n.f("No secure connection to %s. It needs HTTPS there, with a certificate this device trusts.",
                    ServerAddress.shown(origin)), error);
        } catch (IOException error) {
            Log.w(TAG, "Server not reached", error);
            throw (IOException) new java.net.ConnectException(I18n.f("Cannot reach Seedpipe at %s."
                    + " Check that it is on and on this network.", ServerAddress.shown(origin))).initCause(error);
        }
    }

    private static byte[] read(InputStream input, int limit) throws IOException {
        var output = new ByteArrayOutputStream();
        var buffer = new byte[8192];
        for (int count; (count = input.read(buffer)) != -1;) {
            if (count > limit - output.size()) throw new IOException(I18n.t("The torrent or response is too large"));
            output.write(buffer, 0, count);
        }
        return output.toByteArray();
    }
}
