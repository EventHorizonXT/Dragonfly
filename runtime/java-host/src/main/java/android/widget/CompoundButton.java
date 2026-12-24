package android.widget;

import android.content.Context;

public abstract class CompoundButton extends TextView {
    public interface OnCheckedChangeListener {
        void onCheckedChanged(CompoundButton buttonView, boolean isChecked);
    }
    private boolean checked;
    public CompoundButton(Context context) { super(context); }
    public void setChecked(boolean checked) { this.checked = checked; }
    public boolean isChecked() { return checked; }
    public void setOnCheckedChangeListener(OnCheckedChangeListener listener) {}
}
