package android.widget;

import android.content.Context;

import dev.dragonfly.javahost.HostRuntimeState;

public class Toast {
    public static final int LENGTH_SHORT = 0;
    public static final int LENGTH_LONG = 1;

    private final CharSequence text;

    private Toast(CharSequence text) {
        this.text = text != null ? text : "";
    }

    public static Toast makeText(Context context, CharSequence text, int duration) {
        return new Toast(text);
    }

    public static Toast makeText(Context context, int resId, int duration) {
        return new Toast("");
    }

    public void show() {
        if (text.length() > 0) {
            HostRuntimeState.recordToast(text.toString());
        }
    }

    public void cancel() {}
}
