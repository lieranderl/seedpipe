package io.seedpipe.tv;

import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.DialogInterface;
import android.content.Intent;
import android.content.SharedPreferences;
import android.net.Uri;
import android.provider.Settings;
import android.util.Log;
import android.widget.Button;
import java.io.File;
import java.util.Locale;

/**
 * The updater's screens: Settings > About > Check for updates, the once-a-day check when
 * Check automatically is on, the offer, the download with its progress, Android's "install
 * unknown apps" permission, and the hand-over to the package installer ({@link Updater}).
 */
final class UpdateFlow {
    private final LibraryActivity app;
    /** An automatic check is in flight. */
    private boolean checking;

    UpdateFlow(LibraryActivity app) {
        this.app = app;
    }

    /**
     * The activity came to the front: finish an install that waited for Android's permission or
     * for the app to be in front (kept in the preferences, since Android may restart the app
     * when the permission is granted), else check if due.
     */
    void started() {
        if (resumeWaiting()) return;
        SharedPreferences prefs = Updater.prefs(app);
        // On the main thread while nothing runs, so it never deletes a download in progress.
        if (!app.busy) Updater.cleanUp(app);
        long now = System.currentTimeMillis();
        if (checking || !prefs.getBoolean(Updater.AUTO, false) || !Updates.due(prefs.getLong(Updater.LAST_CHECK, 0), now)) return;
        checking = true;
        // Counted from the start, so a check that fails (offline) waits a day too.
        prefs.edit().putLong(Updater.LAST_CHECK, now).apply();
        Thread thread = new Thread(() -> {
            Updater.Release release = null;
            try {
                release = Updater.check(app);
            } catch (Exception error) {
                Log.i(LibraryActivity.TAG, "Update check failed", error);
            }
            Updater.Release found = release;
            app.runOnUiThread(() -> {
                checking = false;
                if (found == null || found.versionCode <= Updater.installedCode(app)) return;
                // Offered once per release; Settings > About > Check for updates offers it again.
                if (found.versionCode == prefs.getLong(Updater.OFFERED, 0) || !app.idle()) return;
                prefs.edit().putLong(Updater.OFFERED, found.versionCode).apply();
                offer(found);
            });
        }, "seedpipe-update-check");
        thread.setDaemon(true);
        thread.start();
    }

    /**
     * A request ended (posted after its result ran): an install that waited because one was
     * running continues now. When Android restarts the app as the permission is granted, the
     * library's first request is still running at onStart.
     */
    void requestEnded() {
        if (app.idle()) resumeWaiting();
    }

    /**
     * Continues the install kept in the preferences, if any and nothing runs. It goes through
     * {@link #install} again, so a download that ended in the background and never asked for
     * Android's permission asks for it now. True when there was one to continue.
     */
    private boolean resumeWaiting() {
        SharedPreferences prefs = Updater.prefs(app);
        String waiting = prefs.getString(Updater.WAITING, null);
        if (waiting == null || app.busy) return false;
        prefs.edit().remove(Updater.WAITING).apply();
        File apk = new File(waiting);
        if (apk.isFile()) install(apk);
        return true;
    }

    /** Settings > About > Check for updates. */
    void checkNow() {
        app.request(I18n.t("Checking for updates…"), () -> {
            Updater.cleanUp(app);
            return Updater.check(app);
        }, release -> {
            if (release.versionCode > Updater.installedCode(app)) offer(release);
            else app.showError(I18n.f("Seedpipe %s is the newest version.", Updater.installedName(app)));
        });
    }

    /** The newest version the last check found, when it is newer than this install; else null. */
    String available() {
        String latest = Updater.prefs(app).getString(Updater.LATEST, null);
        return latest != null && Updates.versionCode(latest) > Updater.installedCode(app) ? latest : null;
    }

    private void offer(Updater.Release release) {
        String size = release.apkSize > 0 ? String.format(Locale.ROOT, " (%.0f MiB)", release.apkSize / (1024.0 * 1024.0)) : "";
        AlertDialog ask = new AlertDialog.Builder(app)
                .setTitle(I18n.f("Seedpipe %s is available", release.version))
                .setMessage(I18n.f("This TV has %1$s. Update downloads the new version from GitHub%2$s, checks it,"
                        + " and Android asks you to confirm the install. Seedpipe closes while it installs, so playback"
                        + " stops for a moment; the library and settings stay.", Updater.installedName(app), size))
                .setNegativeButton(I18n.t("Later"), null)
                .setPositiveButton(I18n.t("Update"), (dialog, which) -> download(release))
                .show();
        // It may open by itself over whatever the viewer was doing: a stray OK must not start it.
        Button later = ask.getButton(DialogInterface.BUTTON_NEGATIVE);
        if (later != null) later.requestFocus();
    }

    private void download(Updater.Release release) {
        String pending = I18n.f("Downloading Seedpipe %s…", release.version);
        app.request(pending, () -> Updater.download(app, release,
                (done, total) -> app.runOnUiThread(() -> app.progress(pending + " " + Updates.progress(done, total)))),
                this::install);
    }

    /**
     * Installs at once when Android lets Seedpipe install apps; otherwise asks for that first.
     * A download that ended while the app was in the background waits for it to come back:
     * Android would not show its confirmation screen from there.
     */
    private void install(File apk) {
        if (!app.idle()) {
            Updater.prefs(app).edit().putString(Updater.WAITING, apk.getPath()).apply();
            return;
        }
        if (app.getPackageManager().canRequestPackageInstalls()) {
            commit(apk);
            return;
        }
        new AlertDialog.Builder(app).setTitle(I18n.t("Allow Seedpipe to install the update?"))
                .setMessage(I18n.t("Android installs updates from an app only once you allow it. On the next screen,"
                        + " allow Seedpipe to install unknown apps, then press Back: the update continues."))
                .setNegativeButton(I18n.t("Cancel"), null)
                .setPositiveButton(I18n.t("Open settings"), (dialog, which) -> {
                    try {
                        Updater.prefs(app).edit().putString(Updater.WAITING, apk.getPath()).apply();
                        app.startActivity(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                                Uri.parse("package:" + app.getPackageName())));
                    } catch (ActivityNotFoundException | SecurityException missing) {
                        // Some TVs lack that screen: the package installer asks in its own way.
                        Updater.prefs(app).edit().remove(Updater.WAITING).apply();
                        commit(apk);
                    }
                })
                .show();
    }

    private void commit(File apk) {
        app.request(I18n.t("Starting the install…"), () -> {
            Updater.install(app, apk);
            return apk;
        }, done -> app.showError(I18n.t("Confirm the update on the screen Android shows.")));
    }
}
