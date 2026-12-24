package android.util;

import java.nio.charset.StandardCharsets;

/** Full Android android.util.Base64 shim supporting DEFAULT, NO_WRAP, NO_PADDING, URL_SAFE, CRLF. */
public class Base64 {
    public static final int DEFAULT = 0;
    public static final int NO_PADDING = 1;
    public static final int NO_WRAP = 2;
    public static final int CRLF = 4;
    public static final int URL_SAFE = 8;
    public static final int NO_CLOSE = 16;

    public static byte[] decode(String str, int flags) {
        if (str == null) return new byte[0];
        return decode(str.getBytes(StandardCharsets.UTF_8), flags);
    }

    public static byte[] decode(byte[] input, int flags) {
        if (input == null || input.length == 0) return new byte[0];
        return decode(input, 0, input.length, flags);
    }

    public static byte[] decode(byte[] input, int offset, int len, int flags) {
        if (input == null || len <= 0) return new byte[0];
        String raw = new String(input, offset, len, StandardCharsets.ISO_8859_1);
        // Strip whitespace and tolerate both URL-safe and standard alphabets like Android's Base64
        StringBuilder sb = new StringBuilder(raw.length());
        for (int i = 0; i < raw.length(); i++) {
            char c = raw.charAt(i);
            if (c <= ' ') continue;
            if ((flags & URL_SAFE) != 0) {
                if (c == '+') c = '-';
                else if (c == '/') c = '_';
            } else {
                if (c == '-') c = '+';
                else if (c == '_') c = '/';
            }
            sb.append(c);
        }
        String clean = sb.toString();
        java.util.Base64.Decoder decoder = ((flags & URL_SAFE) != 0)
                ? java.util.Base64.getUrlDecoder()
                : java.util.Base64.getDecoder();
        return decoder.decode(clean);
    }

    public static String encodeToString(byte[] input, int flags) {
        if (input == null) return "";
        return encodeToString(input, 0, input.length, flags);
    }

    public static String encodeToString(byte[] input, int offset, int len, int flags) {
        return new String(encode(input, offset, len, flags), StandardCharsets.US_ASCII);
    }

    public static byte[] encode(byte[] input, int flags) {
        if (input == null) return new byte[0];
        return encode(input, 0, input.length, flags);
    }

    public static byte[] encode(byte[] input, int offset, int len, int flags) {
        if (input == null || len <= 0) return new byte[0];
        byte[] slice;
        if (offset == 0 && len == input.length) {
            slice = input;
        } else {
            slice = new byte[len];
            System.arraycopy(input, offset, slice, 0, len);
        }
        java.util.Base64.Encoder encoder = ((flags & URL_SAFE) != 0)
                ? java.util.Base64.getUrlEncoder()
                : java.util.Base64.getEncoder();
        if ((flags & NO_PADDING) != 0) {
            encoder = encoder.withoutPadding();
        }
        byte[] encoded = encoder.encode(slice);
        if ((flags & NO_WRAP) != 0) {
            return encoded;
        }
        // Android DEFAULT wraps every 76 chars with \n (or \r\n when CRLF)
        byte[] sep = ((flags & CRLF) != 0) ? new byte[]{'\r', '\n'} : new byte[]{'\n'};
        java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream(encoded.length + (encoded.length / 76 + 1) * sep.length);
        for (int i = 0; i < encoded.length; i += 76) {
            int chunk = Math.min(76, encoded.length - i);
            out.write(encoded, i, chunk);
            out.write(sep, 0, sep.length);
        }
        return out.toByteArray();
    }
}
