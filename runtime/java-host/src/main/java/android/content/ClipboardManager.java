package android.content;

public class ClipboardManager {
    private ClipData current;

    public void setPrimaryClip(ClipData clip) {
        this.current = clip;
    }

    public ClipData getPrimaryClip() {
        return current;
    }

    public boolean hasPrimaryClip() {
        return current != null;
    }
}
