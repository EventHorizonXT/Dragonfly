package android.database.sqlite;

import android.content.ContentValues;
import android.database.Cursor;

import java.io.File;
import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

public final class SQLiteDatabase extends SQLiteClosable {
    public static final int OPEN_READWRITE = 0;
    public static final int OPEN_READONLY = 1;
    public static final int CREATE_IF_NECESSARY = 0x10000000;
    public static final int CONFLICT_REPLACE = 5;

    public interface CursorFactory {
        Cursor newCursor(SQLiteDatabase db, Object masterQuery, String editTable, Object query);
    }

    private static final Map<String, SQLiteDatabase> OPEN_DBS = new ConcurrentHashMap<>();
    private final String path;
    private final Map<String, List<Map<String, Object>>> tables = new ConcurrentHashMap<>();
    private boolean open = true;
    private int version = 1;

    private SQLiteDatabase(String path) {
        this.path = path != null ? path : ":memory:";
    }

    public static SQLiteDatabase openOrCreateDatabase(File file, CursorFactory factory) {
        return openOrCreateDatabase(file != null ? file.getAbsolutePath() : ":memory:", factory);
    }

    public static SQLiteDatabase openOrCreateDatabase(String path, CursorFactory factory) {
        return OPEN_DBS.computeIfAbsent(path != null ? path : ":memory:", SQLiteDatabase::new);
    }

    public static SQLiteDatabase openDatabase(String path, CursorFactory factory, int flags) {
        return openOrCreateDatabase(path, factory);
    }

    public static SQLiteDatabase create(CursorFactory factory) {
        return new SQLiteDatabase(":memory:");
    }

    public static boolean deleteDatabase(File file) {
        if (file != null) OPEN_DBS.remove(file.getAbsolutePath());
        return file != null && file.delete();
    }

    public String getPath() { return path; }
    public boolean isOpen() { return open; }
    public boolean isReadOnly() { return false; }
    public int getVersion() { return version; }
    public void setVersion(int version) { this.version = version; }
    public void beginTransaction() {}
    public void setTransactionSuccessful() {}
    public void endTransaction() {}
    public boolean inTransaction() { return false; }

    public void execSQL(String sql) {}
    public void execSQL(String sql, Object[] bindArgs) {}

    public long insert(String table, String nullColumnHack, ContentValues values) {
        return insertWithOnConflict(table, nullColumnHack, values, 0);
    }

    public long insertOrThrow(String table, String nullColumnHack, ContentValues values) {
        return insert(table, nullColumnHack, values);
    }

    public long replace(String table, String nullColumnHack, ContentValues values) {
        return insertWithOnConflict(table, nullColumnHack, values, CONFLICT_REPLACE);
    }

    public long insertWithOnConflict(String table, String nullColumnHack, ContentValues values, int conflictAlgorithm) {
        List<Map<String, Object>> rows = tables.computeIfAbsent(table != null ? table : "default",
                k -> Collections.synchronizedList(new ArrayList<>()));
        Map<String, Object> row = new LinkedHashMap<>();
        if (values != null) {
            for (String key : values.keySet()) {
                row.put(key, values.get(key));
            }
        }
        rows.add(row);
        return rows.size();
    }

    public int update(String table, ContentValues values, String whereClause, String[] whereArgs) {
        return 0;
    }

    public int delete(String table, String whereClause, String[] whereArgs) {
        List<Map<String, Object>> rows = tables.get(table);
        if (rows == null) return 0;
        if (whereClause == null || whereClause.isEmpty()) {
            int n = rows.size();
            rows.clear();
            return n;
        }
        return 0;
    }

    public Cursor rawQuery(String sql, String[] selectionArgs) {
        return new EmptyCursor();
    }

    public Cursor query(String table, String[] columns, String selection, String[] selectionArgs,
                        String groupBy, String having, String orderBy) {
        return query(table, columns, selection, selectionArgs, groupBy, having, orderBy, null);
    }

    public Cursor query(String table, String[] columns, String selection, String[] selectionArgs,
                        String groupBy, String having, String orderBy, String limit) {
        return new EmptyCursor();
    }

    @Override
    protected void onAllReferencesReleased() {
        open = false;
    }

    private static final class EmptyCursor implements Cursor {
        private boolean closed = false;
        private int pos = -1;
        @Override public int getCount() { return 0; }
        @Override public int getPosition() { return pos; }
        @Override public boolean move(int offset) { return false; }
        @Override public boolean moveToPosition(int position) { return false; }
        @Override public boolean moveToFirst() { return false; }
        @Override public boolean moveToLast() { return false; }
        @Override public boolean moveToNext() { return false; }
        @Override public boolean moveToPrevious() { return false; }
        @Override public boolean isFirst() { return false; }
        @Override public boolean isLast() { return false; }
        @Override public boolean isBeforeFirst() { return true; }
        @Override public boolean isAfterLast() { return true; }
        @Override public int getColumnIndex(String columnName) { return -1; }
        @Override public int getColumnIndexOrThrow(String columnName) { return -1; }
        @Override public String getColumnName(int columnIndex) { return ""; }
        @Override public String[] getColumnNames() { return new String[0]; }
        @Override public int getColumnCount() { return 0; }
        @Override public byte[] getBlob(int columnIndex) { return new byte[0]; }
        @Override public String getString(int columnIndex) { return null; }
        @Override public short getShort(int columnIndex) { return 0; }
        @Override public int getInt(int columnIndex) { return 0; }
        @Override public long getLong(int columnIndex) { return 0; }
        @Override public float getFloat(int columnIndex) { return 0; }
        @Override public double getDouble(int columnIndex) { return 0; }
        @Override public int getType(int columnIndex) { return FIELD_TYPE_NULL; }
        @Override public boolean isNull(int columnIndex) { return true; }
        @Override public boolean isClosed() { return closed; }
        @Override public void close() { closed = true; }
    }
}
