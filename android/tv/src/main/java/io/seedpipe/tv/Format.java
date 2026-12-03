package io.seedpipe.tv;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/** Text the screens show for numbers. Plain Java, so the JVM tests cover it. */
final class Format {
    private Format() {}

    /** 1:02:03, or 12:34 under an hour; negative times read 0:00. */
    static String clock(long ms) {
        long secs = Math.max(0, ms) / 1000, h = secs / 3600, m = secs / 60 % 60, sec = secs % 60;
        return h > 0 ? String.format(Locale.ROOT, "%d:%02d:%02d", h, m, sec) : String.format(Locale.ROOT, "%d:%02d", m, sec);
    }

    /**
     * {@code text} in pieces of at most {@code lines} lines (at least 1), split after a newline,
     * so joined again they are the text. Long text goes on screen a piece at a time.
     */
    static List<String> chunks(String text, int lines) {
        int per = Math.max(1, lines);
        List<String> out = new ArrayList<>();
        int start = 0;
        int count = 0;
        for (int i = 0; i < text.length(); i++) {
            if (text.charAt(i) == '\n' && ++count == per) {
                out.add(text.substring(start, i + 1));
                start = i + 1;
                count = 0;
            }
        }
        if (start < text.length()) out.add(text.substring(start));
        return out;
    }
}
