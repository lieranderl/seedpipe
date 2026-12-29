package io.seedpipe.tv;

import java.util.LinkedHashMap;
import java.util.Map;

/**
 * What another app says about a torrent it hands over: a title and a poster beside the link, in
 * the extras TorrServe takes. Any app can send anything: the title is cut to what the server
 * accepts, and what is no web address is no poster. Plain Java, so the JVM tests cover it.
 */
final class LinkDetails {
    /** The server's limits (normalize_details in crates/httpd/src/api.rs), in bytes. */
    private static final int MAX_TITLE = 512, MAX_URL = 2048;

    private LinkDetails() {}

    /**
     * The fields of an add request for the {@code title} and {@code poster} sent with a torrent
     * its link, or its file, calls {@code name} (or null); empty when they say nothing. A title
     * that only repeats that name is left out: the server makes a better one of it ("Sintel (2010)").
     */
    static Map<String, String> of(String title, String poster, String name) {
        var details = new LinkedHashMap<String, String>();
        title = title(title);
        String known = title(name == null ? null : name.replaceFirst("(?i)\\.torrent$", ""));
        if (title != null && !title.equalsIgnoreCase(known)) details.put("title", title);
        poster = poster(poster);
        if (poster != null) details.put("poster_url", poster);
        return details;
    }

    /** {@code text} on one line and at most {@link #MAX_TITLE} long; null when nothing is left. */
    static String title(String text) {
        if (text == null) return null;
        String line = text.replaceAll("[\\p{Cntrl}\\s\\u0080-\\u009f\\u00a0]+", " ").trim();
        int end = 0;
        for (int bytes = 0; end < line.length();) {
            int c = line.codePointAt(end);
            bytes += c < 0x80 ? 1 : c < 0x800 ? 2 : c < 0x10000 ? 3 : 4;
            if (bytes > MAX_TITLE) break;
            end += Character.charCount(c);
        }
        line = line.substring(0, end).trim();
        return line.isEmpty() ? null : line;
    }

    /**
     * {@code text} when it looks like a web address, else null. The server has the last word on
     * it ({@link SeedpipeApi#addLink}).
     */
    static String poster(String text) {
        String url = text == null ? "" : text.trim();
        boolean web = url.regionMatches(true, 0, "https://", 0, 8) || url.regionMatches(true, 0, "http://", 0, 7);
        return web && url.length() <= MAX_URL ? url : null;
    }
}
