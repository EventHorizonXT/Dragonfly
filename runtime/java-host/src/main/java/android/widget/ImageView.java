package android.widget;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.Drawable;
import android.net.Uri;
import android.view.View;

/** Captures QR Bitmaps / URIs set by Quark / UC / Aliyun / Baidu JAR spiders inside AlertDialogs! */
public class ImageView extends View {
    public enum ScaleType {
        MATRIX, FIT_XY, FIT_START, FIT_CENTER, FIT_END, CENTER, CENTER_CROP, CENTER_INSIDE
    }

    private Bitmap bitmap;
    private Drawable drawable;
    private Uri imageUri;

    public ImageView(Context context) {
        super(context);
    }

    public void setImageBitmap(Bitmap bm) {
        this.bitmap = bm;
    }

    public void setImageDrawable(Drawable d) {
        this.drawable = d;
        if (d instanceof BitmapDrawable bd) {
            this.bitmap = bd.getBitmap();
        } else if (d != null && d.getCapturedBitmap() != null) {
            this.bitmap = d.getCapturedBitmap();
        }
    }

    public void setImageURI(Uri uri) {
        this.imageUri = uri;
    }

    public void setScaleType(ScaleType scaleType) {}
    public void setAdjustViewBounds(boolean adjustViewBounds) {}

    public Bitmap getCapturedBitmap() { return bitmap; }
    public Uri getCapturedUri() { return imageUri; }
    public Drawable getDrawable() { return drawable; }
}
