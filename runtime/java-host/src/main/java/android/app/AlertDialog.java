package android.app;

import android.content.Context;
import android.content.DialogInterface;
import android.graphics.Bitmap;
import android.net.Uri;
import android.view.View;
import android.view.ViewGroup;
import android.widget.ImageView;
import android.widget.TextView;

import dev.dragonfly.javahost.HostRuntimeState;

/**
 * Intercepts Quark / UC / Aliyun / Baidu / 115 QR login AlertDialogs constructed by CatVod JAR spiders:
 * walks the view hierarchy for any ImageView Bitmap / URI + title/message text and publishes a live
 * QR login payload to Dragonfly UI (desktop & iOS) so users can scan & authenticate natively!
 */
public class AlertDialog extends Dialog {
    private CharSequence title = "";
    private CharSequence message = "";

    public AlertDialog(Context context) {
        super(context);
    }

    public AlertDialog(Context context, int themeResId) {
        super(context, themeResId);
    }

    @Override
    public void setTitle(CharSequence title) {
        this.title = title != null ? title : "";
    }

    public void setMessage(CharSequence message) {
        this.message = message != null ? message : "";
    }

    public void setView(View view) {
        this.contentView = view;
    }

    @Override
    public void show() {
        super.show();
        inspectAndCaptureQr(contentView);
    }

    @Override
    public void dismiss() {
        super.dismiss();
        HostRuntimeState.clearPendingQr();
    }

    private void inspectAndCaptureQr(View root) {
        if (root == null) return;
        StringBuilder texts = new StringBuilder();
        if (message != null && message.length() > 0) texts.append(message);
        Bitmap[] foundBmp = new Bitmap[1];
        Uri[] foundUri = new Uri[1];
        walk(root, foundBmp, foundUri, texts);
        String t = (title != null && title.length() > 0) ? title.toString() : "网盘扫码授权";
        String m = texts.toString().trim();
        if (foundBmp[0] != null) {
            HostRuntimeState.captureQrBitmap(t, m, foundBmp[0]);
        } else if (foundUri[0] != null) {
            HostRuntimeState.captureQrUrl(t, m, foundUri[0].toString());
        }
    }

    private static void walk(View v, Bitmap[] bmpOut, Uri[] uriOut, StringBuilder textOut) {
        if (v == null) return;
        if (v instanceof ImageView iv) {
            if (bmpOut[0] == null && iv.getCapturedBitmap() != null) {
                bmpOut[0] = iv.getCapturedBitmap();
            }
            if (uriOut[0] == null && iv.getCapturedUri() != null) {
                uriOut[0] = iv.getCapturedUri();
            }
        } else if (v instanceof TextView tv) {
            CharSequence cs = tv.getText();
            if (cs != null && cs.length() > 0) {
                if (textOut.length() > 0) textOut.append('\n');
                textOut.append(cs);
            }
        }
        if (v instanceof ViewGroup vg) {
            for (int i = 0; i < vg.getChildCount(); i++) {
                walk(vg.getChildAt(i), bmpOut, uriOut, textOut);
            }
        }
    }

    public static class Builder {
        private final AlertDialog dialog;

        public Builder(Context context) {
            this.dialog = new AlertDialog(context);
        }

        public Builder(Context context, int themeResId) {
            this.dialog = new AlertDialog(context, themeResId);
        }

        public Context getContext() { return dialog.getContext(); }
        public Builder setTitle(CharSequence title) { dialog.setTitle(title); return this; }
        public Builder setTitle(int titleId) { return this; }
        public Builder setMessage(CharSequence message) { dialog.setMessage(message); return this; }
        public Builder setMessage(int messageId) { return this; }
        public Builder setView(View view) { dialog.setView(view); return this; }
        public Builder setCancelable(boolean cancelable) { dialog.setCancelable(cancelable); return this; }
        public Builder setOnDismissListener(OnDismissListener l) { dialog.setOnDismissListener(l); return this; }
        public Builder setOnCancelListener(OnCancelListener l) { dialog.setOnCancelListener(l); return this; }
        public Builder setPositiveButton(CharSequence text, OnClickListener listener) { return this; }
        public Builder setNegativeButton(CharSequence text, OnClickListener listener) { return this; }
        public Builder setNeutralButton(CharSequence text, OnClickListener listener) { return this; }
        public Builder setItems(CharSequence[] items, OnClickListener listener) { return this; }

        public AlertDialog create() {
            return dialog;
        }

        public AlertDialog show() {
            dialog.show();
            return dialog;
        }
    }
}
