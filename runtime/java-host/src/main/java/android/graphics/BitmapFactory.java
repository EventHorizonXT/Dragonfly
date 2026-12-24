package android.graphics;

import java.io.ByteArrayOutputStream;
import java.io.FileInputStream;
import java.io.InputStream;
import java.util.Arrays;

public class BitmapFactory {
    public static class Options {
        public boolean inJustDecodeBounds = false;
        public int inSampleSize = 1;
        public int outWidth = 256;
        public int outHeight = 256;
        public String outMimeType = "image/png";
    }

    public static Bitmap decodeByteArray(byte[] data, int offset, int length) {
        if (data == null || length <= 0) return null;
        return Bitmap.fromRawBytes(Arrays.copyOfRange(data, offset, Math.min(data.length, offset + length)));
    }

    public static Bitmap decodeByteArray(byte[] data, int offset, int length, Options opts) {
        return decodeByteArray(data, offset, length);
    }

    public static Bitmap decodeStream(InputStream is) {
        if (is == null) return null;
        try {
            ByteArrayOutputStream baos = new ByteArrayOutputStream();
            byte[] buf = new byte[8192];
            int n;
            while ((n = is.read(buf)) > 0) baos.write(buf, 0, n);
            return Bitmap.fromRawBytes(baos.toByteArray());
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static Bitmap decodeFile(String pathName) {
        if (pathName == null) return null;
        try (FileInputStream fis = new FileInputStream(pathName)) {
            return decodeStream(fis);
        } catch (Throwable ignored) {
            return null;
        }
    }
}
