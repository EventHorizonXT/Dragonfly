package com.github.catvod.crawler;

import android.util.Log;

/**
 * Standard CatVod SpiderDebug logger invoked by dynamic TVBox JAR spiders.
 */
@SuppressWarnings("unused")
public class SpiderDebug {
    private static final String TAG = "SpiderDebug";

    public static void log(Throwable th) {
        if (th != null) {
            Log.e(TAG, th.getMessage() != null ? th.getMessage() : th.toString(), th);
        }
    }

    public static void log(String msg) {
        if (msg != null) {
            Log.d(TAG, msg);
        }
    }
}
