package io.seedpipe.tv;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * What to change in the launcher's Watch Next row so that it mirrors Continue watching: which
 * rows to delete, which entries to insert and which rows to update. Plain Java, so the JVM tests
 * cover it; {@link WatchNext} applies it to TvProvider.
 */
final class WatchNextPlan {
    /** At most this many rows: the launcher shows a handful, newest first. */
    static final int MAX = 10;

    /** One of this app's Watch Next rows: its id, its "hash:index" key, whether it still shows. */
    static final class Row {
        final long id;
        final String key;
        /** False once the viewer removed it from the launcher. */
        final boolean browsable;

        Row(long id, String key, boolean browsable) {
            this.id = id;
            this.key = key;
            this.browsable = browsable;
        }
    }

    /** One Continue watching entry as its row shows it. */
    static final class Entry {
        final String key;
        final String hash;
        final int file;
        final String title;
        /** "S01 E03" or the file's name for a file of a pack; null for a single file. */
        final String episode;
        /** An https poster address, or null. */
        final String poster;
        final boolean series;
        final boolean movie;
        /** Where it stopped and how long it is, in ms; -1 when unknown. */
        final long positionMs;
        final long durationMs;
        /** When it was last watched, Unix ms. */
        final long engagedMs;

        Entry(String hash, int file, String title, String episode, String poster, boolean series, boolean movie,
                long positionMs, long durationMs, long engagedMs) {
            this.key = hash + ":" + file;
            this.hash = hash;
            this.file = file;
            this.title = title;
            this.episode = episode;
            this.poster = poster;
            this.series = series;
            this.movie = movie;
            this.positionMs = positionMs;
            this.durationMs = durationMs;
            this.engagedMs = engagedMs;
        }

        /** Everything the row shows, so an unchanged list writes nothing. */
        String signature() {
            return key + '\t' + title + '\t' + episode + '\t' + poster + '\t' + series + movie + '\t'
                    + positionMs + '\t' + durationMs + '\t' + engagedMs;
        }
    }

    final List<Long> deletes = new ArrayList<>();
    final List<String> inserts = new ArrayList<>();
    /** Key to row id, for rows that stay. */
    final Map<String, Long> updates = new LinkedHashMap<>();

    private WatchNextPlan() {}

    /**
     * The plan from the wanted keys (Continue watching, newest first; only the first {@link #MAX}
     * count) and this app's rows now. A row for a key no longer wanted goes, and so does a second
     * row for one key. A row the viewer removed from the launcher is left alone while its file
     * stays in Continue watching, so it does not come back; once the file leaves, the row goes.
     */
    static WatchNextPlan of(List<String> wanted, List<Row> rows) {
        WatchNextPlan plan = new WatchNextPlan();
        Set<String> want = new LinkedHashSet<>(wanted.subList(0, Math.min(MAX, wanted.size())));
        Set<String> kept = new HashSet<>();
        for (Row row : rows) {
            if (row.key == null || !want.contains(row.key) || !kept.add(row.key)) {
                plan.deletes.add(row.id);
            } else if (row.browsable) {
                plan.updates.put(row.key, row.id);
            }
        }
        for (String key : want) if (!kept.contains(key)) plan.inserts.add(key);
        return plan;
    }

    /** The signature of a whole list ({@link Entry#signature}), to skip writing an unchanged one. */
    static String signature(List<Entry> entries) {
        StringBuilder text = new StringBuilder();
        for (int i = 0; i < entries.size() && i < MAX; i++) text.append(entries.get(i).signature()).append('\n');
        return text.toString();
    }
}
