package dev.dragonfly.android.ui;

import android.content.Context;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.graphics.Typeface;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import androidx.annotation.NonNull;
import androidx.annotation.OptIn;
import androidx.appcompat.app.AppCompatActivity;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.Player;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.ui.PlayerView;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

import dev.dragonfly.android.BuildConfig;
import dev.dragonfly.android.core.CoreBridge;
import dev.dragonfly.android.core.HybridSpiderService;
import dev.dragonfly.android.core.Models;
import dev.dragonfly.android.player.ExoPlayerHolder;

/**
 * Fullscreen OLED Cinema Live IPTV Player backed by Media3 ExoPlayer:
 * - Edge-to-Edge WindowInsets safe drawer & floating HUD (zero cutout/gesture collision)
 * - Auto-failover across backup stream URLs
 * - Sleek translucent Group + Channel drawer with tabular channel numbers & vector controls
 * - 0-9 digit zapping, ↑/↓ channel zapping, ←/→ line switching
 */
@OptIn(markerClass = UnstableApi.class)
public class LiveActivity extends AppCompatActivity {
    private ExoPlayer player;
    private PlayerView playerView;
    private ProgressBar loadingSpinner;
    private View drawerOverlay;
    private LinearLayout groupListHost;
    private LinearLayout channelListHost;
    private TextView infoBanner;
    private TextView digitOverlay;
    private Button decoderPickBtn;

    private List<Models.LiveGroupItem> groups = new ArrayList<>();
    private int activeGroupIdx = 0;
    private int activeChannelIdx = 0;
    private int activeLineIdx = 0;
    private int liveDecoderMode = ExoPlayerHolder.DECODER_AUTO;
    private String activeStreamUrl = "";
    private final StringBuilder digitBuf = new StringBuilder();
    private final Handler handler = new Handler(Looper.getMainLooper());
    private final List<Button> groupButtons = new ArrayList<>();
    private final List<Button> channelButtons = new ArrayList<>();
    private boolean isLandscape = BuildConfig.IS_TV;
    private long lastBackPressAt = 0L;
    private boolean pausedByLifecycle = false;

    private final Runnable hideInfoTask = () -> infoBanner.animate()
            .alpha(0f).setDuration(200).setInterpolator(Theme.easeOut())
            .withEndAction(() -> infoBanner.setVisibility(View.GONE)).start();
    private final Runnable commitDigitsTask = this::commitDigitZap;

    public static void launch(Context ctx) {
        ctx.startActivity(new Intent(ctx, LiveActivity.class));
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        Theme.setupEdgeToEdge(this);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        if (BuildConfig.IS_TV) {
            setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE);
        }
        hideSystemBars();
        liveDecoderMode = ExoPlayerHolder.loadPreferredDecoder(this);
        buildUi();
        loadLiveSources(0);
    }

    private void hideSystemBars() {
        getWindow().getDecorView().setSystemUiVisibility(
                View.SYSTEM_UI_FLAG_FULLSCREEN
                        | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
        );
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) hideSystemBars();
    }

    @Override
    protected void onPause() {
        super.onPause();
        if (player != null && player.isPlaying()) {
            pausedByLifecycle = true;
            player.pause();
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        hideSystemBars();
        if (pausedByLifecycle && player != null) {
            pausedByLifecycle = false;
            player.play();
        }
    }

    private void buildUi() {
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(0xFF000000);

        playerView = new PlayerView(this);
        playerView.setUseController(false);
        playerView.setBackgroundColor(0xFF000000);
        playerView.setOnClickListener(v -> toggleDrawer());
        root.addView(playerView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        loadingSpinner = new ProgressBar(this);
        root.addView(loadingSpinner, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));

        // Bottom floating glass channel HUD
        infoBanner = new TextView(this);
        infoBanner.setTextColor(Theme.TEXT_PRIMARY);
        infoBanner.setTextSize(14f);
        infoBanner.setTypeface(Typeface.DEFAULT_BOLD);
        Theme.applyTabularNums(infoBanner);
        infoBanner.setBackground(Theme.roundedRect(0xD80D111A, Theme.BORDER_ACTIVE, 0.8f, 22f, this));
        infoBanner.setPadding(Theme.dp(this, 18), Theme.dp(this, 9), Theme.dp(this, 18), Theme.dp(this, 9));
        FrameLayout.LayoutParams ibLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        ibLp.bottomMargin = Theme.dp(this, 36);
        root.addView(infoBanner, ibLp);

        // Top-right digit zapping overlay
        digitOverlay = new TextView(this);
        digitOverlay.setTextColor(Theme.ACCENT_AMBER);
        digitOverlay.setTextSize(34f);
        digitOverlay.setTypeface(Typeface.DEFAULT_BOLD);
        Theme.applyTabularNums(digitOverlay);
        digitOverlay.setBackground(Theme.roundedRect(0xDC0B0E14, Theme.BORDER_ACTIVE, 1.5f, 14f, this));
        digitOverlay.setPadding(Theme.dp(this, 18), Theme.dp(this, 8), Theme.dp(this, 18), Theme.dp(this, 8));
        digitOverlay.setVisibility(View.GONE);
        FrameLayout.LayoutParams digLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP | Gravity.END);
        digLp.topMargin = Theme.dp(this, 36);
        digLp.rightMargin = Theme.dp(this, 24);
        root.addView(digitOverlay, digLp);

        // Left OLED Glass Group + Channel Drawer (safe insets!)
        LinearLayout drawer = new LinearLayout(this);
        drawer.setOrientation(LinearLayout.VERTICAL);
        drawer.setBackgroundColor(0xEC0B0E15);
        Theme.applyAllInsetsPadding(drawer, 14, 12, 14, 12);
        drawerOverlay = drawer;

        LinearLayout drawerTop = new LinearLayout(this);
        drawerTop.setOrientation(LinearLayout.HORIZONTAL);
        drawerTop.setGravity(Gravity.CENTER_VERTICAL);

        ImageView backBtn = Theme.makeIconButton(this, Icons.Name.CHEVRON_LEFT, Theme.TEXT_PRIMARY, Theme.BG_PILL_SUBTLE, "返回");
        backBtn.setOnClickListener(v -> finish());
        LinearLayout.LayoutParams bLp = new LinearLayout.LayoutParams(Theme.dp(this, 34), Theme.dp(this, 34));
        bLp.rightMargin = Theme.dp(this, 10);
        drawerTop.addView(backBtn, bLp);

        TextView hdr = Theme.makeTitle(this, "电视直播", 17f);
        drawerTop.addView(hdr, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        Button customBtn = Theme.makeChipButton(this, "直播源", false);
        customBtn.setOnClickListener(v -> showLiveSourceDialog());
        drawerTop.addView(customBtn);

        decoderPickBtn = Theme.makeChipButton(this, ExoPlayerHolder.decoderLabel(liveDecoderMode), false);
        decoderPickBtn.setOnClickListener(v -> showLiveEngineDecoderPicker());
        LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        dlp.leftMargin = Theme.dp(this, 6);
        drawerTop.addView(decoderPickBtn, dlp);

        if (!BuildConfig.IS_TV) {
            ImageView rotBtn = Theme.makeIconButton(this, Icons.Name.FULLSCREEN, Theme.TEXT_SECONDARY, Theme.BG_PILL_SUBTLE, "横竖屏切换");
            rotBtn.setOnClickListener(v -> {
                isLandscape = !isLandscape;
                setRequestedOrientation(isLandscape
                        ? ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                        : ActivityInfo.SCREEN_ORIENTATION_PORTRAIT);
            });
            LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(Theme.dp(this, 34), Theme.dp(this, 34));
            rlp.leftMargin = Theme.dp(this, 6);
            drawerTop.addView(rotBtn, rlp);
        }

        ImageView extBtn = Theme.makeIconButton(this, Icons.Name.EXTERNAL, Theme.TEXT_SECONDARY, Theme.BG_PILL_SUBTLE, "外部播放");
        extBtn.setOnClickListener(v -> {
            Models.LiveChannelItem ch = currentChannel();
            ExoPlayerHolder.openExternalPlayer(this, activeStreamUrl, ch != null ? ch.name : "直播");
        });
        LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(Theme.dp(this, 34), Theme.dp(this, 34));
        elp.leftMargin = Theme.dp(this, 6);
        drawerTop.addView(extBtn, elp);

        ImageView closeBtn = Theme.makeIconButton(this, Icons.Name.CLOSE, Theme.TEXT_MUTED, Theme.BG_PILL_SUBTLE, "收起");
        closeBtn.setOnClickListener(v -> setDrawerVisible(false));
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(Theme.dp(this, 34), Theme.dp(this, 34));
        clp.leftMargin = Theme.dp(this, 6);
        drawerTop.addView(closeBtn, clp);

        drawer.addView(drawerTop, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        View sep = new View(this);
        sep.setBackgroundColor(Theme.BORDER_HAIRLINE);
        LinearLayout.LayoutParams sepLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1);
        sepLp.topMargin = Theme.dp(this, 10);
        sepLp.bottomMargin = Theme.dp(this, 10);
        drawer.addView(sep, sepLp);

        LinearLayout cols = new LinearLayout(this);
        cols.setOrientation(LinearLayout.HORIZONTAL);

        ScrollView groupScroll = new ScrollView(this);
        groupListHost = new LinearLayout(this);
        groupListHost.setOrientation(LinearLayout.VERTICAL);
        groupScroll.addView(groupListHost);
        cols.addView(groupScroll, new LinearLayout.LayoutParams(Theme.dp(this, 124), ViewGroup.LayoutParams.MATCH_PARENT));

        ScrollView chScroll = new ScrollView(this);
        channelListHost = new LinearLayout(this);
        channelListHost.setOrientation(LinearLayout.VERTICAL);
        chScroll.addView(channelListHost);
        LinearLayout.LayoutParams chLp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1f);
        chLp.leftMargin = Theme.dp(this, 10);
        cols.addView(chScroll, chLp);

        drawer.addView(cols, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        int drawerW = BuildConfig.IS_TV
                ? Theme.dp(this, 440)
                : Math.min(Theme.dp(this, 348), Math.round(getResources().getDisplayMetrics().widthPixels * 0.88f));
        root.addView(drawer, new FrameLayout.LayoutParams(drawerW, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.START));
        setContentView(root);
    }

    private void loadLiveSources(int startIndex) {
        loadingSpinner.setVisibility(View.VISIBLE);
        showInfo("正在加载直播频道...");
        HybridSpiderService.get().loadLiveCascade(startIndex, new HybridSpiderService.ResultCallback<List<Models.LiveGroupItem>>() {
            @Override
            public void onSuccess(List<Models.LiveGroupItem> data) {
                if (isFinishing()) return;
                groups = data;
                activeGroupIdx = 0;
                activeChannelIdx = 0;
                activeLineIdx = 0;
                renderGroupsAndChannels();
                playChannel(0, 0, 0);
            }

            @Override
            public void onError(String message) {
                if (isFinishing()) return;
                loadingSpinner.setVisibility(View.GONE);
                showInfo(message);
                setDrawerVisible(true);
            }
        });
    }

    private void updateGroupHighlightsInPlace() {
        for (int i = 0; i < groupButtons.size(); i++) {
            boolean active = (i == activeGroupIdx);
            groupButtons.get(i).setBackground(Theme.focusableCardBg(this, Theme.BG_SURFACE, active, 10f));
            groupButtons.get(i).setTextColor(active ? Theme.ACCENT_AMBER : Theme.TEXT_SECONDARY);
        }
    }

    private void renderGroupsAndChannels() {
        if (groupButtons.size() != groups.size()) {
            groupListHost.removeAllViews();
            groupButtons.clear();
            for (int i = 0; i < groups.size(); i++) {
                final int gIdx = i;
                Models.LiveGroupItem g = groups.get(i);
                Button btn = Theme.makeChipButton(this, g.name, i == activeGroupIdx);
                btn.setBackground(Theme.focusableCardBg(this, Theme.BG_SURFACE, i == activeGroupIdx, 10f));
                btn.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
                btn.setOnClickListener(v -> {
                    activeGroupIdx = gIdx;
                    updateGroupHighlightsInPlace();
                    renderChannelListOnly();
                });
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.bottomMargin = Theme.dp(this, 6);
                groupListHost.addView(btn, lp);
                groupButtons.add(btn);
            }
        } else {
            updateGroupHighlightsInPlace();
        }
        renderChannelListOnly();
    }

    private void renderChannelListOnly() {
        channelListHost.removeAllViews();
        channelButtons.clear();
        if (activeGroupIdx < 0 || activeGroupIdx >= groups.size()) return;
        Models.LiveGroupItem curGroup = groups.get(activeGroupIdx);
        for (int j = 0; j < curGroup.channels.size(); j++) {
            final int cIdx = j;
            Models.LiveChannelItem ch = curGroup.channels.get(j);
            boolean active = (j == activeChannelIdx);
            String num = String.format(Locale.US, "%02d  ", j + 1);
            String label = num + ch.name + (ch.urls.size() > 1 ? " · " + ch.urls.size() + "源" : "");
            Button btn = Theme.makeChipButton(this, label, active);
            btn.setBackground(Theme.focusableCardBg(this, Theme.BG_SURFACE, active, 10f));
            btn.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
            Theme.applyTabularNums(btn);
            btn.setOnClickListener(v -> {
                playChannel(activeGroupIdx, cIdx, 0);
                setDrawerVisible(false);
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.bottomMargin = Theme.dp(this, 6);
            channelListHost.addView(btn, lp);
            channelButtons.add(btn);
        }
    }

    private Models.LiveChannelItem currentChannel() {
        if (activeGroupIdx < 0 || activeGroupIdx >= groups.size()) return null;
        Models.LiveGroupItem g = groups.get(activeGroupIdx);
        if (activeChannelIdx < 0 || activeChannelIdx >= g.channels.size()) return null;
        return g.channels.get(activeChannelIdx);
    }

    private void playChannel(int gIdx, int cIdx, int lineIdx) {
        playChannelWithDecoder(gIdx, cIdx, lineIdx, liveDecoderMode, liveDecoderMode == ExoPlayerHolder.DECODER_FFMPEG_PREFER);
    }

    private void showLiveEngineDecoderPicker() {
        String[] options = new String[]{
                (liveDecoderMode == ExoPlayerHolder.DECODER_AUTO ? "● " : "   ") + "Media3 · 智能硬解（自动回退 FFmpeg）",
                (liveDecoderMode == ExoPlayerHolder.DECODER_HW_ONLY ? "● " : "   ") + "Media3 · 纯硬解（MediaCodec）",
                (liveDecoderMode == ExoPlayerHolder.DECODER_FFMPEG_PREFER ? "● " : "   ") + "Media3 · 优先软解（FFmpeg）",
                "   外部播放器打开当前频道（MX / VLC / Kodi）"
        };
        Theme.makeDarkAlert(this)
                .setTitle("直播播放器与解码方式")
                .setItems(options, (d, which) -> {
                    if (which == 3) {
                        Models.LiveChannelItem ch = currentChannel();
                        ExoPlayerHolder.openExternalPlayer(this, activeStreamUrl, ch != null ? ch.name : "直播");
                        return;
                    }
                    liveDecoderMode = which == 1
                            ? ExoPlayerHolder.DECODER_HW_ONLY
                            : (which == 2 ? ExoPlayerHolder.DECODER_FFMPEG_PREFER : ExoPlayerHolder.DECODER_AUTO);
                    ExoPlayerHolder.savePreferredDecoder(this, liveDecoderMode);
                    if (decoderPickBtn != null) {
                        decoderPickBtn.setText(ExoPlayerHolder.decoderLabel(liveDecoderMode));
                        Theme.styleChip(this, decoderPickBtn, liveDecoderMode == ExoPlayerHolder.DECODER_FFMPEG_PREFER);
                    }
                    playChannel(activeGroupIdx, activeChannelIdx, activeLineIdx);
                    hideSystemBars();
                })
                .setOnDismissListener(d -> hideSystemBars())
                .show();
    }

    private void playChannelWithDecoder(int gIdx, int cIdx, int lineIdx, int decoderMode, boolean triedFfmpeg) {
        if (gIdx < 0 || gIdx >= groups.size()) return;
        Models.LiveGroupItem g = groups.get(gIdx);
        if (cIdx < 0 || cIdx >= g.channels.size()) return;
        Models.LiveChannelItem ch = g.channels.get(cIdx);
        if (ch.urls.isEmpty()) return;

        activeGroupIdx = gIdx;
        activeChannelIdx = cIdx;
        activeLineIdx = Math.max(0, Math.min(lineIdx, ch.urls.size() - 1));
        activeStreamUrl = ch.urls.get(activeLineIdx);

        String modeTag = decoderMode == ExoPlayerHolder.DECODER_FFMPEG_PREFER ? " · FFmpeg软解" : "";
        showInfo(ch.name + "  ·  线路 " + (activeLineIdx + 1) + "/" + ch.urls.size() + modeTag);
        loadingSpinner.setVisibility(View.VISIBLE);

        releasePlayer();
        player = ExoPlayerHolder.create(this, ch.headers, decoderMode);
        playerView.setPlayer(player);
        player.addListener(new Player.Listener() {
            @Override
            public void onPlaybackStateChanged(int state) {
                if (state == Player.STATE_READY) {
                    loadingSpinner.setVisibility(View.GONE);
                } else if (state == Player.STATE_BUFFERING) {
                    loadingSpinner.setVisibility(View.VISIBLE);
                }
            }

            @Override
            public void onPlayerError(@NonNull PlaybackException error) {
                loadingSpinner.setVisibility(View.GONE);
                if (decoderMode == ExoPlayerHolder.DECODER_AUTO
                        && !triedFfmpeg
                        && ExoPlayerHolder.isDecoderError(error)) {
                    showInfo(ch.name + " 硬解异常，自动切换 FFmpeg 软解...");
                    playChannelWithDecoder(activeGroupIdx, activeChannelIdx, activeLineIdx,
                            ExoPlayerHolder.DECODER_FFMPEG_PREFER, true);
                    return;
                }
                if (activeLineIdx + 1 < ch.urls.size()) {
                    showInfo(ch.name + " 切至备用线路 " + (activeLineIdx + 2) + "...");
                    playChannel(activeGroupIdx, activeChannelIdx, activeLineIdx + 1);
                } else {
                    showInfo("「" + ch.name + "」暂不可播，点击屏幕切换频道或外部播放");
                }
            }
        });
        player.setMediaItem(ExoPlayerHolder.buildMediaItem(activeStreamUrl, ch.headers, false));
        player.prepare();
        player.play();
    }

    private void stepChannel(int delta) {
        if (groups.isEmpty()) return;
        Models.LiveGroupItem g = groups.get(activeGroupIdx);
        if (g.channels.isEmpty()) return;
        int next = (activeChannelIdx + delta + g.channels.size()) % g.channels.size();
        playChannel(activeGroupIdx, next, 0);
    }

    private void stepLine(int delta) {
        Models.LiveChannelItem ch = currentChannel();
        if (ch == null || ch.urls.size() <= 1) return;
        int next = (activeLineIdx + delta + ch.urls.size()) % ch.urls.size();
        playChannel(activeGroupIdx, activeChannelIdx, next);
    }

    private void commitDigitZap() {
        String s = digitBuf.toString();
        digitBuf.setLength(0);
        digitOverlay.setVisibility(View.GONE);
        if (s.isEmpty() || groups.isEmpty()) return;
        try {
            int num = Integer.parseInt(s);
            Models.LiveGroupItem g = groups.get(activeGroupIdx);
            if (num >= 1 && num <= g.channels.size()) {
                playChannel(activeGroupIdx, num - 1, 0);
            }
        } catch (Throwable ignored) {
        }
    }

    private void showLiveSourceDialog() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(Theme.dp(this, 18), Theme.dp(this, 12), Theme.dp(this, 18), Theme.dp(this, 8));

        EditText nameEt = Theme.makeInput(this, "直播源名称（选填）");
        EditText urlEt = Theme.makeInput(this, "独立 M3U / TXT 直播源地址");
        CoreBridge.getKv("custom_live_name", (ok, env, err) -> {
            if (ok && env != null && !env.isNull("data") && !isFinishing()) {
                nameEt.setText(env.optString("data", ""));
            }
        });
        CoreBridge.getKv("custom_live_url", (ok, env, err) -> {
            if (ok && env != null && !env.isNull("data") && !isFinishing()) {
                urlEt.setText(env.optString("data", ""));
            }
        });
        box.addView(nameEt);
        LinearLayout.LayoutParams ulp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        ulp.topMargin = Theme.dp(this, 10);
        box.addView(urlEt, ulp);

        Theme.makeDarkAlert(this)
                .setTitle("独立直播源设置")
                .setView(box)
                .setPositiveButton("保存并加载", (d, w) -> {
                    String newUrl = urlEt.getText().toString().trim();
                    String newName = nameEt.getText().toString().trim();
                    CoreBridge.setKv("custom_live_name", newName, (ok1, e1, er1) ->
                            CoreBridge.setKv("custom_live_url", newUrl, (ok2, e2, er2) -> {
                                if (!isFinishing()) loadLiveSources(0);
                            }));
                })
                .setNeutralButton("切换仓内直播源", (d, w) -> showRepoLivePicker())
                .setNegativeButton("取消", null)
                .show();
    }

    private void showRepoLivePicker() {
        Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
        if (repo == null || repo.lives.isEmpty()) {
            Toast.makeText(this, "当前订阅仓未包含内置直播源", Toast.LENGTH_SHORT).show();
            return;
        }
        String[] names = new String[repo.lives.size()];
        for (int i = 0; i < repo.lives.size(); i++) {
            names[i] = repo.lives.get(i).name;
        }
        Theme.makeDarkAlert(this)
                .setTitle("选择仓库直播源")
                .setItems(names, (d, which) -> CoreBridge.getKv("custom_live_url", (ok, env, err) -> {
                    if (isFinishing()) return;
                    String customUrl = (ok && env != null && !env.isNull("data")) ? env.optString("data", "") : "";
                    int offset = !customUrl.trim().isEmpty() ? 1 : 0;
                    loadLiveSources(which + offset);
                }))
                .show();
    }

    private void setDrawerVisible(boolean show) {
        drawerOverlay.animate().cancel();
        if (playerView != null) {
            playerView.setFocusable(!show);
        }
        if (show) {
            renderGroupsAndChannels();
            drawerOverlay.setVisibility(View.VISIBLE);
            drawerOverlay.setAlpha(0f);
            drawerOverlay.animate().alpha(1f).setDuration(180).setInterpolator(Theme.easeOut()).start();
            if (activeChannelIdx >= 0 && activeChannelIdx < channelButtons.size()) {
                channelButtons.get(activeChannelIdx).requestFocus();
            } else if (!groupButtons.isEmpty()) {
                groupButtons.get(Math.max(0, Math.min(activeGroupIdx, groupButtons.size() - 1))).requestFocus();
            }
        } else {
            drawerOverlay.animate().alpha(0f).setDuration(140).setInterpolator(Theme.easeOut())
                    .withEndAction(() -> drawerOverlay.setVisibility(View.GONE)).start();
        }
    }

    private void toggleDrawer() {
        setDrawerVisible(drawerOverlay.getVisibility() != View.VISIBLE);
    }

    private void showInfo(String text) {
        infoBanner.animate().cancel();
        infoBanner.setText(text);
        infoBanner.setAlpha(1f);
        infoBanner.setVisibility(View.VISIBLE);
        handler.removeCallbacks(hideInfoTask);
        handler.postDelayed(hideInfoTask, 4200L);
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (keyCode >= KeyEvent.KEYCODE_0 && keyCode <= KeyEvent.KEYCODE_9) {
            digitBuf.append((char) ('0' + (keyCode - KeyEvent.KEYCODE_0)));
            digitOverlay.setText(digitBuf.toString());
            digitOverlay.setVisibility(View.VISIBLE);
            handler.removeCallbacks(commitDigitsTask);
            handler.postDelayed(commitDigitsTask, 1200L);
            return true;
        }
        boolean drawerOpen = drawerOverlay.getVisibility() == View.VISIBLE;
        if (!drawerOpen) {
            if (keyCode == KeyEvent.KEYCODE_DPAD_CENTER || keyCode == KeyEvent.KEYCODE_ENTER) {
                toggleDrawer();
                return true;
            } else if (keyCode == KeyEvent.KEYCODE_DPAD_UP || keyCode == KeyEvent.KEYCODE_PAGE_UP) {
                stepChannel(-1);
                return true;
            } else if (keyCode == KeyEvent.KEYCODE_DPAD_DOWN || keyCode == KeyEvent.KEYCODE_PAGE_DOWN) {
                stepChannel(1);
                return true;
            } else if (keyCode == KeyEvent.KEYCODE_DPAD_LEFT) {
                stepLine(-1);
                return true;
            } else if (keyCode == KeyEvent.KEYCODE_DPAD_RIGHT) {
                stepLine(1);
                return true;
            } else if (keyCode == KeyEvent.KEYCODE_MENU) {
                showLiveSourceDialog();
                return true;
            } else if (keyCode == KeyEvent.KEYCODE_BACK) {
                long now = System.currentTimeMillis();
                if (now - lastBackPressAt < 2000L) {
                    finish();
                } else {
                    lastBackPressAt = now;
                    Toast.makeText(this, "再按一次返回退出直播", Toast.LENGTH_SHORT).show();
                }
                return true;
            }
        } else if (keyCode == KeyEvent.KEYCODE_BACK) {
            setDrawerVisible(false);
            return true;
        }
        return super.onKeyDown(keyCode, event);
    }

    private void releasePlayer() {
        if (player != null) {
            try {
                player.release();
            } catch (Throwable ignored) {
            }
            player = null;
        }
    }

    @Override
    protected void onDestroy() {
        handler.removeCallbacksAndMessages(null);
        releasePlayer();
        super.onDestroy();
    }
}
