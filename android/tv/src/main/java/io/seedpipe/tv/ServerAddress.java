package io.seedpipe.tv;

import java.util.Locale;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** The address of another seedpipe, as typed in Settings > Server. */
final class ServerAddress {
    private static final int PORT = 7373;
    /** An optional scheme, a name, IPv4 or [IPv6] address, an optional port; a path such as /ui is dropped. */
    private static final Pattern FORM = Pattern.compile("(?:(https?)://)?([a-z0-9](?:[a-z0-9.-]*[a-z0-9])?|\\[[0-9a-f:.]+\\])(?::([0-9]{1,5}))?(?:/.*)?");

    private ServerAddress() {}

    /** The origin for {@code typed} ("http://192.168.1.1:7373"), or null when it is no address. */
    static String origin(String typed) {
        Matcher match = FORM.matcher(typed.trim().toLowerCase(Locale.ROOT));
        if (!match.matches()) return null;
        String scheme = match.group(1) == null ? "http" : match.group(1);
        int port = match.group(3) != null ? Integer.parseInt(match.group(3)) : scheme.equals("https") ? 443 : PORT;
        if (port < 1 || port > 65535) return null;
        return scheme + "://" + match.group(2) + ":" + port;
    }

    /** The host of an {@link #origin}. */
    static String host(String origin) {
        return origin.substring(origin.indexOf("://") + 3, origin.lastIndexOf(':'));
    }

    /**
     * Whether {@code link} is on {@code origin}. An origin always names its port; a link leaves it
     * out when it is the scheme's own (80, 443).
     */
    static boolean serves(String origin, String link) {
        String standard = origin.startsWith("https://") ? ":443" : ":80";
        return begins(link, origin + "/")
                || (origin.endsWith(standard) && begins(link, origin.substring(0, origin.length() - standard.length()) + "/"));
    }

    private static boolean begins(String link, String start) {
        return link.regionMatches(true, 0, start, 0, start.length());
    }

    /** An {@link #origin} as shown and typed: without http://. */
    static String shown(String origin) {
        return origin.startsWith("http://") ? origin.substring(7) : origin;
    }

    /** The likely address of the router on the network of {@code own}, this device's IPv4 address; "" without one. */
    static String router(String own) {
        return own == null ? "" : own.substring(0, own.lastIndexOf('.') + 1) + "1:" + PORT;
    }
}
