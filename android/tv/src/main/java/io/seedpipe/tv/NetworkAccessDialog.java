package io.seedpipe.tv;

import android.app.AlertDialog;
import android.net.Uri;
import android.text.InputType;
import android.view.View;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import org.json.JSONArray;
import org.json.JSONObject;

/** Settings for the TV's optional HTTPS listener. The PEM inputs are write-only. */
final class NetworkAccessDialog {
    private static final int MAX_PEM = 64 * 1024;
    private static final int DEFAULT_HTTPS_PORT = 7374;

    private final LibraryActivity app;
    private final JSONObject state;
    private final boolean firstSetup;
    private final CheckBox enabled;
    private final EditText hostname, port, origins;
    private final TextView message;
    private AlertDialog dialog;
    private boolean selectingKey;
    private Uri certificateFile, keyFile;
    private String certificateText = "", keyText = "";
    private Button certificateButton, keyButton;

    NetworkAccessDialog(LibraryActivity app, JSONObject state) {
        this.app = app;
        this.state = state;
        String savedHostname = state.optString("hostname");
        firstSetup = !state.optBoolean("enabled") && savedHostname.isEmpty();
        enabled = checkbox("Enable HTTPS", firstSetup || state.optBoolean("enabled"));
        hostname = field("Certificate hostname", savedHostname, InputType.TYPE_CLASS_TEXT);
        port = field("HTTPS port", Integer.toString(state.optInt("port", DEFAULT_HTTPS_PORT)),
                InputType.TYPE_CLASS_NUMBER);
        JSONArray allowed = state.optJSONArray("origins");
        StringBuilder lines = new StringBuilder();
        for (int i = 0; allowed != null && i < allowed.length(); i++) {
            if (i > 0) lines.append('\n');
            lines.append(allowed.optString(i));
        }
        origins = field("Allowed web origins, one per line", lines.toString(),
                InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
        message = app.label(state.isNull("error") ? "" : I18n.t(state.optString("error")),
                16, LibraryActivity.WARNING_SOFT);
        message.setVisibility(state.isNull("error") ? View.GONE : View.VISIBLE);
    }

    void show() {
        LinearLayout form = new LinearLayout(app);
        form.setOrientation(LinearLayout.VERTICAL);
        form.setPadding(app.dp(24), app.dp(4), app.dp(24), app.dp(16));
        form.setFocusableInTouchMode(true);
        if (!state.isNull("https_url")) {
            String url = state.optString("https_url");
            TextView address = app.label(I18n.f("Server URL: %s", url), 17, LibraryActivity.TEXT);
            app.copyOnTap(address, address, url, false);
            form.addView(address);
            form.addView(app.label(I18n.f("Certificate expires: %s (UTC)", state.optString("certificate_expires")),
                    16, LibraryActivity.SOFT));
            form.addView(app.button(I18n.t("Show management token"), LibraryActivity.SECONDARY, this::showToken));
        }
        form.addView(message);
        form.addView(app.label(I18n.t(firstSetup
                        ? "Import both PEM files. The app uses the hostname from a certificate with one DNS name."
                        : "Import both PEM files to install or replace the certificate."),
                16, LibraryActivity.SOFT));
        certificateButton = app.button(I18n.t("Import certificate chain"), LibraryActivity.SECONDARY,
                () -> select(false));
        form.addView(certificateButton);
        keyButton = app.button(I18n.t("Import private key"), LibraryActivity.SECONDARY, () -> select(true));
        form.addView(keyButton);
        LinearLayout advanced = new LinearLayout(app);
        advanced.setOrientation(LinearLayout.VERTICAL);
        advanced.addView(enabled);
        addField(advanced, "Certificate hostname", hostname);
        addField(advanced, "HTTPS port", port);
        addField(advanced, "Allowed web origins, one per line", origins);
        if (firstSetup) {
            advanced.setVisibility(View.GONE);
            Button showAdvanced = app.button(I18n.t("Advanced settings"), LibraryActivity.SECONDARY, () -> {
                boolean opening = advanced.getVisibility() == View.GONE;
                advanced.setVisibility(opening ? View.VISIBLE : View.GONE);
                if (opening) enabled.requestFocus();
            });
            form.addView(showAdvanced);
        }
        form.addView(advanced);

        ScrollView scroll = new ScrollView(app);
        scroll.addView(form);
        dialog = new AlertDialog.Builder(app).setTitle(I18n.t("Network access")).setView(scroll)
                .setNegativeButton(I18n.t("Close"), null)
                .setPositiveButton(I18n.t("Save network settings"), null).create();
        dialog.show();
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(v -> save());
        // Open without focusing a text box and showing the keyboard over the form.
        certificateButton.requestFocus();
    }

    private CheckBox checkbox(String label, boolean checked) {
        CheckBox field = new CheckBox(app);
        field.setText(I18n.t(label));
        field.setChecked(checked);
        return field;
    }

    private EditText field(String label, String value, int type) {
        EditText field = new EditText(app);
        field.setId(View.generateViewId());
        field.setContentDescription(I18n.t(label));
        field.setInputType(type | (type == InputType.TYPE_CLASS_NUMBER ? 0 : InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS));
        field.setText(value);
        return field;
    }

    private void addField(LinearLayout form, String label, EditText field) {
        TextView caption = app.label(I18n.t(label), 16, LibraryActivity.SOFT);
        caption.setLabelFor(field.getId());
        form.addView(caption);
        form.addView(field);
    }

    private void select(boolean key) {
        selectingKey = key;
        new AlertDialog.Builder(app).setTitle(I18n.t(key ? "Import private key" : "Import certificate chain"))
                .setItems(I18n.all("Open PEM file", "Paste PEM text"), (d, index) -> {
                    if (index == 0) app.chooseNetworkPem(this);
                    else paste();
                }).setNegativeButton(I18n.t("Cancel"), null).show();
    }

    void selectPem(Uri uri) {
        if (!dialog.isShowing()) return;
        if (selectingKey) {
            keyFile = uri;
            keyText = "";
            keyButton.setText(I18n.t("Private key selected"));
        } else {
            certificateFile = uri;
            certificateText = "";
            certificateButton.setText(I18n.t("Certificate chain selected"));
        }
    }

    void showPickerUnavailable() {
        paste();
    }

    private void paste() {
        boolean key = selectingKey;
        EditText pem = field("PEM text", "", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
        pem.setSaveEnabled(false);
        pem.setMaxLines(5);
        secure(new AlertDialog.Builder(app).setTitle(I18n.t("Paste PEM text")).setView(pem)
                .setNegativeButton(I18n.t("Cancel"), null)
                .setPositiveButton(I18n.t("Use PEM text"), (d, which) -> {
                    String value = pem.getText().toString().trim();
                    if (key) {
                        keyFile = null;
                        keyText = value;
                        keyButton.setText(I18n.t(value.isEmpty() ? "Import private key" : "Private key selected"));
                    } else {
                        certificateFile = null;
                        certificateText = value;
                        certificateButton.setText(I18n.t(value.isEmpty() ? "Import certificate chain" : "Certificate chain selected"));
                    }
                    pem.setText("");
                }).create()).show();
    }

    /** Keeps a dialog that shows a secret out of screenshots and casts, like the Phone panel. */
    private static AlertDialog secure(AlertDialog dialog) {
        dialog.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        return dialog;
    }

    private void showToken() {
        try {
            String token = LibraryActivity.api().managementToken();
            AlertDialog shown = secure(new AlertDialog.Builder(app).setTitle(I18n.t("Management token"))
                    .setMessage(token).setPositiveButton(I18n.t("Close"), null).create());
            shown.show();
            app.copyFromMessage(shown, AlertDialog.BUTTON_POSITIVE, token, true);
        } catch (IOException error) {
            showError(error.getMessage());
        }
    }

    private void save() {
        int httpsPort;
        try {
            httpsPort = Integer.parseInt(port.getText().toString().trim());
            if (httpsPort < 1 || httpsPort > 65535) throw new NumberFormatException();
        } catch (NumberFormatException error) {
            showError(I18n.t("Enter an HTTPS port from 1 to 65535."));
            return;
        }
        JSONArray allowed = new JSONArray();
        for (String line : origins.getText().toString().split("\n")) {
            if (!line.trim().isEmpty()) allowed.put(line.trim());
        }

        Uri cert = certificateFile, key = keyFile;
        String certPem = certificateText, keyPem = keyText, name = hostname.getText().toString().trim();
        boolean https = enabled.isChecked();
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setEnabled(false);
        dialog.hide();
        app.request(I18n.t("Saving network settings…"), () -> {
            JSONObject settings = new JSONObject().put("enabled", https).put("hostname", name)
                    .put("port", httpsPort).put("origins", allowed)
                    .put("certificate", readPem(cert, certPem)).put("key", readPem(key, keyPem));
            return LibraryActivity.api().saveNetworkAccess(settings);
        }, updated -> {
            dialog.dismiss();
            new NetworkAccessDialog(app, updated).show();
        }, error -> {
            dialog.show();
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).setEnabled(true);
            showError(error);
        });
    }

    private String readPem(Uri uri, String pasted) throws IOException {
        if (uri == null) return pasted;
        try (var input = app.getContentResolver().openInputStream(uri)) {
            if (input == null) throw new IOException(I18n.t("Could not read the selected file"));
            var output = new ByteArrayOutputStream();
            byte[] buffer = new byte[8192];
            for (int count; (count = input.read(buffer)) != -1;) {
                if (count > MAX_PEM - output.size()) throw new IOException(I18n.t("Each PEM file must be at most 64 KiB."));
                output.write(buffer, 0, count);
            }
            return new String(output.toByteArray(), StandardCharsets.UTF_8);
        }
    }

    private void showError(String error) {
        message.setText(error);
        message.setVisibility(View.VISIBLE);
        message.announceForAccessibility(error);
    }
}
