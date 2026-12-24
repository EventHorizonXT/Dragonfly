package android.app;

import android.content.Context;

public class ProgressDialog extends AlertDialog {
    public static final int STYLE_SPINNER = 0;
    public static final int STYLE_HORIZONTAL = 1;

    public ProgressDialog(Context context) { super(context); }
    public ProgressDialog(Context context, int theme) { super(context, theme); }
    public void setProgressStyle(int style) {}
    public void setIndeterminate(boolean indeterminate) {}
    public void setMax(int max) {}
    public void setProgress(int value) {}
    public static ProgressDialog show(Context context, CharSequence title, CharSequence message) {
        return show(context, title, message, true, true);
    }
    public static ProgressDialog show(Context context, CharSequence title, CharSequence message, boolean indeterminate, boolean cancelable) {
        ProgressDialog d = new ProgressDialog(context);
        d.setTitle(title);
        d.setMessage(message);
        d.setCancelable(cancelable);
        d.show();
        return d;
    }
}
