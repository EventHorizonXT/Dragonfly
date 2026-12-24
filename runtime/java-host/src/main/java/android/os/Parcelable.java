package android.os;

public interface Parcelable {
    interface Creator<T> {
        T createFromParcel(Object source);
        T[] newArray(int size);
    }

    int describeContents();
    void writeToParcel(Object dest, int flags);
}
