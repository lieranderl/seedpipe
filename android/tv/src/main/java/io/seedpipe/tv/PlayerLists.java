package io.seedpipe.tv;

import java.util.List;

/**
 * Rules for handing a player several files as a list and reading back where it stopped. Plain
 * Java, so the JVM tests cover it.
 */
final class PlayerLists {
    /** The most files in one list: Android refuses a launch whose extras near 1 MB. */
    static final int MAX = 300;
    /** Files kept before the one that starts, when not all of them fit. */
    private static final int BEFORE = 50;

    /**
     * The most characters of subtitle links and labels in one list, about 200 KB: files with many
     * subtitles pass Android's limit long before {@link #MAX}.
     */
    static final int MAX_SUBTITLE_CHARS = 100_000;

    private PlayerLists() {}

    /** Where a list of at most {@link #MAX} of {@code size} files begins, so file {@code start} is in it. */
    static int from(int size, int start) {
        return Math.max(0, Math.min(start - BEFORE, size - MAX));
    }

    /**
     * Whether a player's "end_by" says it played to the end: MX Player and Just Player say
     * "playback_completion", DDD and Just+ with a list "completion".
     */
    static boolean toEnd(String endBy) {
        return "playback_completion".equals(endBy) || "completion".equals(endBy);
    }

    /**
     * The file played last at or after {@code since} (Unix seconds), by the server's marks: for a
     * list in a player that reports nothing (VLC). The later one of a tie; null when none was.
     */
    static Video lastPlayed(List<Video> files, long since) {
        Video last = null;
        for (Video file : files) {
            if (file.resumeAt >= since && file.resumeAt > 0 && (last == null || file.resumeAt >= last.resumeAt)) last = file;
        }
        return last;
    }
}
