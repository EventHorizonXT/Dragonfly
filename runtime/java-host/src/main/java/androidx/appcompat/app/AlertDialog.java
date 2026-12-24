package androidx.appcompat.app;

import android.content.Context;

/** Maps androidx.appcompat.app.AlertDialog directly to our QR-capturing android.app.AlertDialog shim. */
public class AlertDialog extends android.app.AlertDialog {
    public AlertDialog(Context context) {
        super(context);
    }

    public AlertDialog(Context context, int themeResId) {
        super(context, themeResId);
    }

    public static class Builder extends android.app.AlertDialog.Builder {
        public Builder(Context context) {
            super(context);
        }

        public Builder(Context context, int themeResId) {
            super(context, themeResId);
        }
    }
}
