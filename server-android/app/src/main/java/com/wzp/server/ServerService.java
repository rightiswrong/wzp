package com.wzp.server;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.util.Log;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Keeps the server running with the screen off: foreground notification, CPU
 * wake lock and Wi-Fi lock for as long as it is started.
 */
public final class ServerService extends Service {
    static final String ACTION_STOP = "com.wzp.server.STOP";
    static final int PORT = 4433;
    private static final String TAG = "WzpServer";
    private static final String CHANNEL = "server";
    private static final int NOTIFICATION_ID = 1;

    /** All native calls go through here, in order, off the main thread. */
    static final ExecutorService NATIVE = Executors.newSingleThreadExecutor();

    /** Why the last start failed, for the activity; null if it did not. */
    static volatile String lastError;

    private final Handler main = new Handler(Looper.getMainLooper());
    private PowerManager.WakeLock cpu;
    private WifiManager.WifiLock wifi;

    static String dataDir(Context c) {
        return c.getFilesDir().getAbsolutePath() + "/server";
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        // startForeground first, always: Android kills the app otherwise.
        try {
            showNotification("Starting…");
        } catch (IllegalStateException e) {
            // Android 12+ may refuse when it restarts us in the background
            // and the app is not exempt from battery optimisation.
            lastError = "Android stopped the server in the background. Allow running with the screen off.";
            Log.w(TAG, "foreground start refused", e);
            stopSelf();
            return START_NOT_STICKY;
        }
        if (intent != null && ACTION_STOP.equals(intent.getAction())) {
            NATIVE.execute(() -> {
                Native.stop();
                main.post(this::finish);
            });
            return START_NOT_STICKY;
        }
        lock();
        String dir = dataDir(this);
        NATIVE.execute(() -> {
            String error;
            String address = "";
            try {
                JSONObject r = new JSONObject(Native.start(dir, PORT));
                error = r.has("error") ? r.getString("error") : null;
                if (error == null && r.getJSONArray("addresses").length() > 0) {
                    address = r.getJSONArray("addresses").getString(0) + ":" + r.getInt("port");
                }
            } catch (JSONException e) {
                error = e.toString();
            }
            lastError = error;
            String text = address.isEmpty() ? "Running, waiting for Wi-Fi" : "Running on " + address;
            boolean failed = error != null;
            main.post(() -> {
                if (failed) {
                    Log.e(TAG, "start failed: " + lastError);
                    finish();
                } else {
                    showNotification(text);
                }
            });
        });
        // Restarted by the system (with a null intent) if it is ever killed.
        return START_STICKY;
    }

    private void finish() {
        unlock();
        stopForeground(STOP_FOREGROUND_REMOVE);
        stopSelf();
    }

    @Override
    public void onDestroy() {
        unlock();
        NATIVE.execute(Native::stop);
        super.onDestroy();
    }

    @SuppressWarnings("deprecation") // WIFI_MODE_FULL_LOW_LATENCY only works with the screen on
    private void lock() {
        if (cpu == null) {
            PowerManager pm = (PowerManager) getSystemService(POWER_SERVICE);
            cpu = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "wzp:server");
            cpu.setReferenceCounted(false);
        }
        cpu.acquire();
        if (wifi == null) {
            WifiManager wm = (WifiManager) getApplicationContext().getSystemService(WIFI_SERVICE);
            wifi = wm.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "wzp:server");
            wifi.setReferenceCounted(false);
        }
        wifi.acquire();
    }

    private void unlock() {
        if (cpu != null && cpu.isHeld()) cpu.release();
        if (wifi != null && wifi.isHeld()) wifi.release();
    }

    private void showNotification(String text) {
        NotificationManager nm = getSystemService(NotificationManager.class);
        nm.createNotificationChannel(
                new NotificationChannel(CHANNEL, "Server running", NotificationManager.IMPORTANCE_LOW));
        PendingIntent open = PendingIntent.getActivity(
                this, 0, new Intent(this, MainActivity.class), PendingIntent.FLAG_IMMUTABLE);
        PendingIntent stop = PendingIntent.getService(
                this, 1, new Intent(this, ServerService.class).setAction(ACTION_STOP), PendingIntent.FLAG_IMMUTABLE);
        Notification n = new Notification.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.ic_server)
                .setContentTitle(getString(R.string.app_name))
                .setContentText(text)
                .setOngoing(true)
                .setContentIntent(open)
                .addAction(new Notification.Action.Builder(null, "Stop", stop).build())
                .build();
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(NOTIFICATION_ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
        } else {
            startForeground(NOTIFICATION_ID, n);
        }
    }
}
