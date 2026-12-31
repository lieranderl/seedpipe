package io.seedpipe.tv;

import java.io.UnsupportedEncodingException;
import java.net.URLDecoder;
import java.util.Locale;
import java.util.regex.Pattern;

/** Torrent links typed or handed to the app. Plain Java, so the JVM tests cover it. */
final class Links {
    /** A v1 info hash: 40 hex or 32 base32 characters. */
    private static final Pattern HASH = Pattern.compile("[0-9a-fA-F]{40}|[A-Za-z2-7]{32}");

    private Links() {}

    /**
     * The link to add for {@code text}: a magnet URI (any case of the scheme) with an exact topic
     * ({@code xt=}), or a bare info hash, trimmed; null for anything else, which the server would
     * refuse anyway.
     */
    static String torrentLink(String text) {
        if (text == null) return null;
        String link = text.trim();
        if (HASH.matcher(link).matches()) return link;
        if (!link.regionMatches(true, 0, "magnet:", 0, "magnet:".length())) return null;
        return link.toLowerCase(Locale.ROOT).contains("xt=") ? link : null;
    }

    /** Whether a magnet link names its torrent by a whole v1 info hash, as the server needs. */
    static boolean hasInfoHash(String magnet) {
        return infoHash(magnet) != null;
    }

    /** The v1 info hash of a {@link #torrentLink}, as it has it (hex or base32); null when it has none. */
    static String infoHash(String link) {
        if (HASH.matcher(link).matches()) return link;
        int query = link.indexOf('?');
        String topic = "urn:btih:";
        for (String part : link.substring(query + 1).trim().split("&")) {
            if (!part.regionMatches(true, 0, "xt=", 0, 3)) continue;
            // Decoded, as the server reads it: some apps encode the colons.
            String value = decoded(part.substring(3));
            if (!value.regionMatches(true, 0, topic, 0, topic.length())) continue;
            String hash = value.substring(topic.length());
            if (HASH.matcher(hash).matches()) return hash;
        }
        return null;
    }

    /** A query value percent-decoded, or as it came with a stray '%'. */
    private static String decoded(String value) {
        try {
            // The String overload: decode(String, Charset) needs Android 13 (API 33).
            return URLDecoder.decode(value, "UTF-8");
        } catch (UnsupportedEncodingException | IllegalArgumentException malformed) {
            return value;
        }
    }

    /**
     * Whether a link another app handed over may come from a web page: browsers mark what a page
     * opens {@code BROWSABLE}, or name the page as the {@code referrer} (null when there is none).
     */
    static boolean fromWebPage(boolean browsable, String referrer) {
        return browsable || referrer != null && (referrer.regionMatches(true, 0, "http:", 0, 5)
                || referrer.regionMatches(true, 0, "https:", 0, 6));
    }

    /**
     * The name a magnet link gives its torrent ({@code dn=}, percent-decoded and trimmed), to show
     * before adding it; null when it has none.
     */
    static String magnetName(String link) {
        if (link == null) return null;
        int query = link.indexOf('?');
        if (query < 0) return null;
        for (String part : link.substring(query + 1).split("&")) {
            if (!part.regionMatches(true, 0, "dn=", 0, 3)) continue;
            String name = decoded(part.substring(3)).trim();
            return name.isEmpty() ? null : name;
        }
        return null;
    }
}
