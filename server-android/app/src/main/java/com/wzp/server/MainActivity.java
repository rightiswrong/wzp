package com.wzp.server;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.drawable.BitmapDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.PowerManager;
import android.provider.Settings;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** One screen: start/stop, how to connect (QR, link, address + token), who is here. */
public final class MainActivity extends Activity {
    private static final long REFRESH_MS = 2000;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable tick = this::refresh;
    private boolean visible;
    private boolean running;
    private String link = "";
    private String shownQr = "";

    private TextView state;
    private Button toggle;
    private LinearLayout details;
    private ImageView qr;
    private TextView connect;
    private TextView people;
    private Button battery;
    private Button newToken;

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        LinearLayout col = new LinearLayout(this);
        col.setOrientation(LinearLayout.VERTICAL);
        col.setPadding(dp(20), dp(20), dp(20), dp(20));

        TextView title = text(24);
        title.setText(R.string.app_name);
        col.addView(title);
        state = text(16);
        col.addView(state);
        toggle = button("Start server", v -> toggle());
        col.addView(toggle);

        details = new LinearLayout(this);
        details.setOrientation(LinearLayout.VERTICAL);
        qr = new ImageView(this);
        qr.setContentDescription("Pairing QR code");
        LinearLayout.LayoutParams q = new LinearLayout.LayoutParams(dp(260), dp(260));
        q.gravity = Gravity.CENTER_HORIZONTAL;
        q.topMargin = dp(16);
        details.addView(qr, q);
        connect = text(16);
        connect.setTextIsSelectable(true);
        details.addView(connect);
        details.addView(button("Copy pairing link", v -> copyLink()));
        details.addView(button("Share pairing link", v -> shareLink()));
        people = text(16);
        details.addView(people);
        col.addView(details);

        newToken = button("New access token…", v -> confirmNewToken());
        col.addView(newToken);
        battery = button("Allow running with the screen off", v -> askBattery());
        col.addView(battery);

        ScrollView scroll = new ScrollView(this);
        scroll.setFitsSystemWindows(true);
        scroll.addView(col);
        setContentView(scroll);
        show(new JSONObject());
    }

    @Override
    protected void onStart() {
        super.onStart();
        visible = true;
        refresh();
    }

    @Override
    protected void onStop() {
        visible = false;
        main.removeCallbacks(tick);
        super.onStop();
    }

    private void toggle() {
        toggle.setEnabled(false);
        if (running) {
            startService(new Intent(this, ServerService.class).setAction(ServerService.ACTION_STOP));
        } else {
            if (Build.VERSION.SDK_INT >= 33) {
                // The server runs either way; this is only for the notification.
                requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, 1);
            }
            ServerService.lastError = null;
            startForegroundService(new Intent(this, ServerService.class));
        }
        main.removeCallbacks(tick);
        main.postDelayed(tick, 700);
    }

    private void refresh() {
        main.removeCallbacks(tick);
        ServerService.NATIVE.execute(() -> {
            JSONObject s;
            Bitmap code = null;
            String l = "";
            try {
                s = new JSONObject(Native.status());
                l = s.optString("pairing_link");
                if (!l.isEmpty() && !l.equals(shownQr)) code = render(Native.qr(l));
            } catch (JSONException e) {
                s = new JSONObject();
            }
            JSONObject status = s;
            Bitmap bitmap = code;
            String newLink = l;
            main.post(() -> {
                if (bitmap != null) {
                    BitmapDrawable d = new BitmapDrawable(getResources(), bitmap);
                    d.setFilterBitmap(false); // keep the modules sharp
                    qr.setImageDrawable(d);
                    shownQr = newLink;
                }
                show(status);
                if (visible) {
                    main.removeCallbacks(tick);
                    main.postDelayed(tick, REFRESH_MS);
                }
            });
        });
    }

    private void show(JSONObject s) {
        running = s.optBoolean("running");
        link = s.optString("pairing_link");
        toggle.setEnabled(true);
        toggle.setText(running ? "Stop server" : "Start server");
        details.setVisibility(running ? View.VISIBLE : View.GONE);
        newToken.setVisibility(running ? View.GONE : View.VISIBLE);
        PowerManager pm = getSystemService(PowerManager.class);
        battery.setVisibility(pm.isIgnoringBatteryOptimizations(getPackageName()) ? View.GONE : View.VISIBLE);

        String error = ServerService.lastError;
        if (!running) {
            state.setText(error == null ? "Stopped" : "Could not start: " + error);
            return;
        }
        boolean online = !link.isEmpty();
        state.setText(online ? "Running" : "Running, but this device is not on a local network");
        qr.setVisibility(online ? View.VISIBLE : View.GONE);
        StringBuilder c = new StringBuilder();
        if (online) {
            c.append("In WarzonePhone, open Settings and paste the pairing link as the relay address, or enter:\n");
            JSONArray a = s.optJSONArray("addresses");
            for (int i = 0; a != null && i < a.length(); i++) {
                c.append("\nAddress  ").append(a.optString(i)).append(':').append(s.optInt("port"));
            }
            c.append("\nToken  ").append(s.optString("token"));
        }
        connect.setText(c);

        StringBuilder p = new StringBuilder("Signed in: ").append(s.optInt("online"));
        JSONArray rooms = s.optJSONArray("rooms");
        for (int i = 0; rooms != null && i < rooms.length(); i++) {
            JSONObject r = rooms.optJSONObject(i);
            String name = r.optString("name");
            if (name.startsWith("file-")) name = "File transfer";
            else if (name.startsWith("call-")) name = "Direct call";
            p.append('\n').append(name).append(": ").append(r.optInt("people"));
        }
        people.setText(p);
    }

    /** "side:modules" to a one-pixel-per-module bitmap with the 4-module quiet zone. */
    private static Bitmap render(String code) {
        int colon = code.indexOf(':');
        if (colon < 0) return null;
        int n = Integer.parseInt(code.substring(0, colon));
        int size = n + 8;
        Bitmap b = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888);
        b.eraseColor(Color.WHITE);
        for (int i = 0; i < n * n; i++) {
            if (code.charAt(colon + 1 + i) == '1') b.setPixel(4 + i % n, 4 + i / n, Color.BLACK);
        }
        return b;
    }

    private void copyLink() {
        getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText("Pairing link", link));
        Toast.makeText(this, "Pairing link copied", Toast.LENGTH_SHORT).show();
    }

    private void shareLink() {
        Intent send = new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, link);
        startActivity(Intent.createChooser(send, "Anyone with this link can use the server"));
    }

    private void confirmNewToken() {
        new AlertDialog.Builder(this)
                .setTitle("Create a new access token?")
                .setMessage("Everyone who uses this server has to pair again.")
                .setNegativeButton("Cancel", null)
                .setPositiveButton("New token", (d, w) -> ServerService.NATIVE.execute(() -> {
                    String r = Native.resetToken(ServerService.dataDir(this));
                    main.post(() -> Toast.makeText(this,
                            r.contains("\"error\"") ? r : "New token at the next start", Toast.LENGTH_LONG).show());
                }))
                .show();
    }

    private void askBattery() {
        startActivity(new Intent(
                Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:" + getPackageName())));
    }

    private TextView text(int sp) {
        TextView t = new TextView(this);
        t.setTextSize(sp);
        t.setPadding(0, dp(8), 0, dp(8));
        return t;
    }

    private Button button(String label, View.OnClickListener l) {
        Button b = new Button(this);
        b.setText(label);
        b.setAllCaps(false);
        b.setOnClickListener(l);
        return b;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }
}
