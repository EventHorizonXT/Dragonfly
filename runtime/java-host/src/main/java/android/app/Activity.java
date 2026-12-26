package android.app;

import android.content.ComponentName;
import android.content.Context;
import android.content.ContextWrapper;
import android.content.Intent;
import android.view.Window;

public class Activity extends ContextWrapper {
    private final Window window = new Window();
    private Intent intent = new Intent();

    public Activity(Context base) {
        super(base);
    }

    public ComponentName getComponentName() {
        return new ComponentName(getPackageName(), "dev.dragonfly.app.MainActivity");
    }

    public String getLocalClassName() {
        return "MainActivity";
    }

    public Intent getIntent() {
        return intent;
    }

    public void setIntent(Intent newIntent) {
        this.intent = newIntent != null ? newIntent : new Intent();
    }

    public CharSequence getTitle() {
        return "Dragonfly";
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
