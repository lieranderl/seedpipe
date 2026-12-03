package io.seedpipe.tv;

import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.media.tv.TvContract;
import android.util.Log;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * Mirrors Continue watching into the TV home screen's Watch Next row (TvProvider, API 26), so a
 * film or episode stopped part-way resumes from the launcher. Each row carries its "hash:index"
 * as the internal provider id and opens {@link OpenActivity} with {@link OpenActivity#RESUME}.
 * Best effort: a launcher without TvProvider, or one that refuses the write, keeps no row. Call
 * off the main thread.
 */
final class WatchNext {
    private static final String TAG = "Seedpipe";

    private WatchNext() {}

    /**
     * Brings this app's Watch Next rows in line with {@code entries} (newest first). False when
     * TvProvider refused or failed (such as one not up yet after boot), so the caller tries again;
     * true when done, or when there is no provider to write to (a null cursor).
     */
    static boolean sync(Context context, List<WatchNextPlan.Entry> entries) {
        ContentResolver resolver = context.getContentResolver();
        try {
            List<WatchNextPlan.Row> rows = new ArrayList<>();
            // TvProvider shows an app only its own rows.
            try (Cursor cursor = resolver.query(TvContract.WatchNextPrograms.CONTENT_URI, new String[]{
                    TvContract.WatchNextPrograms._ID,
                    TvContract.WatchNextPrograms.COLUMN_INTERNAL_PROVIDER_ID,
                    TvContract.WatchNextPrograms.COLUMN_BROWSABLE}, null, null, null)) {
                if (cursor == null) return true;
                while (cursor.moveToNext()) {
                    rows.add(new WatchNextPlan.Row(cursor.getLong(0), cursor.getString(1), cursor.getInt(2) != 0));
                }
            }
            Map<String, WatchNextPlan.Entry> byKey = new HashMap<>();
            List<String> wanted = new ArrayList<>();
            for (WatchNextPlan.Entry entry : entries) {
                if (byKey.putIfAbsent(entry.key, entry) == null) wanted.add(entry.key);
            }
            WatchNextPlan plan = WatchNextPlan.of(wanted, rows);
            for (long id : plan.deletes) resolver.delete(TvContract.buildWatchNextProgramUri(id), null, null);
            for (Map.Entry<String, Long> update : plan.updates.entrySet()) {
                resolver.update(TvContract.buildWatchNextProgramUri(update.getValue()),
                        values(context, byKey.get(update.getKey())), null, null);
            }
            for (String key : plan.inserts) {
                resolver.insert(TvContract.WatchNextPrograms.CONTENT_URI, values(context, byKey.get(key)));
            }
            return true;
        } catch (RuntimeException error) {
            // No TvProvider (IllegalArgumentException: unknown URI), or it refused (SecurityException).
            Log.w(TAG, "Watch Next not updated", error);
            return false;
        }
    }

    /** The row for one entry: a "continue" card with its progress, poster and resume link. */
    private static ContentValues values(Context context, WatchNextPlan.Entry entry) {
        ContentValues values = new ContentValues();
        values.put(TvContract.WatchNextPrograms.COLUMN_WATCH_NEXT_TYPE,
                TvContract.WatchNextPrograms.WATCH_NEXT_TYPE_CONTINUE);
        values.put(TvContract.WatchNextPrograms.COLUMN_TYPE, entry.series && entry.episode != null
                ? TvContract.WatchNextPrograms.TYPE_TV_EPISODE
                : entry.movie ? TvContract.WatchNextPrograms.TYPE_MOVIE : TvContract.WatchNextPrograms.TYPE_CLIP);
        values.put(TvContract.WatchNextPrograms.COLUMN_INTERNAL_PROVIDER_ID, entry.key);
        values.put(TvContract.WatchNextPrograms.COLUMN_TITLE, entry.title);
        values.put(TvContract.WatchNextPrograms.COLUMN_EPISODE_TITLE, entry.episode);
        values.put(TvContract.WatchNextPrograms.COLUMN_LAST_ENGAGEMENT_TIME_UTC_MILLIS, entry.engagedMs);
        if (entry.positionMs > 0 && entry.durationMs > 0) {
            // Integer columns.
            values.put(TvContract.WatchNextPrograms.COLUMN_LAST_PLAYBACK_POSITION_MILLIS,
                    (int) Math.min(Integer.MAX_VALUE, entry.positionMs));
            values.put(TvContract.WatchNextPrograms.COLUMN_DURATION_MILLIS,
                    (int) Math.min(Integer.MAX_VALUE, entry.durationMs));
        }
        if (entry.poster != null) {
            values.put(TvContract.WatchNextPrograms.COLUMN_POSTER_ART_URI, entry.poster);
            values.put(TvContract.WatchNextPrograms.COLUMN_POSTER_ART_ASPECT_RATIO,
                    TvContract.WatchNextPrograms.ASPECT_RATIO_2_3);
        }
        Intent resume = new Intent(context, OpenActivity.class).setAction(OpenActivity.RESUME)
                .putExtra(OpenActivity.EXTRA_HASH, entry.hash).putExtra(OpenActivity.EXTRA_FILE, entry.file);
        values.put(TvContract.WatchNextPrograms.COLUMN_INTENT_URI, resume.toUri(Intent.URI_INTENT_SCHEME));
        return values;
    }
}
