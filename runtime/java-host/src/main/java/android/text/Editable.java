package android.text;

public interface Editable extends CharSequence, Appendable {
    void clear();
    Editable replace(int st, int en, CharSequence source);
    Editable insert(int where, CharSequence text);
    Editable delete(int st, int en);
}
