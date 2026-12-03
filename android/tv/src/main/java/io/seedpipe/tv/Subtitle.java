package io.seedpipe.tv;

import java.util.List;

/** A sidecar subtitle of a video (an entry of the file listing's "subtitles"). Plain Java. */
final class Subtitle {
    /** At most this many are handed to a player. */
    static final int MAX = 8;
    final String label;
    /** An ISO 639-1 code, or null. */
    final String lang;
    /** Its root-relative URL (WebVTT for SRT and WebVTT, ASS/SSA as they are), unsigned. */
    final String url;

    Subtitle(String label, String lang, String url) {
        this.label = label;
        this.lang = lang;
        this.url = url;
    }

    /**
     * Which of the subtitles in {@code langs} (in listing order: the one named like the video
     * first) a player that takes only one gets: the first in the device's {@code language}, else
     * the first. Android reports the legacy codes for Hebrew, Indonesian and Yiddish.
     */
    static int preferred(List<String> langs, String language) {
        String lang = switch (language) {
            case "iw" -> "he";
            case "in" -> "id";
            case "ji" -> "yi";
            default -> language;
        };
        return Math.max(0, langs.indexOf(lang));
    }
}
