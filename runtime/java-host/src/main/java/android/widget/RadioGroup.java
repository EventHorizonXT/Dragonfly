package android.widget;

import android.content.Context;

public class RadioGroup extends LinearLayout {
    public interface OnCheckedChangeListener {
        void onCheckedChanged(RadioGroup group, int checkedId);
    }
    private int checkedId = -1;
    public RadioGroup(Context context) { super(context); }
    public void check(int id) { this.checkedId = id; }
    public int getCheckedRadioButtonId() { return checkedId; }
    public void setOnCheckedChangeListener(OnCheckedChangeListener listener) {}
}
