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
            String name = part.substring(3);
            try {
                // The String overload: decode(String, Charset) needs Android 13 (API 33).
                name = URLDecoder.decode(name, "UTF-8");
            } catch (UnsupportedEncodingException | IllegalArgumentException malformed) {
                // A stray '%': show it as it came.
            }
            name = name.trim();
            return name.isEmpty() ? null : name;
        }
        return null;
    }
}
