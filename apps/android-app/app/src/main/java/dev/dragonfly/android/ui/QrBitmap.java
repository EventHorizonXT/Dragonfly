package dev.dragonfly.android.ui;

import android.graphics.Bitmap;
import android.graphics.Color;

import com.google.zxing.BarcodeFormat;
import com.google.zxing.EncodeHintType;
import com.google.zxing.common.BitMatrix;
import com.google.zxing.qrcode.QRCodeWriter;
import com.google.zxing.qrcode.decoder.ErrorCorrectionLevel;

import java.util.EnumMap;
import java.util.Map;

/**
 * Offline QR code matrix & crisp ARGB_8888 Bitmap generator (API 19+ safe).
 */
public final class QrBitmap {
    private QrBitmap() {
    }

    /**
     * Encodes text into a square boolean QR matrix (true = dark module), testable on pure JVM.
     */
    public static boolean[][] encodeMatrix(String content, int minSize) throws Exception {
        if (content == null || content.trim().isEmpty()) {
            throw new IllegalArgumentException("QR content is empty");
        }
        Map<EncodeHintType, Object> hints = new EnumMap<>(EncodeHintType.class);
        hints.put(EncodeHintType.CHARACTER_SET, "UTF-8");
        hints.put(EncodeHintType.ERROR_CORRECTION, ErrorCorrectionLevel.M);
        hints.put(EncodeHintType.MARGIN, 4);
        int bounded = Math.max(33, Math.min(minSize, 1024));
        BitMatrix matrix = new QRCodeWriter().encode(
                content, BarcodeFormat.QR_CODE, bounded, bounded, hints);
        int w = matrix.getWidth();
        int h = matrix.getHeight();
        boolean[][] out = new boolean[h][w];
        for (int y = 0; y < h; y++) {
            for (int x = 0; x < w; x++) {
                out[y][x] = matrix.get(x, y);
            }
        }
        return out;
    }

    /**
     * Generates a sharp black-on-white QR Bitmap suitable for camera & album scanning.
     */
    public static Bitmap generate(String content, int sizePx) throws Exception {
        int dim = Math.max(256, Math.min(sizePx, 1024));
        boolean[][] matrix = encodeMatrix(content, dim);
        int h = matrix.length;
        int w = matrix[0].length;
        int[] pixels = new int[w * h];
        for (int y = 0; y < h; y++) {
            int row = y * w;
            boolean[] line = matrix[y];
            for (int x = 0; x < w; x++) {
                pixels[row + x] = line[x] ? Color.BLACK : Color.WHITE;
            }
        }
        Bitmap bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
        bmp.setPixels(pixels, 0, w, 0, 0, w, h);
        return bmp;
    }
}
