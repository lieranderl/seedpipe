package io.seedpipe.tv;

import android.app.AlertDialog;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.os.Build;
import android.os.SystemClock;
import android.text.InputType;
import android.util.Log;
import android.widget.EditText;
import java.io.IOException;
import java.net.ConnectException;
import java.net.SocketTimeoutException;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import org.json.JSONObject;

/**
 * Settings > Server: the seedpipe this app shows and plays from. {@link SeedpipeService#api} stays
 * this device's own engine, which is off while another server is chosen; the app talks to
 * {@link #client}.
 */
final class RemoteServer {
    private static final String PREFS = "server", ORIGIN = "origin";
    /** Before a saved server's origin: the key of its token. */
    private static final String TOKEN = "token ";
    private static final int CLAIM_MS = 2000;
    /** The other server, or null for this device. */
    private static volatile SeedpipeApi other;

    private RemoteServer() {}

    /** The server in use; null while this device's engine is not running. */
    static SeedpipeApi client() {
        SeedpipeApi server = other;
        return server != null ? server : SeedpipeService.api;
    }

    static boolean inUse() { return other != null; }

    /** "192.168.1.1:7373", or "This device". */
    static String name() {
        SeedpipeApi server = other;
        return server == null ? I18n.t("This device") : ServerAddress.shown(server.localOrigin());
    }

    /** Whether another server is chosen, for what starts this device's engine by itself. */
    static boolean chosen(Context context) {
        return prefs(context).getString(ORIGIN, null) != null;
    }

    /** Before the library's first request. */
    static void load(Context context) {
        SharedPreferences prefs = prefs(context);
        String origin = prefs.getString(ORIGIN, null);
        other = origin == null ? null : new SeedpipeApi(origin, prefs.getString(TOKEN + origin, ""));
    }

    /** The origins of the servers that gave this device access, by address. */
    private static List<String> saved(Context context) {
        List<String> origins = new ArrayList<>();
        for (String key : prefs(context).getAll().keySet()) if (key.startsWith(TOKEN)) origins.add(key.substring(TOKEN.length()));
        Collections.sort(origins);
        return origins;
    }

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }

    /** Its engine settings; without an answer only {@code unavailable}, why: Settings opens anyway, to change the server. */
    static JSONObject settings() throws Exception {
        try {
            return client().settings();
        } catch (IOException error) {
            return new JSONObject().put("unavailable", error.getMessage());
        }
    }

    /**
     * Restarts the other server's engine and waits until it answers again. Its uptime starts over
     * then ({@link Restarted}); until that, the old engine may still answer. Returns the settings it runs with.
     */
    static JSONObject restart() throws Exception {
        SeedpipeApi server = client();
        long before = server.status().getLong("uptime_ms");
        long since = SystemClock.elapsedRealtime();
        server.restartEngine();
        long deadline = SystemClock.uptimeMillis() + LibraryActivity.RESTART_WAIT_MS;
        while (true) {
            Thread.sleep(250);
            try {
                long elapsed = SystemClock.elapsedRealtime() - since;
                if (Restarted.is(before, elapsed, server.status().getLong("uptime_ms"))) return server.settings();
            } catch (IOException restarting) {
                Log.d(LibraryActivity.TAG, "Waiting for the other server", restarting);
            }
            if (SystemClock.uptimeMillis() > deadline) {
                throw new IOException(I18n.f("The settings are saved, but Seedpipe at %s did not come back. Check it there.", name()));
            }
        }
    }

    /** Settings > Server: this device, a saved server, or a new address. */
    static void choose(LibraryActivity app) {
        List<String> origins = saved(app);
        List<String> items = new ArrayList<>();
        items.add(I18n.t("This device"));
        for (String origin : origins) items.add(ServerAddress.shown(origin));
        items.add(I18n.t("Another Seedpipe…"));
        int current = inUse() ? 1 + origins.indexOf(other.localOrigin()) : 0;
        var builder = new AlertDialog.Builder(app).setTitle(I18n.t("Server"))
                .setSingleChoiceItems(items.toArray(new String[0]), current, (dialog, which) -> {
                    dialog.dismiss();
                    if (which == 0) {
                        if (inUse()) use(app, null, null);
                    // The one in use too: it may no longer take the saved token.
                    } else if (which <= origins.size()) {
                        open(app, origins.get(which - 1));
                    } else {
                        enterAddress(app);
                    }
                })
                .setNegativeButton(I18n.t("Cancel"), null);
        if (!origins.isEmpty()) builder.setNeutralButton(I18n.t("Remove…"), (dialog, which) -> remove(app, origins));
        builder.show();
    }

    /** Forgets a saved server and its token; without the one in use, this device is used again. */
    private static void remove(LibraryActivity app, List<String> origins) {
        String[] items = origins.stream().map(ServerAddress::shown).toArray(String[]::new);
        new AlertDialog.Builder(app).setTitle(I18n.t("Remove which server?"))
                .setItems(items, (dialog, which) -> {
                    String origin = origins.get(which);
                    boolean used = inUse() && origin.equals(other.localOrigin());
                    var edit = prefs(app).edit().remove(TOKEN + origin);
                    if (used) edit.remove(ORIGIN);
                    if (!edit.commit()) app.showError(I18n.t("Could not save the setting."));
                    else if (used) use(app, null, null);
                    else app.showError(I18n.f("%s removed. To use it again, enter its address and allow this device there.", items[which]));
                })
                .setNegativeButton(I18n.t("Cancel"), null).show();
    }

    /** Switches to {@code origin} once it answers; asks it for access when it is new or no longer takes the saved token. */
    private static void open(LibraryActivity app, String origin) {
        app.askLocalNetwork();
        String token = prefs(app).getString(TOKEN + origin, null);
        if (token == null) {
            connect(app, origin);
            return;
        }
        app.request(I18n.f("Connecting to %s…", ServerAddress.shown(origin)), () -> {
            for (boolean again = false; ; again = true) {
                try {
                    new SeedpipeApi(origin, token).torrents();
                    if (!inUse()) Updater.copyDaily(app);
                    return true;
                } catch (SeedpipeApi.Refused refused) {
                    if (refused.status == 401) return false;
                    // A library poll with the same wrong token makes the server refuse any for a second.
                    if (refused.status != 429 || again) throw refused;
                    Thread.sleep(1200);
                }
            }
        }, accepted -> {
            if (accepted) use(app, origin, token);
            else connect(app, origin);
        });
    }

    /** Asks for the address of another server. */
    private static void enterAddress(LibraryActivity app) {
        EditText input = app.field("192.168.1.1:7373");
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        input.setText(inUse() ? name() : ServerAddress.router(SeedpipeApi.lanAddress()));
        input.setSelection(input.length());
        AlertDialog dialog = new AlertDialog.Builder(app).setTitle(I18n.t("Use another Seedpipe"))
                .setMessage(I18n.t("Its address on your network, such as your router's. It must run Seedpipe 1.5.0 or newer with network control on."
                        + " While it is used, Seedpipe on this device stops. Its library stays here and comes back when you choose This device."
                        + " The connection is not encrypted, unless the address starts with https://."))
                .setView(input).setNegativeButton(I18n.t("Cancel"), null).setPositiveButton(I18n.t("Connect"), null).create();
        dialog.setOnShowListener(ignored -> dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
            String origin = ServerAddress.origin(input.getText().toString());
            if (origin == null) {
                input.setError(I18n.t("Enter an address such as 192.168.1.1:7373"));
                return;
            }
            String host = ServerAddress.host(origin);
            if (host.equals("localhost") || host.startsWith("127.") || host.equals(SeedpipeApi.lanAddress())) {
                if (!inUse()) {
                    input.setError(I18n.t("That is this device, which is used already"));
                    return;
                }
                dialog.dismiss();
                use(app, null, null);
                return;
            }
            dialog.dismiss();
            open(app, origin);
        }));
        dialog.show();
    }

    /** Asks {@code origin} for access and waits until someone allows it in its web console. */
    private static void connect(LibraryActivity app, String origin) {
        String address = ServerAddress.shown(origin), device = I18n.f("Seedpipe on %s", Build.MODEL);
        AlertDialog[] waiting = {null};
        app.request(I18n.f("Connecting to %s…", address), () -> {
            SeedpipeApi server = new SeedpipeApi(origin, "");
            JSONObject asked;
            try {
                asked = server.askAccess(device);
            } catch (SeedpipeApi.Refused refused) {
                if (refused.status != 404) throw refused;
                throw new IOException(I18n.f("Seedpipe at %s cannot give access. Update it to 1.5.0 or newer, and start it with a token.", address));
            }
            String code = asked.getString("code");
            app.runOnUiThread(() -> {
                if (!app.busy || app.isDestroyed()) return;
                waiting[0] = new AlertDialog.Builder(app).setTitle(I18n.f("Allow number %s", code))
                        .setMessage(I18n.f("On a phone or computer, open %1$s and sign in."
                                + " It asks about “%2$s”: check that the number is %3$s and select Allow.", origin + "/ui", device, code))
                        .setNegativeButton(I18n.t("Cancel"), (dialog, which) -> app.cancelRequest())
                        .setOnCancelListener(dialog -> app.cancelRequest()).show();
                // The browser may be on this phone or tablet.
                app.copyFromMessage(waiting[0], AlertDialog.BUTTON_NEGATIVE, origin + "/ui", false);
            });
            String secret = asked.getString("secret");
            long until = System.currentTimeMillis() + asked.optLong("expires_in_secs", 300) * 1000;
            while (System.currentTimeMillis() < until) {
                Thread.sleep(CLAIM_MS);
                JSONObject answer;
                try {
                    answer = server.claimAccess(secret);
                } catch (ConnectException | SocketTimeoutException missed) {
                    continue; // Wi-Fi may drop for a moment; the request still waits.
                }
                String status = answer.optString("status");
                if ("denied".equals(status)) throw new IOException(I18n.f("Access was refused at %s.", address));
                if (!"allowed".equals(status)) continue;
                String token = answer.getString("token");
                new SeedpipeApi(origin, token).torrents();
                if (!inUse()) Updater.copyDaily(app);
                return token;
            }
            throw new IOException(I18n.f("Nobody allowed this device at %s. Try again.", address));
        }, token -> {
            if (waiting[0] != null) waiting[0].dismiss();
            use(app, origin, token);
        }, text -> {
            if (waiting[0] != null) waiting[0].dismiss();
            app.showError(text);
        });
    }

    /** Switches to {@code origin} (null: this device) and opens the library afresh, with nothing of the old server's. */
    private static void use(LibraryActivity app, String origin, String token) {
        var edit = prefs(app).edit();
        if (origin == null) edit.remove(ORIGIN);
        else edit.putString(ORIGIN, origin).putString(TOKEN + origin, token);
        if (!edit.commit()) {
            app.showError(I18n.t("Could not save the setting."));
            return;
        }
        load(app);
        SeedpipeService.failure = null;
        SeedpipeService.updateVersion = null;
        if (origin != null) app.stopService(new Intent(app, SeedpipeService.class));
        app.startActivity(new Intent(app, LibraryActivity.class).setAction(Intent.ACTION_MAIN)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK));
    }
}
