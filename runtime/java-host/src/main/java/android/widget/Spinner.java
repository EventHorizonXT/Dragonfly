package android.widget;

import android.content.Context;

public class Spinner extends AdapterView<SpinnerAdapter> {
    private SpinnerAdapter adapter;
    public Spinner(Context context) { super(context); }
    public void setAdapter(SpinnerAdapter adapter) { this.adapter = adapter; }
    public SpinnerAdapter getAdapter() { return adapter; }
}
