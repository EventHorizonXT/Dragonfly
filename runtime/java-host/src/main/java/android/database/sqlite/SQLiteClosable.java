package android.database.sqlite;

import java.io.Closeable;

public abstract class SQLiteClosable implements Closeable {
    public void acquireReference() {}
    public void releaseReference() {}
    protected abstract void onAllReferencesReleased();
    @Override
    public void close() { onAllReferencesReleased(); }
}
