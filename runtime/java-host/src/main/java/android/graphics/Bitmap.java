package android.graphics;

import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;
import java.io.OutputStream;
import java.util.Arrays;
import java.util.zip.CRC32;
import java.util.zip.Deflater;
import java.util.zip.DeflaterOutputStream;

/**
 * Pure java.base Android Bitmap shim (ZERO java.awt / javax.imageio dependency so it runs
 * cleanly inside OpenJDK Mobile Zero VM on iOS/iPadOS as well as macOS/Windows!).
 * Supports QR code Bitmap creation (Zxing -> Bitmap.createBitmap / setPixels / setPixel)
 * and real PNG encoding so captured netdisk QR dialogs render crisp PNGs in Dragonfly UI.
 */
public class Bitmap {
    public enum Config {
        ALPHA_8, RGB_565, ARGB_4444, ARGB_8888, RGBA_F16, HARDWARE
    }

    public enum CompressFormat {
        JPEG, PNG, WEBP
    }

    private final int width;
    private final int height;
    private final Config config;
    private final int[] pixels;
    private byte[] rawEncodedBytes;
    private boolean recycled = false;

    private Bitmap(int width, int height, Config config, int[] pixels) {
        this.width = Math.max(1, width);
        this.height = Math.max(1, height);
        this.config = config != null ? config : Config.ARGB_8888;
        this.pixels = pixels != null ? pixels : new int[this.width * this.height];
    }

    static Bitmap fromRawBytes(byte[] raw) {
        Bitmap b = new Bitmap(256, 256, Config.ARGB_8888, new int[1]);
        b.rawEncodedBytes = raw;
        return b;
    }

    public static Bitmap createBitmap(int width, int height, Config config) {
        return new Bitmap(width, height, config, new int[Math.max(1, width) * Math.max(1, height)]);
    }

    public static Bitmap createBitmap(int[] colors, int width, int height, Config config) {
        int[] copy = Arrays.copyOf(colors, Math.max(1, width) * Math.max(1, height));
        return new Bitmap(width, height, config, copy);
    }

    public static Bitmap createBitmap(int[] colors, int offset, int stride, int width, int height, Config config) {
        int[] out = new int[Math.max(1, width) * Math.max(1, height)];
        for (int y = 0; y < height; y++) {
            int srcOff = offset + y * stride;
            int dstOff = y * width;
            if (srcOff >= 0 && srcOff + width <= colors.length) {
                System.arraycopy(colors, srcOff, out, dstOff, width);
            }
        }
        return new Bitmap(width, height, config, out);
    }

    public static Bitmap createScaledBitmap(Bitmap src, int dstWidth, int dstHeight, boolean filter) {
        if (src == null) return createBitmap(dstWidth, dstHeight, Config.ARGB_8888);
        if (src.rawEncodedBytes != null) return src;
        int w = Math.max(1, dstWidth);
        int h = Math.max(1, dstHeight);
        int[] out = new int[w * h];
        for (int y = 0; y < h; y++) {
            int sy = Math.min(src.height - 1, (y * src.height) / h);
            for (int x = 0; x < w; x++) {
                int sx = Math.min(src.width - 1, (x * src.width) / w);
                out[y * w + x] = src.pixels[sy * src.width + sx];
            }
        }
        return new Bitmap(w, h, src.config, out);
    }

    public int getWidth() { return width; }
    public int getHeight() { return height; }
    public Config getConfig() { return config; }
    public boolean isRecycled() { return recycled; }
    public void recycle() { recycled = true; }

    public void setPixel(int x, int y, int color) {
        if (x >= 0 && x < width && y >= 0 && y < height) {
            pixels[y * width + x] = color;
        }
    }

    public int getPixel(int x, int y) {
        if (x >= 0 && x < width && y >= 0 && y < height) {
            return pixels[y * width + x];
        }
        return 0;
    }

    public void setPixels(int[] src, int offset, int stride, int x, int y, int w, int h) {
        if (src == null) return;
        for (int row = 0; row < h; row++) {
            int dy = y + row;
            if (dy < 0 || dy >= height) continue;
            for (int col = 0; col < w; col++) {
                int dx = x + col;
                if (dx < 0 || dx >= width) continue;
                int idx = offset + row * stride + col;
                if (idx >= 0 && idx < src.length) {
                    pixels[dy * width + dx] = src[idx];
                }
            }
        }
    }

    public void getPixels(int[] dst, int offset, int stride, int x, int y, int w, int h) {
        if (dst == null) return;
        for (int row = 0; row < h; row++) {
            int sy = y + row;
            if (sy < 0 || sy >= height) continue;
            for (int col = 0; col < w; col++) {
                int sx = x + col;
                if (sx < 0 || sx >= width) continue;
                int idx = offset + row * stride + col;
                if (idx >= 0 && idx < dst.length) {
                    dst[idx] = pixels[sy * width + sx];
                }
            }
        }
    }

    public void eraseColor(int c) {
        Arrays.fill(pixels, c);
    }

    public boolean compress(CompressFormat format, int quality, OutputStream stream) {
        try {
            byte[] png = toPngBytes();
            stream.write(png);
            stream.flush();
            return true;
        } catch (Throwable ignored) {
            return false;
        }
    }

    /** Encodes this Bitmap into valid standard PNG bytes using only java.base. */
    public byte[] toPngBytes() {
        if (rawEncodedBytes != null && rawEncodedBytes.length > 0) {
            return rawEncodedBytes;
        }
        try {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            out.write(new byte[]{(byte) 0x89, 'P', 'N', 'G', '\r', '\n', 0x1A, '\n'});

            // IHDR chunk
            ByteArrayOutputStream ihdr = new ByteArrayOutputStream(13);
            DataOutputStream dh = new DataOutputStream(ihdr);
            dh.writeInt(width);
            dh.writeInt(height);
            dh.writeByte(8); // bit depth
            dh.writeByte(6); // RGBA
            dh.writeByte(0); // compression
            dh.writeByte(0); // filter
            dh.writeByte(0); // interlace
            writePngChunk(out, "IHDR", ihdr.toByteArray());

            // IDAT chunk (filtered RGBA scanlines)
            ByteArrayOutputStream idat = new ByteArrayOutputStream();
            try (DeflaterOutputStream dos = new DeflaterOutputStream(idat, new Deflater(Deflater.DEFAULT_COMPRESSION))) {
                byte[] row = new byte[1 + width * 4];
                for (int y = 0; y < height; y++) {
                    row[0] = 0; // filter type None
                    int base = y * width;
                    for (int x = 0; x < width; x++) {
                        int argb = pixels[base + x];
                        int o = 1 + x * 4;
                        row[o] = (byte) ((argb >>> 16) & 0xFF);     // R
                        row[o + 1] = (byte) ((argb >>> 8) & 0xFF);  // G
                        row[o + 2] = (byte) (argb & 0xFF);          // B
                        row[o + 3] = (byte) ((argb >>> 24) & 0xFF); // A
                    }
                    dos.write(row);
                }
            }
            writePngChunk(out, "IDAT", idat.toByteArray());
            writePngChunk(out, "IEND", new byte[0]);
            return out.toByteArray();
        } catch (Throwable t) {
            return new byte[0];
        }
    }

    private static void writePngChunk(OutputStream out, String type, byte[] data) throws Exception {
        DataOutputStream dos = new DataOutputStream(out);
        dos.writeInt(data.length);
        byte[] typeBytes = type.getBytes(java.nio.charset.StandardCharsets.US_ASCII);
        dos.write(typeBytes);
        dos.write(data);
        CRC32 crc = new CRC32();
        crc.update(typeBytes);
        crc.update(data);
        dos.writeInt((int) crc.getValue());
    }
}
