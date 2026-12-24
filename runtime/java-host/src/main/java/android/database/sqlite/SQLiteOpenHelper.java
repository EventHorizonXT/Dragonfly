package android.database.sqlite;

import android.content.Context;

public abstract class SQLiteOpenHelper implements AutoCloseable {
    private final SQLiteDatabase db;

    public SQLiteOpenHelper(Context context, String name, SQLiteDatabase.CursorFactory factory, int version) {
        this.db = SQLiteDatabase.openOrCreateDatabase(name != null ? name : ":memory:", factory);
    }

    public abstract void onCreate(SQLiteDatabase db);
    public abstract void onUpgrade(SQLiteDatabase db, int oldVersion, int newVersion);
    public SQLiteDatabase getWritableDatabase() { return db; }
    public SQLiteDatabase getReadableDatabase() { return db; }
    @Override public void close() { db.close(); }
}
