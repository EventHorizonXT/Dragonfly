package android.graphics.drawable;

public class LayerDrawable extends Drawable {
    private final Drawable[] layers;
    public LayerDrawable(Drawable[] layers) { this.layers = layers != null ? layers : new Drawable[0]; }
    public int getNumberOfLayers() { return layers.length; }
    public Drawable getDrawable(int index) { return layers[index]; }
    public void setId(int index, int id) {}
}
