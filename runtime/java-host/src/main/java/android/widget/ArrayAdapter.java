package android.widget;

import android.content.Context;
import android.view.View;
import android.view.ViewGroup;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

public class ArrayAdapter<T> implements ListAdapter {
    private final Context context;
    private final List<T> items;

    public ArrayAdapter(Context context, int resource) {
        this.context = context;
        this.items = new ArrayList<>();
    }

    public ArrayAdapter(Context context, int resource, T[] objects) {
        this.context = context;
        this.items = new ArrayList<>(objects != null ? Arrays.asList(objects) : List.of());
    }

    public ArrayAdapter(Context context, int resource, List<T> objects) {
        this.context = context;
        this.items = new ArrayList<>(objects != null ? objects : List.of());
    }

    public void add(T object) { items.add(object); }
    public void clear() { items.clear(); }
    public void notifyDataSetChanged() {}
    @Override public int getCount() { return items.size(); }
    @Override public T getItem(int position) { return items.get(position); }
    @Override public long getItemId(int position) { return position; }
    @Override public View getView(int position, View convertView, ViewGroup parent) { return new TextView(context); }
    @Override public boolean isEmpty() { return items.isEmpty(); }
    @Override public boolean areAllItemsEnabled() { return true; }
    @Override public boolean isEnabled(int position) { return true; }
}
