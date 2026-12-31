package dev.dragonfly.android.player;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.os.Build;
import android.os.IBinder;

import androidx.annotation.Nullable;
import androidx.core.app.NotificationCompat;
import androidx.core.app.ServiceCompat;

import dev.dragonfly.android.R;

/** Lightweight media playback foreground service used only for explicit background-audio mode. */
public final class PlaybackBackgroundService extends Service {
    public static final String ACTION_CONTROL = "dev.dragonfly.android.PLAYBACK_SERVICE_CONTROL";
    public static final String EXTRA_COMMAND = "command";
    public static final String EXTRA_IS_LIVE = "is_live";
    public static final int COMMAND_TOGGLE = 1;
    public static final int COMMAND_NEXT = 2;
    public static final int COMMAND_STOP = 3;
    private static final int NOTIFICATION_ID = 261229;
    private static final String CHANNEL_ID = "dragonfly_playback";
    private static final String EXTRA_TITLE = "title";
    private static final String EXTRA_SUBTITLE = "subtitle";

    public static final int COMMAND_FAILED = 4;
    private static String activeOwner;
    private static long generation;
    private static final String SESSION = "generation";

    private static String owner(boolean live) { return live ? "LIVE" : "VOD"; }

    public static boolean owns(boolean live) { return owner(live).equals(activeOwner); }

    public static boolean accepts(Intent intent, boolean live) {
        int cmd = intent.getIntExtra(EXTRA_COMMAND, 0);
        return intent.getLongExtra(SESSION, -1) == generation
                && (owns(live) || (cmd == COMMAND_FAILED && activeOwner == null));
    }

    public static boolean start(Context context, String title, String subtitle, boolean live, boolean paused) {
        if (context == null) return false;
        long request = owns(live) ? generation : generation + 1;
        try {
            Intent intent = new Intent(context, PlaybackBackgroundService.class)
                    .putExtra(EXTRA_TITLE, title).putExtra(EXTRA_SUBTITLE, subtitle)
                    .putExtra(EXTRA_IS_LIVE, live).putExtra("paused", paused)
                    .putExtra(SESSION, request);
            android.content.ComponentName result = Build.VERSION.SDK_INT >= 26
                    ? context.startForegroundService(intent) : context.startService(intent);
            if (result == null) return false;
            generation = request;
            activeOwner = owner(live);
            return true;
        } catch (RuntimeException error) {
            android.util.Log.w("PlaybackService", "Start failed " + error.getClass().getSimpleName());
            return false;
        }
    }

    public static void stop(Context context, boolean live) {
        if (!owns(live)) return;
        activeOwner = null;
        ++generation;
        try {
            context.stopService(new Intent(context, PlaybackBackgroundService.class));
        } catch (RuntimeException error) {
            android.util.Log.w("PlaybackService", "Stop failed " + error.getClass().getSimpleName());
        }
    }

    public static void requestNotifications(androidx.activity.ComponentActivity activity,
            androidx.activity.result.ActivityResultLauncher<String> launcher) {
        if (Build.VERSION.SDK_INT < 33 || androidx.core.content.ContextCompat.checkSelfPermission(
                activity, android.Manifest.permission.POST_NOTIFICATIONS)
                == android.content.pm.PackageManager.PERMISSION_GRANTED) return;
        android.content.SharedPreferences prefs = activity.getSharedPreferences("playback_notifications", MODE_PRIVATE);
        if (prefs.getBoolean("asked", false)) return;
        prefs.edit().putBoolean("asked", true).apply();
        launcher.launch(android.Manifest.permission.POST_NOTIFICATIONS);
    }

    @Override
    public void onCreate() {
        super.onCreate();
        createChannel();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent == null) {
            stopSelf(startId);
            return START_NOT_STICKY;
        }
        String title = intent.getStringExtra(EXTRA_TITLE);
        String subtitle = intent.getStringExtra(EXTRA_SUBTITLE);
        boolean isLive = intent.getBooleanExtra(EXTRA_IS_LIVE, false);
        if (!owns(isLive) || intent.getLongExtra(SESSION, -1) != generation) {
            if (activeOwner == null) stopSelf(startId);
            return START_NOT_STICKY;
        }
        boolean paused = intent.getBooleanExtra("paused", false);
        try {
            Notification notification = buildNotification(title, subtitle, isLive, paused);
            int type = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q
                    ? android.content.pm.ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK : 0;
            ServiceCompat.startForeground(this, NOTIFICATION_ID, notification, type);
        } catch (Throwable ignored) {
            // Notification permission or OEM foreground restrictions must not kill playback.
            try {
                startForeground(NOTIFICATION_ID, buildNotification(title, subtitle, isLive, paused));
            } catch (RuntimeException error) {
                android.util.Log.w("PlaybackService", "Promotion failed " + error.getClass().getSimpleName());
                activeOwner = null;
                stopSelf(startId);
                sendBroadcast(new Intent(ACTION_CONTROL).setPackage(getPackageName())
                        .setData(android.net.Uri.parse(PlaybackUiPolicy.controlUri(isLive, generation, COMMAND_FAILED)))
                        .putExtra(EXTRA_COMMAND, COMMAND_FAILED).putExtra(EXTRA_IS_LIVE, isLive)
                        .putExtra(SESSION, generation));
            }
        }
        return START_NOT_STICKY;
    }

    private void createChannel() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return;
        try {
            NotificationChannel channel = new NotificationChannel(
                    CHANNEL_ID, "Dragonfly 后台播放", NotificationManager.IMPORTANCE_LOW);
            channel.setSound(null, null);
            channel.enableVibration(false);
            NotificationManager manager = getSystemService(NotificationManager.class);
            if (manager != null) manager.createNotificationChannel(channel);
        } catch (Throwable ignored) {
        }
    }

    public static android.content.IntentFilter controlFilter() {
        android.content.IntentFilter filter = new android.content.IntentFilter(ACTION_CONTROL);
        filter.addDataScheme("dragonfly");
        filter.addDataAuthority("playback-bg", null);
        return filter;
    }

    private PendingIntent broadcast(int command, boolean isLive, int requestCode) {
        Intent intent = new Intent(ACTION_CONTROL).setPackage(getPackageName())
                .setData(android.net.Uri.parse(PlaybackUiPolicy.controlUri(isLive, generation, command)))
                .putExtra(SESSION, generation).putExtra(EXTRA_COMMAND, command)
                .putExtra(EXTRA_IS_LIVE, isLive);
        int flags = PendingIntent.FLAG_UPDATE_CURRENT
                | (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M ? PendingIntent.FLAG_IMMUTABLE : 0);
        return PendingIntent.getBroadcast(this, requestCode, intent, flags);
    }

    private Notification buildNotification(String title, String subtitle, boolean isLive, boolean paused) {
        Class<?> targetActivity = isLive
                ? dev.dragonfly.android.ui.LiveActivity.class
                : PlayerActivity.class;
        Intent openIntent = new Intent(this, targetActivity)
                .setData(android.net.Uri.parse(PlaybackUiPolicy.controlUri(isLive, generation, 0)))
                .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        int flags = PendingIntent.FLAG_UPDATE_CURRENT
                | (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M ? PendingIntent.FLAG_IMMUTABLE : 0);
        PendingIntent contentIntent = PendingIntent.getActivity(this, isLive ? 270 : 260, openIntent, flags);
        String nextLabel = isLive ? "下一台" : "下一集";
        int reqBase = isLive ? 270 : 260;
        NotificationCompat.Builder builder = new NotificationCompat.Builder(this, CHANNEL_ID)
                .setSmallIcon(android.R.drawable.ic_media_play)
                .setContentTitle(title != null && !title.isEmpty() ? title : "Dragonfly")
                .setContentText(subtitle != null && !subtitle.isEmpty() ? subtitle : "后台播放中")
                .setContentIntent(contentIntent)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setCategory(NotificationCompat.CATEGORY_TRANSPORT)
                .setPriority(NotificationCompat.PRIORITY_LOW)
                .addAction(android.R.drawable.ic_media_next, nextLabel, broadcast(COMMAND_NEXT, isLive, reqBase + 1))
                .addAction(paused ? android.R.drawable.ic_media_play : android.R.drawable.ic_media_pause, paused ? "继续" : "暂停", broadcast(COMMAND_TOGGLE, isLive, reqBase + 2))
                .addAction(android.R.drawable.ic_menu_close_clear_cancel, "停止", broadcast(COMMAND_STOP, isLive, reqBase + 3));
        return builder.build();
    }

    @Override
    public void onDestroy() {
        try {
            ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE);
        } catch (Throwable ignored) {
            try {
                stopForeground(true);
            } catch (Throwable ignoredAgain) {
            }
        }
        super.onDestroy();
    }

    @Nullable
    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
