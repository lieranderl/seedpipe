package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.eq;

final class LinksTest {
    private LinksTest() {}

    static void testMagnetsAndHashesAreAccepted() {
        String magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Film";
        eq(magnet, Links.torrentLink("  " + magnet + "\n"));
        eq("MAGNET:?XT=urn:btih:X", Links.torrentLink("MAGNET:?XT=urn:btih:X"));
        eq("0123456789ABCDEF0123456789abcdef01234567", Links.torrentLink("0123456789ABCDEF0123456789abcdef01234567"));
        eq("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567", Links.torrentLink("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"));
    }

    static void testAnythingElseIsRefused() {
        eq(null, Links.torrentLink(null));
        eq(null, Links.torrentLink(""));
        eq(null, Links.torrentLink("magnet:?dn=no-topic"));
        eq(null, Links.torrentLink("http://example.com/a.torrent"));
        eq(null, Links.torrentLink("0123456789abcdef"));
        eq(null, Links.torrentLink("0123456789abcdef0123456789abcdef0123456g"));
    }

    /** An added link is named before it downloads: dn= decoded, else nothing to name. */
    static void testMagnetNamesAreDecoded() {
        eq("Big Buck Bunny (2008)", Links.magnetName("magnet:?xt=urn:btih:ABC&dn=Big+Buck+Bunny%20%282008%29&tr=x"));
        eq("Film", Links.magnetName("magnet:?DN=Film&xt=urn:btih:ABC"));
        eq("Фильм", Links.magnetName("magnet:?xt=urn:btih:ABC&dn=%D0%A4%D0%B8%D0%BB%D1%8C%D0%BC"));
        eq("100% real", Links.magnetName("magnet:?dn=100% real&xt=urn:btih:ABC"));
        eq(null, Links.magnetName("magnet:?xt=urn:btih:ABC"));
        eq(null, Links.magnetName("magnet:?xt=urn:btih:ABC&dn=+"));
        eq(null, Links.magnetName("0123456789abcdef0123456789abcdef01234567"));
        eq(null, Links.magnetName(null));
    }

    /** Only a whole hash plays unasked: the server refuses the rest. */
    static void testMagnetsWithAWholeHash() {
        eq(true, Links.hasInfoHash("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567"));
        eq(true, Links.hasInfoHash("MAGNET:?dn=Film&XT=urn:BTIH:ABCDEFGHIJKLMNOPQRSTUVWXYZ234567&tr=x"));
        eq(true, Links.hasInfoHash("magnet:?dn=Film&xt=urn%3Abtih%3A0123456789abcdef0123456789abcdef01234567"));
        eq(false, Links.hasInfoHash("magnet:?xt=urn%3Abtih%3A0123456789abcdef"));
        eq(false, Links.hasInfoHash("magnet:?xt=urn:btih:%zz"));
        eq(false, Links.hasInfoHash("magnet:?xt=urn:btih:0123456789abcdef"));
        eq(false, Links.hasInfoHash("magnet:?xt=foo"));
        eq(false, Links.hasInfoHash("magnet:?dn=xt=urn:btih:0123456789abcdef0123456789abcdef01234567"));
        eq(false, Links.hasInfoHash("magnet:"));
    }

    /** What names a running add at the server, to cancel it. */
    static void testInfoHash() {
        String hash = "0123456789abcdef0123456789abcdef01234567";
        eq(hash, Links.infoHash(hash));
        eq(hash, Links.infoHash("magnet:?dn=Film&xt=urn%3Abtih%3A" + hash + "&tr=x"));
        eq("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567", Links.infoHash("magnet:?xt=urn:btih:ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"));
        eq(null, Links.infoHash("magnet:?xt=urn:btmh:1220" + hash));
        eq(null, Links.infoHash("content://downloads/7"));
    }

    /** What a browser hands over always asks, whichever of the two marks it leaves. */
    static void testWebPageLinksAreTold() {
        eq(true, Links.fromWebPage(true, null));
        eq(true, Links.fromWebPage(true, "android-app://com.example.catalog"));
        eq(true, Links.fromWebPage(false, "https://example.com/film"));
        eq(true, Links.fromWebPage(false, "HTTP://example.com"));
        eq(false, Links.fromWebPage(false, null));
        eq(false, Links.fromWebPage(false, "android-app://com.example.catalog"));
    }
}
