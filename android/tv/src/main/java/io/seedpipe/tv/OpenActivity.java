package io.seedpipe.tv;

import android.app.Activity;
import android.app.SearchManager;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.util.Log;

/**
 * Takes what other apps and the launcher hand Seedpipe (a magnet link or a .torrent file to add,
 * a search another app sends, a Watch Next card to resume) and forwards it to the
 * one {@link LibraryActivity}, bringing its task to the front (a player open there closes); then
 * it finishes at once without showing anything. A trampoline, so another app's VIEW never starts
 * a second library in that app's task.
 */
public final class OpenActivity extends Activity {
    /** To LibraryActivity: add the torrent in the data (a magnet: URI, or a content URI of a .torrent). */
    static final String ADD = "io.seedpipe.tv.ADD";
    /** To LibraryActivity: show the library searched for {@link #EXTRA_QUERY}. */
    static final String SEARCH = "io.seedpipe.tv.SEARCH";
    /** Resume file {@link #EXTRA_FILE} of torrent {@link #EXTRA_HASH} (a Watch Next card), here and in LibraryActivity. */
    static final String RESUME = "io.seedpipe.tv.RESUME";
    static final String EXTRA_HASH = "hash";
    static final String EXTRA_FILE = "file";
    static final String EXTRA_QUERY = "query";
    /**
     * With {@link #ADD}: no web page sent it, so Settings > Links from other apps may play it
     * without asking ({@link LinkMode}). Absent, the library asks.
     */
    static final String EXTRA_MAY_PLAY = "may_play";
    /** With {@link #ADD}: the title, the poster's address and the category the other app gave ({@link LinkDetails}), if any. */
    static final String EXTRA_TITLE = "title", EXTRA_POSTER = "poster", EXTRA_CATEGORY = "category";
    /** With {@link #ADD}: what the other app asks for ({@link LinkAction#sent}), obeyed only where no question is due. */
    static final String EXTRA_ACTION = "action";

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        Intent forward = state == null ? forward(getIntent()) : null;
        if (forward != null) {
            try {
                startActivity(forward.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP
                        | Intent.FLAG_ACTIVITY_SINGLE_TOP));
            } catch (RuntimeException error) {
                Log.w("Seedpipe", "Could not open the library", error);
            }
        }
        // Theme.NoDisplay: finish before onResume.
        finish();
    }

    /** What to ask LibraryActivity for, or null for an intent with nothing to act on. */
    private Intent forward(Intent intent) {
        if (intent == null || intent.getAction() == null) return null;
        String action = intent.getAction();
        Intent library = new Intent(this, LibraryActivity.class);
        if (Intent.ACTION_VIEW.equals(action)) {
            Uri data = intent.getData();
            if (data == null) return null;
            Uri referrer = getReferrer();
            boolean web = Links.fromWebPage(intent.hasCategory(Intent.CATEGORY_BROWSABLE),
                    referrer == null ? null : referrer.toString());
            // A content URI is readable through the grant this intent carried: pass the grant on.
            return library.setAction(ADD).setData(data).putExtra(EXTRA_MAY_PLAY, !web)
                    .putExtra(EXTRA_TITLE, LinkDetails.title(sent(intent, EXTRA_TITLE)))
                    .putExtra(EXTRA_POSTER, LinkDetails.poster(sent(intent, EXTRA_POSTER)))
                    .putExtra(EXTRA_CATEGORY, LinkDetails.category(sent(intent, EXTRA_CATEGORY)))
                    // Null when it asks for nothing: then the setting says.
                    .putExtra(EXTRA_ACTION, LinkAction.sent(sent(intent, EXTRA_ACTION), LinkAction.ADD).word)
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        }
        if (Intent.ACTION_SEARCH.equals(action)) {
            String query = intent.getStringExtra(SearchManager.QUERY);
            return library.setAction(SEARCH).putExtra(EXTRA_QUERY, query == null ? "" : query.trim());
        }
        if (RESUME.equals(action)) {
            String hash = intent.getStringExtra(EXTRA_HASH);
            int file = intent.getIntExtra(EXTRA_FILE, -1);
            if (hash == null || file < 0) return null;
            return library.setAction(RESUME).putExtra(EXTRA_HASH, hash).putExtra(EXTRA_FILE, file);
        }
        return null;
    }

    /** The text another app put in the extra {@code name}, in any case as TorrServe takes it, or null. */
    private static String sent(Intent intent, String name) {
        try {
            Bundle extras = intent.getExtras();
            if (extras == null) return null;
            for (String key : extras.keySet()) {
                CharSequence text = name.equalsIgnoreCase(key) ? extras.getCharSequence(key) : null;
                if (text != null) return text.toString();
            }
        } catch (RuntimeException error) {
            // An extra of a class only the sender has: the link is good all the same.
            Log.w("Seedpipe", "Could not read what came with the link", error);
        }
        return null;
    }
}
