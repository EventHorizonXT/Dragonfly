package dev.dragonfly.android.ui;

import android.graphics.drawable.ColorDrawable;
import android.widget.ImageView;

import com.bumptech.glide.Glide;
import com.bumptech.glide.load.model.GlideUrl;
import com.bumptech.glide.load.model.LazyHeaders;

import dev.dragonfly.android.core.HttpClients;
import dev.dragonfly.android.core.LocalProxyServer;

/**
 * Loads real remote movie posters with Glide + automatic anti-hotlink Referer & User-Agent
 * (fixes Douban `img*.doubanio.com` 403 broken posters cleanly!).
 */
public final class ImageHelper {
    private ImageHelper() {
    }

    public static void loadPoster(ImageView target, String url, String title) {
        int fallbackColor = Theme.cinemaAccentForTitle(title);
        ColorDrawable placeholder = new ColorDrawable(fallbackColor);
        if (url == null || url.trim().isEmpty()
                || !(url.trim().startsWith("http://") || url.trim().startsWith("https://"))) {
            target.setImageDrawable(placeholder);
            return;
        }
        String cleanUrl = url.trim();
        LazyHeaders.Builder hb = new LazyHeaders.Builder()
                .addHeader("User-Agent", HttpClients.BROWSER_UA);
        String ref = LocalProxyServer.inferImageReferer(cleanUrl);
        if (ref != null && !ref.isEmpty()) {
            hb.addHeader("Referer", ref);
        }
        try {
            GlideUrl glideUrl = new GlideUrl(cleanUrl, hb.build());
            Glide.with(target.getContext())
                    .load(glideUrl)
                    .placeholder(placeholder)
                    .error(placeholder)
                    .centerCrop()
                    .into(target);
        } catch (Throwable ignored) {
            target.setImageDrawable(placeholder);
        }
    }
}
