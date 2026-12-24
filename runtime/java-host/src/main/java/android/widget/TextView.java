package android.widget;

import android.content.Context;
import android.view.View;

public class TextView extends View {
    public interface OnEditorActionListener {
        boolean onEditorAction(TextView v, int actionId, android.view.KeyEvent event);
    }

    private CharSequence text = "";

    public TextView(Context context) {
        super(context);
    }

    public void setText(CharSequence text) { this.text = text != null ? text : ""; }
    public void setText(int resId) {}
    public CharSequence getText() { return text; }
    public void setTextColor(int color) {}
    public void setTextColor(android.content.res.ColorStateList colors) {}
    public void setTextSize(float size) {}
    public void setTextSize(int unit, float size) {}
    public void setTypeface(android.graphics.Typeface tf) {}
    public void setTypeface(android.graphics.Typeface tf, int style) {}
    public void setEllipsize(android.text.TextUtils.TruncateAt where) {}
    public void setGravity(int gravity) {}
    public void setSingleLine(boolean singleLine) {}
    public void setMaxLines(int maxLines) {}
    public void setHint(CharSequence hint) {}
    public void setHintTextColor(int color) {}
    public void setOnEditorActionListener(OnEditorActionListener l) {}
    public void addTextChangedListener(android.text.TextWatcher watcher) {}
    public void setMovementMethod(android.text.method.MovementMethod movement) {}
}
