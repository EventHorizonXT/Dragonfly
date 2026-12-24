package android.content.pm;

import java.nio.charset.StandardCharsets;
import java.util.Arrays;

public class Signature {
    private final byte[] bytes;

    public Signature(byte[] signature) {
        this.bytes = signature != null ? signature.clone() : new byte[0];
    }

    public Signature(String text) {
        this.bytes = text != null ? text.getBytes(StandardCharsets.UTF_8) : new byte[0];
    }

    public byte[] toByteArray() { return bytes.clone(); }

    public String toCharsString() {
        StringBuilder sb = new StringBuilder(bytes.length * 2);
        for (byte b : bytes) sb.append(String.format("%02x", b & 0xFF));
        return sb.toString();
    }

    @Override public int hashCode() { return Arrays.hashCode(bytes); }
    @Override public boolean equals(Object o) { return o instanceof Signature s && Arrays.equals(bytes, s.bytes); }
}
