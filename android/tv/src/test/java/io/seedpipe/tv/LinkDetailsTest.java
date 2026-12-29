package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.eq;

import java.nio.charset.StandardCharsets;
import java.util.Map;

final class LinkDetailsTest {
    private static final String POSTER = "https://image.tmdb.org/t/p/w500/abc.jpg";

    private LinkDetailsTest() {}

    static void testATitleAndAPosterAreTheAddsFields() {
        eq(Map.of("title", "Film", "poster_url", POSTER), LinkDetails.of("Film", POSTER, "Film.2024.1080p"));
        eq(Map.of("title", "Film"), LinkDetails.of("Film", null, null));
        eq(Map.of("poster_url", POSTER), LinkDetails.of("", POSTER, null));
        eq(Map.of(), LinkDetails.of(null, null, null));
        eq(Map.of(), LinkDetails.of(" ", "none", "Film"));
    }

    /** The server shows "Film (2024)" for this name, unless the same text is saved as the title. */
    static void testATitleThatOnlyRepeatsTheNameIsLeftOut() {
        eq(Map.of(), LinkDetails.of("Film.2024.1080p ", null, "film.2024.1080p"));
        eq(Map.of(), LinkDetails.of("Film.2024.1080p", null, "Film.2024.1080p.TORRENT"));
        String longName = "я".repeat(300);
        eq(Map.of(), LinkDetails.of(longName, null, longName));
    }

    static void testATitleIsOneLine() {
        eq("Big Buck Bunny (2008)", LinkDetails.title("  Big Buck\r\n\tBunny\0 (2008)\u0085\n"));
        eq("Фильм", LinkDetails.title("Фильм\u00a0"));
        eq(null, LinkDetails.title(" \n\u001b "));
        eq(null, LinkDetails.title(null));
    }

    /** At most 512 bytes, as the server counts them, and no half of a character. */
    static void testALongTitleIsCut() {
        eq("a".repeat(512), LinkDetails.title("a".repeat(600)));
        eq("я".repeat(256), LinkDetails.title("я".repeat(256)));
        eq("a" + "я".repeat(255), LinkDetails.title("a" + "я".repeat(256)));
        eq("中".repeat(170), LinkDetails.title("中".repeat(171)));
        String emoji = "\ud83c\udfac";
        eq("a" + emoji.repeat(127), LinkDetails.title("a" + emoji.repeat(128)));
        eq(512, LinkDetails.title(emoji.repeat(1000)).getBytes(StandardCharsets.UTF_8).length);
        eq("a".repeat(511), LinkDetails.title("a".repeat(511) + " b"));
    }

    static void testAPosterIsAWebAddress() {
        eq(POSTER, LinkDetails.poster(" " + POSTER + "\n"));
        eq("HTTP://example.com:8080/a b.jpg?w=1|2", LinkDetails.poster("HTTP://example.com:8080/a b.jpg?w=1|2"));
        eq("https://example.com/ф\ud83c.jpg", LinkDetails.poster("https://example.com/ф\ud83c.jpg"));
        for (String text : new String[] {null, "", "null", "/abc.jpg", "//example.com/a.jpg", "file:///sdcard/a.jpg",
                "content://media/1", "data:image/png;base64,AAAA", "https:a.jpg", "https://a.b/" + "a".repeat(2048)}) {
            eq(null, LinkDetails.poster(text));
        }
    }
}
