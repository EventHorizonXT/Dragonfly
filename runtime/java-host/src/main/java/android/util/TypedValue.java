package android.util;

public class TypedValue {
    public static final int COMPLEX_UNIT_PX = 0;
    public static final int COMPLEX_UNIT_DIP = 1;
    public static final int COMPLEX_UNIT_SP = 2;
    public static final int COMPLEX_UNIT_PT = 3;
    public static final int COMPLEX_UNIT_IN = 4;
    public static final int COMPLEX_UNIT_MM = 5;

    public int type;
    public int data;
    public CharSequence string;

    public static float applyDimension(int unit, float value, DisplayMetrics metrics) {
        float density = metrics != null ? metrics.density : 2.0f;
        float scaled = metrics != null ? metrics.scaledDensity : 2.0f;
        return switch (unit) {
            case COMPLEX_UNIT_PX -> value;
            case COMPLEX_UNIT_DIP -> value * density;
            case COMPLEX_UNIT_SP -> value * scaled;
            default -> value;
        };
    }
}
