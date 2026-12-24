package android.util;

import java.util.TreeMap;

public class SparseArray<E> implements Cloneable {
    private final TreeMap<Integer, E> map = new TreeMap<>();

    public SparseArray() {}
    public SparseArray(int initialCapacity) {}

    public void put(int key, E value) { map.put(key, value); }
    public void append(int key, E value) { map.put(key, value); }
    public E get(int key) { return map.get(key); }
    public E get(int key, E valueIfKeyNotFound) { return map.getOrDefault(key, valueIfKeyNotFound); }
    public void remove(int key) { map.remove(key); }
    public void delete(int key) { map.remove(key); }
    public void clear() { map.clear(); }
    public int size() { return map.size(); }
    public boolean contains(int key) { return map.containsKey(key); }
    public int keyAt(int index) {
        int i = 0;
        for (Integer k : map.keySet()) {
            if (i++ == index) return k;
        }
        throw new IndexOutOfBoundsException("Index: " + index);
    }
    public E valueAt(int index) {
        int i = 0;
        for (E v : map.values()) {
            if (i++ == index) return v;
        }
        throw new IndexOutOfBoundsException("Index: " + index);
    }
}
