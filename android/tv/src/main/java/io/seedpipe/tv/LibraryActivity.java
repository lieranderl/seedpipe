package io.seedpipe.tv;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipDescription;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.DialogInterface;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.res.ColorStateList;
import android.content.res.Configuration;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.Rect;
import android.graphics.Typeface;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.ClipDrawable;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.LayerDrawable;
import android.graphics.drawable.StateListDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.Parcel;
import android.os.PersistableBundle;
import android.os.SystemClock;
import android.provider.OpenableColumns;
import android.speech.RecognizerIntent;
import android.text.InputType;
import android.text.SpannableStringBuilder;
import android.text.Spanned;
import android.text.TextUtils;
import android.text.format.Formatter;
import android.text.style.ForegroundColorSpan;
import android.text.style.RelativeSizeSpan;
import android.util.Log;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.inputmethod.EditorInfo;
import android.webkit.MimeTypeMap;
import android.widget.ArrayAdapter;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;
import java.io.IOException;
import java.io.InterruptedIOException;
import java.net.ConnectException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.RejectedExecutionException;
import org.json.JSONArray;
import org.json.JSONObject;

/**
 * The whole TV app in one activity, with views built in code: a Home screen of poster rows,
 * a Detail screen per torrent, and full-screen overlays for buffering and for the QR panels.
 */
public final class LibraryActivity extends Activity {
    static final String TAG = "Seedpipe";
    static final int BACKGROUND = 0xff0f1114;
    static final int SURFACE = 0x12ffffff;
    static final int SURFACE_FOCUSED = 0x2effffff;
    static final int TEXT = 0xfff2f1ee;
    static final int MUTED = 0xff9aa0a9;
    static final int SOFT = 0xffc9cdd3;
    private static final int TAB_TEXT = 0xffb9bec6;
    private static final int BRAND = 0xffc4391f;
    private static final int ACCENT = 0xffe4573a;
    static final int ACCENT_SOFT = 0xffff8a70;
    private static final int OK = 0xff3ecf8e;
    private static final int OK_SOFT = 0xff8ee6b6;
    private static final int WARNING = 0xfff0a43a;
    static final int WARNING_SOFT = 0xffffbf5e;
    static final int PRIMARY = 0, SECONDARY = 1, TAB = 2;
    private static final int OPEN_TORRENT = 1;
    /** The external player, started for a result so it can report where it stopped. */
    private static final int PLAYER = 2;
    /** The speech recognizer, for a spoken search. */
    private static final int SPEECH = 3;
    private static final int OPEN_NETWORK_PEM = 4;
    /**
     * Where a Continue watching card's other choices are, the same words on screen and for a screen
     * reader, with Menu for those who cannot hold a key.
     */
    /** Times an unchanged Watch Next row is written again after a failed sync (one per refresh). */
    private static final int WATCH_NEXT_RETRIES = 10;
    /** Vimu's result code for playback that reached the end. */
    private static final int VIMU_COMPLETED = 1;
    private static final long BUFFER_POLL_MS = 1000;
    private static final long LIBRARY_POLL_MS = 5000;
    private static final long ERROR_MS = 8000;
    /** How long the icon beside a copied value shows a tick. */
    private static final long COPIED_MS = 2000;
    private static final int CARD_W = 112, CARD_H = 168, CARD_GAP = 16;
    /** Gap between a card's focus ring and its poster, in dp. */
    private static final int RING = 6;
    /** A focused poster's zoom: it grows by 2.5 dp at the top and bottom, inside the ring's 3 dp stroke. */
    private static final float ZOOM = 1.03f;
    /** The notice TMDB asks for, in its own words in every language, as on the console's Settings page. */
    private static final String TMDB_NOTICE = "This product uses the TMDB API but is not endorsed or certified by TMDB.";
    /** Lines a fact under Detail's poster may take: State needs three in Russian with a large font. */
    private static final int FACT_LINES = 3;
    /** The widest the Search button gets with a search in it, in dp. */
    private static final int SEARCH_W = 170;
    /** Size of the colour glow in Home's top right corner, in dp. */
    private static final int GLOW = 440;
    private final I18n.Language screenLanguage = I18n.language();
    private final String tooSlowText = I18n.t("Connection is slower than the video needs. Expect pauses.");
    private final String[] tabNames = I18n.all("Home", "Movies", "Series", "Music", "Other");
    /** The Music tab's index in {@link #tabNames}: hidden when no installed app plays audio. */
    private static final int MUSIC_TAB = 3;
    private static final String[] TAB_KEYS = {"", "movie", "series", "music", "other"};
    /** Each tab's torrents in the empty-tab notices ("No movies yet"), English keys for {@link I18n}. */
    private static final String[] TAB_WORDS = {"torrents", "movies", "series", "music", "other"};
    private static final String[] CATEGORY_KEYS = {"movie", "series", "music", "other", "none"};
    private final String[] categoryRows = I18n.all("Movies", "Series", "Music", "Other", "Uncategorized");
    private final String[] categoryNames = I18n.all("Movie", "Series", "Music", "Other", "Uncategorized");
    private static final int STREAMING = 0, READY = 1, SLOW = 2, ASLEEP = 3, STORED = 4;
    private final String[] stateNames = I18n.all("Streaming", "Ready", "Slow", "Asleep", "Stored");
    private final String[] stateLines = I18n.all("Streaming now", "Ready to play", "Slow connection",
            "Asleep · wakes on play", "Stored · loads on play");
    private static final int[] STATE_COLORS = {ACCENT, OK, WARNING, MUTED, SOFT};

    /** What the user asked for: requests, saves and lease drops. Never waits behind a poll. */
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    /** Background polls (library, Detail stats, buffering progress), one at a time. */
    private final ExecutorService poller = Executors.newSingleThreadExecutor();
    /** The buffering screen's extra numbers, which the poller must not wait for. Its thread ends when idle. */
    private final ExecutorService sampler = Executors.newCachedThreadPool();
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable autoRefresh = this::autoRefresh;
    private final Runnable hideMessage = () -> showMessage("");
    private PosterLoader posters;
    private float density;
    /** On a TV the layout runs as built; a phone or tablet fits it ({@link #attachBaseContext}). */
    private boolean tv;

    boolean isTv() { return tv; }
    /** A phone or small tablet held upright ({@link Canvas#narrow}): what is side by side on a TV is stacked. */
    private boolean narrow;

    boolean isNarrow() { return narrow; }

    /**
     * A screen's margin left and right, in pixels: {@code wide} dp, a TV's title-safe area or more, but
     * 20 dp on a narrow screen, where four posters then fit side by side.
     */
    int edge(int wide) { return dp(narrow ? 20 : wide); }
    /** The display's own density, and the one the layout runs at, on a phone or tablet. */
    private int ownDpi, fittedDpi;
    /** Detail's scrolling files and actions, kept across a redraw on a touch screen. */
    private ScrollView detailScroll;
    /** The window's size in pixels when the layout was fitted to it. */
    private int[] fittedSize;
    /** The window changed size while playback or a request was in flight: refit once it ends. */
    private boolean refitPending;
    /**
     * Until when (uptime) a refit waits for a player to come up, or for what follows its close: saving
     * its place and offering the next file. {@link #settled} ends it early.
     */
    private long settling;
    private static final long SETTLE_MS = 5000;
    /** How long a dialog just shown may take to get the focus of the window under it. */
    private static final long DIALOG_FOCUS_MS = 300;
    /** The state a phone or tablet was rebuilt with, until {@link #afterRebuild} has used it. */
    private Bundle rebuilt;
    /** The width the top bar was last fitted to, in pixels. */
    private int barWidth;
    /**
     * The Detail page (its torrent's hash) or Settings (its unsaved edits, as JSON) open when the
     * activity was rebuilt, to open again once the library loads.
     */
    private String restoreDetail, restoreSettings, restoreSettingsFocus;
    private JSONArray torrents = new JSONArray();
    private final HashMap<String, JSONObject> byHash = new HashMap<>();
    /** The Home cards by info hash, to return focus to the same card. */
    private final HashMap<String, View> cards = new HashMap<>();
    /** Their state chips by info hash, updated in place while the rows keep their shape. */
    private final HashMap<String, Chip> chips = new HashMap<>();
    /** Continue watching ({@code GET /api/v1/resume}), newest first; refreshed with the library poll. */
    private JSONArray resumeItems = new JSONArray();
    /** The Continue watching cards by "hash:index", updated in place while the row keeps its shape. */
    private final HashMap<String, ResumeCard> resumeCards = new HashMap<>();
    /** The Continue watching card focused last ("hash:index"), or null when a library card was. */
    private String focusResume;
    /** The torrent whose Continue watching card went away while it was focused last ({@link #followCard}). */
    private String lostCard;
    private View firstCard;
    private View removeAll;
    private String firstHash;
    private FrameLayout root;
    private FrameLayout screens;
    private FrameLayout detail;
    FrameLayout settings;
    private SettingsScreen settingsScreen;
    private NetworkAccessDialog networkAccessDialog;
    /** The listing changed while Detail was open; rebuild the rows when Home shows again. */
    private boolean homeStale;
    private LinearLayout home;
    private LinearLayout rows;
    private LinearLayout notice;
    private View noticeAction;
    private ScrollView rowsScroll;
    private View hero;
    /** The focused title's colour, glowing from the screen's top right corner behind Home. */
    private GradientDrawable heroGlow;
    private TextView heroEyebrow;
    private TextView heroTitle;
    private TextView heroMeta;
    private TextView status;
    /** Status texts, longest first ({@link #showStatus}). */
    private String[] statusForms = {I18n.t("Starting…")};
    private GradientDrawable statusDot;
    private TextView message;
    private LinearLayout topBar;
    private ImageView topBarMark;
    private HorizontalScrollView tabsScroll;
    private Button searchButton;
    private Button addButton;
    private Button phoneButton;
    private final Button[] tabs = new Button[tabNames.length];
    private String filter = "";
    private int tab;
    private String focusHash;
    /** What the Home rows show now; a refresh with the same signature keeps the views (and focus). */
    private String signature = "";
    private boolean loaded;
    private boolean listing;
    /** Bumped by every user request and every listing shown: a poll started before either is stale. */
    private int libraryGeneration;
    /**
     * Continue watching fetches, numbered as they are issued (main thread): a list applies only
     * when it is newer than the one shown, so a poll that read before the player's position was
     * saved cannot replace the answer fetched after it.
     */
    private int resumeTicket, resumeApplied;
    boolean busy;
    /** Bumped by every request and by Back while one runs: a result for an older one is dropped. */
    private volatile int generation;
    /** The request in flight, how it reports failure, and its worker thread while it runs. */
    private Future<?> running;
    private Result<String> runningFailure;
    private volatile Thread runningThread;
    /** The overlay on top of the screens (buffering, a QR panel or a text panel), or null. */
    private View overlay;
    private Buffering buffering;
    private Panel panel;
    /** Between onStop and onStart: never start the player or poll the server from the background. */
    private boolean stopped;
    /** The file in the player now ("hash:index"), to save where it stops. */
    private String playing;
    /** With {@link #playing} from a player given Play all's list: its last file, which a finished list ends on, else -1. */
    private int playingLast = -1;
    /** Play all's list for the launch being prepared, read once by {@link #startPlayer}. */
    private PlayList pendingList;
    /**
     * What plays, or gets ready to, came from another app ({@link #openPending}): once the player
     * closes with nothing to go on with, go back to that app ({@link #returnToSender}).
     */
    private boolean fromLink;
    /** Counts what was set to play, so a late {@link #returnToSender} never acts for a newer playback. */
    private int playId;
    /** The request ({@link #generation}) that adds a link or gets it ready to play: Back then returns to its sender. */
    private int linkRequest;
    /** What {@link #linkRequest} added, as it was sent. */
    private Intent linkSent;
    /** The info hash of the magnet being added; null when none is. */
    private String addedHash;
    /** The server looks for that torrent's metadata, to play it: that can take a minute, so what is opened next goes first. */
    private boolean searching;
    /** VLC starts for a link: {@link #onStop} takes the library out from under it. */
    private boolean stepsAside;
    /** How long {@link #returnToSender} gives a new link that closed the player to arrive, and checks again. */
    private static final long RETURN_MS = 300;
    /** How long it waits for the window's focus; without it a dialog is open, and stays. */
    private static final long RETURN_WAIT_MS = 1500;
    /** A torrent last opened in a player that reports nothing back (VLC): refresh its Detail on return. */
    private String playedWithoutResult;
    /** The file of {@link #playedWithoutResult}, to offer the next episode if it played to the end. */
    private int playedFileWithoutResult = -1;
    /** The files of the list {@link #playedWithoutResult} got, as any of them may have played last; else null. */
    private int[] playedList;
    /**
     * When the player started, by the server's clock (Unix seconds): after one that reports
     * nothing, only a mark the engine noted since then counts, not one left from an earlier viewing.
     */
    private long playedSince;
    /** The torrent a dialog is open for, "Up next", "Play with" or {@link #videoChoice}, else null. */
    private String asked;
    /** The open list of a link's files to play one of ({@link #chooseVideo}), else null. */
    private AlertDialog videoChoice;
    /** How often {@link #holdTemporary} says a temporary torrent is in use: the server removes one 5 minutes after. */
    private static final long HOLD_MS = 60_000;
    /**
     * It gives up after this many turns asleep in a row: 4 hours for a player that says when it
     * closes, and 10 minutes otherwise (VLC, an open dialog). A player that goes on after that
     * brings the torrent back by its link.
     */
    private static final int HOLD_PLAYER_MAX = 4 * 60, HOLD_ASLEEP_MAX = 10;
    private int heldAsleep;
    /** A torrent playing all its files (Play all, or a series from its main button or card): as one plays to the end, the next starts. */
    private String playAll;
    /** The player title for {@link #playAll}. */
    private String playAllTitle;
    /** Live stats on Detail while a torrent streams. */
    private final Runnable detailStats = this::pollDetailStats;
    private String detailHash;
    private LinearLayout detailStatsBox;
    /** Detail's Seeders and State values, refreshed with the library poll ({@link #updateDetail}). */
    private TextView detailSeeders, detailState;
    /** A Detail stats poll is in flight; it schedules the next one itself. */
    private boolean detailPolling;
    /** Detail's action buttons and file rows, to keep the focused one across a re-render. */
    private ButtonRows detailActions;
    private final ArrayList<View> detailRows = new ArrayList<>();
    /** A player start that waits for the activity to come back (buffering is off). */
    private Runnable pendingLaunch;
    /** The torrent {@link #pendingLaunch} plays. */
    private String pendingHash;
    /** The files Detail shows, to redraw it after an edit, and its Edit button to focus then. */
    private JSONArray detailFiles;
    /** Whether the page open now was drawn as a temporary torrent's. */
    private boolean detailTemporary;
    private Button detailEdit;
    /** Whether an installed app plays audio streams: audio files are listed and Music shown only then. */
    private boolean audioPlayable;
    /** Back on Android 13+ ({@link #syncBack}); null on older versions, which call onBackPressed. */
    private BackDispatch backDispatch;
    /**
     * A link to add, a search or a Watch Next resume that came through {@link OpenActivity},
     * waiting for the library to load and for the request running now ({@link #openPending}).
     */
    private Intent pendingOpen;
    /** Whether {@link #pendingOpen} may play without asking: {@link #playsLink} said so as it came, and no web page sent it. */
    private boolean pendingPlays;
    /** When {@link #openPending} stops waiting for the window's focus and asks (uptime), or 0. */
    private long focusBy;
    /** How long a link waits for the focus of a window just opened; a dialog over it keeps that. */
    private static final long FOCUS_WAIT_MS = 1500;
    /**
     * The ADD the viewer confirmed in {@link #confirmAdd}: only this very object adds (an extra
     * would not do, since other apps can send LibraryActivity an ADD of their own).
     */
    private Intent confirmedAdd;
    /** What to do with {@link #confirmedAdd} ({@link #added}). */
    private LinkAction confirmedAction = LinkAction.ADD;
    /** What Watch Next shows now ({@link WatchNextPlan#signature}), so an unchanged row is not rewritten. */
    private String watchNextShown;
    /** The signature whose Watch Next sync last failed, and how many times in a row. */
    private String watchNextFailed;
    private int watchNextFailures;
    /** Check for updates, the offer of a release the engine found, and installing an update. */
    UpdateFlow updates;
    /** {@link #askLocalNetwork}'s request code (UpdateFlow asks for notifications with 0). */
    private static final int LOCAL_NETWORK_REQUEST = 1;
    /** The library's own preferences, and the flag set once the viewer declines Nearby devices for good. */
    private static final String LIBRARY_PREFS = "library", LOCAL_NETWORK_DECLINED = "local_network_declined";
    static final String ASK_CATEGORY = "ask_category";
    /** {@link #linkMode}: whether links may play without the question, and whether those are kept then. */
    static final String PLAY_LINKS = "play_links";
    private static final String SAVE_LINKS = "save_links";

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        if (state == null && repeated()) {
            finish();
            return;
        }
        // Not in the manifest, which cannot tell a TV from a phone. Nor can some boxes that do not
        // say they are TVs, but those cannot sense how they are held.
        if (tv || getSystemService(android.hardware.SensorManager.class)
                .getDefaultSensor(android.hardware.Sensor.TYPE_ACCELEROMETER) == null)
            setRequestedOrientation(android.content.pm.ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE);
        RemoteServer.load(this);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) backDispatch = new BackDispatch(this, this::back);
        density = getResources().getDisplayMetrics().density;
        posters = new PosterLoader(main, getCacheDir());
        if (state != null) {
            filter = state.getString("filter", "");
            tab = Math.max(0, Math.min(tabNames.length - 1, state.getInt("tab")));
            playing = state.getString("playing");
            fromLink = state.getBoolean("from_link");
            playingLast = state.getInt("playing_last", -1);
            playAll = state.getString("play_all");
            playAllTitle = state.getString("play_all_title");
            playedWithoutResult = state.getString("played_without_result");
            playedFileWithoutResult = state.getInt("played_file_without_result", -1);
            playedList = state.getIntArray("played_list");
            playedSince = state.getLong("played_since");
            restoreDetail = state.getString("detail");
            restoreSettings = state.getString("settings_draft");
            restoreSettingsFocus = state.getString("settings_focus");
            if (!tv) {
                rebuilt = state;
                pendingOpen = state.getParcelable("pending_open");
                var asked = state.getStringArrayList("access_asked");
                if (asked != null) accessAsked.addAll(asked);
            }
        } else {
            // A recreated activity gets its first intent again: act on it only once.
            hold(opened(getIntent()));
        }
        audioPlayable = audioPlayerInstalled();
        if (!audioPlayable && tab == MUSIC_TAB) tab = 0;
        buildView();
        if (!tv) {
            padForCutout();
            fullScreen();
        }
        updates = new UpdateFlow(this);
        if (state == null) askLocalNetwork();
        if (rebuilt != null && rebuilt.getBoolean("engine_stopped")) {
            // Turning the phone does not start what was stopped: Retry does.
            rebuilt = null;
            showFailure(I18n.t("Seedpipe is stopped."));
        } else {
            refresh();
        }
        holdWhilePlaying();
        // After the library's first request, which it waits for.
        if (state == null && updateAsked(getIntent())) updates.notified();
    }

    /**
     * Whether Android opened this library over one already in the task, with a player on top of that:
     * it does when the launcher's (or the notification's) intent is not the one the task last began
     * with, such as a link's. Closing this one at once shows the player again. False in a task of
     * another app, where this is the only library, and for an intent with something to do.
     */
    private boolean repeated() {
        if (isTaskRoot() || opened(getIntent()) != null || updateAsked(getIntent())) return false;
        for (var task : getSystemService(android.app.ActivityManager.class).getAppTasks()) {
            var info = task.getTaskInfo();
            int id = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q ? info.taskId : info.id;
            if (id == getTaskId()) return getComponentName().equals(info.baseActivity);
        }
        return false;
    }

    /**
     * Android 17+ blocks an app targeting API 37 from the local network until the viewer allows
     * Nearby devices ({@code ACCESS_LOCAL_NETWORK}): without it a phone cannot open the console,
     * DLNA and LSD hear nothing and peers on the LAN are unreachable, while the internet and the
     * player on this TV (loopback) still work. Asked at each launch while not granted, until the
     * viewer declines it for good (Android stops showing the prompt after two refusals): then it
     * is no longer asked and the message about it is shown that once, not at every launch.
     */
    void askLocalNetwork() {
        if (Build.VERSION.SDK_INT < 37) return;
        var prefs = getSharedPreferences(LIBRARY_PREFS, MODE_PRIVATE);
        if (checkSelfPermission(android.Manifest.permission.ACCESS_LOCAL_NETWORK)
                == android.content.pm.PackageManager.PERMISSION_GRANTED) {
            // Allowed in Settings after all: ask again should it be revoked later.
            if (prefs.getBoolean(LOCAL_NETWORK_DECLINED, false)) prefs.edit().remove(LOCAL_NETWORK_DECLINED).apply();
            return;
        }
        if (prefs.getBoolean(LOCAL_NETWORK_DECLINED, false)) return;
        requestPermissions(new String[]{android.Manifest.permission.ACCESS_LOCAL_NETWORK}, LOCAL_NETWORK_REQUEST);
    }

    @Override public void onRequestPermissionsResult(int code, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(code, permissions, results);
        if (code != LOCAL_NETWORK_REQUEST || results.length == 0) return;
        if (results[0] == android.content.pm.PackageManager.PERMISSION_GRANTED) return;
        if (Build.VERSION.SDK_INT >= 37
                && !shouldShowRequestPermissionRationale(android.Manifest.permission.ACCESS_LOCAL_NETWORK)) {
            // Declined for good: Android will not show the prompt again. Say how to allow it this
            // once, and stop asking at every launch.
            var prefs = getSharedPreferences(LIBRARY_PREFS, MODE_PRIVATE);
            if (prefs.getBoolean(LOCAL_NETWORK_DECLINED, false)) return;
            prefs.edit().putBoolean(LOCAL_NETWORK_DECLINED, true).apply();
        }
        showError(I18n.t("Without Nearby devices access, phones and other devices on the network"
                + " cannot reach Seedpipe. Allow it in Android Settings > Apps > Seedpipe > Permissions."));
    }

    /** OpenActivity brought the library forward with something to do (the task was running). */
    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        if (updateAsked(intent)) updates.notified();
        Intent open = opened(intent);
        if (open == null || !goesFirst(open)) return;
        // Something new to show here: what played before no longer goes back to its sender.
        if (!busy && buffering == null) endLink();
        hold(open);
        // What runs now may end in a dialog or a player, which this must not play over: ask.
        if (loaded && busy) pendingPlays = false;
        if (!loaded && !busy) refresh();
        else openPending();
    }

    /**
     * Whether to act on {@code open}, just brought here. What still waits for a torrent's metadata
     * to play it ({@link #searching}) then ends, unless {@code open} is that same link again.
     */
    private boolean goesFirst(Intent open) {
        if (!searching) return true;
        Uri link = open.getData();
        if (Objects.equals(link, linkSent.getData()) && Objects.equals(open.getStringExtra(OpenActivity.EXTRA_ACTION),
                linkSent.getStringExtra(OpenActivity.EXTRA_ACTION))) return false;
        // The same torrent in another way: the server's search goes on for that.
        if (link != null && addedHash != null && addedHash.equalsIgnoreCase(Links.infoHash(link.toString()))) addedHash = null;
        cancelRequest();
        return true;
    }

    /**
     * Whether {@code intent} is the update notification's ({@link SeedpipeService#EXTRA_UPDATE}),
     * not Recents relaunching the task it started, which carries the same extra.
     */
    private static boolean updateAsked(Intent intent) {
        return intent != null && intent.getBooleanExtra(SeedpipeService.EXTRA_UPDATE, false)
                && (intent.getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) == 0;
    }

    /** A dialog or Android's permission prompt closed: an offer it held back may show now. */
    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        // Before Android 11 a dialog or the keyboard brings the system bars back.
        if (focused && !tv) fullScreen();
        // A link that waited for this ({@link #openPending}), before an offer takes the focus again.
        if (focused && focusBy != 0) openPending();
        if (focused && updates != null) updates.maybeOffer();
        // A dialog that put a refit off has closed. Not at once: coming back from a player, this window
        // may get the focus for a moment before Up next, which already shows.
        if (focused && !tv) refitSoon();
    }

    // ---------------------------------------------------------------- Phones and tablets

    /**
     * Fits the TV layout to a phone or tablet before any view exists: a display with less room
     * than the TV's 960 x 540 dp gets the density at which it holds that ({@link Canvas}). A TV
     * keeps its own configuration untouched.
     */
    @Override protected void attachBaseContext(Context base) {
        super.attachBaseContext(base);
        android.app.UiModeManager mode = base.getSystemService(android.app.UiModeManager.class);
        // Some boxes report the normal UI mode but are TVs all the same: Leanback tells them apart.
        tv = mode != null && mode.getCurrentModeType() == Configuration.UI_MODE_TYPE_TELEVISION
                || base.getPackageManager().hasSystemFeature(android.content.pm.PackageManager.FEATURE_LEANBACK);
        if (tv) return;
        ownDpi = base.getResources().getConfiguration().densityDpi;
        fittedSize = windowSize(base);
        fittedDpi = Canvas.fitDensityDpi(fittedSize[0], fittedSize[1], ownDpi);
        narrow = Canvas.narrow(fittedSize[0], fittedDpi);
        if (fittedDpi == ownDpi) return;
        // Only what differs: the rest of the configuration still follows the system's. The sizes
        // in dp are fixed with it, so a window of another size rebuilds the activity.
        Configuration fitted = new Configuration();
        fitted.densityDpi = fittedDpi;
        fitted.screenWidthDp = fittedSize[0] * 160 / fittedDpi;
        fitted.screenHeightDp = fittedSize[1] * 160 / fittedDpi;
        fitted.smallestScreenWidthDp = Math.min(fitted.screenWidthDp, fitted.screenHeightDp);
        applyOverrideConfiguration(fitted);
    }

    /**
     * This window's size in pixels, from the window manager: the resources' own figures follow
     * the configuration {@link #attachBaseContext} fixed, so they would not show a rotation.
     */
    private static int[] windowSize(Context context) {
        WindowManager windows = context.getSystemService(WindowManager.class);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            android.graphics.Rect bounds = windows.getCurrentWindowMetrics().getBounds();
            return new int[]{bounds.width(), bounds.height()};
        }
        android.util.DisplayMetrics real = new android.util.DisplayMetrics();
        windows.getDefaultDisplay().getRealMetrics(real);
        return new int[]{real.widthPixels, real.heightPixels};
    }

    /**
     * A phone or tablet may turn, and a foldable unfold: a window of another size is fitted anew by
     * building the activity again (its state is saved like any recreation's). A phone turned
     * from one landscape side to the other keeps its size and is left as it is.
     */
    @Override public void onConfigurationChanged(Configuration next) {
        super.onConfigurationChanged(next);
        // These stay until they are closed.
        if (!tv && buffering != null) buffering.fit();
        if (!tv && panel != null) panel.fit();
        if (screenLanguage == I18n.language() && (tv || java.util.Arrays.equals(windowSize(this), fittedSize))) {
            // Turned back before it was refitted.
            if (!tv) refitPending = false;
            // A TV that another app had left upright turns only after onCreate.
            else if (barWidth != getResources().getDisplayMetrics().widthPixels
                    && density == getResources().getDisplayMetrics().density) fitTopBar();
            return;
        }
        refitPending = true;
        refitWhenIdle();
    }

    /**
     * Rebuilds the activity for a new language or window size ({@link #onConfigurationChanged}), but not while
     * buffering, a waiting player start, a request, the choice of a link's file or a link about to be opened
     * is in flight: a recreation would drop them (the saved state holds none), so the screen keeps the old fit
     * until they end. A phone or tablet, which turns in the middle of anything, also waits for an open panel or
     * dialog (that takes the window's focus, and may hold typed text), while a player starts and for what follows
     * its close.
     * In a split screen the other app may have the focus for long, so there only the rest counts.
     */
    private void refitWhenIdle() {
        if (!tv && refitPending) {
            long wait = settling - SystemClock.uptimeMillis();
            if (wait > 0) {
                main.postDelayed(this::refitWhenIdle, wait);
                return;
            }
            // Stopped, as behind the player: the player's answer comes after this.
            if (stopped || panel != null || (!hasWindowFocus() && !isInMultiWindowMode())) return;
        }
        if (!refitPending || busy || buffering != null || pendingLaunch != null || videoChoice != null
                || (loaded && pendingOpen != null) || isFinishing() || isDestroyed()) return;
        refitPending = false;
        recreate();
    }

    /** What follows the player's close is done. */
    private void settled() {
        if (tv) return;
        settling = 0;
        refitSoon();
    }

    /** {@link #refitWhenIdle} after something ended that may have opened a dialog: once that has the focus. */
    private void refitSoon() {
        main.postDelayed(this::refitWhenIdle, tv ? 0 : DIALOG_FOCUS_MS);
    }

    /**
     * A phone shows the library full screen as a TV does, the system bars a swipe away: the
     * layout keeps the TV's margins, which have no room for them. Only a camera cutout pads it.
     */
    private void fullScreen() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            getWindow().setDecorFitsSystemWindows(false);
            android.view.WindowInsetsController bars = getWindow().getInsetsController();
            if (bars == null) return;
            bars.setSystemBarsBehavior(android.view.WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            bars.hide(android.view.WindowInsets.Type.systemBars());
        } else {
            getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                    | View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
    }

    /** How to reach a card's more actions: the remote's keys on a TV, a long press on a touch screen. */
    private String moreHint() {
        return I18n.t(tv ? "Hold OK or press Menu for more" : "Touch and hold for more");
    }

    /** Keeps the screens clear of a camera cutout, which a full-screen window reaches into. */
    private void padForCutout() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) return;
        root.setOnApplyWindowInsetsListener((view, insets) -> {
            android.view.DisplayCutout cutout = insets.getDisplayCutout();
            if (cutout == null) view.setPadding(0, 0, 0, 0);
            else view.setPadding(cutout.getSafeInsetLeft(), cutout.getSafeInsetTop(),
                    cutout.getSafeInsetRight(), cutout.getSafeInsetBottom());
            return insets;
        });
    }

    /**
     * {@code intent} when it is one of OpenActivity's (add, search, resume), else null. Also null
     * for an old one that Android starts the library with again: from Recents once it closed, and on
     * Android 17 after an update of the app, then without the extras OpenActivity always sends.
     */
    private static Intent opened(Intent intent) {
        if (intent == null || intent.getExtras() == null
                || (intent.getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0) return null;
        String action = intent.getAction();
        return OpenActivity.ADD.equals(action) || OpenActivity.SEARCH.equals(action)
                || OpenActivity.RESUME.equals(action) ? intent : null;
    }

    /** Keeps {@code intent} (or null) for {@link #openPending}. */
    private void hold(Intent intent) {
        pendingOpen = intent;
        pendingPlays = intent != null && OpenActivity.ADD.equals(intent.getAction()) && playsLink(intent)
                && intent.getBooleanExtra(OpenActivity.EXTRA_MAY_PLAY, false) && accepted(intent.getData());
        focusBy = 0;
    }

    /** Not a magnet the server would refuse: that one asks, so that it closes nothing by itself. */
    private static boolean accepted(Uri uri) {
        return uri != null && (!"magnet".equalsIgnoreCase(uri.getScheme()) || Links.hasInfoHash(uri.toString()));
    }

    /**
     * Whether {@link #pendingOpen} plays without the question: the setting lets it, no web page
     * sent it, the server can add it, and it would not interrupt buffering or a panel, or drop
     * unsaved settings.
     */
    private boolean playsPending() {
        return pendingPlays && playsLink(pendingOpen) && overlay == null
                && (settingsScreen == null || settingsScreen.edits().length() == 0);
    }

    /**
     * Acts on {@link #pendingOpen} once the library is loaded and no request runs (else a later
     * {@link #finish} tries again): an add not yet confirmed asks first ({@link #confirmAdd}),
     * unless it {@link #playsPending plays at once} and no dialog is open but the list of an
     * earlier link ({@link #videoChoice}), which it replaces;
     * otherwise it closes what covers Home, then adds the link, searches, or resumes the Watch
     * Next file.
     */
    private void openPending() {
        Intent intent = pendingOpen;
        if (intent == null || !loaded || busy || isDestroyed()) return;
        boolean plays = intent != confirmedAdd && playsPending();
        if (plays && videoChoice != null) videoChoice.dismiss();
        if (plays && !hasWindowFocus()) {
            // The library is still coming to the front, which plays; or a dialog is open, which asks.
            long now = SystemClock.uptimeMillis();
            if (focusBy == 0) {
                focusBy = now + FOCUS_WAIT_MS;
                main.postDelayed(this::openPending, FOCUS_WAIT_MS);
            }
            if (now < focusBy) return;
            plays = false;
        }
        hold(null);
        String action = intent.getAction();
        if (OpenActivity.ADD.equals(action) && intent != confirmedAdd) {
            confirmAdd(intent, plays);
            return;
        }
        // It may have waited for a link's player to start: that no longer goes back to its sender.
        endLink();
        confirmedAdd = null;
        LinkAction todo = confirmedAction;
        confirmedAction = LinkAction.ADD;
        if (buffering != null) buffering.cancel();
        if (panel != null) panel.close();
        if (videoChoice != null) videoChoice.dismiss();
        if (onSubScreen()) showHome();
        if (OpenActivity.ADD.equals(action)) {
            Uri uri = intent.getData();
            if (uri == null) return;
            if ("magnet".equalsIgnoreCase(uri.getScheme())) {
                String link = Links.torrentLink(uri.toString());
                if (link == null) showError(I18n.t("This magnet link has no torrent in it."));
                else addLink(link, todo, details(intent, Links.magnetName(link)));
            } else {
                addFile(uri, todo, details(intent, displayName(uri)));
            }
            // Add alone shows the torrent in the library.
            if (busy && todo != LinkAction.ADD) {
                fromLink = true;
                linkRequest = generation;
                linkSent = intent;
            }
        } else if (OpenActivity.SEARCH.equals(action)) {
            String query = intent.getStringExtra(OpenActivity.EXTRA_QUERY);
            if (tab != 0) selectTab(0);
            setFilter(query == null ? "" : query.trim());
        } else if (OpenActivity.RESUME.equals(action)) {
            resumeFromWatchNext(intent.getStringExtra(OpenActivity.EXTRA_HASH),
                    intent.getIntExtra(OpenActivity.EXTRA_FILE, -1));
        }
    }

    /**
     * Any app, or a page in the TV's browser, can hand Seedpipe a magnet link or .torrent file:
     * name it and ask before anything downloads (and is shared from this TV's address). Asks over
     * whatever is on screen; only Add or Play interrupts it, through {@link #openPending} again.
     * Play adds, then plays, of several files the one chosen ({@link #added}): what catalog apps
     * such as NUM hand over is meant to be watched. With {@code plays} it does not ask: it does
     * what the app that sent the link asked for, else what the setting says ({@link LinkMode}).
     */
    private void confirmAdd(Intent intent, boolean plays) {
        Uri uri = intent.getData();
        if (uri == null) return;
        boolean magnet = "magnet".equalsIgnoreCase(uri.getScheme());
        String name;
        if (magnet) {
            String link = Links.torrentLink(uri.toString());
            if (link == null) {
                showError(I18n.t("This magnet link has no torrent in it."));
                return;
            }
            name = Links.magnetName(link);
        } else {
            name = displayName(uri);
        }
        name = LinkDetails.shown(intent.getStringExtra(OpenActivity.EXTRA_TITLE), name);
        if (plays) {
            confirmed(intent, LinkAction.sent(intent.getStringExtra(OpenActivity.EXTRA_ACTION), linkMode().action));
            return;
        }
        String what = name != null ? I18n.f("“%s”", name) : I18n.t(magnet ? "a magnet link" : "a .torrent file");
        AlertDialog ask = new AlertDialog.Builder(this).setTitle(I18n.t("Add torrent?"))
                .setMessage(RemoteServer.inUse()
                        ? I18n.f("Another app asked Seedpipe to add %1$s. After Add or Play, Seedpipe at %2$s downloads and shares it."
                                + " Add saves it in the library there; Play only plays it.", what, RemoteServer.name())
                        : I18n.f("Another app asked Seedpipe to add %s."
                                + " Add and Play both start downloading it and sharing it from this device. Add saves it in the library; Play only plays it.", what))
                .setNegativeButton(I18n.t("Cancel"), null)
                .setNeutralButton(I18n.t("Add"), (ignored, which) -> confirmed(intent, LinkAction.ADD))
                .setPositiveButton(I18n.t("Play"), (ignored, which) -> confirmed(intent, LinkAction.PLAY))
                .show();
        // Another app opened this dialog, so a stray OK press must not add: start on Cancel.
        Button cancel = ask.getButton(DialogInterface.BUTTON_NEGATIVE);
        if (cancel != null) cancel.requestFocus();
    }

    /** What the app that sent this ADD says about the torrent, which its link or file calls {@code name}. */
    private static Map<String, String> details(Intent intent, String name) {
        return LinkDetails.of(intent.getStringExtra(OpenActivity.EXTRA_TITLE),
                intent.getStringExtra(OpenActivity.EXTRA_POSTER), intent.getStringExtra(OpenActivity.EXTRA_CATEGORY), name);
    }

    private void confirmed(Intent intent, LinkAction todo) {
        Intent waiting = pendingOpen;
        confirmedAdd = intent;
        confirmedAction = todo;
        pendingOpen = intent;
        openPending();
        // Another link came while this one's question was open: it asks after this one.
        if (waiting != null && pendingOpen == null) {
            pendingOpen = waiting;
            pendingPlays = false;
        }
    }

    /** The file name a content URI's provider gives, else its last path segment; null if neither. */
    private String displayName(Uri uri) {
        if ("content".equalsIgnoreCase(uri.getScheme())) {
            try (Cursor cursor = getContentResolver().query(uri, new String[]{OpenableColumns.DISPLAY_NAME},
                    null, null, null)) {
                if (cursor != null && cursor.moveToFirst() && !cursor.isNull(0)) return cursor.getString(0);
            } catch (RuntimeException error) {
                Log.d("Seedpipe", "No name for " + uri, error);
            }
        }
        String last = uri.getLastPathSegment();
        return last == null || last.isEmpty() ? null : last;
    }

    /** A Watch Next card: resume that file as its Continue watching card would, else open its torrent. */
    private void resumeFromWatchNext(String hash, int index) {
        if (hash == null) return;
        String key = hash + ":" + index;
        for (JSONObject item : resumeEntries()) {
            if (!key.equals(resumeKey(item))) continue;
            Video video = resumeVideo(item);
            JSONObject torrent = byHash.get(hash);
            String title = torrent == null ? item.optString("display_title") : title(torrent);
            if (video.resumable()) playCard(item, title, true);
            else openDetail(hash);
            return;
        }
        if (byHash.containsKey(hash)) openDetail(hash);
        else showError(I18n.t("That video is no longer in the library."));
    }

    @Override protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putString("filter", filter);
        state.putInt("tab", tab);
        state.putString("playing", playing);
        state.putBoolean("from_link", fromLink);
        state.putInt("playing_last", playingLast);
        state.putString("play_all", playAll);
        state.putString("play_all_title", playAllTitle);
        state.putString("played_without_result", playedWithoutResult);
        state.putInt("played_file_without_result", playedFileWithoutResult);
        state.putIntArray("played_list", playedList);
        state.putLong("played_since", playedSince);
        if (!tv) {
            // It may turn at any time: also before the library has loaded, or with a message to read.
            state.putParcelable("pending_open", pendingOpen);
            // A question still open goes with the screen in a split screen: then ask again.
            if (accessPrompt == null) state.putStringArrayList("access_asked", new ArrayList<>(accessAsked));
            state.putString("detail", restoreDetail);
            state.putString("settings_draft", restoreSettings);
            state.putString("settings_focus", restoreSettingsFocus);
            if (isChangingConfigurations() && !busy) {
                if (message.getVisibility() == View.VISIBLE) state.putString("message", message.getText().toString());
                state.putBoolean("engine_stopped", !loaded && !RemoteServer.inUse() && SeedpipeService.api == null);
            }
            ScrollView page = openPage();
            if (page.getChildCount() > 0) {
                state.putFloat("scrolled", page.getScrollY() / (float) Math.max(1, page.getChildAt(0).getHeight()));
            }
        }
        if (detailHash != null && detail.getVisibility() == View.VISIBLE) state.putString("detail", detailHash);
        if (settingsScreen != null && settings.getVisibility() == View.VISIBLE) {
            state.putString("settings_draft", settingsScreen.edits().toString());
            state.putString("settings_focus", settingsScreen.focusedKey());
        }
    }

    /** What scrolls on the page that shows: Settings, Detail or Home. */
    private ScrollView openPage() {
        return settings.getVisibility() == View.VISIBLE && settings.getChildAt(0) instanceof ScrollView page ? page
                : detail.getVisibility() == View.VISIBLE && detailScroll != null ? detailScroll : rowsScroll;
    }

    /** Once the page open before a rebuild is back: about where it was scrolled, and the message it showed. */
    private void afterRebuild() {
        if (busy || rebuilt == null) return;
        String said = rebuilt.getString("message");
        float scrolled = rebuilt.getFloat("scrolled");
        rebuilt = null;
        if (said != null && message.getVisibility() != View.VISIBLE) showError(said);
        ScrollView page = openPage();
        if (scrolled > 0) page.post(() -> page.scrollTo(0, Math.round(scrolled * page.getChildAt(0).getHeight())));
    }

    @Override protected void onStart() {
        super.onStart();
        // A stopped activity may miss the configuration callback until it becomes visible.
        if (screenLanguage != I18n.language()) refitPending = true;
        // Back from the TV's accessibility settings: Keep running in the background as it is now.
        if (settingsScreen != null) settingsScreen.resumed();
        stopped = false;
        // An audio player installed (or removed) while away shows (or hides) Music.
        boolean audio = audioPlayerInstalled();
        if (audio != audioPlayable) {
            audioPlayable = audio;
            tabs[MUSIC_TAB].setVisibility(audio ? View.VISIBLE : View.GONE);
            fitTopBar();
            if (!audio && tab == MUSIC_TAB) selectTab(0);
            else if (loaded) renderHome(false);
        }
        if (buffering != null) buffering.resume();
        Runnable launch = pendingLaunch;
        pendingLaunch = null;
        if (launch != null) launch.run();
        main.post(autoRefresh);
        main.post(this::refitWhenIdle);
        main.post(detailStats);
        String played = playedWithoutResult;
        int playedFile = playedFileWithoutResult;
        int[] list = playedList;
        long since = playedSince;
        int id = playId;
        playedWithoutResult = null;
        playedFileWithoutResult = -1;
        playedList = null;
        // The engine notes where the stream stopped; give it a moment, then show it.
        if (played != null) {
            settling = SystemClock.uptimeMillis() + SETTLE_MS;
            main.postDelayed(() -> {
                refreshDetailFiles(played);
                refreshContinue();
                offerNextIfFinished(played, playedFile, list, since, id);
            }, 1500);
        }
        updates.started();
    }

    /** Re-read a torrent's files (resume marks) if its Detail is still showing. */
    private void refreshDetailFiles(String hash) {
        SeedpipeApi client = RemoteServer.client();
        if (client == null || stopped || !hash.equals(detailHash) || detail.getVisibility() != View.VISIBLE) return;
        try {
            poller.execute(() -> {
                try {
                    JSONArray files = client.files(hash);
                    main.post(() -> {
                        JSONObject torrent = byHash.get(hash);
                        if (torrent != null && hash.equals(detailHash) && detail.getVisibility() == View.VISIBLE && !busy) {
                            rerenderDetail(torrent, files);
                        }
                    });
                } catch (Exception error) {
                    Log.w(TAG, "File list refresh failed", error);
                    // The next visit shows it.
                }
            });
        } catch (RejectedExecutionException closing) {
            // Closing.
        }
    }

    @Override protected void onStop() {
        stopped = true;
        main.removeCallbacks(autoRefresh);
        main.removeCallbacks(detailStats);
        if (buffering != null) buffering.pause();
        // Closing VLC shows what is under it. It has a task of its own and says nothing when it
        // closes, so the library goes behind the app that sent the link now, while VLC covers it.
        if (stepsAside) moveTaskToBack(true);
        stepsAside = false;
        // Left with nothing to play (Home over "Up next", say): opened again, the app stays.
        if (playing == null && !busy && buffering == null && pendingLaunch == null) {
            endLink();
            // Put off by the list of a link's files, say: the next start may bring a link, which it would drop.
            main.post(this::refitWhenIdle);
        }
        super.onStop();
    }

    @Override public void onTrimMemory(int level) {
        super.onTrimMemory(level);
        if (level >= TRIM_MEMORY_BACKGROUND) posters.clear();
    }

    @Override protected void onDestroy() {
        main.removeCallbacks(autoRefresh);
        main.removeCallbacks(detailStats);
        main.removeCallbacks(hideMessage);
        main.removeCallbacks(holdTemporary);
        Buffering session = buffering;
        if (session != null) {
            session.close();
            // Only a real exit drops the lease; otherwise it lapses on its own within a minute.
            // The worker is shutting down, so cancel on a short-lived thread.
            if (isFinishing()) new Thread(session::cancelOnServer, "seedpipe-prebuffer-cancel").start();
        }
        worker.shutdownNow();
        poller.shutdownNow();
        sampler.shutdownNow();
        // Null in one that closed itself in onCreate.
        if (posters != null) posters.shutdown();
        super.onDestroy();
    }

    // ---------------------------------------------------------------- Layout

    private void buildView() {
        root = new FrameLayout(this);
        root.setBackgroundColor(BACKGROUND);
        screens = new FrameLayout(this);
        root.addView(screens, new FrameLayout.LayoutParams(-1, -1));

        home = column();
        // A round glow that fades out on every side: a band behind the title alone ended in hard edges.
        heroGlow = new GradientDrawable();
        heroGlow.setGradientType(GradientDrawable.RADIAL_GRADIENT);
        heroGlow.setGradientCenter(1, 0);
        heroGlow.setGradientRadius(dp(GLOW));
        // Dark colours this close to each other show as stripes without it.
        heroGlow.setDither(true);
        glow(Color.TRANSPARENT);
        LayerDrawable backdrop = new LayerDrawable(new Drawable[]{heroGlow});
        backdrop.setLayerSize(0, dp(GLOW), dp(GLOW));
        backdrop.setLayerGravity(0, Gravity.TOP | Gravity.RIGHT);
        home.setBackground(backdrop);
        home.setPadding(edge(48), dp(27), edge(48), 0);
        // Clip children so rows scrolled up stay below the hero; the rows area reaches into
        // the side padding itself so a zoomed, ringed card is never cut at the edge.
        home.setClipToPadding(false);
        screens.addView(home, new FrameLayout.LayoutParams(-1, -1));
        home.addView(topBar(), new LinearLayout.LayoutParams(-1, narrow ? -2 : dp(44)));
        if (RemoteServer.inUse()) {
            // Whose library this is. It lies over the hero's empty top, so the rows keep their place;
            // on a narrow screen it would meet the hero's text at a large font size.
            TextView server = label(I18n.t("Server") + "  ·  " + RemoteServer.name(), 15, SOFT);
            server.setSingleLine(true);
            server.setEllipsize(TextUtils.TruncateAt.END);
            server.setGravity(Gravity.CENTER_VERTICAL | Gravity.END);
            home.addView(server, margins(-1, narrow ? -2 : dp(22), 0, dp(4), 0, narrow ? 0 : -dp(26)));
        }

        FrameLayout heroBox = new FrameLayout(this);
        LinearLayout heroText = column();
        heroText.setGravity(Gravity.BOTTOM);
        heroText.setPadding(0, 0, narrow ? 0 : dp(200), dp(6));
        heroEyebrow = caps(label("", 15, ACCENT_SOFT));
        heroTitle = bold(label("", 34, TEXT));
        heroTitle.setSingleLine(true);
        heroTitle.setEllipsize(TextUtils.TruncateAt.END);
        heroMeta = label("", 17, SOFT);
        heroMeta.setSingleLine(true);
        heroMeta.setEllipsize(TextUtils.TruncateAt.END);
        heroText.addView(heroEyebrow);
        heroText.addView(heroTitle, margins(-1, -2, 0, dp(4), 0, dp(4)));
        heroText.addView(heroMeta);
        heroBox.addView(heroText, new FrameLayout.LayoutParams(-1, -1));
        hero = heroBox;
        home.addView(heroBox, margins(-1, dp(128), 0, dp(8), 0, 0));

        // Its padding is part of the fade, or rows crossing the padding end in a dark line.
        rowsScroll = new EdgeFadeScrollView(this);
        rowsScroll.setFocusable(false);
        rowsScroll.setVerticalScrollBarEnabled(false);
        // Focus scrolling keeps a card this far from the edges (inside the overscan margin),
        // and rows fade out there instead of ending in a hard cut.
        rowsScroll.setVerticalFadingEdgeEnabled(true);
        rowsScroll.setFadingEdgeLength(dp(40));
        rowsScroll.setClipToPadding(false);
        // Home clips this scroller to its frame; inside it nothing clips, so zoomed cards
        // keep their focus ring and rows scroll off into the side margins.
        rowsScroll.setClipChildren(false);
        rowsScroll.setPadding(edge(48), 0, edge(48), dp(27));
        rows = column();
        rows.setClipChildren(false);
        rowsScroll.addView(rows, new FrameLayout.LayoutParams(-1, -2));
        home.addView(rowsScroll, margins(-1, 0, -edge(48), 0, -edge(48), 0, 1));

        notice = column();
        notice.setGravity(Gravity.CENTER);
        notice.setClipChildren(false);
        notice.setVisibility(View.GONE);
        home.addView(notice, new LinearLayout.LayoutParams(-1, 0, 1));

        detail = new FrameLayout(this);
        detail.setVisibility(View.GONE);
        screens.addView(detail, new FrameLayout.LayoutParams(-1, -1));
        settings = new FrameLayout(this);
        settings.setVisibility(View.GONE);
        screens.addView(settings, new FrameLayout.LayoutParams(-1, -1));

        message = label("", 16, TEXT);
        message.setBackground(round(0xf01a1d22, 10));
        message.setPadding(dp(14), dp(8), dp(14), dp(8));
        message.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        message.setVisibility(View.GONE);
        // Bottom-right: the screens keep their actions on the left, so the message never covers them.
        FrameLayout.LayoutParams place = new FrameLayout.LayoutParams(-2, -2, Gravity.BOTTOM | Gravity.END);
        place.setMargins(edge(48), 0, edge(48), dp(27));
        root.addView(message, place);
        setContentView(root);
    }

    private View topBar() {
        LinearLayout bar = new LinearLayout(this);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setClipChildren(false);
        bar.setClipToPadding(false);
        // On a narrow screen the tabs and Search get a line of their own, under the buttons.
        LinearLayout tabLine = narrow ? new LinearLayout(this) : bar;
        tabLine.setClipChildren(false);
        ImageView mark = new ImageView(this);
        mark.setImageResource(R.drawable.seedpipe);
        mark.setContentDescription("Seedpipe");
        topBarMark = mark;
        bar.addView(mark, margins(dp(30), dp(22), 0, 0, dp(14), 0));
        tabsScroll = new HorizontalScrollView(this);
        tabsScroll.setFocusable(false);
        tabsScroll.setClipChildren(false);
        tabsScroll.setHorizontalScrollBarEnabled(false);
        tabsScroll.setFadingEdgeLength(dp(24));
        LinearLayout tabRow = new LinearLayout(this);
        tabRow.setClipChildren(false);
        tabsScroll.addView(tabRow, new FrameLayout.LayoutParams(-2, -2));
        tabLine.addView(tabsScroll, new LinearLayout.LayoutParams(-2, -2));
        for (int i = 0; i < tabNames.length; i++) {
            int index = i;
            Button button = button(tabNames[i], TAB, () -> selectTab(index));
            button.setSelected(i == tab);
            if (i == MUSIC_TAB && !audioPlayable) button.setVisibility(View.GONE);
            tabs[i] = button;
            tabRow.addView(button, margins(-2, dp(40), 0, 0, dp(4), 0));
        }
        searchButton = button(searchLabel(), TAB, this::search);
        tabLine.addView(searchButton, new LinearLayout.LayoutParams(-2, dp(40)));
        status = label(I18n.t("Starting…"), 15, SOFT);
        status.setSingleLine(true);
        status.setEllipsize(TextUtils.TruncateAt.END);
        status.setGravity(Gravity.CENTER_VERTICAL);
        statusDot = new GradientDrawable();
        statusDot.setShape(GradientDrawable.OVAL);
        statusDot.setSize(dp(9), dp(9));
        statusDot.setColor(MUTED);
        status.setCompoundDrawablesRelativeWithIntrinsicBounds(statusDot, null, null, null);
        status.setCompoundDrawablePadding(dp(8));
        // Right-aligned in the space the buttons leave: a long status ellipsizes rather than
        // pushing Phone and Settings off the screen.
        LinearLayout statusBox = new LinearLayout(this);
        statusBox.setGravity(Gravity.CENTER_VERTICAL | Gravity.END);
        statusBox.addView(status, new LinearLayout.LayoutParams(-2, -2));
        bar.addView(statusBox, margins(0, -2, dp(12), 0, dp(12), 0, 1));
        // The box narrows when the Search label grows: pick the longest status form that fits.
        statusBox.addOnLayoutChangeListener((view, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom) -> {
            if (right - left != oldRight - oldLeft) view.post(this::fitStatus);
        });
        addButton = button("", SECONDARY, this::addTorrent);
        addButton.setPadding(dp(16), 0, dp(16), 0);
        addButton.setContentDescription(I18n.t("Add"));
        bar.addView(addButton, margins(-2, dp(40), 0, 0, dp(8), 0));
        phoneButton = button("", SECONDARY, this::showWebConsole);
        phoneButton.setContentDescription(I18n.t("Manage from your phone"));
        bar.addView(phoneButton, margins(-2, dp(40), 0, 0, dp(8), 0));
        bar.addView(iconButton(R.drawable.settings, I18n.t("Settings"), this::openSettings), new LinearLayout.LayoutParams(dp(40), dp(40)));
        topBar = tabLine;
        fitTopBar();
        if (!narrow) return bar;
        LinearLayout both = column();
        both.setClipChildren(false);
        both.addView(bar, new LinearLayout.LayoutParams(-1, dp(44)));
        both.addView(tabLine, margins(-1, dp(44), 0, dp(8), 0, 0));
        return both;
    }

    /**
     * Longer words (Russian, a search in the Search button) or a narrow window push Settings off
     * the screen. When the buttons and at least the torrent count do not fit, in this order:
     * tighten the tabs, show Add as "+" and shorten a search in the Search button; show Phone as
     * an icon; leave out the logo; let the tabs scroll in the room that remains. On a narrow screen
     * only the tabs and Search share the line, so the logo stays.
     */
    private void fitTopBar() {
        barWidth = getResources().getDisplayMetrics().widthPixels;
        scrollTabs(0);
        topBarMark.setVisibility(View.VISIBLE);
        showPhoneIcon(false);
        searchButton.setMaxWidth(dp(SEARCH_W));
        tightenTopBar(false);
        if (narrow) {
            tightenTopBar(true);
            showPhoneIcon(true);
            scrollTabs(shrinkSearch(topBarOverflow()));
        } else if (topBarOverflow() > 0) {
            tightenTopBar(true);
            if (shrinkSearch(topBarOverflow()) > 0) {
                showPhoneIcon(true);
                searchButton.setMaxWidth(dp(SEARCH_W));
                if (shrinkSearch(topBarOverflow()) > 0) {
                    topBarMark.setVisibility(View.GONE);
                    scrollTabs(shrinkSearch(topBarOverflow()));
                }
            }
        }
        // The measuring above was not a layout pass.
        topBar.requestLayout();
        tabsScroll.post(this::revealTab);
    }

    /**
     * Narrows Search, as last measured, by up to {@code overflow} pixels, but never below its
     * plain label; returns the pixels still missing.
     */
    private int shrinkSearch(int overflow) {
        if (overflow <= 0) return 0;
        int width = searchButton.getMeasuredWidth();
        int least = (int) Math.ceil(searchButton.getPaint().measureText(I18n.t("Search")))
                + searchButton.getPaddingLeft() + searchButton.getPaddingRight();
        int taken = Math.min(overflow, Math.max(0, width - least));
        searchButton.setMaxWidth(width - taken);
        return overflow - taken;
    }

    /** Makes the tabs, as last measured, narrower by {@code overflow} pixels and scroll; 0 shows them all. */
    private void scrollTabs(int overflow) {
        boolean scroll = overflow > 0;
        int width = Math.max(0, tabsScroll.getMeasuredWidth() - overflow);
        tabsScroll.getLayoutParams().width = scroll ? width : -2;
        // The bar does not clip its children (their lift), so tabs scrolled out would cover Search.
        tabsScroll.setClipBounds(scroll ? new Rect(0, 0, width, dp(40)) : null);
        tabsScroll.setHorizontalFadingEdgeEnabled(scroll);
    }

    /** Scrolls the focused tab, else the selected one, into view when the tabs scroll ({@link #scrollTabs}). */
    private void revealTab() {
        View shown = tabsScroll.findFocus();
        if (shown == null) shown = tabs[tab];
        // Not requestRectangleOnScreen: a single-line button has a huge scroll offset of its own.
        tabsScroll.smoothScrollTo(shown.getLeft() - (tabsScroll.getWidth() - shown.getWidth()) / 2, 0);
    }

    private void showPhoneIcon(boolean icon) {
        int side = dp(icon ? 8 : 16);
        phoneButton.setPadding(side, 0, side, 0);
        phoneButton.setText(icon ? "" : I18n.t("Phone"));
        phoneButton.setCompoundDrawablesRelativeWithIntrinsicBounds(icon ? R.drawable.phone : 0, 0, 0, 0);
    }

    /** By how many pixels the top bar, with a three-digit count as its status, exceeds the screen. */
    private int topBarOverflow() {
        int any = View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED);
        topBar.measure(any, any);
        if (narrow) return topBar.getMeasuredWidth() - (getResources().getDisplayMetrics().widthPixels - 2 * edge(48));
        int needed = topBar.getMeasuredWidth() - status.getMeasuredWidth() + status.getCompoundPaddingStart()
                + (int) Math.ceil(status.getPaint().measureText("000"));
        return needed - (getResources().getDisplayMetrics().widthPixels - 2 * dp(48));
    }

    private void tightenTopBar(boolean tight) {
        int side = dp(tight ? 9 : 14);
        for (Button button : tabs) {
            button.setPadding(side, 0, side, 0);
            button.setTextSize(tight ? 16 : 17);
        }
        searchButton.setPadding(side, 0, side, 0);
        searchButton.setTextSize(tight ? 16 : 17);
        addButton.setText(tight ? "+" : I18n.t("Add"));
    }

    /**
     * Shows the first of these status texts that fits the room beside Search, longest first;
     * the last one is used when none fits. TalkBack always reads the first.
     */
    private void showStatus(String... forms) {
        statusForms = forms;
        status.setContentDescription(forms[0]);
        fitStatus();
    }

    private void fitStatus() {
        String[] forms = statusForms;
        View box = (View) status.getParent();
        int room = box == null ? 0 : box.getWidth() - status.getCompoundPaddingStart() - status.getCompoundPaddingEnd();
        String pick = forms[forms.length - 1];
        if (room <= 0) {
            pick = forms[0];
        } else {
            for (String form : forms) {
                if (status.getPaint().measureText(form) <= room) {
                    pick = form;
                    break;
                }
            }
        }
        if (!pick.contentEquals(status.getText())) status.setText(pick);
    }

    // ---------------------------------------------------------------- Library data

    private void refresh() {
        if (RemoteServer.inUse()) {
            refreshRemote();
            return;
        }
        if (SeedpipeService.api == null) {
            try {
                startForegroundService(new Intent(this, SeedpipeService.class));
            } catch (IllegalStateException error) {
                showFailure(I18n.t("Could not start the Seedpipe service."));
                return;
            }
        }
        int ticket = ++resumeTicket;
        request(I18n.t("Loading torrent library…"), () -> {
            long deadline = System.currentTimeMillis() + START_WAIT_MS;
            SeedpipeApi gone = null;
            boolean waited = false;
            for (boolean first = true; System.currentTimeMillis() < deadline; first = false) {
                SeedpipeApi client = SeedpipeService.api;
                if (client != null && client != gone) {
                    try {
                        JSONArray list = client.torrents();
                        JSONArray resume = null;
                        try {
                            resume = client.continueWatching();
                        } catch (Exception missing) {
                            Log.w(TAG, "Continue watching failed", missing);
                            // Home shows without the row; the next poll brings it.
                        }
                        return new JSONArray[]{list, resume};
                    } catch (ConnectException refused) {
                        String state = SeedpipeService.restartState().optString("state");
                        if ("restarting".equals(state)) {
                            // Settings restarts the engine in place: wait for it (once; it settles
                            // within RESTART_WAIT_MS either way).
                            if (!waited) deadline = System.currentTimeMillis() + RESTART_WAIT_MS;
                            waited = true;
                        } else {
                            // The engine is gone (a restart gave up) while the service still runs:
                            // stop and start it, then wait for the new one.
                            if (gone != null) throw refused;
                            gone = client;
                            restartService();
                            deadline = System.currentTimeMillis() + RESTART_WAIT_MS;
                        }
                    }
                } else if (!first && SeedpipeService.failure != null) {
                    throw new IOException(SeedpipeService.failure);
                }
                Thread.sleep(100);
            }
            throw new IOException(I18n.t("Seedpipe is still starting. Select Retry to try again."));
        }, pair -> showLibrary(pair[0], newerResume(ticket, pair[1])), this::showFailure);
    }

    /** {@link #refresh} from another server: this device's engine stays off, whatever that one answers. */
    private void refreshRemote() {
        int ticket = ++resumeTicket;
        pollsFailed = 0;
        request(I18n.t("Loading torrent library…"), () -> {
            SeedpipeApi client = api();
            long deadline = SystemClock.uptimeMillis() + START_WAIT_MS;
            while (true) {
                try {
                    JSONArray list = client.torrents();
                    JSONArray resume = null;
                    try {
                        resume = client.continueWatching();
                    } catch (Exception missing) {
                        // As in refresh(): the next poll brings it.
                        Log.w(TAG, "Continue watching failed", missing);
                    }
                    return new JSONArray[]{list, resume};
                } catch (ConnectException unreachable) {
                    // Wi-Fi may take a few seconds to come back after standby.
                    if (SystemClock.uptimeMillis() > deadline) throw unreachable;
                }
                Thread.sleep(500);
            }
        }, pair -> showLibrary(pair[0], newerResume(ticket, pair[1])), this::showFailure);
    }

    /** Library polls in a row another server did not answer; at {@link #POLLS_GONE} Home says so. */
    private int pollsFailed;
    private static final int POLLS_GONE = 3;

    /** {@code list} when fetch {@code ticket} is newer than the Continue watching list shown, else null. */
    private JSONArray newerResume(int ticket, JSONArray list) {
        if (list == null || ticket < resumeApplied) return null;
        resumeApplied = ticket;
        return list;
    }

    /** Whether Home shows the Continue watching row now (the whole library, no search, no overlay). */
    private boolean continueShown() {
        return tab == 0 && filter.isEmpty() && home.getVisibility() == View.VISIBLE;
    }

    /** Asks the running service to stop and start the engine (from any thread). */
    void restartService() throws IOException {
        SeedpipeService.failure = null;
        try {
            startService(new Intent(this, SeedpipeService.class).setAction(SeedpipeService.RESTART));
        } catch (IllegalStateException error) {
            throw new IOException(I18n.t("Could not restart the Seedpipe service."));
        }
    }

    /** The question about an app that asks for access, while it shows. */
    private AlertDialog accessPrompt;
    /** The waiting requests asked about: closed with Back, they are not asked again. */
    private final java.util.Set<String> accessAsked = new java.util.HashSet<>();
    private boolean accessLooking;

    /** Asks about an app that wants to use Seedpipe, such as Lampa on another device. */
    private void lookForAccessRequests() {
        SeedpipeApi client = SeedpipeService.api;
        if (client == null || accessLooking || accessPrompt != null || buffering != null) return;
        accessLooking = true;
        try {
            poller.execute(() -> {
                JSONArray waiting = null;
                try {
                    waiting = client.accessRequests();
                } catch (Exception error) {
                    Log.d(TAG, "Access request poll failed", error);
                }
                JSONArray requests = waiting;
                main.post(() -> {
                    accessLooking = false;
                    if (requests == null || stopped || isDestroyed() || accessPrompt != null || buffering != null) return;
                    java.util.Set<String> ids = new java.util.HashSet<>();
                    JSONObject next = null;
                    // The newest one not asked about yet.
                    for (int i = 0; i < requests.length(); i++) {
                        JSONObject request = requests.optJSONObject(i);
                        if (request == null) continue;
                        String id = request.optString("id");
                        ids.add(id);
                        if (!accessAsked.contains(id)) next = request;
                    }
                    accessAsked.retainAll(ids);
                    if (next == null) return;
                    accessAsked.add(next.optString("id"));
                    accessPrompt = AccessPrompt.show(this, client, next, () -> accessPrompt = null);
                });
            });
        } catch (RejectedExecutionException closing) {
            accessLooking = false;
        }
    }

    /**
     * Every {@link #LIBRARY_POLL_MS} while started: one short {@code GET /api/v1/torrents} on the
     * worker, skipped while a request, a previous listing or buffering is in flight; and the offer
     * of a release the service's status poll learned of meanwhile ({@link UpdateFlow#maybeOffer}).
     */
    private void autoRefresh() {
        main.removeCallbacks(autoRefresh);
        if (stopped || isDestroyed()) return;
        main.postDelayed(autoRefresh, LIBRARY_POLL_MS);
        updates.maybeOffer();
        lookForAccessRequests();
        // Allowing an app, here or in the web console, may have turned on what Settings shows.
        SeedpipeService.keepOpened(this);
        if (!busy && settingsScreen != null && settings.getVisibility() == View.VISIBLE) settingsScreen.resumed();
        if (busy || listing || buffering != null) return;
        SeedpipeApi client = RemoteServer.client();
        if (client == null) {
            if (loaded) showFailure(I18n.t("Seedpipe is stopped."));
            return;
        }
        listing = true;
        int generation = libraryGeneration;
        // Only while the row can show: a category tab, a search, Detail or Settings poll the
        // library alone (showHome, selectTab and setFilter ask again on the way back).
        int ticket = continueShown() ? ++resumeTicket : 0;
        try {
            poller.execute(() -> {
                JSONArray result = null;
                JSONArray resume = null;
                boolean dead = false;
                String problem = null;
                try {
                    result = client.torrentsPoll();
                    if (ticket > 0) {
                        try {
                            resume = client.continueWatching();
                        } catch (Exception error) {
                            Log.d(TAG, "Continue watching poll failed", error);
                            // Keep the last row; the next tick asks again.
                        }
                    }
                } catch (Exception error) {
                    Log.d(TAG, "Library poll failed", error);
                    // Keep the last listing; the next tick tries again, unless the
                    // engine gave up restarting: then only Retry (a service
                    // restart) brings it back, so show it.
                    if (RemoteServer.inUse()) problem = failureText(error);
                    else dead = "failed".equals(SeedpipeService.restartState().optString("state"));
                }
                JSONArray list = result;
                JSONArray more = resume;
                boolean gone = dead;
                String unanswered = problem;
                main.post(() -> {
                    listing = false;
                    if (isDestroyed()) return;
                    // A request (add, remove, edit, restart) that ran meanwhile has
                    // newer data: an older listing must not overwrite it.
                    if (generation != libraryGeneration) return;
                    pollsFailed = unanswered == null ? 0 : pollsFailed + 1;
                    if (loaded && !busy && pollsFailed >= POLLS_GONE) showFailure(unanswered);
                    else if (gone && !busy) showFailure(I18n.t("The engine stopped after a failed restart. Select Retry to start it again."));
                    else if (list != null && !busy) {
                        boolean back = !loaded;
                        showLibrary(list, newerResume(ticket, more));
                        // A link the failed start left waiting, now rather than after some later request.
                        if (back) openPending();
                    }
                });
            });
        } catch (RejectedExecutionException closing) {
            listing = false;
        }
    }

    void showLibrary(JSONArray result) {
        showLibrary(result, null);
    }

    /** As above, with a new Continue watching list ({@code resume}; null keeps the last one). */
    void showLibrary(JSONArray result, JSONArray resume) {
        libraryGeneration++;
        if (resume != null) resumeItems = resume;
        torrents = result;
        loaded = true;
        byHash.clear();
        int peers = 0;
        for (int i = 0; i < result.length(); i++) {
            JSONObject torrent = result.optJSONObject(i);
            if (torrent == null) continue;
            byHash.put(torrent.optString("info_hash"), torrent);
            peers += Math.max(0, torrent.optInt("peers"));
        }
        if (detailHash != null && detail.getVisibility() == View.VISIBLE && !byHash.containsKey(detailHash)) {
            // Removed elsewhere (the phone console): Play and Remove would only fail now.
            if (detailHash.equals(focusHash)) focusHash = null;
            showHome();
            showError(I18n.t("This torrent was removed from the library."));
        }
        int count = byHash.size();
        statusDot.setColor(OK);
        String torrents = I18n.plural(count, "%d torrent", "%d torrents");
        if (peers > 0) {
            showStatus(torrents + "  ·  " + I18n.plural(peers, "%d peer", "%d peers"), torrents, String.valueOf(count));
        } else {
            showStatus(torrents, String.valueOf(count));
        }
        renderHome(false);
        reopenAfterRebuild();
        updateDetail();
        syncWatchNext();
    }

    private void showFailure(String text) {
        View focused = getCurrentFocus();
        loaded = false;
        // A link waiting for the library asks once it is back: by then nobody may expect it to play.
        pendingPlays = false;
        signature = "";
        statusDot.setColor(WARNING);
        clearRows();
        if (RemoteServer.inUse()) {
            showStatus(I18n.t("Not connected"));
            notice(I18n.f("No library from %s", RemoteServer.name()), text, I18n.t("Retry"), this::refresh, I18n.t("Change server"), () -> RemoteServer.choose(this));
            keepFocus(focused);
            // Settings open without the library too, to change the server.
            if (!tv && restoreSettings != null) reopenAfterRebuild();
            return;
        }
        showStatus(I18n.t("Not running"));
        notice(I18n.t("Seedpipe isn't running"), text, I18n.t("Retry"), this::refresh, null, null);
        keepFocus(focused);
    }

    /**
     * After rebuilding Home: if the focused view went away with the old rows, or was hidden
     * (such as Retry in the notice once the rows come back), focus Home again.
     */
    private void keepFocus(View before) {
        if (before == null || !before.isAttachedToWindow() || !before.isShown()) restoreHomeFocus();
    }

    // ---------------------------------------------------------------- Home

    private boolean audioPlayerInstalled() {
        return !players(new Intent(Intent.ACTION_VIEW)
                .setDataAndType(Uri.parse("http://127.0.0.1/track.mp3"), "audio/*")).isEmpty();
    }

    private void selectTab(int index) {
        tab = index;
        for (int i = 0; i < tabs.length; i++) tabs[i].setSelected(i == index);
        revealTab();
        if (loaded) renderHome(true);
        if (continueShown()) refreshContinue();
    }

    /** What a search looks in besides the title, as the console and the API do. */
    private static String searchable(JSONObject torrent) {
        var text = new StringBuilder();
        for (String key : new String[]{"name", "original_title", "info_hash"}) {
            String value = str(torrent, key);
            if (value != null) text.append(value).append(' ');
        }
        return Search.fold(text.toString());
    }

    private void renderHome(boolean force) {
        String key = TAB_KEYS[tab];
        String query = Search.fold(filter);
        var visible = new ArrayList<JSONObject>();
        var names = new HashMap<JSONObject, String>();
        for (JSONObject torrent : byHash.values()) {
            if (!key.isEmpty() && !key.equals(torrent.optString("category"))) continue;
            String name = Search.fold(title(torrent));
            if (!query.isEmpty() && !Search.matches(name + " " + searchable(torrent), query)) continue;
            visible.add(torrent);
            names.put(torrent, name);
        }
        // By number ("Show 2" before "Show 10") and without accents, as the console's Name order.
        visible.sort(Comparator.<JSONObject, String>comparing(names::get, Episodes::natural)
                .thenComparing(torrent -> torrent.optString("info_hash")));
        var next = new StringBuilder().append(tab).append('\n').append(filter).append('\n').append(byHash.size())
                .append(audioPlayable);
        for (JSONObject torrent : visible) {
            // Only streaming or not moves a card (to or from the Streaming now row); other state
            // changes update its chip in place, so posters and focus stay.
            next.append('\n').append(torrent.optString("info_hash")).append(state(torrent) == STREAMING)
                    .append(temporary(torrent)).append(torrent.optString("category")).append(title(torrent)).append(str(torrent, "poster_url"));
        }
        // Continue watching shows on the whole library only (not a category tab or a search).
        List<JSONObject> resume = tab == 0 && filter.isEmpty() ? continueItems() : new ArrayList<>();
        for (JSONObject item : resume) next.append("\nR").append(resumeKey(item));
        String built = next.toString();
        if (!force && built.equals(signature)) {
            // Same cards in the same order: only the state chips, resume times and bars move.
            for (JSONObject torrent : visible) {
                Chip chip = chips.get(torrent.optString("info_hash"));
                if (chip != null) chip.set(state(torrent));
            }
            for (JSONObject item : resume) {
                ResumeCard card = resumeCards.get(resumeKey(item));
                if (card != null) card.update(item);
            }
            showHero(focusHash);
            return;
        }
        // Rebuilding the hidden rows would also drop Detail's queued poster; do it on the way back.
        if (!force && onSubScreen()) {
            homeStale = true;
            return;
        }
        homeStale = false;
        signature = built;
        View focused = getCurrentFocus();
        boolean onRemoveAll = focused != null && focused == removeAll;
        clearRows();
        if (byHash.isEmpty()) {
            notice(I18n.t("No torrents yet"), I18n.t("Add one here or scan the Phone code to add from your phone"),
                    I18n.t("Add"), this::addTorrent, I18n.t("Phone"), this::showWebConsole);
        } else if (visible.isEmpty()) {
            String what = TAB_WORDS[tab];
            if (filter.isEmpty()) notice(I18n.t("No " + what + " yet"), I18n.t("Torrents you add in this category appear here."), null, null, null, null);
            else notice(I18n.f("Nothing matches “%s”", filter), I18n.t("Try another search or clear it to see all " + what + "."),
                    I18n.t("Clear search"), () -> setFilter(""), null, null);
        } else {
            rowsScroll.setVisibility(View.VISIBLE);
            notice.setVisibility(View.GONE);
            hero.setVisibility(View.VISIBLE);
            if (tab == 0) {
                addContinueRow(resume);
                var streaming = new ArrayList<JSONObject>();
                for (JSONObject torrent : visible) if (state(torrent) == STREAMING) streaming.add(torrent);
                addRow(I18n.t("Streaming now"), streaming);
                for (int c = 0; c < CATEGORY_KEYS.length; c++) {
                    var group = new ArrayList<JSONObject>();
                    for (JSONObject torrent : visible) {
                        if (state(torrent) != STREAMING && categoryIndex(torrent.optString("category")) == c) group.add(torrent);
                    }
                    // Without an audio player a music torrent has nothing to play: say so.
                    boolean silent = !audioPlayable && "music".equals(CATEGORY_KEYS[c]);
                    addRow(silent ? categoryRows[c] + "  ·  " + I18n.t("install an app that plays audio") : categoryRows[c], group);
                }
            } else {
                addGrid(tabNames[tab] + "  ·  " + visible.size(), visible);
            }
            addRemoveAll(visible);
        }
        followCard();
        if (onRemoveAll && removeAll != null) removeAll.requestFocus();
        else keepFocus(focused);
        showHero(focusHash);
    }

    private void clearRows() {
        posters.cancel();
        cards.clear();
        chips.clear();
        resumeCards.clear();
        firstCard = null;
        firstHash = null;
        removeAll = null;
        rows.removeAllViews();
        glow(Color.TRANSPARENT);
    }

    private void addRow(String header, List<JSONObject> items) {
        if (items.isEmpty()) return;
        addScrollingRow(header, cardLine(items));
    }

    private void addScrollingRow(CharSequence header, LinearLayout line) {
        rows.addView(rowHeader(header));
        HorizontalScrollView scroll = new HorizontalScrollView(this);
        scroll.setFocusable(false);
        scroll.setHorizontalScrollBarEnabled(false);
        scroll.setClipToPadding(false);
        scroll.setClipChildren(false);
        scroll.addView(line);
        rows.addView(scroll, margins(-1, -2, -dp(8), 0, 0, 0));
    }

    /** A category tab: every match in wrapped rows, so D-pad down walks the grid. */
    private void addGrid(String header, List<JSONObject> items) {
        rows.addView(rowHeader(header));
        int width = getResources().getConfiguration().screenWidthDp - (narrow ? 40 : 96);
        int columns = Math.max(1, (width + CARD_GAP) / (CARD_W + CARD_GAP));
        for (int start = 0; start < items.size(); start += columns) {
            rows.addView(cardLine(items.subList(start, Math.min(items.size(), start + columns))),
                    margins(-2, -2, -dp(8), 0, 0, 0));
        }
    }

    /**
     * Below the last row, out of the way of a stray OK: removes every torrent shown (the whole
     * library, or what the category tab and the search leave). One torrent has Remove on its page.
     */
    private void addRemoveAll(List<JSONObject> shown) {
        if (shown.size() < 2) return;
        var hashes = new ArrayList<String>();
        for (JSONObject torrent : shown) hashes.add(torrent.optString("info_hash"));
        Button all = button(I18n.t("Remove all") + "  ·  " + hashes.size(), SECONDARY, () -> confirmRemoveAll(hashes));
        rows.addView(all, margins(-2, dp(48), 0, dp(20), 0, dp(8)));
        removeAll = all;
    }

    private TextView rowHeader(CharSequence text) {
        TextView header = bold(label("", 19, TEXT));
        header.setText(text);
        header.setPadding(0, dp(12), 0, 0);
        return header;
    }

    private LinearLayout cardLine(List<JSONObject> items) {
        LinearLayout line = new LinearLayout(this);
        line.setClipChildren(false);
        // The frame's ring margin hangs into the padding, so the posters line up with the headers.
        // It clips to its padding: a narrow grid has no room to spare on the right.
        line.setPadding(dp(8 - RING), dp(10 - RING), dp(narrow ? 0 : 8), dp(10 - RING));
        for (JSONObject torrent : items) {
            line.addView(card(torrent), margins(dp(CARD_W + 2 * RING), dp(CARD_H + 2 * RING), 0, 0, dp(CARD_GAP - 2 * RING), 0));
        }
        return line;
    }

    /** A poster tile: tinted colour with the title, covered by the poster image once it loads. */
    private FrameLayout tile(JSONObject torrent, int width, int height, int textSize) {
        return tile(torrent.optString("info_hash"), title(torrent), str(torrent, "poster_url"), width, height, textSize);
    }

    /** As above, for any poster address; {@code seed} picks the tile's colour. */
    private FrameLayout tile(String seed, String title, String poster, int width, int height, int textSize) {
        FrameLayout tile = new FrameLayout(this);
        tile.setBackground(round(tint(seed), 10));
        tile.setClipToOutline(true);
        TextView name = bold(label(title, textSize, 0xebffffff));
        name.setGravity(Gravity.BOTTOM | Gravity.START);
        name.setPadding(dp(10), dp(34), dp(10), dp(10));
        name.setMaxLines(5);
        name.setEllipsize(TextUtils.TruncateAt.END);
        tile.addView(name, new FrameLayout.LayoutParams(-1, -1));
        // Cleartext is blocked except to the local daemon: http posters are tried over https.
        if (PosterHosts.https(poster) != null) {
            ImageView image = new ImageView(this);
            image.setScaleType(ImageView.ScaleType.CENTER_CROP);
            image.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            tile.addView(image, new FrameLayout.LayoutParams(-1, -1));
            posters.load(image, poster, dp(width), dp(height));
        }
        return tile;
    }

    /** A Home card's state chip (dot and name) and spoken description, changed in place. */
    private final class Chip {
        final View card;
        final TextView name;
        final GradientDrawable dot;
        final String title;
        final String category;
        int state = -1;

        Chip(View card, TextView name, GradientDrawable dot, String title, String category) {
            this.card = card;
            this.name = name;
            this.dot = dot;
            this.title = title;
            this.category = category;
        }

        void set(int next) {
            if (next == state) return;
            state = next;
            name.setText(stateNames[next]);
            dot.setColor(STATE_COLORS[next]);
            card.setContentDescription(title + ", " + stateNames[next] + ", " + category);
        }
    }

    /** The focusable frame of a Home card: the ring sits RING dp outside the poster's rounded clip. */
    private FrameLayout posterFrame(View poster) {
        FrameLayout card = new FrameLayout(this);
        card.setBackground(focusRing(10 + RING));
        // After setBackground, which replaces the padding with the drawable's own.
        card.setPadding(dp(RING), dp(RING), dp(RING), dp(RING));
        // Else the zoomed poster is cut to its unzoomed rectangle, which takes its round corners off.
        card.setClipToPadding(false);
        card.addView(poster, new FrameLayout.LayoutParams(-1, -1));
        card.setFocusable(true);
        card.setClickable(true);
        return card;
    }

    /** Unlike {@link #lift} it does not raise the poster: its shadow would grey the white ring around it. */
    private static void zoom(View poster, boolean focused) {
        poster.animate().scaleX(focused ? ZOOM : 1f).scaleY(focused ? ZOOM : 1f).setDuration(120).start();
    }

    private View card(JSONObject torrent) {
        String hash = torrent.optString("info_hash");
        String name = title(torrent);
        int state = state(torrent);
        FrameLayout poster = tile(torrent, CARD_W, CARD_H, 16);
        LinearLayout chip = new LinearLayout(this);
        chip.setGravity(Gravity.CENTER_VERTICAL);
        chip.setBackground(round(0xd90f1114, 999));
        chip.setPadding(dp(5), dp(2), dp(6), dp(2));
        View dot = new View(this);
        GradientDrawable fill = new GradientDrawable();
        fill.setShape(GradientDrawable.OVAL);
        fill.setColor(STATE_COLORS[state]);
        dot.setBackground(fill);
        chip.addView(dot, margins(dp(8), dp(8), 0, 0, dp(4), 0));
        TextView stateName = label(stateNames[state], 14, TEXT);
        // Keep the full state on one line inside the fixed-width poster.
        stateName.setMaxLines(1);
        stateName.setAutoSizeTextTypeUniformWithConfiguration(11, 14, 1, android.util.TypedValue.COMPLEX_UNIT_SP);
        stateName.setEllipsize(TextUtils.TruncateAt.END);
        chip.addView(stateName);
        FrameLayout.LayoutParams corner = new FrameLayout.LayoutParams(-2, -2, Gravity.TOP | Gravity.START);
        corner.setMargins(dp(6), dp(6), dp(6), 0);
        poster.addView(chip, corner);
        String category = categoryNames[categoryIndex(torrent.optString("category"))];
        if (temporary(torrent)) {
            FrameLayout.LayoutParams below = new FrameLayout.LayoutParams(-2, -2, Gravity.TOP | Gravity.START);
            below.setMargins(dp(6), dp(32), dp(6), 0);
            poster.addView(temporaryChip(11, 14), below);
            category = I18n.t("Temporary") + ", " + category;
        }
        FrameLayout card = posterFrame(poster);
        Chip holder = new Chip(card, stateName, fill, name, category);
        holder.set(state);
        chips.put(hash, holder);
        card.setOnFocusChangeListener((view, focused) -> {
            // Zoom the poster inside the fixed frame: nothing grows past the frame, so scroll
            // containers cannot clip the ring.
            zoom(poster, focused);
            if (focused) {
                focusHash = hash;
                focusResume = null;
                if (!hash.equals(lostCard)) lostCard = null;
                showHero(hash);
            }
        });
        card.setOnClickListener(view -> { if (!busy) openDetail(hash); });
        cards.put(hash, card);
        if (firstCard == null) {
            firstCard = card;
            firstHash = hash;
        }
        return card;
    }

    /** The amber "Temporary" badge with a clock: this torrent is not kept in the library. */
    private TextView temporaryChip(int smallest, int size) {
        TextView chip = bold(label(I18n.t("Temporary"), size, 0xff1a1206));
        chip.setBackground(round(WARNING, 999));
        chip.setPadding(dp(6), dp(2), dp(8), dp(2));
        chip.setGravity(Gravity.CENTER_VERTICAL);
        Drawable clock = getDrawable(R.drawable.temporary);
        clock.setBounds(0, 0, dp(size), dp(size));
        chip.setCompoundDrawablesRelative(clock, null, null, null);
        chip.setCompoundDrawablePadding(dp(4));
        chip.setMaxLines(1);
        // Android refuses a range of one size.
        if (smallest < size) {
            chip.setAutoSizeTextTypeUniformWithConfiguration(smallest, size, 1, android.util.TypedValue.COMPLEX_UNIT_SP);
        }
        return chip;
    }

    private void showHero(String hash) {
        ResumeCard resume = focusResume == null ? null : resumeCards.get(focusResume);
        if (resume != null && resume.hash.equals(hash)) {
            showResumeHero(resume);
            return;
        }
        // Only a title shown on Home: after a tab change the last focused one may be filtered out.
        if (hash == null || !cards.containsKey(hash)) hash = firstHash;
        JSONObject torrent = hash == null ? null : byHash.get(hash);
        if (torrent == null) {
            glow(Color.TRANSPARENT);
            return;
        }
        heroEyebrow.setText(stateLines[state(torrent)]);
        heroTitle.setText(title(torrent));
        heroMeta.setText(meta(torrent));
        glow(tint(torrent.optString("info_hash")));
    }

    /** Colours the backdrop behind Home; transparent clears it. */
    private void glow(int tint) {
        int rgb = tint & 0x00ffffff;
        boolean shown = tint != Color.TRANSPARENT;
        heroGlow.setColors(new int[]{rgb | (shown ? 0x99000000 : 0), rgb | (shown ? 0x38000000 : 0), rgb});
    }

    /** "Movie · 6.1 GB · Speed OK · 24 seeders", with the speed verdict coloured. */
    private CharSequence meta(JSONObject torrent) {
        var text = new SpannableStringBuilder(categoryNames[categoryIndex(torrent.optString("category"))]);
        text.append("  ·  ").append(size(torrent.optLong("size_bytes")));
        if (temporary(torrent)) {
            text.append("  ·  ");
            int start = text.length();
            text.append(I18n.t(TEMPORARY));
            text.setSpan(new ForegroundColorSpan(WARNING_SOFT), start, text.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        }
        String health = switch (torrent.optString("health")) {
            case "ok" -> I18n.t("Speed OK");
            case "marginal" -> I18n.t("Marginal speed");
            case SeedpipeApi.TOO_SLOW -> I18n.t("Slow connection");
            default -> null;
        };
        if (health != null) {
            text.append("  ·  ");
            int start = text.length();
            text.append(health);
            text.setSpan(new ForegroundColorSpan("ok".equals(torrent.optString("health")) ? OK_SOFT : WARNING_SOFT),
                    start, text.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        }
        int seeders = Math.max(0, torrent.optInt("connected_seeders"));
        text.append("  ·  ").append(I18n.plural(seeders, "%d seeder", "%d seeders"));
        return text;
    }

    /** A centred message in place of the rows, with up to two buttons. */
    private void notice(String heading, String text, String first, Runnable firstAction, String second, Runnable secondAction) {
        rowsScroll.setVisibility(View.GONE);
        hero.setVisibility(View.GONE);
        notice.setVisibility(View.VISIBLE);
        notice.removeAllViews();
        TextView head = bold(label(heading, 34, TEXT));
        head.setGravity(Gravity.CENTER);
        notice.addView(head);
        TextView body = label(text, 18, SOFT);
        body.setGravity(Gravity.CENTER);
        notice.addView(body, margins(-2, -2, 0, dp(10), 0, 0));
        noticeAction = null;
        if (first == null) return;
        LinearLayout actions = new LinearLayout(this);
        actions.setClipChildren(false);
        Button primary = button(first, PRIMARY, firstAction);
        actions.addView(primary, new LinearLayout.LayoutParams(-2, dp(48)));
        if (second != null) actions.addView(button(second, SECONDARY, secondAction), margins(-2, dp(48), dp(14), 0, 0, 0));
        notice.addView(actions, margins(-2, -2, 0, dp(26), 0, dp(40)));
        noticeAction = primary;
    }

    /**
     * The focused card of a series went on to another episode while the player was open: so does
     * the focus. With an episode played to the end there is no card until the next one starts;
     * the focus waits on the poster.
     */
    private void followCard() {
        if (focusResume != null && !resumeCards.containsKey(focusResume)) lostCard = focusHash;
        if (lostCard == null) return;
        for (ResumeCard card : resumeCards.values()) {
            if (!card.hash.equals(lostCard)) continue;
            focusResume = card.key;
            lostCard = null;
            return;
        }
    }

    private void restoreHomeFocus() {
        if (overlay != null || onSubScreen()) return;
        ResumeCard resume = focusResume == null ? null : resumeCards.get(focusResume);
        View target = resume != null ? resume.view : focusHash == null ? null : cards.get(focusHash);
        if (target == null) target = firstCard;
        if (target == null) target = noticeAction;
        if (target == null) target = tabs[tab];
        target.requestFocus();
    }

    /** Detail or Settings covers Home. */
    /** Opens the Detail page or Settings that was open before the activity was rebuilt, once. */
    private void reopenAfterRebuild() {
        String hash = restoreDetail, draft = restoreSettings, focusKey = restoreSettingsFocus;
        restoreDetail = restoreSettings = restoreSettingsFocus = null;
        if (onSubScreen()) return;
        if (hash != null && byHash.containsKey(hash)) {
            openDetail(hash);
        } else if (draft != null) {
            try {
                openSettings(focusKey, new JSONObject(draft));
            } catch (org.json.JSONException damaged) {
                openSettings();
            }
        }
    }

    private boolean onSubScreen() {
        return detail.getVisibility() == View.VISIBLE || settings.getVisibility() == View.VISIBLE;
    }

    void showHome() {
        main.removeCallbacks(detailStats);
        detailHash = null;
        detailStatsBox = null;
        detailSeeders = null;
        detailState = null;
        detailFiles = null;
        detailEdit = null;
        detailActions = null;
        detailRows.clear();
        detail.setVisibility(View.GONE);
        detail.removeAllViews();
        settings.setVisibility(View.GONE);
        settings.removeAllViews();
        settingsScreen = null;
        home.setVisibility(View.VISIBLE);
        syncBack();
        if (homeStale) renderHome(true);
        restoreHomeFocus();
        if (continueShown()) refreshContinue();
    }

    private String searchLabel() {
        return filter.isEmpty() ? I18n.t("Search") : I18n.f("Search: %s", filter);
    }

    private void setFilter(String text) {
        filter = text;
        searchButton.setText(searchLabel());
        fitTopBar();
        if (loaded) renderHome(true);
        if (continueShown()) refreshContinue();
    }

    private void search() {
        EditText input = field(I18n.t("Title, torrent name or info hash"));
        input.setText(filter);
        input.setSelection(input.length());
        // The keyboard's action key (and Enter) searches, rather than moving focus to Clear.
        input.setImeOptions(EditorInfo.IME_ACTION_SEARCH);
        AlertDialog.Builder dialog = new AlertDialog.Builder(this).setTitle(I18n.t("Search torrents")).setView(input)
                .setNeutralButton(I18n.t("Clear"), (ignored, which) -> setFilter(""))
                .setPositiveButton(I18n.t("Search"), (ignored, which) -> setFilter(input.getText().toString().trim()));
        // Back cancels anyway, so the third button speaks when the TV can listen.
        if (speechAvailable()) dialog.setNegativeButton(I18n.t("Speak"), (ignored, which) -> voiceSearch());
        else dialog.setNegativeButton(I18n.t("Cancel"), null);
        AlertDialog shown = dialog.show();
        input.setOnEditorActionListener((view, action, event) -> {
            boolean enter = event != null && event.getKeyCode() == KeyEvent.KEYCODE_ENTER;
            if (enter && event.getAction() != KeyEvent.ACTION_DOWN) return true;
            if (action != EditorInfo.IME_ACTION_SEARCH && action != EditorInfo.IME_ACTION_DONE && !enter) return false;
            setFilter(input.getText().toString().trim());
            shown.dismiss();
            return true;
        });
    }

    /** Whether an installed app turns speech into text (the TV's voice input). */
    private boolean speechAvailable() {
        return !getPackageManager().queryIntentActivities(new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH), 0).isEmpty();
    }

    /** Asks the TV's speech recognizer for a title; the words become the search ({@link #SPEECH}). */
    private void voiceSearch() {
        Intent speech = new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                .putExtra(RecognizerIntent.EXTRA_PROMPT, "Say a title")
                .putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1);
        try {
            startActivityForResult(speech, SPEECH);
        } catch (ActivityNotFoundException | SecurityException error) {
            search();
        }
    }

    /** The remote's search key (KEYCODE_SEARCH), when the TV hands it to the app: search by voice. */
    @Override public boolean onSearchRequested() {
        if (busy || overlay != null) return true;
        if (speechAvailable()) voiceSearch();
        else search();
        return true;
    }

    // ---------------------------------------------------------------- Continue watching

    /** "hash:index" of a Continue watching entry. */
    private static String resumeKey(JSONObject item) {
        return item.optString("info_hash") + ":" + item.optInt("file_index", -1);
    }

    /** The Continue watching entries Home can show: video files of torrents in the listing. */
    private List<JSONObject> resumeEntries() {
        var items = new ArrayList<JSONObject>();
        for (int i = 0; i < resumeItems.length(); i++) {
            JSONObject item = resumeItems.optJSONObject(i);
            if (item == null || item.optInt("file_index", -1) < 0) continue;
            // Removed since the last poll, or nothing here can play it.
            if (!byHash.containsKey(item.optString("info_hash")) || mediaType(item.optString("file_name")) == null) continue;
            items.add(item);
        }
        return items;
    }

    /** The most Continue watching cards. */
    private static final int CONTINUE_MAX = 20;

    /**
     * Continue watching as shown: of a series only the episode watched last. The player got the
     * whole list, and every episode left in it part-way has a mark of its own.
     */
    private List<JSONObject> continueItems() {
        var series = new java.util.HashSet<String>();
        List<JSONObject> items = resumeEntries(); // Newest first.
        items.removeIf(item -> {
            String hash = item.optString("info_hash");
            JSONObject torrent = byHash.get(hash);
            boolean category = "series".equals((torrent == null ? item : torrent).optString("category"));
            return Episodes.ofSeries(item.optString("file_name"), item.optInt("torrent_files", 1), category) && !series.add(hash);
        });
        return items.subList(0, Math.min(items.size(), CONTINUE_MAX));
    }

    /**
     * Mirrors the Continue watching row into the launcher's Watch Next row ({@link WatchNext}, on
     * the poller), when what it shows changed. Only with the library loaded: an empty listing
     * would otherwise clear the row.
     */
    private void syncWatchNext() {
        if (!loaded) return;
        var entries = new ArrayList<WatchNextPlan.Entry>();
        for (JSONObject item : continueItems()) {
            String hash = item.optString("info_hash");
            JSONObject torrent = byHash.get(hash);
            Video video = resumeVideo(item);
            String category = torrent == null ? item.optString("category") : torrent.optString("category");
            entries.add(new WatchNextPlan.Entry(hash, video.index,
                    torrent == null ? item.optString("display_title") : title(torrent), resumeWhich(item),
                    posters.shownUrl(str(torrent == null ? item : torrent, "poster_url")),
                    "series".equals(category), "movie".equals(category),
                    video.resumeMs, video.durationMs, item.optLong("resume_at") * 1000));
        }
        String shown = WatchNextPlan.signature(entries);
        if (shown.equals(watchNextShown)) return;
        watchNextShown = shown;
        android.content.Context app = getApplicationContext();
        try {
            poller.execute(() -> {
                boolean done = WatchNext.sync(app, entries);
                main.post(() -> {
                    if (done) {
                        watchNextFailed = null;
                        watchNextFailures = 0;
                    } else if (shown.equals(watchNextShown)) {
                        // Not written (TvProvider not up yet after boot, say): the next refresh
                        // syncs again although Continue watching has not changed, a few times.
                        watchNextFailures = shown.equals(watchNextFailed) ? watchNextFailures + 1 : 1;
                        watchNextFailed = shown;
                        if (watchNextFailures <= WATCH_NEXT_RETRIES) watchNextShown = null;
                    }
                });
            });
        } catch (RejectedExecutionException closing) {
            watchNextShown = null;
        }
    }

    /** The entry as a {@link Video}, for the same Resume path Detail uses. */
    private Video resumeVideo(JSONObject item) {
        String name = item.optString("file_name");
        String mime = mediaType(name);
        return video(item.optInt("file_index", -1), name, path(item.optJSONArray("path"), name),
                mime == null ? "video/*" : mime, item);
    }

    /** Which file of a pack ("S01 E03", else its name), or null for a single-file torrent. */
    private static String resumeWhich(JSONObject item) {
        return Episodes.which(item.optString("file_name"), item.optInt("torrent_files", 1));
    }

    /**
     * Asks for Continue watching now (after the player closed): one short request on the
     * poller, dropped if a request or a newer listing came meanwhile.
     */
    private void refreshContinue() {
        SeedpipeApi client = RemoteServer.client();
        if (client == null || stopped || !loaded) return;
        int ticket = ++resumeTicket;
        try {
            poller.execute(() -> {
                JSONArray list;
                try {
                    list = client.continueWatching();
                } catch (Exception error) {
                    Log.w(TAG, "Continue watching refresh failed", error);
                    return; // The next library poll brings it.
                }
                main.post(() -> {
                    if (isDestroyed() || busy || newerResume(ticket, list) == null) return;
                    resumeItems = list;
                    renderHome(false);
                    syncWatchNext();
                });
            });
        } catch (RejectedExecutionException closing) {
            // Closing.
        }
    }

    /** A Continue watching card: where it stopped, its live label and bar. */
    private final class ResumeCard {
        final String key;
        final String hash;
        final View view;
        final TextView where;
        final View fill;
        final View rest;
        JSONObject item;

        ResumeCard(String key, String hash, View view, TextView where, View fill, View rest) {
            this.key = key;
            this.hash = hash;
            this.view = view;
            this.where = where;
            this.fill = fill;
            this.rest = rest;
        }

        void update(JSONObject next) {
            item = next;
            Video video = resumeVideo(next);
            int percent = Math.max(0, Math.min(100, next.optInt("percent",
                    video.bytes > 0 && video.resumeOffset > 0 ? (int) (video.resumeOffset * 100 / video.bytes) : 0)));
            where.setText(video.resumable() ? "▶ " + video.resumeClock() : I18n.f("%d%% watched", percent));
            ((LinearLayout.LayoutParams) fill.getLayoutParams()).weight = percent;
            ((LinearLayout.LayoutParams) rest.getLayoutParams()).weight = Math.max(1, 100 - percent);
            fill.requestLayout();
            JSONObject torrent = byHash.get(hash);
            String which = resumeWhich(next);
            String progress = video.progress();
            view.setContentDescription((torrent == null ? next.optString("display_title") : title(torrent))
                    + (which == null ? "" : ", " + which)
                    + ", " + (video.resumable() ? I18n.f("resume at %s", video.resumeClock()) : progress == null ? I18n.t("started") : progress)
                    + ". " + moreHint() + ".");
            if (view.isFocused()) showResumeHero(this);
        }
    }

    private void addContinueRow(List<JSONObject> items) {
        if (items.isEmpty()) return;
        LinearLayout line = new LinearLayout(this);
        line.setClipChildren(false);
        line.setPadding(dp(8 - RING), dp(10 - RING), dp(8), dp(10 - RING));
        for (JSONObject item : items) {
            line.addView(resumeCard(item), margins(dp(CARD_W + 2 * RING), dp(CARD_H + 2 * RING), 0, 0, dp(CARD_GAP - 2 * RING), 0));
        }
        // Select resumes at once, so say where the other choices are.
        var header = new SpannableStringBuilder(I18n.t("Continue watching"));
        int hint = header.length();
        header.append("  ·  " + moreHint());
        header.setSpan(new ForegroundColorSpan(MUTED), hint, header.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        header.setSpan(new RelativeSizeSpan(0.8f), hint, header.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
        addScrollingRow(header, line);
    }

    /** A library-style card with the resume time (or how far) and a bar; select resumes at once. */
    private View resumeCard(JSONObject item) {
        String hash = item.optString("info_hash");
        String key = resumeKey(item);
        JSONObject torrent = byHash.get(hash);
        FrameLayout poster = tile(torrent == null ? item : torrent, CARD_W, CARD_H, 16);
        // Without a poster the tile's title sits at the bottom, under the foot: move it to the top.
        TextView name = (TextView) poster.getChildAt(0);
        name.setGravity(Gravity.TOP | Gravity.START);
        name.setPadding(dp(10), dp(12), dp(10), dp(10));
        name.setMaxLines(3);
        LinearLayout foot = column();
        foot.setBackground(new GradientDrawable(GradientDrawable.Orientation.TOP_BOTTOM, new int[]{0x000f1114, 0xe60f1114}));
        foot.setPadding(dp(8), dp(20), dp(8), dp(8));
        String which = resumeWhich(item);
        if (which != null) {
            TextView label = bold(label(which, 13, TEXT));
            label.setSingleLine(true);
            label.setEllipsize(TextUtils.TruncateAt.MIDDLE);
            foot.addView(label);
        }
        TextView where = bold(label("", 14, ACCENT_SOFT));
        where.setSingleLine(true);
        where.setEllipsize(TextUtils.TruncateAt.END);
        foot.addView(where);
        LinearLayout bar = new LinearLayout(this);
        bar.setBackground(round(0x40ffffff, 2));
        bar.setClipToOutline(true);
        View fill = new View(this);
        fill.setBackground(round(ACCENT, 2));
        View rest = new View(this);
        bar.addView(fill, new LinearLayout.LayoutParams(0, -1, 0));
        bar.addView(rest, new LinearLayout.LayoutParams(0, -1, 100));
        foot.addView(bar, margins(-1, dp(4), 0, dp(5), 0, 0));
        poster.addView(foot, new FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM));
        FrameLayout card = posterFrame(poster);
        ResumeCard holder = new ResumeCard(key, hash, card, where, fill, rest);
        holder.update(item);
        card.setOnFocusChangeListener((view, focused) -> {
            zoom(poster, focused);
            if (focused) {
                focusHash = hash;
                focusResume = key;
                lostCard = null;
                showResumeHero(holder);
            }
        });
        card.setOnClickListener(view -> { if (!busy) resumeFromHome(holder); });
        card.setOnLongClickListener(view -> {
            if (!busy) resumeMenu(holder);
            return true;
        });
        card.setOnKeyListener((view, code, event) -> {
            if (code != KeyEvent.KEYCODE_MENU) return false;
            if (event.getAction() == KeyEvent.ACTION_UP && !busy) resumeMenu(holder);
            return true;
        });
        resumeCards.put(key, holder);
        if (firstCard == null) {
            firstCard = card;
            firstHash = hash;
        }
        return card;
    }

    private void showResumeHero(ResumeCard card) {
        JSONObject torrent = byHash.get(card.hash);
        Video video = resumeVideo(card.item);
        String which = resumeWhich(card.item);
        String progress = video.progress();
        heroEyebrow.setText(I18n.t("Continue watching"));
        heroTitle.setText(torrent == null ? card.item.optString("display_title") : title(torrent));
        heroMeta.setText((which == null ? "" : which + "  ·  ")
                + (progress == null ? size(video.bytes) : progress));
        glow(tint(card.hash));
    }

    /** Select on a card: resume at once (the Detail Resume path); with no time known, ask. */
    private void resumeFromHome(ResumeCard card) {
        Video video = resumeVideo(card.item);
        if (!video.resumable()) {
            resumeMenu(card);
            return;
        }
        playCard(card.item, playerTitle(card), true);
    }

    /**
     * A Continue watching entry: {@link #playFile}, for which the torrent's files are read first,
     * as the entry does not hold them.
     */
    private void playCard(JSONObject item, String title, boolean resume) {
        String hash = item.optString("info_hash");
        Video video = resumeVideo(item);
        if (item.optInt("torrent_files", 1) <= 1) {
            play(hash, video, title, resume);
            return;
        }
        endLink();
        request(preparing(resume ? video.startMs() : 0), () -> api().files(hash), files -> {
            List<Video> videos = playable(files);
            for (Video file : videos) {
                if (file.index != video.index) continue;
                // As the listing has it now: it may have gone on elsewhere since the card was drawn.
                boolean partWay = resume && file.resumable();
                playFile(hash, file, title, partWay, videos);
                return;
            }
            play(hash, video, title, resume);
        });
    }

    private String playerTitle(ResumeCard card) {
        JSONObject torrent = byHash.get(card.hash);
        return torrent == null ? card.item.optString("display_title") : title(torrent);
    }

    /** Long-press or Menu on a card: open its Detail, play from the start, or forget the mark. */
    private void resumeMenu(ResumeCard card) {
        Video video = resumeVideo(card.item);
        String hash = card.hash;
        var labels = new ArrayList<String>();
        var actions = new ArrayList<Runnable>();
        if (video.resumable()) {
            labels.add(I18n.f("Resume from %s", video.resumeClock()));
            actions.add(() -> playCard(card.item, playerTitle(card), true));
        }
        labels.add(I18n.t("Play from the start"));
        actions.add(() -> playCard(card.item, playerTitle(card), false));
        labels.add(I18n.t("Open details"));
        actions.add(() -> openDetail(hash));
        labels.add(I18n.t("Forget where it stopped"));
        actions.add(() -> forgetFromHome(card));
        String which = resumeWhich(card.item);
        String heading = playerTitle(card) + (which == null ? "" : " · " + which);
        new AlertDialog.Builder(this).setTitle(heading)
                .setItems(labels.toArray(new String[0]), (dialog, which2) -> actions.get(which2).run())
                .setNegativeButton(I18n.t("Cancel"), null).show();
    }

    /** Forget a mark from Home; focus moves to the next card in the row (else the previous one). */
    private void forgetFromHome(ResumeCard card) {
        int index = card.item.optInt("file_index", -1);
        String hash = card.hash;
        List<JSONObject> shown = continueItems();
        String neighbour = null;
        for (int i = 0; i < shown.size(); i++) {
            if (!card.key.equals(resumeKey(shown.get(i)))) continue;
            if (i + 1 < shown.size()) neighbour = resumeKey(shown.get(i + 1));
            else if (i > 0) neighbour = resumeKey(shown.get(i - 1));
        }
        String next = neighbour;
        request(I18n.t("Forgetting…"), () -> {
            SeedpipeApi client = api();
            client.clearResume(hash, index);
            return client.continueWatching();
        }, list -> {
            resumeApplied = ++resumeTicket;
            resumeItems = list;
            focusResume = next;
            renderHome(false);
            restoreHomeFocus();
            syncWatchNext();
        });
    }

    // ---------------------------------------------------------------- Detail

    /**
     * A file of the listing, or a Continue watching entry, as a {@link Video}: {@code path} is its
     * path in the torrent ({@link #path}).
     */
    private static Video video(int index, String name, String path, String mime, JSONObject file) {
        return new Video(index, name, path, mime,
                // A file listing says "bytes"; a Continue watching entry "size_bytes".
                file.optLong("bytes", file.optLong("size_bytes")),
                file.optLong("resume_position_ms", -1),
                file.optBoolean("resume_estimated", false),
                file.optLong("duration_ms", file.optLong("resume_duration_ms", -1)),
                file.optLong("resume_offset", -1),
                file.optLong("resume_at", 0),
                // Continue watching entries carry neither: they are in progress by definition.
                file.optBoolean("resume_finished", false),
                file.optBoolean("resume_in_progress", true),
                file.optBoolean("watched", false),
                file.has("index") ? subtitles(file) : null);
    }

    /** Path components joined with '/', or {@code fallback} without any. */
    private static String path(JSONArray components, String fallback) {
        if (components == null || components.length() == 0) return fallback;
        var joined = new StringBuilder();
        for (int i = 0; i < components.length(); i++) {
            if (i > 0) joined.append('/');
            joined.append(components.optString(i));
        }
        return joined.toString();
    }

    /** The subtitles of one file of the listing, the one named like the video first. */
    private static List<Subtitle> subtitles(JSONObject file) {
        var out = new ArrayList<Subtitle>();
        JSONArray list = file.optJSONArray("subtitles");
        for (int i = 0; list != null && i < list.length() && out.size() < Subtitle.MAX; i++) {
            JSONObject sub = list.optJSONObject(i);
            if (sub == null || !sub.optString("url", "").startsWith("/stream/")) continue;
            out.add(new Subtitle(sub.optString("label", "Subtitles"), sub.isNull("lang") ? null : sub.optString("lang"),
                    sub.optString("url", "")));
        }
        return out;
    }

    /** The subtitles of file {@code index} in a whole listing. */
    private static List<Subtitle> subtitles(JSONArray files, int index) {
        for (int i = 0; i < files.length(); i++) {
            JSONObject file = files.optJSONObject(i);
            if (file != null && file.optInt("index", -1) == index) return subtitles(file);
        }
        return new ArrayList<>();
    }

    /** Playback links to a video's subtitles, for the player's intent extras. */
    private static final class PlayerSubs {
        final ArrayList<Uri> uris = new ArrayList<>();
        final ArrayList<String> names = new ArrayList<>();
        final ArrayList<String> langs = new ArrayList<>();

        /** The one VLC gets: in the device's language, else the first (the one named like the video). */
        Uri preferred() {
            return uris.get(Subtitle.preferred(langs, Locale.getDefault().getLanguage()));
        }
    }

    /**
     * Signed links to the video's subtitles: one playback credential for the whole torrent signs
     * them all, so this costs one request, none without subtitles (plus the file listing for a
     * Continue watching entry). Best effort: a failure leaves them out.
     */
    private static PlayerSubs playerSubs(SeedpipeApi client, String hash, Video video) {
        try {
            List<Subtitle> listed = video.subtitles;
            // A Continue watching entry: the file listing has them.
            if (listed == null) listed = subtitles(client.files(hash), video.index);
            return listed.isEmpty() ? new PlayerSubs() : signed(client, listed, client.torrentCredential(hash));
        } catch (Exception error) {
            Log.w(TAG, "Subtitle links failed", error);
            return new PlayerSubs();
        }
    }

    private static PlayerSubs signed(SeedpipeApi client, List<Subtitle> listed, String credential) throws IOException {
        PlayerSubs subs = new PlayerSubs();
        for (Subtitle sub : listed) {
            subs.uris.add(client.streamUri(sub.url, credential));
            subs.names.add(sub.label);
            subs.langs.add(sub.lang);
        }
        return subs;
    }

    /** 1:02:03, or 12:34 under an hour ({@link Format#clock}). */
    private static String clock(long ms) {
        return Format.clock(ms);
    }

    private void openDetail(String hash) {
        JSONObject torrent = byHash.get(hash);
        if (torrent == null) return;
        focusHash = hash;
        request(I18n.t("Loading files…"), () -> api().files(hash), files -> renderDetail(torrent, files));
    }

    /**
     * Where Play and Play all start: the file stopped part-way last (resumed where a time is
     * known), else the one after the last watched to the end, else the first episode or the film
     * (not its sample).
     */
    static final class Start {
        final Video video;
        final boolean resume;

        private Start(Video video, boolean resume) {
            this.video = video;
            this.resume = resume;
        }

        static Start of(List<Video> videos) {
            int stopped = StartFile.stopped(videos);
            if (stopped >= 0) return new Start(videos.get(stopped), videos.get(stopped).resumable());
            int next = StartFile.nextUp(videos);
            return new Start(videos.get(next >= 0 ? next : StartFile.first(videos)), false);
        }
    }

    /** The files of a listing the TV offers to play, in episode order (not the torrent's). */
    private List<Video> playable(JSONArray files) {
        var videos = new ArrayList<Video>();
        for (int i = 0; i < files.length(); i++) {
            JSONObject file = files.optJSONObject(i);
            if (file == null) continue;
            JSONArray components = file.optJSONArray("path");
            if (components == null || components.length() == 0) continue;
            String filename = components.optString(components.length() - 1);
            String mime = mediaType(filename);
            if (mime != null) videos.add(video(file.optInt("index", -1), filename, path(components, filename), mime, file));
        }
        // S01E02 before S01E10, Season 1 before Season 2.
        videos.sort((a, b) -> Episodes.compare(a.path, b.path));
        return videos;
    }

    /**
     * Up next: after file {@code index} of a pack played to the end, offer the file after it
     * ({@link StartFile#upNext}), for a series or files numbered like episodes (not an album or
     * extras). It resumes where that file stopped, if it did. False when there is nothing to offer.
     */
    private boolean offerNext(String hash, int index, JSONArray files) {
        boolean chain = hash.equals(playAll);
        JSONObject torrent = byHash.get(hash);
        if ((torrent == null && !chain) || stopped || isDestroyed() || busy || overlay != null) {
            if (chain) playAll = null; // Cannot go on now: Play all ends.
            return false;
        }
        List<Video> videos = playable(files);
        Video current = null;
        for (Video video : videos) if (video.index == index) current = video;
        Video after = current == null ? null : chain ? StartFile.next(videos, current) : StartFile.upNext(videos, current);
        if (chain) {
            // Play all: straight on to the next file, whatever it is; done after the last.
            if (after == null) playAll = null;
            else playAll(hash, after, playAllTitle, after.resumable(), videos);
            return after != null;
        }
        if (after == null) return false;
        boolean episodes = "series".equals(torrent.optString("category"))
                || (Episodes.seasonEpisode(current.path) != null && Episodes.seasonEpisode(after.path) != null);
        if (!episodes) return false;
        String name = title(torrent);
        int id = playId;
        asked = hash;
        holdWhilePlaying();
        new AlertDialog.Builder(this).setTitle(I18n.t("Up next"))
                .setMessage(name + "\n" + after.name)
                .setPositiveButton(I18n.f("Play %s", episode(after, videos)), (dialog, which) -> {
                    boolean link = fromLink && id == playId;
                    if (link) playLink(hash, after, name, after.resumable(), videos);
                    else playFile(hash, after, name, after.resumable(), videos);
                })
                .setNegativeButton(I18n.t("Not now"), (dialog, which) -> returnToSender(id))
                .setOnCancelListener(dialog -> returnToSender(id))
                .setOnDismissListener(dialog -> asked = null)
                .show();
        return true;
    }

    /**
     * After a link's video, or when it was given up before a player opened (Back while it was added
     * or buffered, no file or no player chosen), while {@link #fromLink} and {@link #playId} is
     * {@code id}: puts the library behind the app that sent it, unless something else came up
     * meanwhile (another link, a request, a dialog).
     */
    private void returnToSender(int id) {
        if (!fromLink || id != playId) return;
        long until = SystemClock.uptimeMillis() + RETURN_WAIT_MS;
        settling = until; // A refit would drop this.
        main.postDelayed(() -> returnToSender(id, until), RETURN_MS);
    }

    private void returnToSender(int id, long until) {
        if (!fromLink || id != playId || isDestroyed()) return;
        boolean clear = !stopped && playing == null && pendingOpen == null && overlay == null && !onSubScreen();
        // Busy: the library loads again after Android recreated the activity behind the player.
        if (clear && (busy || !hasWindowFocus()) && SystemClock.uptimeMillis() < until) {
            main.postDelayed(() -> returnToSender(id, until), RETURN_MS);
            return;
        }
        fromLink = false;
        if (clear && !busy && hasWindowFocus()) moveTaskToBack(true);
        settled();
    }

    /**
     * Keeps a temporary torrent while it buffers, its player is open, or the file of a link, the
     * player or the next episode is being chosen: a player paused for long can drop its connection,
     * and the server removes the torrent soon after.
     */
    private void holdWhilePlaying() {
        heldAsleep = 0;
        main.removeCallbacks(holdTemporary);
        if (heldHash() != null) main.postDelayed(holdTemporary, HOLD_MS);
    }

    /** The torrent {@link #holdWhilePlaying} keeps now; null for none. */
    private String heldHash() {
        if (playing != null) return playing.substring(0, playing.indexOf(':'));
        if (buffering != null) return buffering.hash;
        if (pendingLaunch != null) return pendingHash;
        return playedWithoutResult != null ? playedWithoutResult : asked;
    }

    private final Runnable holdTemporary = this::holdOnce;

    private void holdOnce() {
        String hash = heldHash();
        SeedpipeApi client = RemoteServer.client();
        if (hash == null || isDestroyed()) return;
        try {
            poller.execute(() -> {
                boolean asleep = true;
                try {
                    JSONObject torrent = client == null ? new JSONObject() : client.holdTemporary(hash);
                    if (torrent == null) return;
                    asleep = client == null || torrent.optBoolean("asleep");
                } catch (Exception error) {
                    Log.d(TAG, "Cannot hold the torrent", error);
                }
                boolean idle = asleep;
                main.post(() -> {
                    heldAsleep = idle ? heldAsleep + 1 : 0;
                    main.removeCallbacks(holdTemporary);
                    if (heldAsleep < (playing != null ? HOLD_PLAYER_MAX : HOLD_ASLEEP_MAX)) main.postDelayed(holdTemporary, HOLD_MS);
                });
            });
        } catch (RejectedExecutionException closing) {
            // Closing.
        }
    }

    /** What played no longer returns to the app that sent it. */
    private void endLink() {
        fromLink = false;
        playId++;
    }

    /** Whether the stop just reported for file {@code index} of a listing was at its end. */
    private boolean endedIn(JSONArray files, int index) {
        for (Video video : playable(files)) if (video.index == index) return video.ended();
        return false;
    }

    /**
     * Whether file {@code index} of a listing is watched to the end by its resume mark, noted at
     * or after {@code since} (Unix seconds).
     */
    private static boolean finishedIn(JSONArray files, int index, long since) {
        for (int i = 0; i < files.length(); i++) {
            JSONObject file = files.optJSONObject(i);
            if (file != null && file.optInt("index", -1) == index) {
                return file.optBoolean("resume_finished", false) && file.optLong("resume_at", 0) >= since;
            }
        }
        return false;
    }

    /**
     * After a player that reports nothing (VLC): if the engine's mark since its start
     * ({@code since}) says file {@code index} played to the end, offer the next episode. After a
     * {@code list} (file indexes, else null), that is the file of it that played last. Nothing once
     * something else was set to play since then ({@link #playId} is no longer {@code id}).
     */
    private void offerNextIfFinished(String hash, int index, int[] list, long since, int id) {
        SeedpipeApi client = RemoteServer.client();
        if (client == null || stopped || index < 0) return;
        try {
            poller.execute(() -> {
                try {
                    JSONArray files = client.files(hash);
                    main.post(() -> {
                        if (id != playId) return;
                        Video last = list == null ? null : PlayerLists.lastPlayed(playable(files), list, since);
                        int ended = last != null ? last.index : index;
                        if (finishedIn(files, ended, since)) offerNext(hash, ended, files);
                        else if (hash.equals(playAll)) playAll = null; // Stopped part-way: Play all ends.
                        settled();
                    });
                } catch (Exception error) {
                    Log.d(TAG, "File list for the next episode failed", error);
                    // No prompt; Detail's Play next offers it.
                }
            });
        } catch (RejectedExecutionException closing) {
            // Closing.
        }
    }

    private void renderDetail(JSONObject torrent, JSONArray files) {
        String hash = torrent.optString("info_hash");
        String name = title(torrent);
        List<Video> videos = playable(files);
        int listed = 0;
        for (int i = 0; i < files.length(); i++) {
            JSONObject file = files.optJSONObject(i);
            JSONArray components = file == null ? null : file.optJSONArray("path");
            if (components != null && components.length() > 0) listed++;
        }
        int hidden = listed - videos.size();

        detail.removeAllViews();
        LinearLayout page = new LinearLayout(this);
        page.setPadding(edge(48), dp(27), dp(narrow ? 12 : 40), 0);
        page.setClipChildren(false);

        LinearLayout left = column();
        int posterHeight = narrow ? 210 : detailPosterHeight();
        int posterWidth = posterHeight * 2 / 3;
        View poster = tile(torrent, posterWidth, posterHeight, 24);
        poster.setContentDescription(I18n.f("Poster for %s", name));
        left.addView(poster, new LinearLayout.LayoutParams(dp(posterWidth), dp(posterHeight)));
        if (!narrow) page.addView(left, new LinearLayout.LayoutParams(dp(200), -1));

        ScrollView scroll = new ScrollView(this);
        detailScroll = scroll;
        scroll.setFocusable(false);
        scroll.setVerticalScrollBarEnabled(false);
        scroll.setClipToPadding(false);
        scroll.setVerticalFadingEdgeEnabled(true);
        scroll.setFadingEdgeLength(dp(40));
        LinearLayout body = column();
        body.setClipChildren(false);
        body.setPadding(narrow ? 0 : dp(8), 0, dp(8), dp(27));
        // On a narrow screen the poster scrolls with the rest, the title and the facts beside it.
        LinearLayout head = body, facts = left;
        if (narrow) {
            head = facts = column();
            LinearLayout top = new LinearLayout(this);
            top.addView(left, new LinearLayout.LayoutParams(-2, -2));
            top.addView(head, margins(0, -2, dp(20), 0, 0, 0, 1));
            body.addView(top, new LinearLayout.LayoutParams(-1, -2));
        }
        String category = categoryNames[categoryIndex(torrent.optString("category"))];
        head.addView(caps(label(category + "  ·  " + I18n.plural(videos.size(), "%d video file", "%d video files"),
                15, MUTED)));
        TextView heading = bold(label(name, 32, TEXT));
        heading.setMaxLines(2);
        heading.setEllipsize(TextUtils.TruncateAt.END);
        head.addView(heading, margins(-1, -2, 0, dp(6), 0, 0));
        String own = str(torrent, "name");
        if (own != null && !own.equals(name)) {
            // The format and the release group are only in the torrent's own name.
            TextView line = label(own, 15, MUTED);
            line.setMaxLines(2);
            line.setEllipsize(TextUtils.TruncateAt.END);
            head.addView(line, margins(-1, -2, 0, dp(4), 0, 0));
        }
        info(facts, I18n.t("Size"), 16).setText(size(torrent.optLong("size_bytes")));
        detailSeeders = info(facts, I18n.t("Seeders"), 8);
        detailState = info(facts, I18n.t("State"), 8);
        showSeedersAndState(torrent);
        String magnet = str(torrent, "magnet_uri");
        boolean temporary = temporary(torrent);
        detailTemporary = temporary;
        if (temporary) {
            // As the console says it: not in the library until kept.
            body.addView(temporaryChip(16, 16), margins(-2, -2, 0, dp(8), 0, 0));
            body.addView(label(I18n.t(TEMPORARY_NOTE), 16, WARNING_SOFT), margins(-1, -2, 0, dp(6), 0, 0));
        }

        // A long Resume label or longer words can outgrow the column: the buttons then wrap.
        ButtonRows actions = new ButtonRows(this, dp(12), dp(48));
        detailActions = actions;
        detailRows.clear();
        Button play = null;
        if (!videos.isEmpty()) {
            Start begin = Start.of(videos);
            Video start = begin.video;
            boolean resume = begin.resume;
            // An episode brings its series, so Play all would do the same.
            boolean series = series(hash, videos, start);
            Runnable go = () -> playFile(hash, start, name, resume, videos);
            if (resume) {
                String which = videos.size() > 1 ? " " + episode(start, videos) : "";
                play = button(I18n.t("Resume") + which + " · " + start.resumeClock(), PRIMARY, go);
            } else if (start.stopped() && videos.size() > 1) {
                // Part-way, but at no known time: from its start.
                play = button(I18n.f("Play %s", episode(start, videos)), PRIMARY, go);
            } else if (StartFile.nextUp(videos) >= 0 && !start.stopped()) {
                play = button(I18n.t("Play next") + " · " + episode(start, videos), PRIMARY, go);
            } else {
                String label = videos.size() > 1 && "series".equals(torrent.optString("category")) ? I18n.t("Play episode 1") : I18n.t("Play");
                play = button(label, PRIMARY, go);
            }
            actions.add(play);
            if (videos.size() > 1 && !series) actions.add(button(I18n.t("Play all"), SECONDARY, () -> playAll(hash, start, name, resume, videos)));
        }
        if (temporary && magnet != null) actions.add(button(I18n.t("Keep"), SECONDARY, () -> keep(hash, magnet)));
        if (magnet != null) {
            actions.add(button(I18n.t("Send magnet to phone"), SECONDARY, () -> showMagnet(name, magnet)));
        }
        detailEdit = button(I18n.t("Edit"), SECONDARY, () -> editDetails(hash));
        actions.add(detailEdit);
        // A single file has the same in its own menu.
        if (videos.size() > 1 && videos.stream().anyMatch(video -> video.progress() != null)) {
            actions.add(button(I18n.t("Reset progress"), SECONDARY, () -> confirmReset(hash, name)));
        }
        actions.add(button(I18n.t("Remove"), SECONDARY, () -> confirmRemove(hash, name)));
        body.addView(actions, margins(-1, -2, 0, dp(22), 0, dp(4)));
        // Live numbers while the torrent is loaded; hidden for a stored one.
        Stats live = new Stats();
        live.view.setTag(live);
        live.view.setVisibility(View.GONE);
        body.addView(live.view, margins(-1, -2, 0, dp(18), 0, 0));
        detailHash = hash;
        detailFiles = files;
        detailStatsBox = live.view;
        main.post(detailStats);

        if (videos.isEmpty()) {
            String none = !audioPlayable && "music".equals(torrent.optString("category"))
                    ? I18n.t("Install an app that plays audio to play this music.")
                    : I18n.t("This torrent has no supported video files.");
            body.addView(label(none, 17, SOFT), margins(-1, -2, 0, dp(22), 0, 0));
        } else {
            body.addView(bold(label(I18n.t("Files"), 19, TEXT)), margins(-1, -2, 0, dp(22), 0, dp(2)));
            for (int i = 0; i < videos.size(); i++) {
                View row = fileRow(i + 1, videos.get(i), hash, name, videos);
                detailRows.add(row);
                if (narrow) {
                    // The line under the name may wrap.
                    row.setMinimumHeight(dp(72));
                    row.setPadding(dp(20), dp(8), dp(20), dp(8));
                }
                body.addView(row, margins(-1, narrow ? -2 : dp(72), 0, dp(8), 0, 0));
                if (i == 0) actions.below(row);
            }
        }
        if (hidden > 0) {
            String hiddenText = audioPlayable ? I18n.plural(hidden, "%d other file hidden", "%d other files hidden")
                    : I18n.plural(hidden, "%d non-video file hidden", "%d non-video files hidden");
            body.addView(label(hiddenText, 15, MUTED),
                    margins(-1, -2, 0, dp(10), 0, 0));
        }
        scroll.addView(body, new FrameLayout.LayoutParams(-1, -2));
        page.addView(scroll, margins(0, -1, narrow ? 0 : dp(32), 0, 0, 0, 1));
        detail.addView(page, new FrameLayout.LayoutParams(-1, -1));

        home.setVisibility(View.GONE);
        detail.setVisibility(View.VISIBLE);
        syncBack();
        (play != null ? play : actions.getChildAt(0)).requestFocus();
    }

    /**
     * Redraws Detail with new data (resume marks) without moving the user: focus stays on the
     * same file row or action button instead of jumping back to Play.
     */
    private void rerenderDetail(JSONObject torrent, JSONArray files) {
        View focused = getCurrentFocus();
        int row = detailRows.indexOf(focused);
        int action = focused != null && detailActions != null && focused.getParent() == detailActions
                ? detailActions.indexOfChild(focused) : -1;
        // A touch screen focuses nothing: keep the files where they were scrolled instead.
        int scrolled = detailScroll == null || !detail.isInTouchMode() ? 0 : detailScroll.getScrollY();
        renderDetail(torrent, files);
        if (scrolled > 0) {
            ScrollView scroll = detailScroll;
            scroll.post(() -> scroll.scrollTo(0, scrolled));
        }
        View target = row >= 0 && row < detailRows.size() ? detailRows.get(row)
                : action >= 0 && action < detailActions.getChildCount() ? detailActions.getChildAt(action) : null;
        if (target != null) target.requestFocus();
    }

    /**
     * Detail's poster height in dp: 300, or less when a larger system font needs the room for the
     * facts under it, which cannot scroll. Counts the longest State, as it changes while shown.
     */
    private int detailPosterHeight() {
        int state = 0;
        for (String line : stateLines) state = Math.max(state, factHeight(line, 16));
        int facts = 3 * factHeight("0", 15) + 2 * factHeight("0", 16) + state + dp(16 + 8 + 8);
        int room = getResources().getDisplayMetrics().heightPixels - 2 * dp(27) - facts;
        return Math.max(120, Math.min(300, (int) (room / density)));
    }

    private int factHeight(String text, int size) {
        TextView view = label(text, size, TEXT);
        view.setMaxLines(FACT_LINES);
        view.measure(View.MeasureSpec.makeMeasureSpec(dp(200), View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED));
        return view.getMeasuredHeight();
    }

    /** Adds a fact under Detail's poster (beside it on a narrow screen), its name over its value (returned), so both get the full width. */
    private TextView info(LinearLayout facts, String name, int top) {
        facts.addView(label(name, 15, MUTED), margins(-1, -2, 0, dp(top), 0, 0));
        TextView value = label("", 16, TEXT);
        value.setMaxLines(FACT_LINES);
        facts.addView(value);
        return value;
    }

    private void showSeedersAndState(JSONObject torrent) {
        String seeders = I18n.f("%d connected", Math.max(0, torrent.optInt("connected_seeders")));
        String state = stateLines[state(torrent)];
        // Unchanged text would still lay the page out again.
        if (!seeders.contentEquals(detailSeeders.getText())) detailSeeders.setText(seeders);
        if (!state.contentEquals(detailState.getText())) detailState.setText(state);
    }

    /** A new library listing while Detail is open: show the torrent's seeders and state now. */
    private void updateDetail() {
        JSONObject torrent = detailHash == null ? null : byHash.get(detailHash);
        if (torrent == null || detailState == null) return;
        // Kept meanwhile from a phone or another app: the badge and Keep go.
        if (detailTemporary != temporary(torrent) && detailFiles != null && !busy && detail.getVisibility() == View.VISIBLE) {
            rerenderDetail(torrent, detailFiles);
            return;
        }
        showSeedersAndState(torrent);
        // The stats poll stops on a stored torrent; another app or device may have loaded it since.
        if (state(torrent) != STORED && detailStatsBox.getVisibility() != View.VISIBLE) main.post(detailStats);
    }

    private View fileRow(int number, Video video, String hash, String title, List<Video> videos) {
        LinearLayout row = new LinearLayout(this);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(dp(20), 0, dp(20), 0);
        row.setFocusable(true);
        row.setClickable(true);
        row.setBackground(states(SURFACE, SURFACE_FOCUSED, 12, false));
        TextView name = bold(label(video.name, 18, TEXT));
        name.setSingleLine(true);
        name.setEllipsize(TextUtils.TruncateAt.MIDDLE);
        String meta = describeFile(row, number, name, video, "", MUTED);
        row.setContentDescription(I18n.f("Play %s", video.name) + ", " + meta + ". " + I18n.t(tv ? "Hold OK for file actions" : "Touch and hold for file actions"));
        // Full-width rows sit flush with the scroller's edges: lift without zooming, so the
        // focus ring is never cut.
        row.setOnFocusChangeListener((view, focused) -> lift(view, focused));
        row.setOnClickListener(view -> {
            if (busy) return;
            if (video.progress() == null) playFile(hash, video, title, false, videos);
            else chooseStart(hash, video, title, videos);
        });
        row.setOnLongClickListener(view -> {
            if (!busy) fileActions(hash, video, title);
            return true;
        });
        row.setOnKeyListener((view, keyCode, event) -> {
            if (keyCode != KeyEvent.KEYCODE_MENU) return false;
            if (event.getAction() == KeyEvent.ACTION_UP && !busy) fileActions(hash, video, title);
            return true;
        });
        return row;
    }

    /**
     * Fills a file's row: its number, {@code name}, and under it {@code folder} (may be empty), type,
     * size and where it stopped, in {@code color}. Returns that line, for a screen reader.
     */
    private String describeFile(LinearLayout row, int number, TextView name, Video video, String folder, int color) {
        row.addView(bold(label(String.valueOf(number), 22, ACCENT)), new LinearLayout.LayoutParams(dp(40), -2));
        LinearLayout texts = column();
        texts.addView(name);
        int dot = video.name.lastIndexOf('.');
        String type = dot < 0 ? I18n.t("Video") : video.name.substring(dot + 1).toUpperCase(Locale.ROOT);
        String meta = (folder.isEmpty() ? "" : folder + "  ·  ") + type + "  ·  " + size(video.bytes);
        String progress = video.progress();
        var line = new SpannableStringBuilder(meta);
        if (progress != null) {
            line.append("  ·  ");
            int start = line.length();
            line.append(progress);
            line.setSpan(new ForegroundColorSpan(ACCENT_SOFT), start, line.length(), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            meta += ", " + progress;
        }
        TextView facts = label("", 15, color);
        facts.setText(line);
        texts.addView(facts, margins(-2, -2, 0, dp(2), 0, 0));
        row.addView(texts, new LinearLayout.LayoutParams(0, -2, 1));
        return meta;
    }

    private void fileActions(String hash, Video video, String title) {
        var labels = new ArrayList<String>();
        var actions = new ArrayList<Runnable>();
        labels.add(I18n.t("Media details"));
        actions.add(() -> inspectFile(hash, video));
        labels.add(I18n.t("Prepare for playback"));
        actions.add(() -> prepareFile(hash, video));
        JSONObject torrent = byHash.get(hash);
        if (torrent != null && !"series".equals(torrent.optString("category")) && detailRows.size() == 1) {
            labels.add(I18n.t("Continue from another release"));
            actions.add(() -> choosePreviousRelease(hash, video, title));
        }
        new AlertDialog.Builder(this).setTitle(video.name)
                .setItems(labels.toArray(new String[0]), (dialog, index) -> actions.get(index).run())
                .setNegativeButton(I18n.t("Cancel"), null).show();
    }

    private void inspectFile(String hash, Video video) {
        String filename = video.name.toLowerCase(Locale.ROOT);
        request(I18n.t("Reading media details…"), () -> {
            SeedpipeApi client = api();
            return filename.endsWith(".mkv") || filename.endsWith(".mk3d") || filename.endsWith(".webm")
                    ? client.probeMediaInfo(hash, video.index) : client.mediaInfo(hash, video.index);
        }, info -> {
            var lines = new ArrayList<String>();
            if (!info.isNull("container")) lines.add(info.optString("container"));
            JSONArray tracks = info.optJSONArray("tracks");
            if (tracks == null || tracks.length() == 0) lines.add(I18n.t("Embedded track details unavailable"));
            else for (int i = 0; i < tracks.length(); i++) {
                JSONObject track = tracks.optJSONObject(i);
                if (track == null) continue;
                String kind = switch (track.optString("kind")) {
                    case "video" -> I18n.t("Video");
                    case "audio" -> I18n.t("Audio");
                    case "subtitle" -> I18n.t("Subtitles");
                    default -> "";
                };
                if (kind.isEmpty()) continue;
                var parts = new ArrayList<String>();
                parts.add(kind);
                for (String key : List.of("codec", "language", "name")) {
                    if (!track.isNull(key)) parts.add(track.optString(key));
                }
                int width = track.optInt("width"), height = track.optInt("height");
                if (width > 0 && height > 0) parts.add(width + "×" + height);
                if (!track.isNull("hdr_transfer")) parts.add("HDR " + track.optString("hdr_transfer"));
                lines.add(String.join(" · ", parts));
            }
            if (video.subtitles != null) {
                for (Subtitle sub : video.subtitles) lines.add(I18n.t("External subtitle") + " · " + sub.label);
            }
            new AlertDialog.Builder(this).setTitle(I18n.t("Media details"))
                    .setMessage(String.join("\n", lines)).setPositiveButton(I18n.t("Close"), null).show();
        });
    }

    private void prepareFile(String hash, Video video) {
        int buffer = BufferChoice.forPrepare(prebufferSetting());
        request(I18n.t("Preparing for playback…"), () -> {
            SeedpipeApi client = api();
            boolean resume = video.resumable();
            var progress = client.prebuffer(hash, video.index, buffer, resume ? video.startMs() : 0, resume ? video.resumeBytes() : 0);
            for (int attempt = 0; !progress.ready && attempt < 12; attempt++) {
                Thread.sleep(1000);
                progress = client.prebufferStatus(hash, video.index);
            }
            return progress;
        }, progress -> new AlertDialog.Builder(this).setTitle(video.name)
                .setMessage(progress.ready ? I18n.t("Ready to play") : I18n.t("Still waiting for data"))
                .setPositiveButton(I18n.t("Close"), null).show());
    }

    private void choosePreviousRelease(String hash, Video video, String title) {
        request(I18n.t("Loading…"), () -> api().continueWatching(), recent -> {
            var choices = new ArrayList<Video>();
            var labels = new ArrayList<String>();
            for (int i = 0; i < recent.length(); i++) {
                JSONObject item = recent.optJSONObject(i);
                if (item == null || hash.equals(item.optString("info_hash"))
                        || "series".equals(item.optString("category"))
                        || mediaType(item.optString("file_name")) == null) continue;
                Video source = resumeVideo(item);
                if (!source.resumable() || source.durationMs <= source.resumeMs) continue;
                choices.add(source);
                // The torrent's own name: two releases of a film may be shown alike.
                labels.add(item.optString("name", source.name) + " · " + source.resumeClock());
            }
            if (choices.isEmpty()) {
                showError(I18n.t("No saved positions in other releases"));
                return;
            }
            new AlertDialog.Builder(this).setTitle(I18n.t("Choose the previous release of this film"))
                    .setItems(labels.toArray(new String[0]), (dialog, index) ->
                            confirmPreviousRelease(hash, video, title, choices.get(index)))
                    .setNegativeButton(I18n.t("Cancel"), null).show();
        });
    }

    private void confirmPreviousRelease(String hash, Video target, String title, Video source) {
        request(I18n.t("Reading media details…"), () -> api().mediaInfo(hash, target.index), info -> {
            long known = info.optLong("duration_ms", target.durationMs);
            long startMs = source.startMs();
            if (known > 0 && (Math.abs(known - source.durationMs) > 30_000 || startMs >= known)) {
                showError(I18n.t("This release has a different duration"));
                return;
            }
            long duration = known > 0 ? known : source.durationMs;
            long approximate = target.bytes > 0
                    ? Math.min(target.bytes - 1, (long) ((double) target.bytes * startMs / duration)) : 0;
            new AlertDialog.Builder(this).setTitle(I18n.f("Resume from %s", source.resumeClock()))
                    .setMessage(I18n.t("Confirm this is the same cut of the film."))
                    .setPositiveButton(I18n.t("Resume"), (dialog, which) -> {
                        playAll = null;
                        playAt(hash, target, title, startMs, approximate);
                    })
                    .setNegativeButton(I18n.t("Cancel"), null).show();
        });
    }

    /** Edit: the category, the display title or a poster from TMDB. The original title is set from the phone console. */
    private void editDetails(String hash) {
        JSONObject torrent = byHash.get(hash);
        if (torrent == null) return;
        String name = title(torrent);
        new AlertDialog.Builder(this).setTitle(I18n.f("Edit “%s”", name))
                .setItems(new String[]{I18n.f("Category: %s", categoryNames[categoryIndex(torrent.optString("category"))]),
                        I18n.f("Title: %s", name), I18n.t("Find poster and title")}, (dialog, which) -> {
                    // Back or Cancel in any of them returns here.
                    Runnable back = () -> editDetails(hash);
                    if (which == 0) chooseCategory(hash, I18n.t("Category"), I18n.t("Cancel"), back);
                    else if (which == 1) editTitle(hash, back);
                    else findPoster(hash, back);
                })
                .setNegativeButton(I18n.t("Cancel"), null).show();
    }

    /** A single choice of category; a new one is saved at once. */
    private void chooseCategory(String hash, String heading, String dismiss) {
        chooseCategory(hash, heading, dismiss, null);
    }

    /** As above; {@code back} (if set) runs when the list is left with Back or {@code dismiss}. */
    private void chooseCategory(String hash, String heading, String dismiss, Runnable back) {
        JSONObject torrent = byHash.get(hash);
        int checked = categoryIndex(torrent == null ? null : torrent.optString("category"));
        new AlertDialog.Builder(this).setTitle(heading)
                .setSingleChoiceItems(categoryNames, checked, (dialog, which) -> {
                    dialog.dismiss();
                    if (which != checked) saveDetails(hash, "category", CATEGORY_KEYS[which]);
                    else if (back != null) back.run();
                })
                .setNegativeButton(dismiss, back == null ? null : (dialog, which) -> back.run())
                .setOnCancelListener(back == null ? null : dialog -> back.run())
                .show();
    }

    /** The display title; an empty one falls back to the torrent's own name. */
    private void editTitle(String hash, Runnable back) {
        JSONObject torrent = byHash.get(hash);
        if (torrent == null) return;
        EditText input = field(I18n.t("Title (empty: taken from the torrent's name)"));
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_WORDS);
        input.setText(title(torrent));
        input.setSelection(input.getText().length());
        AlertDialog dialog = new AlertDialog.Builder(this).setTitle(I18n.t("Title")).setView(input)
                .setNegativeButton(I18n.t("Cancel"), (ignored, which) -> back.run()).setPositiveButton(I18n.t("Save"), null)
                .setOnCancelListener(ignored -> back.run()).create();
        dialog.setOnShowListener(ignored -> dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
            String text = input.getText().toString().trim();
            // The server's limit is 512 UTF-8 bytes.
            if (text.getBytes(StandardCharsets.UTF_8).length > 512) {
                input.setError(I18n.t("Too long"));
                return;
            }
            dialog.dismiss();
            saveDetails(hash, "title", text.isEmpty() ? JSONObject.NULL : text);
        }));
        dialog.show();
    }

    /** Searches TMDB, through the server, for the torrent's titles. Nothing is saved until a poster is chosen. */
    private void findPoster(String hash, Runnable back) {
        request(I18n.t("Searching TMDB for posters…"), () -> api().posters(hash), found -> {
            if (found == null) {
                // The key is long, so it is typed or pasted in the console, not here with a remote.
                posterProblem(I18n.t("Poster search needs your own TMDB key, which is free. Select Phone to open the web console,"
                        + " then add the key there under Settings > Posters."), I18n.t("Phone"), this::showWebConsole, back);
            } else if (found.length() == 0) {
                posterProblem(I18n.t("TMDB has no poster for this title. Change the title and try again."),
                        I18n.t("Change title"), () -> editTitle(hash, back), back);
            } else {
                choosePoster(hash, found, back);
            }
        });
    }

    /** Why there is nothing to choose from, with what to do about it. */
    private void posterProblem(String text, String action, Runnable run, Runnable back) {
        new AlertDialog.Builder(this).setTitle(I18n.t("Find poster and title")).setMessage(text)
                .setPositiveButton(action, (dialog, which) -> run.run())
                .setNegativeButton(I18n.t("Cancel"), (dialog, which) -> back.run())
                .setOnCancelListener(dialog -> back.run()).show();
    }

    /** The posters found, in a row to walk with the remote; OK saves one as the torrent's. */
    private void choosePoster(String hash, JSONArray found, Runnable back) {
        LinearLayout line = new LinearLayout(this);
        line.setClipChildren(false);
        line.setClipToPadding(false);
        line.setPadding(dp(24 - RING), dp(12 - RING), dp(24 - RING), 0);
        HorizontalScrollView scroll = new HorizontalScrollView(this);
        scroll.setFocusable(false);
        scroll.setHorizontalScrollBarEnabled(false);
        scroll.setHorizontalFadingEdgeEnabled(true);
        scroll.addView(line);
        LinearLayout content = column();
        content.addView(scroll);
        TextView credit = label(TMDB_NOTICE, 13, MUTED);
        content.addView(credit, margins(-1, -2, dp(24), dp(10), dp(24), 0));
        AlertDialog dialog = new AlertDialog.Builder(this).setTitle(I18n.t("Choose a poster")).setView(content)
                .setNegativeButton(I18n.t("Cancel"), (ignored, which) -> back.run())
                .setOnCancelListener(ignored -> back.run()).create();
        for (int i = 0; i < found.length(); i++) {
            JSONObject choice = found.optJSONObject(i);
            String url = choice == null ? null : str(choice, "poster_url");
            if (url == null) continue;
            String name = choice.optString("title");
            String year = choice.has("year") ? String.valueOf(choice.optInt("year")) : "";
            String thumbnail = str(choice, "thumbnail_url");
            FrameLayout poster = tile(url, name, thumbnail == null ? url : thumbnail, CARD_W, CARD_H, 16);
            FrameLayout card = posterFrame(poster);
            card.setContentDescription(year.isEmpty() ? name : name + ", " + year);
            card.setOnFocusChangeListener((view, focused) -> zoom(poster, focused));
            card.setOnClickListener(view -> {
                dialog.dismiss();
                savePoster(hash, url, str(choice, "suggested_title"), back);
            });
            LinearLayout entry = column();
            entry.addView(card, new LinearLayout.LayoutParams(dp(CARD_W + 2 * RING), dp(CARD_H + 2 * RING)));
            entry.addView(caption(name, 2, TEXT), margins(-1, -2, dp(RING), dp(2), dp(RING), 0));
            entry.addView(caption(year, 1, MUTED), margins(-1, -2, dp(RING), 0, dp(RING), 0));
            line.addView(entry, margins(dp(CARD_W + 2 * RING), -2, 0, 0, dp(CARD_GAP - 2 * RING), 0));
        }
        dialog.setOnShowListener(ignored -> {
            // Else Cancel has the focus, and the posters look like something only to read.
            if (line.getChildAt(0) instanceof LinearLayout first) first.getChildAt(0).requestFocus();
        });
        dialog.show();
    }

    /** Saves the poster chosen, and its title too if the user wants that one. */
    private void savePoster(String hash, String url, String title, Runnable back) {
        JSONObject torrent = byHash.get(hash);
        if (title == null || torrent == null || title.equals(title(torrent))) {
            saveDetails(hash, "poster_url", url);
            return;
        }
        AlertDialog ask = new AlertDialog.Builder(this).setTitle(I18n.t("Title")).setMessage(I18n.f("Change the title to “%s” too?", title))
                .setPositiveButton(I18n.t("Change title"), (dialog, which) -> saveDetails(hash, Map.of("poster_url", url, "title", title)))
                .setNegativeButton(I18n.t("Poster only"), (dialog, which) -> saveDetails(hash, "poster_url", url))
                .setOnCancelListener(dialog -> back.run()).create();
        showOn(ask, AlertDialog.BUTTON_POSITIVE);
    }

    /** Text under a poster to choose; the poster's own description says the same to a screen reader. */
    private TextView caption(String text, int lines, int color) {
        TextView caption = label(text, 14, color);
        caption.setMaxLines(lines);
        caption.setEllipsize(TextUtils.TruncateAt.END);
        caption.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        return caption;
    }

    private void saveDetails(String hash, String key, Object value) {
        saveDetails(hash, Map.of(key, value));
    }

    /** PATCH the details given, then redraw Home and, if it shows this torrent, Detail. */
    private void saveDetails(String hash, Map<String, Object> changes) {
        request(I18n.t("Saving…"), () -> {
            SeedpipeApi client = api();
            client.edit(hash, new JSONObject(changes));
            return client.torrents();
        }, list -> {
            showLibrary(list);
            JSONObject torrent = byHash.get(hash);
            if (torrent != null && hash.equals(detailHash) && detailFiles != null && detail.getVisibility() == View.VISIBLE) {
                renderDetail(torrent, detailFiles);
                if (detailEdit != null) detailEdit.requestFocus();
            }
        });
    }

    /** Keeps a temporary torrent: an add of its magnet without the temporary flag keeps it. */
    private void keep(String hash, String magnet) {
        request(I18n.t("Keeping torrent…"), () -> {
            SeedpipeApi client = api();
            client.addLink(magnet, false, Map.of(), seconds -> {});
            return client.torrents();
        }, list -> {
            showLibrary(list);
            JSONObject torrent = byHash.get(hash);
            if (torrent != null && hash.equals(detailHash) && detailFiles != null && detail.getVisibility() == View.VISIBLE) {
                renderDetail(torrent, detailFiles);
                if (detailEdit != null) detailEdit.requestFocus();
            }
        });
    }

    private void confirmReset(String hash, String name) {
        showOnCancel(new AlertDialog.Builder(this).setTitle(I18n.f("Reset progress of “%s”?", name))
                .setMessage(I18n.t("All its files become unwatched, and the places where they stopped are forgotten. The torrent stays in the library."))
                .setNegativeButton(I18n.t("Cancel"), null)
                .setPositiveButton(I18n.t("Reset"), (ignored, which) -> resetProgress(hash)).create());
    }

    /** Forgets every mark of a torrent, also of files Detail hides, as if it had just been added. */
    private void resetProgress(String hash) {
        // Back stops the loop: see removeAll.
        int ticket = generation + 1;
        request(I18n.t("Resetting…"), () -> {
            SeedpipeApi client = api();
            JSONArray files = client.files(hash);
            for (int i = 0; i < files.length(); i++) {
                JSONObject file = files.getJSONObject(i);
                if (!file.optBoolean("watched") && !file.has("resume_at")) continue;
                if (ticket != generation) throw new InterruptedIOException(I18n.t("Cancelled."));
                client.clearResume(hash, file.getInt("index"));
            }
            return client.files(hash);
        }, files -> {
            refreshContinue();
            JSONObject torrent = byHash.get(hash);
            // Not rerenderDetail: the button that had the focus is gone.
            if (torrent != null) renderDetail(torrent, files);
        });
    }

    private void confirmRemove(String hash, String name) {
        AlertDialog dialog = new AlertDialog.Builder(this).setTitle(I18n.f("Remove “%s”?", name))
                .setMessage(RemoteServer.inUse()
                        ? I18n.f("It leaves the library of Seedpipe at %s, with its saved progress, for everyone who uses it. Anything playing from it stops.",
                                RemoteServer.name())
                        : I18n.t("It leaves the Seedpipe library on this device."))
                .setNegativeButton(I18n.t("Cancel"), null)
                .setPositiveButton(I18n.t("Remove"), (ignored, which) -> request(I18n.t("Removing torrent…"), () -> {
                    SeedpipeApi client = api();
                    client.remove(hash);
                    return client.torrents();
                }, list -> {
                    if (hash.equals(focusHash)) focusHash = null;
                    showHome();
                    showLibrary(list);
                })).create();
        showOnCancel(dialog);
    }

    private void confirmRemoveAll(List<String> hashes) {
        showOnCancel(new AlertDialog.Builder(this)
                .setTitle(I18n.plural(hashes.size(), "Remove %d torrent?", "Remove %d torrents?"))
                .setMessage(RemoteServer.inUse()
                        ? I18n.f("They leave the library of Seedpipe at %s, with their saved progress, for everyone who uses it. Anything playing from them stops.",
                                RemoteServer.name())
                        : I18n.t("They leave the Seedpipe library on this device, and anything playing from them stops."))
                .setNegativeButton(I18n.t("Cancel"), null)
                .setPositiveButton(I18n.t("Remove all"), (ignored, which) -> removeAll(hashes)).create());
    }

    /** Removes exactly the torrents counted in the question, not ones added since. */
    private void removeAll(List<String> hashes) {
        String pending = I18n.t("Removing torrents…");
        // The ticket request() takes next. Back changes it, which stops the loop even when the
        // HTTP client has used up the thread's interrupt.
        int ticket = generation + 1;
        request(pending, () -> {
            SeedpipeApi client = api();
            for (int i = 0; i < hashes.size(); i++) {
                String step = pending + "  " + (i + 1) + "/" + hashes.size();
                runOnUiThread(() -> { if (ticket == generation) progress(step); });
                if (ticket != generation) throw new InterruptedIOException(I18n.t("Cancelled."));
                try {
                    client.remove(hashes.get(i));
                } catch (Exception error) {
                    // Already gone (the phone console, or a temporary one that idled out) is fine.
                    if (listed(client.torrents(), hashes.get(i))) throw error;
                }
            }
            return client.torrents();
        }, list -> {
            if (hashes.contains(focusHash)) focusHash = null;
            showLibrary(list);
        });
    }

    private static boolean listed(JSONArray torrents, String hash) {
        for (int i = 0; i < torrents.length(); i++) {
            JSONObject torrent = torrents.optJSONObject(i);
            if (torrent != null && hash.equals(torrent.optString("info_hash"))) return true;
        }
        return false;
    }

    /** Shows a question starting on Cancel: a stray OK should never delete, nor let other apps in. */
    static void showOnCancel(AlertDialog dialog) {
        showOn(dialog, AlertDialog.BUTTON_NEGATIVE);
    }

    /** Shows a question starting on one of its buttons: else OK on a remote does nothing until an arrow is pressed. */
    private static void showOn(AlertDialog dialog, int button) {
        dialog.setOnShowListener(ignored -> {
            Button first = dialog.getButton(button);
            if (first != null) first.requestFocus();
        });
        dialog.show();
    }

    // ---------------------------------------------------------------- Playback

    /** A playback link, its subtitles' links and the first prebuffer answer (or why prebuffering failed). */
    private static final class Prepared {
        final Uri uri;
        final PlayerSubs subs;
        final SeedpipeApi.Prebuffer status;
        final String error;
        /** Play all's or a link's list, or null. */
        final PlayList list;

        Prepared(Uri uri, PlayerSubs subs, SeedpipeApi.Prebuffer status, String error) {
            this(uri, subs, status, error, null);
        }

        Prepared(Uri uri, PlayerSubs subs, SeedpipeApi.Prebuffer status, String error, PlayList list) {
            this.uri = uri;
            this.subs = subs;
            this.status = status;
            this.error = error;
            this.list = list;
        }
    }

    /**
     * Play all's or a link's files for a player that takes a list: in order, links, titles, file
     * names, file indexes and subtitles, and where it starts.
     */
    private static final class PlayList {
        final String hash;
        /** The torrent's, without the episode. */
        final String title;
        final ArrayList<Uri> uris = new ArrayList<>();
        final ArrayList<String> names = new ArrayList<>();
        final ArrayList<String> files = new ArrayList<>();
        final ArrayList<Integer> indexes = new ArrayList<>();
        final ArrayList<PlayerSubs> subs = new ArrayList<>();
        int start;
        /** The files from {@link #start} on as an M3U playlist, for VLC; null without one. */
        Uri playlist;

        PlayList(String hash, String title) {
            this.hash = hash;
            this.title = title;
        }
    }

    /**
     * Play all's list of the files in {@code queue}, starting at file {@code index}: one playback
     * credential for the whole torrent signs every file's stream path from the listing (two
     * requests, however many files). Each is named by its place in {@code all}, as Detail shows it.
     * With {@code playlist}, also the link VLC plays (one more).
     */
    private static PlayList playList(SeedpipeApi client, String hash, String title, List<Video> queue, List<Video> all, int index,
            boolean playlist) throws Exception {
        JSONArray files = client.files(hash);
        var streams = new HashMap<Integer, JSONObject>();
        for (int i = 0; i < files.length(); i++) {
            JSONObject file = files.optJSONObject(i);
            if (file != null && file.optString("stream", "").startsWith("/stream/")) streams.put(file.optInt("index", -1), file);
        }
        String credential = client.torrentCredential(hash);
        PlayList list = new PlayList(hash, title);
        int first = 0;
        for (int i = 0; i < queue.size(); i++) if (queue.get(i).index == index) first = PlayerLists.from(queue.size(), i);
        for (Video video : queue.subList(first, Math.min(queue.size(), first + PlayerLists.MAX))) {
            JSONObject file = streams.get(video.index);
            if (file == null) continue;
            if (video.index == index) list.start = list.uris.size();
            list.uris.add(client.streamUri(file.optString("stream"), credential));
            list.names.add(title + " · " + episode(video, all));
            list.files.add(video.name);
            list.indexes.add(video.index);
            list.subs.add(new PlayerSubs());
        }
        if (list.uris.isEmpty() || list.indexes.get(list.start) != index) throw new java.io.IOException("No stream for the file to play");
        // Subtitles while they fit: the file that starts always, those after it, then those before.
        int room = PlayerLists.MAX_CHARS;
        for (int i = 0; i < list.uris.size(); i++) {
            room -= PlayerLists.FILE_CHARS + list.uris.get(i).toString().length()
                    + Math.max(list.names.get(i).length(), list.files.get(i).length());
        }
        for (int i = 0; i < list.subs.size(); i++) {
            int at = (list.start + i) % list.subs.size();
            PlayerSubs subs = signed(client, subtitles(streams.get(list.indexes.get(at))), credential);
            for (Uri uri : subs.uris) room -= PlayerLists.SUBTITLE_CHARS + uri.toString().length();
            for (String name : subs.names) room -= name.length();
            if (i > 0 && room < 0) break;
            list.subs.set(at, subs);
        }
        if (playlist) list.playlist = client.playlist(hash, credential, list.indexes.subList(list.start, list.indexes.size()));
        return list;
    }

    /** "E02" from a series file name, else "file 2" by its place in {@code all}. */
    private static String episode(Video video, List<Video> all) {
        return Episodes.shortLabel(video.name, all.indexOf(video) + 1);
    }

    /** A file that stopped part-way: resume, start over, or forget the mark. */
    private void chooseStart(String hash, Video video, String title, List<Video> videos) {
        var labels = new ArrayList<String>();
        var actions = new ArrayList<Runnable>();
        if (video.resumable()) {
            labels.add(I18n.f("Resume from %s", video.resumeClock()));
            actions.add(() -> playFile(hash, video, title, true, videos));
        }
        labels.add(I18n.t("Play from the start"));
        actions.add(() -> playFile(hash, video, title, false, videos));
        // Without a place part-way, Mark as unwatched does the same.
        if (!video.watched || video.stopped()) {
            labels.add(I18n.t("Forget where it stopped"));
            actions.add(() -> request(I18n.t("Forgetting…"), () -> {
                api().clearResume(hash, video.index);
                return api().files(hash);
            }, files -> {
                JSONObject torrent = byHash.get(hash);
                if (torrent != null) rerenderDetail(torrent, files);
            }));
        }
        if (video.watched) {
            labels.add(I18n.t("Mark as unwatched"));
            actions.add(() -> request(I18n.t("Saving…"), () -> {
                api().setWatched(hash, video.index, false);
                return api().files(hash);
            }, files -> {
                refreshContinue();
                JSONObject torrent = byHash.get(hash);
                if (torrent != null) rerenderDetail(torrent, files);
            }));
        }
        new AlertDialog.Builder(this).setTitle(video.name)
                .setItems(labels.toArray(new String[0]), (dialog, which) -> actions.get(which).run())
                .setNegativeButton(I18n.t("Cancel"), null).show();
    }

    /** Whether {@code video} is an episode of torrent {@code hash}, a series: {@link StartFile#series}. */
    private boolean series(String hash, List<Video> videos, Video video) {
        JSONObject torrent = byHash.get(hash);
        return StartFile.series(videos, video, torrent != null && "series".equals(torrent.optString("category")));
    }

    /** The file the viewer chose: an episode brings its series ({@link #playAll}), anything else plays alone. */
    private void playFile(String hash, Video video, String title, boolean resume, List<Video> videos) {
        if (series(hash, videos, video)) playAll(hash, video, title, resume, videos);
        else play(hash, video, title, resume);
    }

    /** {@code video} alone. */
    private void play(String hash, Video video, String title, boolean resume) {
        playAll = null;
        playAt(hash, video, title, resume ? video.startMs() : 0, resume ? video.resumeBytes() : 0);
    }

    /**
     * What another app sent: {@code video}, with the torrent's other files ({@code videos}) for a
     * player that takes a list. Others play the one file, and {@link #offerNext} asks for the next.
     */
    private void playLink(String hash, Video video, String title, boolean resume, List<Video> videos) {
        playAll = null;
        int before = generation;
        playAt(hash, video, title, resume ? video.startMs() : 0, resume ? video.resumeBytes() : 0,
                StartFile.list(videos, video), videos);
        fromLink = true;
        if (generation != before) linkRequest = generation;
    }

    /**
     * Play on a link with several episodes or films: asks which of {@code videos}, starting on
     * {@code start}, where the torrent's main button would. One stopped part-way goes on from
     * there. Back returns to the app that sent the link.
     */
    private void chooseVideo(String hash, Video start, String title, List<Video> videos) {
        List<Video> choices = StartFile.choices(videos, start);
        // Files of several seasons may have the same names: their folders tell them apart.
        boolean folders = choices.stream().map(Video::folder).distinct().count() > 1;
        var rows = new ArrayAdapter<Video>(this, 0, choices) {
            @Override public View getView(int position, View old, ViewGroup parent) {
                Video video = choices.get(position);
                LinearLayout row = new LinearLayout(getContext());
                row.setGravity(Gravity.CENTER_VERTICAL);
                row.setPadding(dp(24), dp(10), dp(24), dp(10));
                // Whole, where Detail shortens it: the number of the episode is often in the middle.
                TextView name = bold(label(video.name, 18, TEXT));
                name.setMaxLines(3);
                name.setEllipsize(TextUtils.TruncateAt.END);
                describeFile(row, position + 1, name, video, folders ? video.folder() : "", SOFT);
                return row;
            }
        };
        // Left with Home while the link loaded: opened again, the app stays, as in onStop.
        fromLink = !stopped;
        int id = playId;
        asked = hash;
        holdWhilePlaying();
        AlertDialog dialog = new AlertDialog.Builder(this).setTitle(I18n.f("Choose a file from “%s”", title))
                .setAdapter(rows, (ignored, which) -> {
                    boolean link = fromLink && id == playId;
                    Video video = choices.get(which);
                    playLink(hash, video, title, video.resumable(), videos);
                    fromLink = link;
                })
                .setNegativeButton(I18n.t("Cancel"), (ignored, which) -> returnToSender(id))
                .setOnCancelListener(ignored -> returnToSender(id))
                .create();
        dialog.setOnDismissListener(ignored -> {
            if (videoChoice != dialog) return;
            videoChoice = null;
            asked = null;
            // Else onStop does it, or the request that starts the file.
            if (!fromLink) main.post(this::refitWhenIdle);
        });
        // Only once shown does the list know whether a remote or a finger moves in it. The file
        // before it stays in sight: there is more above.
        dialog.setOnShowListener(ignored -> dialog.getListView().setSelectionFromTop(choices.indexOf(start), dp(56)));
        videoChoice = dialog;
        dialog.show();
    }

    /**
     * Play all, and any episode of a series: {@code video}, then the files of {@code videos} after it
     * that belong to it ({@link StartFile#queue}). Players that take a list ({@link #listed}) get it
     * whole and play it themselves; others (Just Player) get one file per launch, and the next starts as the one
     * before plays to the end (see {@link #offerNext}); stopping part-way ends it.
     */
    private void playAll(String hash, Video video, String title, boolean resume, List<Video> videos) {
        playAll = hash;
        playAllTitle = title;
        playAt(hash, video, title, resume ? video.startMs() : 0, resume ? video.resumeBytes() : 0,
                StartFile.queue(videos, video), videos);
    }

    private void playAt(String hash, Video video, String title, long startMs, long startBytes) {
        playAt(hash, video, title, startMs, startBytes, null, null);
    }

    /**
     * {@code queue}: Play all's or a link's files in order, {@code video} among them, for a player
     * that takes a list, or null; {@code all}: the torrent's, which it is from.
     */
    private void playAt(String hash, Video video, String title, long startMs, long startBytes, List<Video> queue,
            List<Video> all) {
        // A link's own playback sets it again after this ({@link #playLink}).
        endLink();
        int index = video.index;
        String mime = video.mime;
        // One title would name every file of a list, so a list has its own ({@link PlayList#title}).
        String single = Episodes.titled(title, video.name);
        // Before buffering: without a player there is nothing to buffer for.
        List<Player> players = players(new Intent(Intent.ACTION_VIEW).setDataAndType(Uri.parse("http://127.0.0.1/stream"), mime));
        if (players.isEmpty()) players = players(new Intent(Intent.ACTION_VIEW).setDataAndType(Uri.parse("http://127.0.0.1/stream"), anyType(mime)));
        if (players.isEmpty()) {
            showError(noPlayer);
            return;
        }
        // VLC starts a playlist at its beginning only: a resume gets the one file.
        boolean playlist = startMs <= 0 && players.stream().anyMatch(player -> VLC.equals(player.component.getPackageName()));
        int buffer = prebufferSetting();
        request(preparing(startMs), () -> {
            SeedpipeApi client = api();
            PlayList list = queue == null ? null : playList(client, hash, title, queue, all, index, playlist);
            Uri uri = list != null ? list.uris.get(list.start) : client.playback(hash, index);
            PlayerSubs subs = playerSubs(client, hash, video);
            if (buffer == BufferChoice.OFF) return new Prepared(uri, subs, null, null, list);
            try {
                return new Prepared(uri, subs, client.prebuffer(hash, index, buffer, startMs, startBytes), null, list);
            } catch (Exception error) {
                return new Prepared(uri, subs, null, failureText(error), list);
            }
        }, prepared -> {
            pendingList = prepared.list;
            if (buffer == BufferChoice.OFF) {
                // No buffering: start the player now, or once the activity is back.
                Runnable launch = () -> launchPlayer(prepared.uri, prepared.subs, mime, single, hash, index, startMs);
                if (stopped) {
                    pendingLaunch = launch;
                    pendingHash = hash;
                    holdWhilePlaying();
                } else {
                    launch.run();
                }
                return;
            }
            // From the background, show the overlay instead: it launches once the activity is back.
            if (prepared.status != null && prepared.status.ready && !stopped) {
                launchPlayer(prepared.uri, prepared.subs, mime, single, hash, index, startMs);
            } else {
                new Buffering(hash, index, prepared.uri, prepared.subs, mime, single, startMs, startBytes, buffer).show(prepared);
            }
        });
    }

    private static String preparing(long startMs) {
        return startMs > 0 ? I18n.f("Preparing to resume at %s…", clock(startMs)) : I18n.t("Preparing stream…");
    }

    /** Settings > Buffer before play: {@link BufferChoice#AUTO} (the default), 0 (start at once) or seconds. */
    int prebufferSetting() {
        SharedPreferences prefs = getSharedPreferences("player", MODE_PRIVATE);
        return BufferChoice.fromStored(prefs.contains("prebuffer_secs") ? prefs.getInt("prebuffer_secs", 0) : null);
    }

    private void launchPlayer(Uri uri, PlayerSubs subs, String mime, String title, String hash, int index, long startMs) {
        if (stopped) return;
        Intent view = new Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime);
        if (subs != null && !subs.uris.isEmpty()) {
            // MX Player and Just Player: "subs" (Uri[]) and "subs.name", none enabled, so the
            // viewer picks one in the player. VLC takes one, "subtitles_location", and shows it.
            view.putExtra("subs", subs.uris.toArray(new Uri[0]));
            view.putExtra("subs.name", subs.names.toArray(new String[0]));
            view.putExtra("subtitles_location", subs.preferred().toString());
        }
        // Player intent extras: where to start, a title, and to hand back where playback
        // stopped. MX Player, Just Player and VLC read "position"/"title"/"return_result";
        // Vimu reads "startfrom"/"forcename".
        int start = (int) Math.min(Integer.MAX_VALUE, Math.max(0, startMs));
        view.putExtra("title", title);
        view.putExtra("forcename", title);
        view.putExtra("return_result", true);
        if (startMs > 0) {
            view.putExtra("position", start);
            view.putExtra("startfrom", start);
            view.putExtra("from_start", false);
        } else {
            view.putExtra("from_start", true);
        }
        List<Player> players = players(view);
        if (players.isEmpty()) {
            view.setDataAndType(uri, anyType(mime));
            players = players(view);
        }
        if (players.isEmpty()) {
            // Uninstalled while buffering: drop the lease rather than let it hold memory until it lapses.
            cancelLease(hash, index);
            showError(noPlayer);
            return;
        }
        String preferred = preferredPlayer();
        for (Player player : players) {
            if (player.component.flattenToString().equals(preferred)) {
                startPlayer(view, player, hash, index);
                return;
            }
        }
        if (players.size() == 1) {
            startPlayer(view, players.get(0), hash, index);
            return;
        }
        choosePlayer(view, players, hash, index);
    }

    private final String noPlayer = I18n.t("No installed app can play this. Install a player such as VLC, then try again.");

    /** "audio/*" for an audio type, else "video/*": what most players register for. */
    private static String anyType(String mime) {
        return mime.startsWith("audio/") ? "audio/*" : "video/*";
    }

    /** An installed app that plays the stream. */
    static final class Player {
        final android.content.ComponentName component;
        final String name;

        Player(android.content.ComponentName component, String name) {
            this.component = component;
            this.name = name;
        }
    }

    /** Android TV's placeholder ("None"): it claims video/* but only says it is unsupported. */
    private static final java.util.Set<String> NOT_PLAYERS = java.util.Set.of("com.android.tv.frameworkpackagestubs");

    /**
     * Players for `view`, one per app, by name. MATCH_ALL: players that take any http link
     * (Vimu, VLC, Just Player) count as browsers to Android, which otherwise lists only the
     * default browser among them once one is set (Opera, say), and so drops every such player.
     */
    List<Player> players(Intent view) {
        var pm = getPackageManager();
        var out = new ArrayList<Player>();
        var seen = new java.util.HashSet<String>();
        int flags = android.content.pm.PackageManager.MATCH_DEFAULT_ONLY | android.content.pm.PackageManager.MATCH_ALL;
        for (var info : pm.queryIntentActivities(view, flags)) {
            var activity = info.activityInfo;
            if (activity == null || getPackageName().equals(activity.packageName)
                    || NOT_PLAYERS.contains(activity.packageName) || !seen.add(activity.packageName)) continue;
            out.add(new Player(new android.content.ComponentName(activity.packageName, activity.name),
                    String.valueOf(info.loadLabel(pm))));
        }
        out.sort(Comparator.comparing(p -> p.name, String.CASE_INSENSITIVE_ORDER));
        return out;
    }

    /** The saved default player ("package/activity"), or null to ask every time. */
    String preferredPlayer() {
        return getSharedPreferences("player", MODE_PRIVATE).getString("component", null);
    }

    void setPreferredPlayer(Player player) {
        var edit = getSharedPreferences("player", MODE_PRIVATE).edit();
        if (player == null) edit.remove("component").remove("name");
        else edit.putString("component", player.component.flattenToString()).putString("name", player.name);
        edit.apply();
    }

    /** "Ask every time", or the default player's name. */
    String preferredPlayerName() {
        var prefs = getSharedPreferences("player", MODE_PRIVATE);
        return prefs.getString("component", null) == null ? I18n.t("Ask every time") : prefs.getString("name", I18n.t("Saved player"));
    }

    /**
     * Our own chooser: a press on a player starts it. The default is set in Settings. Back returns
     * to the app that sent the link, if one did.
     */
    private void choosePlayer(Intent view, List<Player> players, String hash, int index) {
        String[] names = new String[players.size()];
        for (int i = 0; i < names.length; i++) names[i] = players.get(i).name;
        int id = playId;
        // No player: drop the prebuffer lease rather than let it hold memory until it lapses.
        Runnable none = () -> {
            cancelLease(hash, index);
            returnToSender(id);
        };
        AlertDialog dialog = new AlertDialog.Builder(this).setTitle(I18n.t("Play with"))
                .setItems(names, (ignored, which) -> startPlayer(view, players.get(which), hash, index))
                .setNegativeButton(I18n.t("Cancel"), (ignored, which) -> none.run())
                .setOnCancelListener(ignored -> none.run())
                .setOnDismissListener(ignored -> asked = null)
                .create();
        asked = hash;
        holdWhilePlaying();
        dialog.show();
    }

    /** Best-effort DELETE of a prebuffer lease, on the poller so it follows any queued lease POST. */
    private void cancelLease(String hash, int index) {
        try {
            poller.execute(() -> {
                SeedpipeApi client = RemoteServer.client();
                if (client == null) return;
                try {
                    client.cancelPrebuffer(hash, index);
                } catch (Exception error) {
                    Log.w(TAG, "Prebuffer lease cancel failed", error);
                    // The lease lapses on its own.
                }
            });
        } catch (RejectedExecutionException closing) {
            // The activity is closing; the lease lapses on its own.
        }
    }

    /** Vimu (net.gtvbox.videoplayer, also its HD and older builds). */
    private static final String VIMU = "net.gtvbox.";
    /** MX Player, free and Pro. */
    private static final String MX = "com.mxtech.videoplayer";
    /** DDD Video Player. */
    private static final String DDD = "top.rootu.dddplayer";
    /** DDD Player Plus, a fork of it that takes the same list. */
    private static final String DDD_PLUS = "io.github.edembey.dddplayer";
    /** Just+ Player (Just Player, com.brouken.player, takes no list). */
    private static final String JUST_PLUS = "com.justplus.player";
    /** Just+ 2.1.1, the first that takes a list (2.22.2 is 2022002). */
    private static final long JUST_PLUS_LISTS = 2001001;
    /** UPlayer and UPlayer Beta, the players on Ugoos boxes. */
    private static final String UPLAYER = "com.uapplication.uplayer";

    /**
     * Vimu with Play all's list (vimu.tv/player-api, as Lampa sends it): the file list type,
     * "asusfilelist"/"asusnamelist", and "startindex" from 7.99 on (before, the list starts at
     * the file to play). Null when this Vimu takes no list: then it plays one file at a time.
     */
    private Intent vimuList(Intent launch, String pkg, PlayList list) {
        Intent vimu = new Intent(launch).setComponent(null).setPackage(pkg)
                .setDataAndType(list.uris.get(list.start), "application/vnd.gtvbox.filelist");
        long version = versionOf(pkg);
        if (version < 0) return null;
        int from = version >= 799 ? 0 : list.start;
        var urls = new ArrayList<String>();
        for (int i = from; i < list.uris.size(); i++) urls.add(list.uris.get(i).toString());
        vimu.putStringArrayListExtra("asusfilelist", urls);
        vimu.putStringArrayListExtra("asusnamelist", new ArrayList<>(list.names.subList(from, list.names.size())));
        if (from == 0) vimu.putExtra("startindex", list.start);
        // One title would name every file of the list.
        vimu.removeExtra("forcename");
        return getPackageManager().resolveActivity(vimu, 0) != null ? vimu : null;
    }

    /** The version code of an installed app, or -1. */
    private long versionOf(String pkg) {
        try {
            var info = getPackageManager().getPackageInfo(pkg, 0);
            return Build.VERSION.SDK_INT >= Build.VERSION_CODES.P ? info.getLongVersionCode() : info.versionCode;
        } catch (android.content.pm.PackageManager.NameNotFoundException gone) {
            return -1;
        }
    }

    /**
     * MX Player with Play all's list (its intent API, as Lampa sends it): "video_list" holds every
     * file, and playback starts at the data, the file to play, with its position.
     */
    private static Intent mxList(Intent launch, PlayList list) {
        return new Intent(launch)
                .putExtra("video_list", list.uris.toArray(new Uri[0]))
                .putExtra("video_list.name", list.names.toArray(new String[0]))
                .putExtra("video_list_is_explicit", true);
    }

    /** DDD Video Player: MX Player's list, with every file's subtitles ("uris" and "names"). */
    private static Intent dddList(Intent launch, PlayList list) {
        var subtitles = new ArrayList<Bundle>();
        for (PlayerSubs subs : list.subs) {
            Bundle bundle = new Bundle();
            bundle.putParcelableArray("uris", subs.uris.toArray(new Uri[0]));
            bundle.putStringArray("names", subs.names.toArray(new String[0]));
            subtitles.add(bundle);
        }
        return mxList(launch, list).putExtra("start_index", list.start).putParcelableArrayListExtra("video_list.subtitles", subtitles);
    }

    /** Just+ Player's "playlist" (its docs/PLAYLIST_API.md). */
    private static Intent justPlusList(Intent launch, PlayList list) {
        Bundle[] items = new Bundle[list.uris.size()];
        for (int i = 0; i < items.length; i++) {
            Bundle item = new Bundle();
            item.putString("uri", list.uris.get(i).toString());
            String file = list.files.get(i);
            int[] episode = Episodes.seasonEpisode(file);
            if (episode != null) {
                item.putInt("season", episode[0]);
                item.putInt("episode", episode[1]);
            } else {
                item.putString("episode_title", Episodes.which(file, items.length));
            }
            // The list has its own pictures: the launch's is for a single file.
            if (launch.hasExtra("thumbnail")) item.putString("thumbnail", launch.getStringExtra("thumbnail"));
            PlayerSubs subs = list.subs.get(i);
            if (!subs.uris.isEmpty()) {
                Bundle[] subtitles = new Bundle[subs.uris.size()];
                for (int j = 0; j < subtitles.length; j++) {
                    subtitles[j] = new Bundle();
                    subtitles[j].putString("uri", subs.uris.get(j).toString());
                    subtitles[j].putString("label", subs.names.get(j));
                    if (subs.langs.get(j) != null) subtitles[j].putString("language", subs.langs.get(j));
                }
                item.putParcelableArray("subtitles", subtitles);
            }
            items[i] = item;
        }
        int position = launch.getIntExtra("position", 0);
        if (position > 0) items[list.start].putLong("position_ms", position);
        Bundle playlist = new Bundle();
        playlist.putString("title", launch.getStringExtra("title"));
        playlist.putInt("start_index", list.start);
        // Resume or start over was chosen here already.
        playlist.putBoolean("ask_resume", false);
        playlist.putParcelableArray("items", items);
        return new Intent(launch).putExtra("playlist", playlist);
    }

    /**
     * UPlayer's list: links, names and the place of the file to play. It takes a position ("resume")
     * only for a list in groups, made for one video in several qualities (0.4.36 and 0.6.26), so a
     * resume sends the files as a single group. "resumeOption" 1 starts at that position and 2 at the
     * beginning; without it UPlayer goes by its own history. It keeps that under "playlistTitle" for
     * groups and under the video's name otherwise, in another format, and crashes on the wrong one:
     * so the title is one no video has (it is not shown).
     */
    private static Intent uplayerList(Intent launch, PlayList list) {
        var urls = new ArrayList<String>();
        for (Uri uri : list.uris) urls.add(uri.toString());
        Intent uplayer = new Intent(launch)
                .putStringArrayListExtra("titleList", list.names)
                .putExtra("playlistTitle", "Seedpipe " + list.hash)
                .putExtra("playlistPosition", list.start);
        long position = launch.getIntExtra("position", 0);
        if (position <= 0) return uplayer.putStringArrayListExtra("videoList", urls).putExtra("resumeOption", 2);
        // A group's links are in the extra it names; the name shows in the player's menu of qualities.
        String group = "Seedpipe";
        return uplayer.putStringArrayListExtra("videoGroupList", new ArrayList<>(List.of(group)))
                .putStringArrayListExtra(group, urls)
                .putExtra("groupPosition", 0)
                .putExtra("resume", position)
                .putExtra("resumeOption", 1);
    }

    /** What {@code launch} takes on its way to the player, in bytes. */
    private static int size(Intent launch) {
        Parcel parcel = Parcel.obtain();
        try {
            launch.writeToParcel(parcel, 0);
            return parcel.dataSize();
        } finally {
            parcel.recycle();
        }
    }

    /** {@code launch} with the list for player {@code pkg}, or null when it plays one file at a time. */
    private Intent listed(Intent launch, String pkg, PlayList list) {
        if (pkg.startsWith(VIMU)) return vimuList(launch, pkg, list);
        if (pkg.startsWith(MX)) return mxList(launch, list);
        if (pkg.equals(DDD) || pkg.equals(DDD_PLUS)) return dddList(launch, list);
        if (pkg.equals(JUST_PLUS)) return versionOf(pkg) >= JUST_PLUS_LISTS ? justPlusList(launch, list) : null;
        if (pkg.startsWith(UPLAYER)) return uplayerList(launch, list);
        // VLC opens the playlist like a video, which also lets it load the first file's subtitles.
        if (pkg.equals(VLC) && list.playlist != null) return new Intent(launch).setDataAndType(list.playlist, launch.getType());
        return null;
    }

    /** The file index in a stream link of torrent {@code hash} ({@code /stream/{hash}/{index}/...}), or -1. */
    static int streamIndex(Uri uri, String hash) {
        if (uri == null) return -1;
        List<String> parts = uri.getPathSegments();
        if (parts.size() < 3 || !"stream".equals(parts.get(0)) || !hash.equalsIgnoreCase(parts.get(1))) return -1;
        try {
            return Integer.parseInt(parts.get(2));
        } catch (NumberFormatException notIndex) {
            return -1;
        }
    }

    /** VLC's launcher activity only forwards to its player in a new task and finishes at once. */
    private static final String VLC = "org.videolan.vlc";

    private void startPlayer(Intent view, Player player, String hash, int index) {
        if (stopped) return;
        Intent launch = new Intent(view).setComponent(player.component);
        boolean vlc = VLC.equals(player.component.getPackageName());
        // VLC does not say when it closes, and coming back from it looks like opening Seedpipe:
        // nothing returns to the sender then, so the library leaves as VLC opens (onStop).
        stepsAside = vlc && fromLink;
        if (vlc) fromLink = false;
        if (JUST_PLUS.equals(player.component.getPackageName())) {
            // Its list of episodes shows it (2.22.2 shows none for a single file). The player loads it
            // itself, so from the mirror where TMDB is blocked.
            JSONObject torrent = byHash.get(hash);
            String poster = torrent == null ? null : posters.shownUrl(str(torrent, "poster_url"));
            if (poster != null) launch.putExtra("thumbnail", poster);
        }
        if (vlc) {
            // VLC's player is single-task: started for a result from another app, Android
            // answers at once, Seedpipe comes back over it and VLC stops. So start it
            // plainly (no result: the engine's byte offset marks the place, and the
            // server turns it into a time with the file's container duration) with the
            // position as the long VLC reads: VideoPlayerActivity.loadMedia takes
            // extras.getLong(PLAY_EXTRA_START_TIME) ("position", ms), falling back to getInt.
            long start = view.getIntExtra("position", 0);
            launch.removeExtra("position");
            launch.removeExtra("return_result");
            if (start > 0) launch.putExtra("position", start);
            // In its own task: started inside Seedpipe's task, VLC's launcher re-starts the
            // player from the background, Seedpipe stays in front and VLC pauses the stream.
            launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        }
        // Play all's list, for the players that take one.
        PlayList list = pendingList;
        pendingList = null;
        Intent listed = null;
        if (list != null && list.hash.equals(hash) && list.indexes.get(list.start) == index) {
            String pkg = player.component.getPackageName();
            Intent whole = new Intent(launch).putExtra("title", list.title).putExtra("forcename", list.title);
            listed = listed(whole, pkg, list);
            // The poster is in every item of a list, on top of what playList counted: leave it out
            // rather than the list.
            if (listed != null && launch.hasExtra("thumbnail") && size(listed) > PlayerLists.MAX_BYTES) {
                Intent bare = new Intent(whole);
                bare.removeExtra("thumbnail");
                listed = listed(bare, pkg, list);
            }
            // Too much for Android to deliver (hundreds of long names): one file at a time.
            if (listed != null && size(listed) > PlayerLists.MAX_BYTES) listed = null;
        }
        if (listed != null) {
            launch = listed;
            // The player goes through the list itself: no launches from here.
            playAll = null;
        }
        try {
            playingLast = listed != null ? list.indexes.get(list.indexes.size() - 1) : -1;
            playing = vlc ? null : hash + ":" + index;
            playedWithoutResult = vlc ? hash : null;
            playedFileWithoutResult = vlc ? index : -1;
            playedList = vlc && listed != null
                    ? list.indexes.subList(list.start, list.indexes.size()).stream().mapToInt(Integer::intValue).toArray() : null;
            SeedpipeApi client = RemoteServer.client();
            // A few seconds back, for a step of the server's clock before the engine's mark.
            playedSince = client == null ? 0 : client.now() - 5;
            settling = SystemClock.uptimeMillis() + SETTLE_MS;
            if (vlc) startActivity(launch);
            else startActivityForResult(launch, PLAYER);
            holdWhilePlaying();
            // The service tells, in its notification, when this stream is too slow.
            SeedpipeService.watchStreams();
        } catch (ActivityNotFoundException | SecurityException error) {
            playing = null;
            playingLast = -1;
            playedWithoutResult = null;
            playedList = null;
            stepsAside = false;
            cancelLease(hash, index);
            // A default that disappeared or refuses: forget it and ask next time.
            if (player.component.flattenToString().equals(preferredPlayer())) setPreferredPlayer(null);
            showError(I18n.f("Could not open %s.", player.name));
        }
    }

    /**
     * The full-screen buffering overlay shown before the player starts. It polls the prebuffer
     * once a second on the worker (bypassing the busy-guarded {@link #request}), starts the
     * player once the target is buffered, and drops the server-side lease when the user cancels.
     * Polling pauses while the activity is stopped (so the lease is not renewed from the
     * background) and resumes with a POST, which restores a lapsed lease, on the next onStart;
     * a "ready" answer that arrives while stopped launches the player only after that POST.
     */
    private final class Buffering {
        private final String hash;
        private final int index;
        private final Uri uri;
        private final PlayerSubs subs;
        private final String mime;
        private final String title;
        private final long startMs;
        private final long startBytes;
        /** A {@link BufferChoice}: Auto or seconds, re-sent with each lease POST. */
        private final int buffer;
        private final Runnable poll = this::poll;
        private Stats stats;
        private View view;
        private View content;
        private View previous;
        private ProgressBar progress;
        private TextView amount;
        private TextView target;
        private TextView rate;
        private TextView warning;
        private View warningBox;
        private TextView footer;
        private Button whenReady;
        private Button now;
        private Button cancelButton;
        private boolean done;
        private boolean inFlight;
        private boolean sampling;
        /** Polls until the next {@link #sample}. */
        private int untilSample;
        /** The prebuffer session last heard of, or -1: its stream is the one to show the numbers of. */
        private long session = -1;
        /** The Seedpipe service stopped: there is no server for the stream URL any more. */
        private boolean serviceGone;
        /** After a failed poll or a pause, ask again with POST, which also restores a lapsed lease. */
        private boolean restart;

        Buffering(String hash, int index, Uri uri, PlayerSubs subs, String mime, String title, long startMs, long startBytes,
                int buffer) {
            this.buffer = buffer;
            this.hash = hash;
            this.index = index;
            this.uri = uri;
            this.subs = subs;
            this.mime = mime;
            this.title = title;
            this.startMs = startMs;
            this.startBytes = startBytes;
        }

        void show(Prepared prepared) {
            view = build();
            buffering = this;
            holdWhilePlaying();
            // "Play when ready" takes focus, so a stray OK press never skips buffering.
            previous = openOverlay(view, whenReady);
            if (prepared.status != null) update(prepared.status);
            else failed(prepared.error);
            if (stopped) pause();
            schedule();
        }

        private View build() {
            FrameLayout screen = new FrameLayout(LibraryActivity.this);
            screen.setBackgroundColor(blend(BACKGROUND, tint(hash), 0.22f));
            screen.setClickable(true);
            LinearLayout content = column();
            content.setGravity(Gravity.CENTER_HORIZONTAL);
            content.setClipChildren(false);
            content.addView(caps(label(startMs > 0 ? I18n.f("Resuming at %s", clock(startMs)) : I18n.t("Getting ready"), 15, SOFT)));
            TextView heading = bold(label(title, 34, TEXT));
            heading.setGravity(Gravity.CENTER);
            heading.setMaxLines(2);
            heading.setEllipsize(TextUtils.TruncateAt.END);
            content.addView(heading, margins(-2, -2, 0, dp(10), 0, 0));

            progress = new ProgressBar(LibraryActivity.this, null, android.R.attr.progressBarStyleHorizontal);
            progress.setMax(100);
            progress.setFocusable(false);
            progress.setContentDescription(I18n.t("Buffering progress"));
            GradientDrawable fill = round(ACCENT, 5);
            Drawable track = round(0x26ffffff, 5);
            LayerDrawable bar = new LayerDrawable(new Drawable[]{track, new ClipDrawable(fill, Gravity.START, ClipDrawable.HORIZONTAL)});
            bar.setId(0, android.R.id.background);
            bar.setId(1, android.R.id.progress);
            progress.setProgressDrawable(bar);
            content.addView(progress, margins(-1, dp(10), 0, dp(24), 0, 0));

            amount = bold(label(I18n.t("Starting…"), 18, TEXT));
            target = label("", 16, SOFT);
            LinearLayout numbers = tv ? new LinearLayout(LibraryActivity.this) : new Pair(amount, target);
            if (tv) {
                numbers.addView(amount, new LinearLayout.LayoutParams(0, -2, 1));
                numbers.addView(target);
            }
            content.addView(numbers, margins(-1, -2, 0, dp(10), 0, 0));
            rate = label("", 15, MUTED);
            content.addView(rate, margins(-1, -2, 0, dp(2), 0, 0));
            stats = new Stats();
            content.addView(stats.view, margins(-1, -2, 0, dp(16), 0, 0));

            LinearLayout box = new LinearLayout(LibraryActivity.this);
            box.setGravity(Gravity.CENTER_VERTICAL);
            GradientDrawable boxShape = round(0x29f0a43a, 12);
            boxShape.setStroke(dp(1), 0x80f0a43a);
            box.setBackground(boxShape);
            box.setPadding(dp(16), dp(10), dp(16), dp(10));
            box.addView(bold(label("!", 20, WARNING_SOFT)), margins(-2, -2, 0, 0, dp(12), 0));
            warning = label("", 17, TEXT);
            warning.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            box.addView(warning, new LinearLayout.LayoutParams(0, -2, 1));
            box.setVisibility(View.GONE);
            warningBox = box;
            content.addView(box, margins(-1, -2, 0, dp(16), 0, 0));

            ButtonRows actions = new ButtonRows(LibraryActivity.this, dp(12), dp(48));
            whenReady = button(I18n.t("Play when ready"), PRIMARY,
                    () -> whenReady.announceForAccessibility(I18n.t("Opens automatically at 100%")));
            now = button(I18n.t("Play now"), SECONDARY, this::launch);
            cancelButton = button(I18n.t("Cancel"), SECONDARY, this::cancel);
            actions.add(whenReady);
            actions.add(now);
            actions.add(cancelButton);
            content.addView(actions, margins(-2, -2, 0, dp(22), 0, 0));
            footer = label(I18n.t("Opens in your player automatically at 100%."), 15, MUTED);
            content.addView(footer, margins(-2, -2, 0, dp(14), 0, 0));

            FrameLayout.LayoutParams centre = new FrameLayout.LayoutParams(dp(640), -2, Gravity.CENTER);
            screen.addView(content, centre);
            this.content = content;
            if (!tv) fit();
            return screen;
        }

        /** On a phone or tablet, as it is turned: no wider than the window. */
        void fit() {
            content.getLayoutParams().width = Math.min(dp(640), windowSize(LibraryActivity.this)[0] - 2 * dp(20));
            content.requestLayout();
        }

        private void schedule() {
            if (!done && !stopped && !serviceGone) main.postDelayed(poll, BUFFER_POLL_MS);
        }

        /** onStop: stop renewing the lease; the next onStart re-POSTs. */
        void pause() {
            main.removeCallbacks(poll);
            restart = true;
        }

        /** onStart: poll again at once (an in-flight answer reschedules on its own). */
        void resume() {
            if (done || serviceGone) return;
            main.removeCallbacks(poll);
            main.post(poll);
        }

        private void poll() {
            if (done || inFlight || stopped || serviceGone) return;
            SeedpipeApi client = RemoteServer.client();
            if (client == null) {
                stoppedService();
                return;
            }
            inFlight = true;
            boolean post = restart;
            try {
                poller.execute(() -> {
                    SeedpipeApi.Prebuffer status = null;
                    String error = null;
                    try {
                        status = post ? null : client.prebufferStatus(hash, index);
                    } catch (SeedpipeApi.Refused ended) {
                        // Gone when another viewer's player started inside it: open one again at once.
                        if (ended.status != 404) error = failureText(ended);
                    } catch (Exception failure) {
                        error = failureText(failure);
                    }
                    try {
                        if (status == null && error == null) status = client.prebuffer(hash, index, buffer, startMs, startBytes);
                    } catch (Exception failure) {
                        error = failureText(failure);
                    }
                    SeedpipeApi.Prebuffer answer = status;
                    String problem = error;
                    main.post(() -> {
                        inFlight = false;
                        if (done || isDestroyed()) return;
                        if (RemoteServer.client() == null) stoppedService();
                        else if (answer != null) update(answer);
                        else failed(problem);
                        // Ready started the player: nobody reads the numbers any more.
                        if (done) return;
                        sample(client);
                        schedule();
                    });
                });
            } catch (RejectedExecutionException closing) {
                inFlight = false;
            }
        }

        /**
         * Every second poll, the numbers under the progress, one request at a time. They are extra:
         * a slow or failed answer never holds up the next poll, so the player starts once ready.
         */
        private void sample(SeedpipeApi client) {
            if (sampling || stopped || serviceGone || untilSample-- > 0) return;
            untilSample = 1;
            sampling = true;
            long own = session;
            try {
                sampler.execute(() -> {
                    JSONObject telemetry = null;
                    try {
                        telemetry = client.torrentStatus(hash);
                    } catch (Exception error) {
                        Log.d(TAG, "Buffering stats poll failed", error);
                    }
                    JSONObject live = telemetry;
                    main.post(() -> {
                        sampling = false;
                        if (live != null && !done && !isDestroyed()) stats.update(live, SeedpipeApi.stream(live, own));
                    });
                });
            } catch (RejectedExecutionException closing) {
                sampling = false;
            }
        }

        private void update(SeedpipeApi.Prebuffer status) {
            restart = false;
            session = status.session;
            if (status.ready && !stopped) {
                launch();
                return;
            }
            // Ready while stopped: onStart re-POSTs, and that answer launches the player.
            if (stopped) restart = true;
            progress.setProgress(status.percent);
            amount.setText(status.percent + "%" + (status.etaMillis >= 0
                    ? "  ·  " + I18n.f("about %d s left", Math.max(1, (status.etaMillis + 999) / 1000)) : ""));
            String held = "";
            if (status.memoryLimited && status.neededBytesPerSec > 0) {
                // The cache cannot grow to hold all the seconds asked: say what it holds.
                held = "  ·  " + I18n.f("memory holds %d s of %d s",
                        status.targetBytes / status.neededBytesPerSec,
                        (status.askedBytes + status.neededBytesPerSec - 1) / status.neededBytesPerSec);
            }
            String auto = BufferChoice.autoStatus(status.auto, status.seconds);
            target.setText((auto.isEmpty() ? "" : auto + "  ·  ")
                    + I18n.f("%s of %s", size(status.readyBytes), size(status.targetBytes)) + held);
            String download = rate(status.downloadBytesPerSec);
            rate.setText(status.neededBytesPerSec > 0 ? download + "  ·  " + I18n.f("needs %s/s", size(status.neededBytesPerSec))
                    : download);
            setWarning(!status.tooSlow() ? "" : status.neededBytesPerSec > 0
                    ? I18n.f("Connection is slower than the video needs (%s/s of %s/s). Expect pauses.",
                    size(status.downloadBytesPerSec), size(status.neededBytesPerSec))
                    : tooSlowText);
        }

        private void failed(String problem) {
            restart = true;
            setWarning((problem == null ? I18n.t("Buffering failed.") : problem) + " " + I18n.t("Select Play now to start anyway."));
        }

        private void setWarning(String text) {
            warning.setText(text);
            warningBox.setVisibility(text.isEmpty() ? View.GONE : View.VISIBLE);
        }

        /** The service is gone: stop polling for good and leave only Close. */
        private void stoppedService() {
            serviceGone = true;
            main.removeCallbacks(poll);
            setWarning(I18n.t("Seedpipe is stopped."));
            cancelButton.setText(I18n.t("Close"));
            cancelButton.requestFocus();
            whenReady.setVisibility(View.GONE);
            now.setVisibility(View.GONE);
            footer.setVisibility(View.GONE);
        }

        private void launch() {
            if (done || stopped || serviceGone) return;
            close();
            launchPlayer(uri, subs, mime, title, hash, index, startMs);
        }

        /** Cancel, Close or Back. */
        void cancel() {
            if (done) return;
            playAll = null; // Play all ends with the file it was about to play.
            close();
            returnToSender(playId);
            try {
                // On the poller, after any lease POST still queued there, so the
                // DELETE cannot overtake it and leave a lease nobody cancels.
                poller.execute(this::cancelOnServer);
            } catch (RejectedExecutionException closing) {
                // The activity is closing; the lease lapses on its own.
            }
        }

        /** Stops polling and removes the overlay; safe to call more than once. */
        void close() {
            if (done) return;
            done = true;
            main.removeCallbacks(poll);
            if (buffering == this) buffering = null;
            closeOverlay(view, previous);
            refitSoon();
        }

        /** Best-effort DELETE of the lease, off the main thread. */
        void cancelOnServer() {
            SeedpipeApi client = RemoteServer.client();
            if (client == null) return;
            try {
                client.cancelPrebuffer(hash, index);
            } catch (Exception error) {
                Log.w(TAG, "Prebuffer lease cancel failed", error);
                // The lease lapses on its own.
            }
        }
    }

    // ---------------------------------------------------------------- Live stats

    /**
     * A grid of live numbers for one torrent and (when it streams) one file, from
     * {@code GET /api/v1/torrents/{hash}/status}: speed, peers, buffer and health.
     */
    private final class Stats {
        final LinearLayout view = column();
        private final HashMap<String, TextView> values = new HashMap<>();
        private static final String[] NAMES = {"Download", "Video needs", "Buffered ahead", "Peers",
                "Seeders", "Sending to you", "Finding peers", "Failed connections", "Downloaded", "Health"};

        Stats() {
            view.setBackground(round(SURFACE, 12));
            view.setPadding(dp(16), dp(10), dp(16), dp(12));
            LinearLayout row = null;
            for (int i = 0; i < NAMES.length; i++) {
                if (i % 2 == 0) {
                    row = new LinearLayout(LibraryActivity.this);
                    view.addView(row, margins(-1, -2, 0, i == 0 ? 0 : dp(6), 0, 0));
                }
                TextView value = bold(label("–", 15, TEXT));
                values.put(NAMES[i], value);
                row.addView(new Pair(label(I18n.t(NAMES[i]), 15, MUTED), value),
                        margins(0, -2, i % 2 == 0 ? 0 : dp(24), 0, 0, 0, 1));
            }
            view.setContentDescription(I18n.t("Streaming statistics"));
        }

        /** Fill in from a torrent status and, of its streams, the one to describe (null: none). */
        void update(JSONObject status, JSONObject stream) {
            JSONObject peers = orEmpty(status.optJSONObject("peers"));
            JSONObject transfer = orEmpty(status.optJSONObject("transfer"));
            set("Download", rate(transfer.optLong("download_bytes_per_sec")));
            set("Peers", I18n.f("%d of %d", peers.optInt("connected"), peers.optInt("target")));
            set("Sending to you", String.valueOf(peers.optInt("unchoked")));
            set("Seeders", String.valueOf(peers.optInt("seeders")));
            set("Finding peers", finding(peers.optInt("known"), peers.optInt("dials_in_flight")));
            set("Failed connections", failedDials(status.optJSONObject("dial_results")));
            set("Downloaded", size(transfer.optLong("downloaded_bytes")));
            if (stream == null) {
                set("Video needs", "–");
                set("Buffered ahead", "–");
                set("Health", I18n.t("Not streaming"));
                values.get("Health").setTextColor(TEXT);
                return;
            }
            long needed = stream.isNull("needed_bytes_per_sec") ? -1 : stream.optLong("needed_bytes_per_sec", -1);
            set("Video needs", needed > 0 ? rate(needed) : "–");
            double ahead = stream.optDouble("buffer_seconds", -1);
            set("Buffered ahead", ahead >= 0 ? I18n.f("%.0f s · %s", ahead,
                    size(stream.optLong("buffer_ready_bytes"))) : "–");
            String health = stream.optString("health");
            set("Health", switch (health) {
                case "ok" -> I18n.t("Smooth");
                case "marginal" -> I18n.t("Marginal");
                case SeedpipeApi.TOO_SLOW -> I18n.t("Too slow");
                default -> I18n.t("Measuring…");
            });
            TextView healthValue = values.get("Health");
            healthValue.setTextColor("ok".equals(health) ? OK_SOFT
                    : SeedpipeApi.TOO_SLOW.equals(health) || "marginal".equals(health) ? WARNING_SOFT : TEXT);
        }

        private String finding(int known, int dialing) {
            if (known == 0) return dialing > 0 ? I18n.f("%d dialing", dialing) : I18n.t("idle");
            return dialing > 0 ? I18n.f("%d known, %d dialing", known, dialing) : I18n.f("%d known", known);
        }

        private void set(String name, String text) {
            values.get(name).setText(text);
        }
    }

    /**
     * A label with its value at the end of the line, or, when both do not fit (a narrow
     * screen, a long translation), the value under the label. Else the value took the width
     * and squeezed the label to a letter per line.
     */
    private final class Pair extends LinearLayout {
        private final TextView name;
        private final TextView value;

        Pair(TextView name, TextView value) {
            super(LibraryActivity.this);
            this.name = name;
            this.value = value;
            addView(name);
            addView(value);
        }

        @Override
        protected void onMeasure(int widthSpec, int heightSpec) {
            int width = MeasureSpec.getSize(widthSpec);
            int unbounded = MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED);
            // With a set width a new text does not ask for layout: the old text's size would be kept.
            name.forceLayout();
            name.measure(unbounded, unbounded);
            value.measure(unbounded, unbounded);
            boolean fits = MeasureSpec.getMode(widthSpec) == MeasureSpec.UNSPECIFIED
                    || name.getMeasuredWidth() + dp(8) + value.getMeasuredWidth() <= width;
            // Changed in place: new layout params here would ask for another layout pass. The
            // value stays wrap_content either way, so a new text lays the pair out again.
            setOrientation(fits ? HORIZONTAL : VERTICAL);
            LayoutParams forName = (LayoutParams) name.getLayoutParams();
            forName.width = fits ? 0 : LayoutParams.MATCH_PARENT;
            forName.weight = fits ? 1 : 0;
            ((LayoutParams) value.getLayoutParams()).setMarginStart(fits ? dp(8) : 0);
            super.onMeasure(widthSpec, heightSpec);
        }
    }

    /** "38 of 41 · no answer": how many connection attempts failed, and how most of them did. */
    static String failedDials(JSONObject results) {
        if (results == null) return "–";
        int total = 0, failed = 0;
        int[] counts = new int[4];
        for (var names = results.keys(); names.hasNext(); ) {
            String name = names.next();
            int n = results.optInt(name);
            total += n;
            if (name.equals("ok")) continue;
            failed += n;
            counts[switch (name) {
                case "timeout" -> 0;
                case "refused" -> 1;
                case "reset", "handshake_failed", "closed_early" -> 2;
                default -> 3;
            }] += n;
        }
        if (total == 0) return "–";
        String share = I18n.f("%d of %d", failed, total);
        if (failed == 0) return share;
        int most = 0;
        for (int i = 1; i < counts.length; i++) if (counts[i] > counts[most]) most = i;
        return share + " · " + I18n.t(switch (most) {
            case 0 -> "no answer";
            case 1 -> "refused";
            case 2 -> "hung up";
            default -> "unreachable";
        });
    }

    private static final long DETAIL_STATS_MS = 2000;

    /**
     * While Detail shows a loaded torrent, poll its stats every two seconds. Under an overlay
     * (buffering polls the same status itself) it only waits. A stored torrent has nothing live
     * to show, so polling stops; onStart, closing an overlay (a Play may have loaded the torrent)
     * and a listing that shows it loaded ({@link #updateDetail}) start it again.
     */
    private void pollDetailStats() {
        main.removeCallbacks(detailStats);
        String hash = detailHash;
        LinearLayout box = detailStatsBox;
        if (stopped || detailPolling || hash == null || box == null || detail.getVisibility() != View.VISIBLE) return;
        if (overlay != null) {
            main.postDelayed(detailStats, DETAIL_STATS_MS);
            return;
        }
        SeedpipeApi client = RemoteServer.client();
        if (client == null) return;
        detailPolling = true;
        try {
            poller.execute(() -> {
                JSONObject status = null;
                try {
                    status = client.torrentStatus(hash);
                } catch (Exception error) {
                    Log.d(TAG, "Torrent status poll failed", error);
                    // Keep the last numbers; the next tick tries again.
                }
                JSONObject live = status;
                main.post(() -> {
                    detailPolling = false;
                    if (!hash.equals(detailHash) || box != detailStatsBox) {
                        // Detail changed meanwhile; its own poll was skipped while this one ran.
                        main.post(detailStats);
                        return;
                    }
                    if (live != null && "stored".equals(live.optString("state"))) {
                        box.setVisibility(View.GONE);
                        return;
                    }
                    if (live != null) {
                        Stats stats = (Stats) box.getTag();
                        JSONArray streams = live.optJSONArray("streams");
                        stats.update(live, streams == null ? null : streams.optJSONObject(0));
                        box.setVisibility(View.VISIBLE);
                    }
                    main.postDelayed(detailStats, DETAIL_STATS_MS);
                });
            });
        } catch (RejectedExecutionException closing) {
            detailPolling = false;
        }
    }

    // ---------------------------------------------------------------- Overlays

    /** Puts {@code view} over the screens, focuses {@code focus}; returns the focus to restore. */
    private View openOverlay(View view, View focus) {
        View previous = getCurrentFocus();
        overlay = view;
        syncBack();
        // Under the message, which would be hidden behind it otherwise.
        root.addView(view, root.indexOfChild(message), new FrameLayout.LayoutParams(-1, -1));
        focus.requestFocus();
        screens.setDescendantFocusability(ViewGroup.FOCUS_BLOCK_DESCENDANTS);
        screens.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
        return previous;
    }

    private void closeOverlay(View view, View previous) {
        root.removeView(view);
        syncBack();
        if (overlay != view) return;
        overlay = null;
        screens.setDescendantFocusability(ViewGroup.FOCUS_AFTER_DESCENDANTS);
        screens.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_AUTO);
        if (previous != null && previous.isAttachedToWindow() && previous.isShown()) previous.requestFocus();
        else if (detail.getVisibility() == View.VISIBLE) detail.requestFocus();
        else restoreHomeFocus();
        if (detail.getVisibility() == View.VISIBLE) main.post(detailStats);
        // The panel may have put a refit off.
        if (!tv) refitSoon();
    }

    /**
     * A full-screen panel with a QR code on a white square and text beside it. The buttons go
     * under the code when there is one, so the text column only holds text (on a narrow screen
     * the text is under the code and the buttons are last); and the page scales
     * down to fit when it is still taller than the screen (Phone with Control from network and
     * Web apps on, or a large font size), so no line and no button is ever off screen.
     */
    /** A full-screen panel that Back and Done close. */
    interface Panel {
        void close();
        /** The window changed size while it shows. */
        default void fit() {}
    }

    /**
     * A QR panel's {@code code} (null for none; {@code height} in pixels or wrap_content) and {@code text}
     * on its page: side by side, or one under the other in a narrow window ({@link Canvas#narrow}).
     */
    void stack(LinearLayout page, View code, int height, View text) {
        boolean narrow = !tv && Canvas.narrow(windowSize(this)[0], fittedDpi);
        // Inside the TV title-safe area (5% of 960 x 540 dp: 48 x 27 dp), with room to spare.
        int edge = dp(narrow ? 20 : 72);
        page.setPadding(edge, page.getPaddingTop(), edge, page.getPaddingBottom());
        page.setOrientation(narrow ? LinearLayout.VERTICAL : LinearLayout.HORIZONTAL);
        if (code != null) code.setLayoutParams(margins(dp(255), height, 0, 0, narrow ? 0 : dp(48), narrow ? dp(28) : 0));
        text.setLayoutParams(narrow ? new LinearLayout.LayoutParams(-1, -2) : new LinearLayout.LayoutParams(0, -2, 1));
    }

    /** Shows a panel of its own class; returns the focus to restore, for {@link #closePanel}. */
    View openPanel(Panel screen, View view, View focus) {
        panel = screen;
        return openOverlay(view, focus);
    }

    void closePanel(Panel screen, View view, View previous) {
        if (panel != screen) return;
        panel = null;
        closeOverlay(view, previous);
    }

    /** The white square a QR code needs around it, with {@code image} for {@link #showCode} in it. */
    FrameLayout qrSquare(ImageView image, String description) {
        FrameLayout square = new FrameLayout(this);
        square.setBackground(round(Color.WHITE, 16));
        square.setPadding(dp(14), dp(14), dp(14), dp(14));
        image.setScaleType(ImageView.ScaleType.FIT_CENTER);
        image.setContentDescription(description);
        square.addView(image, new FrameLayout.LayoutParams(-1, -1));
        return square;
    }

    void showCode(ImageView image, Bitmap code) {
        BitmapDrawable modules = new BitmapDrawable(getResources(), code);
        modules.setFilterBitmap(false);
        image.setImageDrawable(modules);
    }

    private final class QrPanel implements Panel {
        private final FrameLayout view = new FrameLayout(LibraryActivity.this);
        private final LinearLayout text = column();
        private final LinearLayout page = new LinearLayout(LibraryActivity.this);
        /** The QR code and, under it unless the screen is narrow, the buttons; null without a code. */
        private LinearLayout codeColumn;
        private final boolean secure;
        private LinearLayout box;
        private View previous;
        private String extraName;
        private Runnable extraAction;

        QrPanel(Bitmap code, String description, String eyebrow, String heading, boolean secure) {
            this.secure = secure;
            view.setBackgroundColor(BACKGROUND);
            view.setClickable(true);
            page.setGravity(Gravity.CENTER_VERTICAL);
            page.setPadding(0, dp(36), 0, dp(36));
            page.setClipChildren(false);
            if (code != null) {
                codeColumn = column();
                codeColumn.setClipChildren(false);
                ImageView image = new ImageView(LibraryActivity.this);
                showCode(image, code);
                codeColumn.addView(qrSquare(image, description), new LinearLayout.LayoutParams(-1, dp(255)));
                page.addView(codeColumn);
            }
            text.setClipChildren(false);
            text.addView(caps(label(eyebrow, 15, ACCENT_SOFT)));
            TextView title = bold(label(heading, 28, TEXT));
            title.setMaxLines(3);
            text.addView(title, margins(-1, -2, 0, dp(4), 0, dp(4)));
            page.addView(text);
            fit();
            FitToScreen fit = new FitToScreen(LibraryActivity.this);
            fit.addView(page, new FrameLayout.LayoutParams(-1, -1));
            view.addView(fit, new FrameLayout.LayoutParams(-1, -1));
        }

        @Override public void fit() { stack(page, codeColumn, -2, text); }

        void steps(String... lines) {
            for (int i = 0; i < lines.length; i++) {
                LinearLayout step = new LinearLayout(LibraryActivity.this);
                step.addView(bold(label(String.valueOf(i + 1), 17, MUTED)), new LinearLayout.LayoutParams(dp(24), -2));
                step.addView(label(lines[i], 17, TEXT), new LinearLayout.LayoutParams(0, -2, 1));
                text.addView(step, margins(-1, -2, 0, dp(6), 0, 0));
            }
        }

        /** A caption and a monospace value, in one shared surface box; see {@link #copyOnTap}. */
        void value(String caption, String value, int maxLines) {
            value(caption, value, maxLines, false);
        }

        /** As above; {@code secret} for a value that signs in. */
        void value(String caption, String value, int maxLines, boolean secret) {
            if (box == null) {
                box = column();
                box.setBackground(round(SURFACE, 12));
                box.setPadding(0, dp(6), 0, dp(tv ? 10 : 6));
                text.addView(box, margins(-1, -2, 0, dp(14), 0, 0));
            }
            LinearLayout row = column();
            // Room around it where a tap highlights it.
            row.setPadding(dp(16), dp(tv ? 4 : 6), dp(16), dp(tv ? 0 : 6));
            TextView name = label(caption, 13, MUTED);
            row.addView(name, new LinearLayout.LayoutParams(-2, -2));
            TextView mono = label(value, 17, TEXT);
            mono.setTypeface(Typeface.MONOSPACE);
            mono.setMaxLines(maxLines);
            mono.setEllipsize(TextUtils.TruncateAt.END);
            row.addView(mono);
            copyOnTap(row, name, value, secret);
            box.addView(row);
        }

        void note(String line) {
            text.addView(label(line, 15, WARNING_SOFT), margins(-1, -2, 0, dp(10), 0, 0));
        }

        /** A second button beside Done (Done keeps the focus). */
        void action(String name, Runnable action) {
            extraName = name;
            extraAction = action;
        }

        void show() {
            Button done = button(I18n.t("Done"), SECONDARY, this::close);
            LinearLayout under = codeColumn != null && !narrow ? codeColumn : text;
            if (extraName == null) {
                under.addView(done, margins(-2, dp(48), 0, dp(18), 0, 0));
            } else {
                LinearLayout buttons = new LinearLayout(LibraryActivity.this);
                buttons.setClipChildren(false);
                buttons.addView(done, margins(-2, dp(48), 0, 0, dp(12), 0));
                buttons.addView(button(extraName, SECONDARY, extraAction), new LinearLayout.LayoutParams(-2, dp(48)));
                under.addView(buttons, margins(-2, -2, 0, dp(18), 0, 0));
            }
            panel = this;
            if (secure) getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
            previous = openOverlay(view, done);
        }

        public void close() {
            if (panel != this) return;
            panel = null;
            if (secure) getWindow().clearFlags(WindowManager.LayoutParams.FLAG_SECURE);
            closeOverlay(view, previous);
        }
    }

    /**
     * Shows long read-only text (the licenses) in a full-screen panel: a heading, the text in a
     * scroller that takes the focus, so the D-pad scrolls it, and Done under it. Down at the end
     * of the text moves on to Done; Back closes it as it does the QR panels. The text goes in a
     * piece at a time as the reader nears the end of what is laid out: the third-party notices
     * run to about 9,000 lines, too much to lay out at once on the UI thread of a TV box.
     */
    void showText(String eyebrow, String heading, CharSequence body) {
        new TextPanel(eyebrow, heading, body).show();
    }

    private final class TextPanel implements Panel {
        /** Lines per TextView: a few screens each, so a piece lays out quickly. */
        private static final int PIECE_LINES = 150;
        private final FrameLayout view = new FrameLayout(LibraryActivity.this);
        private final ScrollView scroll = new ScrollView(LibraryActivity.this);
        private final LinearLayout page = column();
        private final LinearLayout pieces = column();
        private final List<String> rest;
        private int next;
        private View previous;

        TextPanel(String eyebrow, String heading, CharSequence body) {
            view.setBackgroundColor(BACKGROUND);
            view.setClickable(true);
            page.setClipChildren(false);
            // Inside the TV title-safe area, as the QR panel.
            page.setPadding(edge(72), dp(36), edge(72), dp(36));
            page.addView(caps(label(eyebrow, 15, ACCENT_SOFT)));
            page.addView(bold(label(heading, 28, TEXT)), margins(-1, -2, 0, dp(4), 0, dp(14)));
            rest = Format.chunks(body.toString(), PIECE_LINES);
            scroll.addView(pieces, new FrameLayout.LayoutParams(-1, -2));
            addPiece();
            addPiece();
            // Within a screen of the end of what is laid out, lay out the next piece.
            scroll.setOnScrollChangeListener((v, x, y, oldX, oldY) -> {
                if (next < rest.size() && y + 2 * scroll.getHeight() >= pieces.getHeight()) addPiece();
            });
            scroll.setFocusable(true);
            scroll.setPadding(dp(20), dp(14), dp(20), dp(14));
            scroll.setClipToPadding(true);
            scroll.setBackground(states(SURFACE, SURFACE, 12, false));
            scroll.setContentDescription(heading);
            page.addView(scroll, margins(-1, 0, 0, 0, 0, 0, 1));
        }

        private void addPiece() {
            if (next >= rest.size()) return;
            // Monospace keeps the license files' own line layout (they wrap at 80 columns). The
            // last line of a piece ends in a newline, which TextView would show as an empty line.
            String piece = rest.get(next++);
            if (next < rest.size() && piece.endsWith("\n")) piece = piece.substring(0, piece.length() - 1);
            TextView text = label(piece, 15, SOFT);
            text.setTypeface(Typeface.MONOSPACE);
            pieces.addView(text, new LinearLayout.LayoutParams(-1, -2));
        }

        void show() {
            Button done = button(I18n.t("Done"), SECONDARY, this::close);
            page.addView(done, margins(-2, dp(48), 0, dp(18), 0, 0));
            view.addView(page, new FrameLayout.LayoutParams(-1, -1));
            panel = this;
            previous = openOverlay(view, scroll);
        }

        public void close() {
            if (panel != this) return;
            panel = null;
            closeOverlay(view, previous);
        }
    }

    /**
     * Holds one child at its natural height and, when that is taller than this view, scales it
     * down from the top left until it fits, so a long panel shrinks rather than runs off screen.
     */
    static final class FitToScreen extends FrameLayout {
        private float scale = 1;

        FitToScreen(Context context) {
            super(context);
            setClipChildren(false);
        }

        @Override
        protected void onMeasure(int widthSpec, int heightSpec) {
            int width = MeasureSpec.getSize(widthSpec);
            int height = MeasureSpec.getSize(heightSpec);
            View child = getChildCount() == 0 ? null : getChildAt(0);
            scale = 1;
            if (child == null || MeasureSpec.getMode(heightSpec) == MeasureSpec.UNSPECIFIED) {
                super.onMeasure(widthSpec, heightSpec);
                return;
            }
            // Laid out wider by 1/scale, the text wraps less, so the second pass always fits.
            for (int pass = 0; pass < 2; pass++) {
                child.measure(MeasureSpec.makeMeasureSpec(Math.round(width / scale), MeasureSpec.EXACTLY),
                        MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED));
                int natural = child.getMeasuredHeight();
                if (natural * scale <= height) break;
                scale = (float) height / natural;
            }
            child.measure(MeasureSpec.makeMeasureSpec(Math.round(width / scale), MeasureSpec.EXACTLY),
                    MeasureSpec.makeMeasureSpec(Math.round(height / scale), MeasureSpec.EXACTLY));
            setMeasuredDimension(width, height);
        }

        @Override
        protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
            if (getChildCount() == 0) return;
            View child = getChildAt(0);
            child.layout(0, 0, child.getMeasuredWidth(), child.getMeasuredHeight());
            child.setPivotX(0);
            child.setPivotY(0);
            child.setScaleX(scale);
            child.setScaleY(scale);
        }
    }

    void showWebConsole() {
        // What an app allowed elsewhere turned on, before the addresses are read.
        SeedpipeService.keepOpened(this);
        SeedpipeApi client = RemoteServer.client();
        if (client == null) {
            showError(I18n.t("Seedpipe is stopped. Select Retry first."));
            return;
        }
        if (!client.webConsole()) {
            // Turned off in Settings: say so rather than show a code for a page that is not served.
            QrPanel screen = new QrPanel(null, "", I18n.t("Manage from your phone"), I18n.t("The web console is off"), client.lanControl() || client.webApps());
            screen.steps(I18n.t("On this device, open Settings and go to Phone and service."),
                    I18n.t("Set Web console to On. Seedpipe restarts for a few seconds."),
                    I18n.t("Select Phone again for the code to scan."));
            showLanApi(screen, client);
            screen.show();
            return;
        }
        if (client.lanConsoleUrl() == null) {
            // Offline: no other device can reach the console, so no code to make.
            showConsolePanel(client, null);
            return;
        }
        request(I18n.t("Making a sign-in code…"), client::pairingCode, issued -> showConsolePanel(client, issued),
                error -> showConsolePanel(client, null));
    }

    /**
     * The Phone panel: a QR code with the console's LAN address and a one-time pairing code
     * ({@code issued}; null when none could be made), so the management token itself is never
     * shown for the console. Only Control from network shows it, as the API credential.
     */
    private void showConsolePanel(SeedpipeApi client, JSONObject issued) {
        String lan = client.lanConsoleUrl();
        String code = issued == null ? null : str(issued, "code");
        String url = code == null ? null : client.pairingUrl(code);
        Bitmap qr = url == null ? null : qrBitmap(url);
        QrPanel screen = new QrPanel(qr, I18n.t("QR code that opens and signs in to the web console"), I18n.t("Manage from your phone"),
                I18n.t(qr != null ? "Scan to add torrents and edit your library" : "Manage your library from another device"), true);
        if (qr != null) {
            long minutes = Math.max(1, issued.optLong("expires_in_secs", 300) / 60);
            screen.steps(I18n.t("Open your phone camera and point it at the code."),
                    I18n.plural(minutes, "It signs one phone in, within %d minute. For another phone, select New code.",
                            "It signs one phone in, within %d minutes. For another phone, select New code."),
                    I18n.t("New torrents appear on this device right away."));
        }
        if (lan != null) screen.value(I18n.t("Or type this address on any device on the network"), lan, 2);
        else screen.value(I18n.t("Console address on this device"), client.consoleUrl(), 2);
        if (code != null) screen.value(I18n.t("Then enter this one-time code"), code, 1, true);
        if (lan == null) {
            screen.note(I18n.t("This device is not connected to a network, so other devices cannot reach it."));
        } else {
            if (code == null) screen.note(I18n.t("No sign-in code could be made. Select New code to try again."));
            showLanApi(screen, client);
            screen.action(I18n.t("New code"), () -> {
                screen.close();
                showWebConsole();
            });
        }
        screen.show();
    }

    /** The Lampa plugin's path; Lampa then asks for access ({@link AccessPrompt}). */
    private static final String PLUGIN = "/seedpipe.js";

    /**
     * Where Lampa finds its plugin, on this TV and (while the engine listens on the network) from
     * another device; the API address for other devices with Control from network on, and the token
     * for other apps with that or Web apps on.
     */
    private static void showLanApi(QrPanel screen, SeedpipeApi client) {
        // Another server's console shows these to who may see them; its token stays off this screen.
        if (RemoteServer.inUse()) return;
        String lan = client.lanOrigin();
        screen.value(I18n.t("Lampa plugin on this device"), client.localOrigin() + PLUGIN, 1);
        if (client.lanControl()) {
            if (lan == null) {
                screen.note(I18n.t("This device is not connected to a network, so other devices cannot reach it."));
                return;
            }
            screen.value(I18n.t("Lampa plugin on another device"), lan + PLUGIN, 1);
            screen.value(I18n.t("API for other devices (Control from network is on)"), lan + "/api/v1", 1);
        } else if (lan != null && client.webConsole()) {
            screen.value(I18n.t("Lampa plugin on another device"), lan + PLUGIN, 1);
        }
        if (client.lanControl() || client.webApps()) screen.value(I18n.t("Management token"), client.managementToken(), 1, true);
    }

    private void showMagnet(String name, String magnet) {
        Bitmap code = qrBitmap(magnet);
        QrPanel screen = new QrPanel(code, I18n.f("QR code with the magnet link for %s", name), I18n.t("Send to your phone"),
                I18n.t(code != null ? "Scan to copy this magnet link" : "This magnet link is too long for a QR code"), false);
        if (code != null) {
            screen.steps(I18n.t("Open your phone camera and point it at the code."),
                    I18n.t("Copy the link, or open it in a torrent app."));
        }
        screen.value(name, magnet, 3);
        screen.show();
    }

    /** The QR modules for `text` with a 2-module border (the white square adds the rest), or null. */
    static Bitmap qrBitmap(String text) {
        String encoded;
        try {
            // This device's engine may never have started ({@link RemoteServer}).
            System.loadLibrary("seedpipe");
            encoded = SeedpipeService.qrNative(text);
        } catch (RuntimeException | LinkageError error) {
            Log.w(TAG, "QR code failed", error);
            return null;
        }
        if (encoded == null) return null;
        int colon = encoded.indexOf(':');
        int size;
        try {
            size = Integer.parseInt(encoded.substring(0, Math.max(0, colon)));
        } catch (NumberFormatException error) {
            return null;
        }
        if (size <= 0 || encoded.length() < colon + 1 + size * size) return null;
        int border = 2, side = size + 2 * border;
        int[] pixels = new int[side * side];
        java.util.Arrays.fill(pixels, Color.WHITE);
        for (int y = 0; y < size; y++) {
            for (int x = 0; x < size; x++) {
                if (encoded.charAt(colon + 1 + y * size + x) == '1') {
                    pixels[(y + border) * side + x + border] = Color.BLACK;
                }
            }
        }
        return Bitmap.createBitmap(pixels, side, side, Bitmap.Config.ARGB_8888);
    }

    // ---------------------------------------------------------------- Settings

    /** The engine restart gives up after about 25 s (stop, then backoff with and without saved settings). */
    static final long RESTART_WAIT_MS = 30000;
    /** How long a fresh start may take before Home offers Retry. */
    private static final long START_WAIT_MS = 5000;

    private void openSettings() {
        openSettings(null);
    }

    /** Opens Settings with the row for {@code focusKey} focused (Video player for null). */
    private void openSettings(String focusKey) {
        openSettings(focusKey, null);
    }

    /** As above, keeping the unsaved {@code edits} ({@link SettingsScreen#edits}; null: none). */
    void openSettings(String focusKey, JSONObject edits) {
        request(I18n.t("Loading settings…"), () -> {
            if (RemoteServer.inUse()) return RemoteServer.settings();
            if (SeedpipeService.api == null) throw new IOException(I18n.t("Seedpipe is still starting. Try again in a moment."));
            String json = SeedpipeService.settingsNative();
            if (json == null) throw new IOException(I18n.t("Seedpipe is stopped. Go back to Home and select Retry."));
            return new JSONObject(json);
        }, state -> {
            settingsScreen = new SettingsScreen(this, state, edits);
            // Visible first: focus requests on a hidden screen are dropped.
            home.setVisibility(View.GONE);
            detail.setVisibility(View.GONE);
            settings.setVisibility(View.VISIBLE);
            syncBack();
            settingsScreen.render(focusKey);
        });
    }

    static JSONObject orEmpty(JSONObject json) {
        return json == null ? new JSONObject() : json;
    }

    static void copy(JSONObject from, JSONObject to, String key) {
        try {
            to.put(key, from.get(key));
        } catch (org.json.JSONException ignored) {
            // Absent keys stay at their default.
        }
    }

    // ---------------------------------------------------------------- Adding torrents

    private void addTorrent() {
        new AlertDialog.Builder(this).setTitle(I18n.t("Add torrent"))
                .setItems(I18n.all("Magnet link or info hash", "Open .torrent file"), (dialog, selection) -> {
                    if (selection == 0) addMagnet();
                    else chooseFile();
                }).setNegativeButton(I18n.t("Cancel"), null).show();
    }

    private void addMagnet() {
        EditText input = field(I18n.t("Magnet link or info hash"));
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        AlertDialog dialog = new AlertDialog.Builder(this).setTitle(I18n.t("Add magnet")).setView(input)
                .setNegativeButton(I18n.t("Cancel"), null).setPositiveButton(I18n.t("Add"), null).create();
        dialog.setOnShowListener(ignored -> dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
            String link = input.getText().toString().trim();
            if (link.isEmpty()) {
                input.setError(I18n.t("Enter a magnet link or info hash"));
                return;
            }
            dialog.dismiss();
            addLink(link);
        }));
        dialog.show();
    }

    /** Adds a magnet link or info hash, then shows it (and asks for a category, if set to). */
    private void addLink(String link) {
        addLink(link, LinkAction.ADD, Map.of());
    }

    /**
     * Adds {@code link} with the {@link #details} sent beside it, then does
     * the rest of {@code todo} ({@link #added}). Shows how long the server has been looking for a
     * magnet's metadata.
     */
    private void addLink(String link, LinkAction todo, Map<String, String> details) {
        // The ticket request() takes next.
        int ticket = generation + 1;
        request(I18n.t("Adding torrent…"), () -> {
            SeedpipeApi client = api();
            JSONObject torrent = client.addLink(link, !todo.keeps, details, seconds -> runOnUiThread(() -> {
                if (ticket != generation) return;
                searching = todo.plays;
                progress(I18n.t("Getting the torrent's details from peers…") + "  ·  " + I18n.f("%d s", seconds));
            }));
            return new Added(torrent, client.torrents(), todo.plays ? client.files(torrent.optString("info_hash")) : null, todo);
        }, this::added);
        if (busy && ticket == generation) addedHash = Links.infoHash(link);
    }

    /** Back while the server looks for a magnet's metadata: it would find it and add the torrent later. */
    private void cancelAdd(String hash) {
        SeedpipeApi client = RemoteServer.client();
        if (client == null) return;
        try {
            // Before anything asked for next, which may add the same torrent again.
            worker.execute(() -> {
                try {
                    client.cancelAdd(hash);
                } catch (Exception error) {
                    Log.d(TAG, "No add to cancel", error);
                }
            });
        } catch (RejectedExecutionException closing) {
            // Closing.
        }
    }

    /** Uploads the .torrent file at {@code uri} (the document picker's, or another app's), then shows it. */
    private void addFile(Uri uri) {
        addFile(uri, LinkAction.ADD, Map.of());
    }

    private void addFile(Uri uri, LinkAction todo, Map<String, String> details) {
        request(I18n.t("Adding torrent…"), () -> {
            SeedpipeApi client = api();
            JSONObject torrent;
            try (var input = getContentResolver().openInputStream(uri)) {
                if (input == null) throw new IOException(I18n.t("Could not read the selected file"));
                torrent = client.addFile(input, !todo.keeps, details);
            }
            return new Added(torrent, client.torrents(), todo.plays ? client.files(torrent.optString("info_hash")) : null, todo);
        }, this::added);
    }

    private void chooseFile() {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
        try {
            startActivityForResult(intent, OPEN_TORRENT);
        } catch (ActivityNotFoundException error) {
            showError(I18n.t("This device has no compatible file picker. You can add a magnet link."));
        }
    }

    void chooseNetworkPem(NetworkAccessDialog dialog) {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
        try {
            startActivityForResult(intent, OPEN_NETWORK_PEM);
            networkAccessDialog = dialog;
        } catch (ActivityNotFoundException error) {
            dialog.showPickerUnavailable();
        }
    }

    @Override protected void onActivityResult(int requestCode, int resultCode, Intent result) {
        super.onActivityResult(requestCode, resultCode, result);
        if (requestCode == OPEN_NETWORK_PEM) {
            NetworkAccessDialog dialog = networkAccessDialog;
            networkAccessDialog = null;
            if (dialog != null && resultCode == RESULT_OK && result != null && result.getData() != null) {
                dialog.selectPem(result.getData());
            }
            return;
        }
        if (requestCode == PLAYER) {
            playerClosed(resultCode, result);
            return;
        }
        if (requestCode == SPEECH) {
            ArrayList<String> heard = resultCode == RESULT_OK && result != null
                    ? result.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS) : null;
            if (heard != null && !heard.isEmpty() && heard.get(0) != null) setFilter(heard.get(0).trim());
            return;
        }
        if (requestCode != OPEN_TORRENT || resultCode != RESULT_OK || result == null) return;
        Uri uri = result.getData();
        if (uri != null) addFile(uri);
    }

    /** A torrent just added, the listing after it, and its files when it is to be played at once. */
    private static final class Added {
        final JSONObject torrent;
        final JSONArray list;
        final JSONArray files;

        final LinkAction todo;

        Added(JSONObject torrent, JSONArray list, JSONArray files, LinkAction todo) {
            this.torrent = torrent;
            this.list = list;
            this.files = files;
            this.todo = todo;
        }
    }

    /** Settings > Library > Ask for a category: whether adding a torrent asks for one. Off by default. */
    boolean asksCategory() {
        return getSharedPreferences(LIBRARY_PREFS, MODE_PRIVATE).getBoolean(ASK_CATEGORY, false);
    }

    void setAsksCategory(boolean on) {
        getSharedPreferences(LIBRARY_PREFS, MODE_PRIVATE).edit().putBoolean(ASK_CATEGORY, on).apply();
    }

    /** Settings > Library > Links from other apps: when a link or file another app hands over needs the question ({@link #confirmAdd}). */
    LinkMode linkMode() {
        var prefs = getSharedPreferences(LIBRARY_PREFS, MODE_PRIVATE);
        return !prefs.getBoolean(PLAY_LINKS, false) ? LinkMode.ASK
                : prefs.getBoolean(SAVE_LINKS, false) ? LinkMode.SAVE : LinkMode.PLAY;
    }

    void setLinkMode(LinkMode mode) {
        getSharedPreferences(LIBRARY_PREFS, MODE_PRIVATE).edit().putBoolean(PLAY_LINKS, mode != LinkMode.ASK)
                .putBoolean(SAVE_LINKS, mode == LinkMode.SAVE).apply();
    }

    /** Whether {@link #linkMode} lets the torrent in this ADD play without the question. */
    private boolean playsLink(Intent intent) {
        return linkMode().skipsQuestion(LinkDetails.complete(intent.getStringExtra(OpenActivity.EXTRA_TITLE),
                intent.getStringExtra(OpenActivity.EXTRA_POSTER), intent.getStringExtra(OpenActivity.EXTRA_CATEGORY)));
    }

    /**
     * Show the new listing, then ask what an uncategorized torrent is, if Settings > Library >
     * Ask for a category is on. Otherwise it stays under "Uncategorized" until edited.
     */
    private void added(Added added) {
        showLibrary(added.list);
        String hash = added.torrent.optString("info_hash");
        if (added.files != null) {
            // Play: of several episodes or films the one the viewer chooses, else where the main
            // button would start; a torrent with nothing to play opens its page.
            JSONObject torrent = byHash.get(hash);
            List<Video> videos = playable(added.files);
            if (torrent == null || videos.isEmpty()) openDetail(hash);
            else {
                Start start = Start.of(videos);
                if (StartFile.several(videos)) chooseVideo(hash, start.video, title(torrent), videos);
                else playLink(hash, start.video, title(torrent), start.resume, videos);
            }
            return;
        }
        if (added.todo == LinkAction.ADD_AND_RETURN) {
            // Any app can ask for this: say what was added, over whichever app shows then.
            Toast.makeText(getApplicationContext(), I18n.f("“%s” is in the library", title(added.torrent)), Toast.LENGTH_LONG).show();
            // Another link that came meanwhile asks here.
            fromLink = !stopped && pendingOpen == null;
            returnToSender(playId);
            return;
        }
        if (!asksCategory()) return;
        JSONObject torrent = byHash.get(hash);
        if (torrent != null && categoryIndex(torrent.optString("category")) == CATEGORY_KEYS.length - 1) {
            chooseCategory(hash, I18n.f("What is “%s”?", title(torrent)), I18n.t("Skip"));
        }
    }

    /**
     * The player returned: save where it stopped if it said so (MX Player, Just Player, DDD and
     * UPlayer send "position"/"duration", Just+ with a list "position_ms"/"duration_ms"). Players that report nothing
     * still leave the byte offset the engine noted while streaming.
     */
    private void playerClosed(int resultCode, Intent result) {
        String file = playing;
        int last = playingLast;
        playing = null;
        playingLast = -1;
        if (file == null) return;
        settling = SystemClock.uptimeMillis() + SETTLE_MS;
        int id = playId;
        Bundle extras = result == null ? null : result.getExtras();
        long position = extras == null ? -1 : number(extras, "position", "position_ms", "extra_position");
        long duration = extras == null ? -1 : number(extras, "duration", "duration_ms", "extra_duration");
        // Played to the end (Vimu answers 1, UPlayer says "isEnded", the others "end_by"): it is
        // watched, with nothing left to resume.
        boolean finished = (resultCode == VIMU_COMPLETED && position <= 0)
                || (extras != null && (PlayerLists.toEnd(extras.getString("end_by")) || extras.getBoolean("isEnded")));
        int colon = file.indexOf(':');
        String hash = file.substring(0, colon);
        // With Play all's list the player says which file it stopped on (Vimu "url", the
        // others the data); a list played through ends on its last file.
        String url = extras == null ? null : extras.getString("url");
        int played = streamIndex(url != null ? Uri.parse(url) : result == null ? null : result.getData(), hash);
        int index = played >= 0 ? played : finished && last >= 0 ? last : Integer.parseInt(file.substring(colon + 1));
        if (position <= 0 && !finished) {
            // A player that says nothing: Play all goes on if the engine's mark says the file
            // played to the end, as after VLC (given a moment to note where the stream stopped).
            long since = playedSince;
            if (hash.equals(playAll)) main.postDelayed(() -> offerNextIfFinished(hash, index, null, since, id), 1500);
            else {
                settled();
                returnToSender(id);
            }
            return;
        }
        SeedpipeApi client = RemoteServer.client();
        if (client == null) return;
        long since = playedSince;
        try {
            worker.execute(() -> {
                try {
                    // The server saves no place for a temporary torrent; its next episode is still offered.
                    boolean kept = !temporary(client.summary(hash));
                    if (kept && finished) client.setWatched(hash, index, true);
                    else if (kept) client.saveResume(hash, index, position, duration);
                    JSONArray listing = client.files(hash);
                    // Only near the end: before it, a mark of the next one is from a look at it.
                    Video ahead = kept && last >= 0 && (finished || endedIn(listing, index)) ? PlayerLists.loadedAhead(playable(listing), index, since) : null;
                    if (ahead != null) {
                        // Watched before, it stays so: that drops its mark as well.
                        if (ahead.watched) client.setWatched(hash, ahead.index, true);
                        else client.clearResume(hash, ahead.index);
                        listing = client.files(hash);
                    }
                    JSONArray files = listing;
                    main.post(() -> {
                        refreshContinue();
                        // A reported time near the end counts as finished too: no place was saved.
                        boolean ended = finished || (kept ? endedIn(files, index) : Video.nearEnd(position, duration));
                        if (kept && !ended) showError(I18n.f("Saved your place at %s.", clock(position)));
                        JSONObject torrent = byHash.get(hash);
                        if (torrent != null && hash.equals(detailHash) && detail.getVisibility() == View.VISIBLE && !busy) {
                            rerenderDetail(torrent, files);
                        }
                        boolean next = ended && offerNext(hash, index, files);
                        if (!ended && hash.equals(playAll)) playAll = null; // Stopped part-way: Play all ends.
                        settled();
                        if (!next) returnToSender(id);
                    });
                } catch (Exception error) {
                    Log.w(TAG, "Saving the resume position failed", error);
                    // The engine's own byte offset still marks the place.
                    main.post(() -> {
                        settled();
                        returnToSender(id);
                    });
                }
            });
        } catch (RejectedExecutionException closing) {
            // Closing; nothing to save to.
        }
    }

    /** The first of `keys` that holds a number (players send int or long), or -1. */
    private static long number(Bundle extras, String... keys) {
        for (String key : keys) {
            Object value = extras.get(key);
            if (value instanceof Number n) return n.longValue();
        }
        return -1;
    }

    /** Whether Back closes something of the app's own (else it leaves the app). */
    private boolean handlesBack() {
        return buffering != null || panel != null || busy || onSubScreen();
    }

    /** Back: cancel buffering, close a panel, cancel the running request, or return Home. */
    private void back() {
        if (buffering != null) buffering.cancel();
        else if (panel != null) panel.close();
        else if (busy) {
            boolean link = generation == linkRequest;
            cancelRequest();
            if (link) returnToSender(playId);
        }
        else if (onSubScreen()) showHome();
        else {
            // Only when a state change missed syncBack: leave as the system would.
            syncBack();
            if (isTaskRoot()) moveTaskToBack(false);
            else finish();
        }
    }

    /**
     * After every change to what {@link #handlesBack} reads: on Android 13+ the Back callback is
     * registered only while the app has something to close.
     */
    private void syncBack() {
        if (backDispatch != null) backDispatch.set(handlesBack());
    }

    /** Android 12 and older (Back never reaches here on 13+ with the callback opt-in). */
    @Override public void onBackPressed() {
        if (handlesBack()) back();
        else super.onBackPressed();
    }

    // ---------------------------------------------------------------- Requests

    static SeedpipeApi api() throws IOException {
        SeedpipeApi client = RemoteServer.client();
        if (client == null) throw new IOException(I18n.t("Seedpipe is stopped. Go back to Home and select Retry."));
        return client;
    }

    interface Request<T> { T run() throws Exception; }
    interface Result<T> { void accept(T value); }

    <T> void request(String pending, Request<T> job, Result<T> success) {
        request(pending, job, success, this::showError);
    }

    /**
     * One busy-guarded job on the worker; success or failure runs on the main thread. Back while
     * it runs cancels it ({@link #cancelRequest}): the screen frees at once and a late result is
     * dropped.
     */
    <T> void request(String pending, Request<T> job, Result<T> success, Result<String> failure) {
        if (busy) return;
        busy = true;
        syncBack();
        libraryGeneration++;
        int ticket = ++generation;
        runningFailure = failure;
        showMessage(pending + "  ·  " + I18n.t("Back to cancel"));
        try {
            running = worker.submit(() -> {
                runningThread = Thread.currentThread();
                try {
                    T result = job.run();
                    runOnUiThread(() -> { if (finish(ticket)) success.accept(result); });
                } catch (Exception | LinkageError error) {
                    // LinkageError: the native library is not loaded yet (the service is starting).
                    String text = error instanceof Exception exception ? failureText(exception)
                            : I18n.t("Seedpipe is still starting. Try again in a moment.");
                    runOnUiThread(() -> { if (finish(ticket)) failure.accept(text); });
                } finally {
                    runningThread = null;
                }
            });
        } catch (RejectedExecutionException closing) {
            busy = false;
            runningFailure = null;
            syncBack();
        }
    }

    /** Ends request {@code ticket}; false when it was cancelled or the activity is closing. */
    private boolean finish(int ticket) {
        if (ticket != generation || isDestroyed() || isFinishing()) return false;
        busy = false;
        running = null;
        runningFailure = null;
        addedHash = null;
        searching = false;
        syncBack();
        showMessage("");
        // After this request's own result has run.
        if (pendingOpen != null) main.post(this::openPending);
        main.post(updates::requestEnded);
        if (rebuilt != null) main.post(this::afterRebuild);
        // After the result, which may start buffering or a player and so put the refit off again.
        refitSoon();
        return true;
    }

    /**
     * Back while busy: drop the request's result, interrupt it and close its connection (a
     * request otherwise holds the screen for up to its read timeout), and report "Cancelled."
     * the way that request reports failures. A call the server already got may still apply, but
     * the search for a magnet's metadata ends ({@link #cancelAdd}).
     */
    void cancelRequest() {
        generation++;
        busy = false;
        // A link still waiting asks when its turn comes: Back must not lead to playback later.
        pendingPlays = false;
        rebuilt = null;
        syncBack();
        main.post(this::refitWhenIdle);
        Future<?> job = running;
        Thread thread = runningThread;
        Result<String> failure = runningFailure;
        String hash = addedHash;
        running = null;
        runningFailure = null;
        addedHash = null;
        searching = false;
        if (job != null) job.cancel(true);
        if (thread != null) SeedpipeApi.abort(thread);
        if (hash != null) cancelAdd(hash);
        showMessage("");
        if (failure != null) failure.accept(I18n.t("Cancelled."));
        main.post(updates::requestEnded);
    }

    private static String failureText(Exception error) {
        return error.getMessage() == null ? I18n.t("Seedpipe request failed.") : error.getMessage();
    }

    private void showMessage(String text) {
        main.removeCallbacks(hideMessage);
        message.setText(text);
        message.setVisibility(text.isEmpty() ? View.GONE : View.VISIBLE);
    }

    /** The running request's progress ({@code text}), in place of what it showed when it started. */
    void progress(String text) {
        if (busy) showMessage(text + "  ·  " + I18n.t("Back to cancel"));
    }

    /**
     * Nothing runs or covers the screens, no link waits for the choice of its file (a request would
     * keep that from playing) and the activity is in front: a dialog may open by itself.
     */
    boolean idle() {
        return !busy && !stopped && overlay == null && videoChoice == null && !isFinishing() && !isDestroyed();
    }

    /** A message that clears itself after a few seconds. */
    void showError(String text) {
        showMessage(text);
        main.postDelayed(hideMessage, ERROR_MS);
    }

    // ---------------------------------------------------------------- Copying

    /**
     * On a phone or tablet, a tap on {@code target} copies {@code value}, to paste into another app
     * on it: Lampa wants its plugin's address. The icon after {@code mark}'s text offers that and
     * turns into a tick. A TV gets none of it, so a remote passes the text by. {@code secret} keeps
     * the value out of the preview Android shows of what was copied.
     */
    void copyOnTap(View target, TextView mark, String value, boolean secret) {
        if (tv) return;
        mark.setCompoundDrawablePadding(dp(6));
        endIcon(mark, R.drawable.copy);
        Runnable offer = () -> endIcon(mark, R.drawable.copy);
        // One line of text is too low for a finger.
        target.setMinimumHeight(dp(48));
        mark.setGravity(Gravity.CENTER_VERTICAL);
        target.setFocusable(true);
        target.setBackground(states(0, SURFACE_FOCUSED, 12, false));
        // TalkBack: "double-tap to copy", not "to activate".
        target.setAccessibilityDelegate(new View.AccessibilityDelegate() {
            @Override public void onInitializeAccessibilityNodeInfo(View host, AccessibilityNodeInfo info) {
                super.onInitializeAccessibilityNodeInfo(host, info);
                info.addAction(new AccessibilityNodeInfo.AccessibilityAction(AccessibilityNodeInfo.ACTION_CLICK, I18n.t("Copy")));
            }
        });
        target.setOnClickListener(ignored -> {
            copy(value, secret);
            endIcon(mark, R.drawable.copied);
            main.removeCallbacks(offer);
            main.postDelayed(offer, COPIED_MS);
        });
    }

    /** {@link #copyOnTap} for the message of an open dialog, whose {@code button} keeps the first focus. */
    void copyFromMessage(AlertDialog dialog, int button, String value, boolean secret) {
        if (tv) return;
        TextView text = dialog.findViewById(android.R.id.message);
        copyOnTap(text, text, value, secret);
        dialog.getButton(button).requestFocus();
    }

    private void copy(String value, boolean secret) {
        ClipData clip = ClipData.newPlainText("Seedpipe", value);
        if (secret) {
            PersistableBundle extras = new PersistableBundle();
            extras.putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true);
            clip.getDescription().setExtras(extras);
        }
        getSystemService(ClipboardManager.class).setPrimaryClip(clip);
        // Android 13 and newer say so themselves.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) Toast.makeText(this, I18n.t("Copied"), Toast.LENGTH_SHORT).show();
    }

    private void endIcon(TextView view, int icon) {
        Drawable drawable = getDrawable(icon);
        drawable.setBounds(0, 0, dp(16), dp(16));
        view.setCompoundDrawablesRelative(null, null, drawable, null);
    }

    // ---------------------------------------------------------------- View helpers

    Button button(String text, int kind, Runnable action) {
        Button button = new Button(this);
        button.setText(text);
        button.setAllCaps(false);
        button.setTextSize(kind == TAB ? 17 : 18);
        button.setSingleLine(true);
        button.setEllipsize(TextUtils.TruncateAt.END);
        button.setMinWidth(0);
        button.setMinHeight(0);
        button.setMinimumWidth(0);
        button.setMinimumHeight(0);
        button.setStateListAnimator(null);
        int side = dp(kind == TAB ? 14 : 22);
        button.setPadding(side, 0, side, 0);
        if (kind == PRIMARY) button.setTypeface(Typeface.DEFAULT_BOLD);
        int fill = kind == PRIMARY ? BRAND : kind == SECONDARY ? 0x1fffffff : 0;
        button.setBackground(states(fill, kind == PRIMARY ? BRAND : SURFACE_FOCUSED, kind == TAB ? 999 : 10, kind == TAB));
        button.setTextColor(kind == TAB
                ? new ColorStateList(new int[][]{{android.R.attr.state_focused}, {android.R.attr.state_selected}, {}},
                        new int[]{TEXT, TEXT, TAB_TEXT})
                : ColorStateList.valueOf(kind == PRIMARY ? Color.WHITE : TEXT));
        // Ring and lift only: a zoomed button grew into the next one (tabs sit 4 dp apart)
        // and its ring was cut by the scroller on Detail.
        button.setOnFocusChangeListener((view, focused) -> lift(view, focused));
        button.setOnClickListener(view -> { if (!busy) action.run(); });
        return button;
    }

    /**
     * Up from every button in `buttons` goes to `above`, and down from `above` to `primary`.
     * Focus search otherwise picks whatever is nearest the row's centre, often the last button.
     */
    static void linkVertically(View above, View primary, ViewGroup buttons) {
        if (above == null || primary == null) return;
        if (above.getId() == View.NO_ID) above.setId(View.generateViewId());
        if (primary.getId() == View.NO_ID) primary.setId(View.generateViewId());
        above.setNextFocusDownId(primary.getId());
        for (int i = 0; i < buttons.getChildCount(); i++) buttons.getChildAt(i).setNextFocusUpId(above.getId());
    }

    /** A square secondary button showing only an icon, named for accessibility. */
    private View iconButton(int icon, String description, Runnable action) {
        ImageView button = new ImageView(this);
        button.setImageResource(icon);
        button.setScaleType(ImageView.ScaleType.CENTER);
        button.setContentDescription(description);
        button.setFocusable(true);
        button.setClickable(true);
        button.setBackground(states(0x1fffffff, SURFACE_FOCUSED, 10, false));
        button.setOnFocusChangeListener((view, focused) -> lift(view, focused));
        button.setOnClickListener(view -> { if (!busy) action.run(); });
        return button;
    }

    /** Rest fill, and a focused fill with the white focus ring (plus a selected pill for tabs). */
    StateListDrawable states(int fill, int focusedFill, int radius, boolean selectable) {
        StateListDrawable background = new StateListDrawable();
        GradientDrawable focused = round(focusedFill, radius);
        focused.setStroke(dp(3), Color.WHITE);
        background.addState(new int[]{android.R.attr.state_focused}, focused);
        // A touch screen's tap focuses nothing: it shows as the focused fill, without the ring.
        // After the focused state, so a remote's held OK keeps the ring.
        background.addState(new int[]{android.R.attr.state_pressed}, round(focusedFill, radius));
        if (selectable) background.addState(new int[]{android.R.attr.state_selected}, round(0x24ffffff, radius));
        background.addState(new int[0], round(fill, radius));
        return background;
    }

    private Drawable focusRing(int radius) {
        StateListDrawable ring = new StateListDrawable();
        GradientDrawable focused = new GradientDrawable();
        focused.setCornerRadius(dp(radius));
        focused.setStroke(dp(3), Color.WHITE);
        ring.addState(new int[]{android.R.attr.state_focused}, focused);
        ring.addState(new int[0], new ColorDrawable(Color.TRANSPARENT));
        return ring;
    }

    /** Focus is a ring plus a slight lift, never colour alone. */
    void lift(View view, boolean focused) {
        view.animate().translationZ(focused ? dp(8) : 0).setDuration(120).start();
    }

    EditText field(String hint) {
        EditText edit = new EditText(this);
        edit.setSingleLine(true);
        edit.setHint(hint);
        edit.setTextSize(18);
        return edit;
    }

    TextView label(String text, int size, int color) {
        TextView label = new TextView(this);
        label.setText(text);
        label.setTextSize(size);
        label.setTextColor(color);
        return label;
    }

    static TextView bold(TextView view) {
        view.setTypeface(Typeface.DEFAULT_BOLD);
        return view;
    }

    static TextView caps(TextView view) {
        view.setAllCaps(true);
        view.setLetterSpacing(0.1f);
        view.setTypeface(Typeface.DEFAULT_BOLD);
        return view;
    }

    LinearLayout column() {
        LinearLayout layout = new LinearLayout(this);
        layout.setOrientation(LinearLayout.VERTICAL);
        return layout;
    }

    static LinearLayout.LayoutParams margins(int width, int height, int start, int top, int end, int bottom) {
        return margins(width, height, start, top, end, bottom, 0);
    }

    static LinearLayout.LayoutParams margins(int width, int height, int start, int top, int end, int bottom, float weight) {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(width, height, weight);
        params.setMarginStart(start);
        params.topMargin = top;
        params.setMarginEnd(end);
        params.bottomMargin = bottom;
        return params;
    }

    private GradientDrawable round(int fill, int radius) {
        GradientDrawable drawable = new GradientDrawable();
        drawable.setColor(fill);
        drawable.setCornerRadius(dp(radius));
        return drawable;
    }

    int dp(int value) {
        return Math.round(value * density);
    }

    /** "6.1 GB": decimal, as Android 8 and newer count, and as the web console does. */
    String size(long bytes) {
        return Formatter.formatShortFileSize(this, Math.max(0, bytes));
    }

    private String rate(long bytesPerSec) {
        return I18n.f("%s/s", size(bytesPerSec));
    }

    // ---------------------------------------------------------------- Torrent helpers

    /** A string field, or null when missing, JSON null or empty. */
    private static String str(JSONObject json, String key) {
        if (json.isNull(key)) return null;
        String value = json.optString(key, "");
        return value.isEmpty() ? null : value;
    }

    /** As the server shows it ("Sintel (2010)"); before 1.6.0 it sent only the saved title and the name. */
    private static String title(JSONObject torrent) {
        String title = str(torrent, "display_title");
        if (title == null) title = str(torrent, "title");
        if (title == null) title = str(torrent, "name");
        return title == null ? I18n.t("Untitled") : title;
    }

    /** The marker of a temporary torrent, the same words as the web console's. */
    static final String TEMPORARY = "Temporary · removed when idle";
    /** What the marker means, shown on the torrent's page beside Keep. */
    static final String TEMPORARY_NOTE = "Not saved in the library, and your place in it is not remembered: removed soon after you stop. Keep saves it.";

    /** Added without keeping (Lampa with "Keep torrents in Seedpipe" off): removed when idle. */
    static boolean temporary(JSONObject torrent) {
        return torrent.optBoolean("temporary", false);
    }

    private static int state(JSONObject torrent) {
        if (torrent.optInt("streams") > 0) return STREAMING;
        if (!torrent.optBoolean("loaded", true)) return STORED;
        if (torrent.optBoolean("asleep")) return ASLEEP;
        if (SeedpipeApi.TOO_SLOW.equals(torrent.optString("health"))) return SLOW;
        return READY;
    }

    /** The category's index in {@link #CATEGORY_KEYS}; unknown keys count as uncategorized. */
    private static int categoryIndex(String key) {
        for (int i = 0; i < CATEGORY_KEYS.length - 1; i++) if (CATEGORY_KEYS[i].equals(key)) return i;
        return CATEGORY_KEYS.length - 1;
    }

    /** A muted colour derived from the info hash, stable across runs. */
    private static int tint(String hash) {
        int seed;
        try {
            seed = Integer.parseInt(hash.substring(0, 6), 16);
        } catch (RuntimeException error) {
            seed = hash.hashCode() & 0xffffff;
        }
        return Color.HSVToColor(new float[]{seed % 360, 0.42f, 0.40f});
    }

    private static int blend(int base, int over, float amount) {
        int r = Math.round(Color.red(base) + (Color.red(over) - Color.red(base)) * amount);
        int g = Math.round(Color.green(base) + (Color.green(over) - Color.green(base)) * amount);
        int b = Math.round(Color.blue(base) + (Color.blue(over) - Color.blue(base)) * amount);
        return Color.rgb(r, g, b);
    }

    /** The type a player is asked to open a file as, or null for a file the TV does not offer to play. */
    private String mediaType(String filename) {
        String extension = MediaTypes.extension(filename);
        if (extension == null) return null;
        String type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension);
        if (type != null && type.startsWith("video/")) return type;
        if (type != null && type.startsWith("audio/") && !type.equals("audio/x-mpegurl")) return audioPlayable ? type : null;
        return MediaTypes.byExtension(extension, audioPlayable);
    }
}
