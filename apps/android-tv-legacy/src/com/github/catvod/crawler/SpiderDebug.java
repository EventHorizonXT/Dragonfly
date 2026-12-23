package com.github.catvod.crawler;

import android.util.Log;

/**
 * Debug logger expected by TVBox DEX spiders on Android 4.4+.
 */
@SuppressWarnings("unused")
public class SpiderDebug {
    private static final String TAG = "SpiderDebug";

    public static void log(Throwable th) {
        if (th != null) Log.d(TAG, th.getMessage(), th);
    }

    public static void log(String msg) {
        if (msg != null) Log.d(TAG, msg);
    }
}
