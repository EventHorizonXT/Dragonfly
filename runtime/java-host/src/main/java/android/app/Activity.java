package android.app;

import android.content.Context;
import android.content.ContextWrapper;
import android.view.Window;

public class Activity extends ContextWrapper {
    private final Window window = new Window();

    public Activity(Context base) {
        super(base);
    }

    public Application getApplication() {
        Context app = getApplicationContext();
        return (app instanceof Application a) ? a : new Application(app);
    }

    public Window getWindow() {
        return window;
    }

    public boolean isFinishing() {
        return false;
    }

    public boolean isDestroyed() {
        return false;
    }

    public void runOnUiThread(Runnable action) {
        if (action != null) {
            try {
                action.run();
            } catch (Throwable ignored) {
            }
        }
    }

    public void finish() {
    }
}
