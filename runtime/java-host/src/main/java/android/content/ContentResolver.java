package android.content;

import android.net.Uri;

import java.io.FileInputStream;
import java.io.FileNotFoundException;
import java.io.InputStream;

public class ContentResolver {
    public InputStream openInputStream(Uri uri) throws FileNotFoundException {
        if (uri != null && "file".equalsIgnoreCase(uri.getScheme()) && uri.getPath() != null) {
            return new FileInputStream(uri.getPath());
        }
        throw new FileNotFoundException("Unsupported URI: " + uri);
    }

    public String getType(Uri uri) {
        return null;
    }
}
