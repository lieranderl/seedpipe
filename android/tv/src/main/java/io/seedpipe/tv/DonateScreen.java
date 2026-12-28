package io.seedpipe.tv;

import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Typeface;
import android.net.Uri;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * Settings > Support Seedpipe: the ways to donate in a list, and beside it the QR code of the one in
 * focus, for a phone: a TV has no browser to count on. A phone or tablet gets an Open button too.
 */
final class DonateScreen implements LibraryActivity.Panel {
    private final LibraryActivity app;
    private final FrameLayout view;
    private final FrameLayout square;
    private final ImageView image;
    private final TextView address;
    private final Map<Donate.Method, Bitmap> codes = new HashMap<>();
    private final Map<Donate.Method, View> rows = new HashMap<>();
    private Donate.Method shown;
    private View previous;

    DonateScreen(LibraryActivity app) {
        this.app = app;
        view = new FrameLayout(app);
        view.setBackgroundColor(LibraryActivity.BACKGROUND);
        view.setClickable(true);
        LinearLayout page = new LinearLayout(app);
        page.setGravity(Gravity.CENTER_VERTICAL);
        // Inside the TV title-safe area, as the other QR panels. Where Open page can fail, with room
        // under the buttons for the message that says so (not quite enough at the largest font sizes).
        boolean narrow = app.isNarrow();
        page.setPadding(app.edge(72), app.dp(36), app.edge(72), app.dp(app.isTv() ? 36 : 72));
        page.setClipChildren(false);
        if (narrow) page.setOrientation(LinearLayout.VERTICAL);
        image = new ImageView(app);
        square = app.qrSquare(image, I18n.t("QR code that opens the ways to donate"));
        page.addView(square, narrow ? LibraryActivity.margins(app.dp(255), app.dp(255), 0, 0, 0, app.dp(28))
                : LibraryActivity.margins(app.dp(255), app.dp(255), 0, 0, app.dp(48), 0));

        LinearLayout text = app.column();
        text.setClipChildren(false);
        text.addView(LibraryActivity.bold(app.label(I18n.t("Support Seedpipe"), 28, LibraryActivity.TEXT)));
        text.addView(app.label(I18n.t("Seedpipe is free. Donations pay for development time and test devices."), 17, LibraryActivity.MUTED),
                LibraryActivity.margins(-1, -2, 0, app.dp(4), 0, 0));
        text.addView(app.label(I18n.t("Open your phone camera and point it at the code."), 17, LibraryActivity.TEXT),
                LibraryActivity.margins(-1, -2, 0, app.dp(10), 0, app.dp(6)));
        List<Donate.Method> methods = Donate.methods(I18n.language());
        for (Donate.Method method : methods) {
            Bitmap code = LibraryActivity.qrBitmap(method.url());
            if (code != null) codes.put(method, code);
            View row = row(method);
            rows.put(method, row);
            text.addView(row, LibraryActivity.margins(-1, -2, 0, app.dp(8), 0, 0));
        }
        // In full, for whoever types it in, and in place of a code that could not be made.
        address = app.label("", 15, LibraryActivity.SOFT);
        address.setTypeface(Typeface.MONOSPACE);
        text.addView(address, LibraryActivity.margins(-1, -2, app.dp(16), app.dp(12), 0, 0));
        LinearLayout buttons = new LinearLayout(app);
        buttons.setClipChildren(false);
        if (!app.isTv()) {
            buttons.addView(app.button(I18n.t("Open page"), LibraryActivity.PRIMARY, this::open),
                    LibraryActivity.margins(-2, app.dp(48), 0, 0, app.dp(12), 0));
        }
        Button done = app.button(I18n.t("Done"), LibraryActivity.SECONDARY, this::close);
        buttons.addView(done, new LinearLayout.LayoutParams(-2, app.dp(48)));
        text.addView(buttons, LibraryActivity.margins(-2, -2, 0, app.dp(14), 0, 0));
        page.addView(text, narrow ? new LinearLayout.LayoutParams(-1, -2) : new LinearLayout.LayoutParams(0, -2, 1));

        LibraryActivity.FitToScreen fit = new LibraryActivity.FitToScreen(app);
        fit.addView(page, new FrameLayout.LayoutParams(-1, -1));
        view.addView(fit, new FrameLayout.LayoutParams(-1, -1));
        select(methods.get(0));
    }

    private View row(Donate.Method method) {
        String name = I18n.t(method.name()), hint = I18n.t(method.hint());
        LinearLayout row = app.column();
        row.setPadding(app.dp(16), app.dp(8), app.dp(16), app.dp(8));
        row.setFocusable(true);
        row.setClickable(true);
        row.setBackground(app.states(LibraryActivity.SURFACE, LibraryActivity.SURFACE_FOCUSED, 12, true));
        row.addView(LibraryActivity.bold(app.label(name, 18, LibraryActivity.TEXT)));
        row.addView(app.label(hint, 15, LibraryActivity.MUTED));
        row.setContentDescription(name + ". " + hint);
        row.setOnFocusChangeListener((ignored, focused) -> {
            app.lift(row, focused);
            if (focused) select(method);
        });
        // A touch screen focuses nothing.
        row.setOnClickListener(ignored -> select(method));
        return row;
    }

    /** Shows the code and the address of {@code method} together. */
    private void select(Donate.Method method) {
        shown = method;
        for (var row : rows.entrySet()) row.getValue().setSelected(row.getKey() == method);
        Bitmap code = codes.get(method);
        square.setVisibility(code == null ? View.INVISIBLE : View.VISIBLE);
        if (code != null) app.showCode(image, code);
        address.setText(method.url());
    }

    private void open() {
        try {
            app.startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(shown.url())));
        } catch (ActivityNotFoundException | SecurityException error) {
            app.showError(I18n.t("No app on this device can open the page. Scan the code instead."));
        }
    }

    void show() {
        previous = app.openPanel(this, view, rows.get(shown));
    }

    @Override
    public void close() {
        app.closePanel(this, view, previous);
    }
}
