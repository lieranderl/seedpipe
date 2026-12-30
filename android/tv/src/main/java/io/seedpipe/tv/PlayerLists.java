package io.seedpipe.tv;

import java.util.List;

/**
 * Rules for handing a player several files as a list and reading back where it stopped. Plain
 * Java, so the JVM tests cover it.
 */
final class PlayerLists {
    /**
     * The most a launch with a list may take, in bytes: Android hands it to the player in a one-way
     * call, which gets half of the 1 MB buffer. One over that never arrives, and nothing says so.
     */
    static final int MAX_BYTES = 450_000;
    /** The most files in one list. */
    static final int MAX = 300;
    /** Files kept before the one that starts, when not all of them fit. */
    private static final int BEFORE = 50;

    /**
     * The characters (two bytes each) a list's links, titles and subtitles share, so that it stays
     * under {@link #MAX_BYTES}: subtitles are left out from where they no longer fit.
     */
    static final int MAX_CHARS = 200_000;
    /** What a file and a subtitle take besides their link and name, in Just+'s format, the largest. */
    static final int FILE_CHARS = 60, SUBTITLE_CHARS = 80;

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

    /** A mark this far into a file, in ms, can be what a player loaded of it ahead of time. */
    private static final long AHEAD_MS = 120_000;

    /**
     * The file after {@code played} (a file index) in {@code ordered}, if its mark since
     * {@code since} (Unix seconds) is likely only what the player loaded: near the end of an episode
     * Just+ begins to load the next one, and the server counts what is read. Null when there is none.
     */
    static Video loadedAhead(List<Video> ordered, int played, long since) {
        for (Video file : ordered) {
            if (file.index != played) continue;
            Video next = StartFile.next(ordered, file);
            if (next == null || !next.stopped() || next.resumeAt < since) return null;
            // A time a player reported is where it was watched to.
            if (next.resumeMs > 0) return next.estimated && next.resumeMs < AHEAD_MS ? next : null;
            return next.resumeOffset * 20 < next.bytes ? next : null;
        }
        return null;
    }

    /**
     * Of {@code files}, the one of {@code list} (file indexes) played last at or after
     * {@code since} (Unix seconds), by the server's marks: for a list in a player that reports
     * nothing (VLC). The later one of a tie; null when none was. The marks do not say who played:
     * another viewer of the same files can still be the last.
     */
    static Video lastPlayed(List<Video> files, int[] list, long since) {
        Video last = null;
        for (Video file : files) {
            if (file.resumeAt < since || file.resumeAt <= 0 || (last != null && file.resumeAt < last.resumeAt)) continue;
            for (int index : list) if (index == file.index) last = file;
        }
        return last;
    }
}
