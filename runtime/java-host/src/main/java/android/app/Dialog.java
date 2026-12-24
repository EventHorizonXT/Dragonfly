package android.app;

import android.content.Context;
import android.content.DialogInterface;
import android.view.View;
import android.view.Window;

public class Dialog implements DialogInterface {
    protected final Context context;
    protected final Window window = new Window();
    protected View contentView;
    protected boolean showing = false;
    protected OnDismissListener dismissListener;
    protected OnCancelListener cancelListener;

    public Dialog(Context context) {
        this.context = context;
    }

    public Dialog(Context context, int themeResId) {
        this.context = context;
    }

    public Context getContext() { return context; }
    public Window getWindow() { return window; }
    public void setContentView(View view) { this.contentView = view; }
    public void setCancelable(boolean flag) {}
    public void setCanceledOnTouchOutside(boolean cancel) {}
    public void setTitle(CharSequence title) {}
    public void setOnDismissListener(OnDismissListener listener) { this.dismissListener = listener; }
    public void setOnCancelListener(OnCancelListener listener) { this.cancelListener = listener; }
    public boolean isShowing() { return showing; }

    public void show() {
        showing = true;
    }

    @Override
    public void dismiss() {
        if (showing) {
            showing = false;
            if (dismissListener != null) dismissListener.onDismiss(this);
        }
    }

    @Override
    public void cancel() {
        if (showing) {
            showing = false;
            if (cancelListener != null) cancelListener.onCancel(this);
            if (dismissListener != null) dismissListener.onDismiss(this);
        }
    }
}
