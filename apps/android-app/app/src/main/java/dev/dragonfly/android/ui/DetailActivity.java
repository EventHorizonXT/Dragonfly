package dev.dragonfly.android.ui;

import android.content.Context;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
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

import org.json.JSONObject;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;

import dev.dragonfly.android.BuildConfig;
import dev.dragonfly.android.core.CoreBridge;
import dev.dragonfly.android.core.HybridSpiderService;
import dev.dragonfly.android.core.Models;
import dev.dragonfly.android.player.ExoPlayerHolder;
import dev.dragonfly.android.player.PlayerActivity;

/**
 * Authentic FongMi TV / Mobile Detail Screen:
 * - Embedded live Media3 ExoPlayer preview window (click/OK -> Fullscreen seamlessly preserving position!)
 * - Automatic Cross-Site Source Matching ("同名换源"):
 *   Always searches all playable sites in background; when arriving from Douban (zero play lines),
 *   automatically opens the first matched playable source so the user can watch in 1 click!
 * - Play Lines + Reverse toggle + 20-episode Range tabs + Episode Grid + Favorite toggle
 */
@OptIn(markerClass = UnstableApi.class)
public class DetailActivity extends AppCompatActivity {
    private static final String EXTRA_SITE_KEY = "site_key";
    private static final String EXTRA_VOD_ID = "vod_id";
    private static final String EXTRA_TITLE = "title";
    private static final String EXTRA_POSTER = "poster";
    private static final String EXTRA_RESUME_MS = "resume_ms";

    private String currentSiteKey = "";
    private String currentVodId = "";
    private String initialTitle = "";
    private String initialPoster = "";
    private long resumeMs = 0L;

    private Models.VodDetailItem detail;
    private int selectedLineIdx = 0;
    private int selectedEpIdx = 0;
    private boolean reverseEpisodes = false;
    private int rangeIdx = 0;
    private boolean autoSwitchedFromDouban = false;

    private ExoPlayer previewPlayer;
    private PlayerView previewView;
    private String previewResolvedUrl = "";
    private HashMap<String, String> previewHeaders = new HashMap<>();
    private TextView previewHint;
    private ProgressBar previewLoading;

    private TextView titleView;
    private TextView metaView;
    private TextView synopsisView;
    private Button favBtn;
    private Button fullscreenBtn;
    private Button reverseBtn;
    private LinearLayout altSourcesRow;
    private TextView altSourcesStatus;
    private LinearLayout linesRow;
    private LinearLayout rangesRow;
    private LinearLayout episodesGrid;

    private final List<Models.VodItem> altSources = new ArrayList<>();

    public static void launch(Context ctx, String siteKey, String vodId, String title, String poster, long resumeMs) {
        Intent it = new Intent(ctx, DetailActivity.class);
        it.putExtra(EXTRA_SITE_KEY, siteKey);
        it.putExtra(EXTRA_VOD_ID, vodId);
        it.putExtra(EXTRA_TITLE, title);
        it.putExtra(EXTRA_POSTER, poster);
        it.putExtra(EXTRA_RESUME_MS, resumeMs);
        ctx.startActivity(it);
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        if (BuildConfig.IS_TV) {
            setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE);
        }
        currentSiteKey = getIntent().getStringExtra(EXTRA_SITE_KEY);
        currentVodId = getIntent().getStringExtra(EXTRA_VOD_ID);
        initialTitle = getIntent().getStringExtra(EXTRA_TITLE);
        initialPoster = getIntent().getStringExtra(EXTRA_POSTER);
        resumeMs = Math.max(0L, getIntent().getLongExtra(EXTRA_RESUME_MS, 0L));
        if (currentSiteKey == null) currentSiteKey = "";
        if (currentVodId == null) currentVodId = "";
        if (initialTitle == null) initialTitle = "影片详情";

        buildUi();
        loadDetailFor(currentSiteKey, currentVodId);
    }

    private void buildUi() {
        ScrollView scroll = new ScrollView(this);
        scroll.setBackgroundColor(Theme.BG_CANVAS);

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        int pad = Theme.dp(this, BuildConfig.IS_TV ? 26 : 14);
        root.setPadding(pad, Theme.dp(this, 14), pad, Theme.dp(this, 28));

        // Top nav row
        LinearLayout navRow = new LinearLayout(this);
        navRow.setOrientation(LinearLayout.HORIZONTAL);
        navRow.setGravity(Gravity.CENTER_VERTICAL);
        Button backBtn = Theme.makeChipButton(this, "← 返回", false);
        backBtn.setOnClickListener(v -> finish());
        navRow.addView(backBtn);

        TextView pageHdr = Theme.makeMuted(this, "影片详情 · 点击小窗全屏播放", 13f);
        LinearLayout.LayoutParams phLp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        phLp.leftMargin = Theme.dp(this, 12);
        navRow.addView(pageHdr, phLp);
        root.addView(navRow);

        // Hero section: TV puts Preview Player left + Info right; Mobile stacks Preview top + Info below
        LinearLayout hero = new LinearLayout(this);
        hero.setOrientation(BuildConfig.IS_TV ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        hlp.topMargin = Theme.dp(this, 14);

        // Embedded FongMi Preview ExoPlayer Frame (16:9)
        FrameLayout previewFrame = new FrameLayout(this);
        previewFrame.setBackground(Theme.focusableCardBg(this, 0xFF000000, false, 12f));
        previewFrame.setFocusable(true);
        previewFrame.setClickable(true);
        previewFrame.setOnClickListener(v -> openFullscreenPlayer());

        previewView = new PlayerView(this);
        previewView.setUseController(false);
        previewView.setBackgroundColor(0xFF000000);
        previewFrame.addView(previewView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        previewLoading = new ProgressBar(this);
        previewFrame.addView(previewLoading, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));

        previewHint = new TextView(this);
        previewHint.setText("正在加载片源...");
        previewHint.setTextColor(0xFFFFFFFF);
        previewHint.setTextSize(12f);
        previewHint.setBackgroundColor(0x99000000);
        previewHint.setPadding(Theme.dp(this, 10), Theme.dp(this, 5), Theme.dp(this, 10), Theme.dp(this, 5));
        previewFrame.addView(previewHint, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM));

        int previewW = BuildConfig.IS_TV ? Theme.dp(this, 420) : ViewGroup.LayoutParams.MATCH_PARENT;
        int previewH = BuildConfig.IS_TV ? Theme.dp(this, 236) : Theme.dp(this, 210);
        LinearLayout.LayoutParams pfLp = new LinearLayout.LayoutParams(previewW, previewH);
        if (BuildConfig.IS_TV) pfLp.rightMargin = Theme.dp(this, 20);
        else pfLp.bottomMargin = Theme.dp(this, 14);
        hero.addView(previewFrame, pfLp);

        // Metadata + Action Buttons Column
        LinearLayout infoCol = new LinearLayout(this);
        infoCol.setOrientation(LinearLayout.VERTICAL);

        titleView = Theme.makeTitle(this, initialTitle, BuildConfig.IS_TV ? 22f : 19f);
        infoCol.addView(titleView);

        metaView = Theme.makeMuted(this, "加载中...", 13f);
        LinearLayout.LayoutParams mlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        mlp.topMargin = Theme.dp(this, 6);
        infoCol.addView(metaView, mlp);

        synopsisView = Theme.makeMuted(this, "", 12.5f);
        synopsisView.setMaxLines(4);
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        slp.topMargin = Theme.dp(this, 6);
        infoCol.addView(synopsisView, slp);

        LinearLayout actionRow = new LinearLayout(this);
        actionRow.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout.LayoutParams alp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        alp.topMargin = Theme.dp(this, 12);

        fullscreenBtn = Theme.makePrimaryButton(this, "▶ 全屏播放");
        fullscreenBtn.setOnClickListener(v -> openFullscreenPlayer());
        actionRow.addView(fullscreenBtn);

        favBtn = Theme.makeChipButton(this, "☆ 收藏", false);
        favBtn.setOnClickListener(v -> toggleFavorite());
        LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        flp.leftMargin = Theme.dp(this, 10);
        actionRow.addView(favBtn, flp);

        reverseBtn = Theme.makeChipButton(this, "正序", false);
        reverseBtn.setOnClickListener(v -> {
            reverseEpisodes = !reverseEpisodes;
            reverseBtn.setText(reverseEpisodes ? "倒序" : "正序");
            rangeIdx = 0;
            renderEpisodes();
        });
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rlp.leftMargin = Theme.dp(this, 10);
        actionRow.addView(reverseBtn, rlp);

        infoCol.addView(actionRow, alp);
        hero.addView(infoCol, new LinearLayout.LayoutParams(
                BuildConfig.IS_TV ? 0 : ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
                BuildConfig.IS_TV ? 1f : 0f));

        root.addView(hero, hlp);

        // FongMi Automatic Cross-Site Source Switcher ("换源列表")
        altSourcesStatus = Theme.makeTitle(this, "全站换源（自动检索中...）", 14f);
        LinearLayout.LayoutParams asTitleLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        asTitleLp.topMargin = Theme.dp(this, 18);
        root.addView(altSourcesStatus, asTitleLp);

        HorizontalScrollView altScroll = new HorizontalScrollView(this);
        altScroll.setHorizontalScrollBarEnabled(false);
        altSourcesRow = new LinearLayout(this);
        altSourcesRow.setOrientation(LinearLayout.HORIZONTAL);
        altScroll.addView(altSourcesRow);
        LinearLayout.LayoutParams asLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        asLp.topMargin = Theme.dp(this, 8);
        root.addView(altScroll, asLp);

        // Play Lines section
        TextView linesTitle = Theme.makeTitle(this, "播放线路", 14f);
        LinearLayout.LayoutParams ltLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        ltLp.topMargin = Theme.dp(this, 16);
        root.addView(linesTitle, ltLp);

        HorizontalScrollView linesScroll = new HorizontalScrollView(this);
        linesScroll.setHorizontalScrollBarEnabled(false);
        linesRow = new LinearLayout(this);
        linesRow.setOrientation(LinearLayout.HORIZONTAL);
        linesScroll.addView(linesRow);
        LinearLayout.LayoutParams lrLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lrLp.topMargin = Theme.dp(this, 8);
        root.addView(linesScroll, lrLp);

        // Episode Range Tabs (1-20, 21-40...)
        HorizontalScrollView rangeScroll = new HorizontalScrollView(this);
        rangeScroll.setHorizontalScrollBarEnabled(false);
        rangesRow = new LinearLayout(this);
        rangesRow.setOrientation(LinearLayout.HORIZONTAL);
        rangeScroll.addView(rangesRow);
        LinearLayout.LayoutParams rrLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rrLp.topMargin = Theme.dp(this, 10);
        root.addView(rangeScroll, rrLp);

        // Episode Grid
        episodesGrid = new LinearLayout(this);
        episodesGrid.setOrientation(LinearLayout.VERTICAL);
        LinearLayout.LayoutParams egLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        egLp.topMargin = Theme.dp(this, 10);
        root.addView(episodesGrid, egLp);

        scroll.addView(root);
        setContentView(scroll);
    }

    private void loadDetailFor(String siteKey, String vodId) {
        currentSiteKey = siteKey;
        currentVodId = vodId;
        Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
        Models.SiteItem site = repo != null ? repo.findSite(siteKey) : null;
        if (site == null) {
            metaView.setText("未找到对应站点：" + siteKey);
            previewLoading.setVisibility(View.GONE);
            return;
        }
        previewLoading.setVisibility(View.VISIBLE);
        previewHint.setText("正在从「" + site.name + "」加载详情...");

        HybridSpiderService.get().loadDetail(this, site, vodId, new HybridSpiderService.ResultCallback<Models.VodDetailItem>() {
            @Override
            public void onSuccess(Models.VodDetailItem data) {
                if (isFinishing()) return;
                detail = data;
                if (detail.title.isEmpty()) detail.title = initialTitle;
                if (detail.poster.isEmpty()) detail.poster = initialPoster;
                selectedLineIdx = 0;
                selectedEpIdx = 0;
                rangeIdx = 0;

                titleView.setText(detail.title);
                StringBuilder meta = new StringBuilder();
                meta.append("来源：").append(site.name);
                if (!detail.year.isEmpty()) meta.append(" · ").append(detail.year);
                if (!detail.area.isEmpty()) meta.append(" · ").append(detail.area);
                if (!detail.remarks.isEmpty()) meta.append(" · ").append(detail.remarks);
                metaView.setText(meta.toString());
                synopsisView.setText(!detail.content.isEmpty() ? detail.content : "暂无剧情简介");

                renderPlayLines();
                renderEpisodes();

                // Always kick off automatic cross-site search for alternative sources ("换源")
                if (altSources.isEmpty()) {
                    startCrossSiteSearch(detail.title, siteKey, detail.playLines.isEmpty());
                } else {
                    renderAltSources();
                }

                if (!detail.playLines.isEmpty()) {
                    resolveAndStartPreview();
                } else {
                    previewLoading.setVisibility(View.VISIBLE);
                    previewHint.setText("豆瓣榜单无直连线路，正在自动聚合全站可播放片源...");
                }
            }

            @Override
            public void onError(String message) {
                if (isFinishing()) return;
                previewLoading.setVisibility(View.GONE);
                previewHint.setText("详情加载失败：" + message);
                if (altSources.isEmpty() && !initialTitle.isEmpty()) {
                    startCrossSiteSearch(initialTitle, siteKey, true);
                }
            }
        });
    }

    private void startCrossSiteSearch(String keyword, String excludeSite, boolean autoPickFirst) {
        altSourcesStatus.setText("全站换源：正在并发搜索「" + keyword + "」...");
        altSources.clear();
        renderAltSources();

        HybridSpiderService.get().searchAllSites(this, keyword, excludeSite, false, new HybridSpiderService.SearchStreamCallback() {
            @Override
            public void onBatch(List<Models.VodItem> newItems, int doneSites, int totalSites) {
                if (isFinishing()) return;
                for (Models.VodItem item : newItems) {
                    boolean dup = false;
                    for (Models.VodItem ex : altSources) {
                        if (ex.siteKey.equals(item.siteKey) && ex.vodId.equals(item.vodId)) {
                            dup = true;
                            break;
                        }
                    }
                    if (!dup) altSources.add(item);
                }
                altSourcesStatus.setText("全站换源（已匹配 " + altSources.size() + " 个可播片源，点击秒切）");
                renderAltSources();

                // FongMi magic: if we arrived from Douban with 0 play lines, auto-load the first matched playable site!
                if (autoPickFirst && !autoSwitchedFromDouban && !altSources.isEmpty()) {
                    autoSwitchedFromDouban = true;
                    Models.VodItem best = pickBestMatch(altSources, keyword);
                    Toast.makeText(DetailActivity.this, "已自动匹配片源：" + best.siteName, Toast.LENGTH_SHORT).show();
                    loadDetailFor(best.siteKey, best.vodId);
                }
            }

            @Override
            public void onComplete(int totalItems, int doneSites, int totalSites) {
                if (isFinishing()) return;
                if (altSources.isEmpty()) {
                    altSourcesStatus.setText("全站换源（暂未搜到其他同名片源）");
                    if (detail == null || detail.playLines.isEmpty()) {
                        previewLoading.setVisibility(View.GONE);
                        previewHint.setText("未在当前仓库搜到可播放源，请切换其他首页源或订阅仓");
                    }
                } else {
                    altSourcesStatus.setText("全站换源（共 " + altSources.size() + " 个源 · 点击切换）");
                }
            }
        });
    }

    private Models.VodItem pickBestMatch(List<Models.VodItem> list, String keyword) {
        String kw = keyword.trim().toLowerCase();
        for (Models.VodItem item : list) {
            if (item.title.trim().toLowerCase().equals(kw)) return item;
        }
        return list.get(0);
    }

    private void renderAltSources() {
        altSourcesRow.removeAllViews();
        for (Models.VodItem item : altSources) {
            boolean isCurrent = item.siteKey.equals(currentSiteKey) && item.vodId.equals(currentVodId);
            String label = item.siteName + (item.remarks.isEmpty() ? "" : " · " + item.remarks);
            Button btn = Theme.makeChipButton(this, label, isCurrent);
            btn.setOnClickListener(v -> {
                releasePreviewPlayer();
                loadDetailFor(item.siteKey, item.vodId);
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.rightMargin = Theme.dp(this, 8);
            altSourcesRow.addView(btn, lp);
        }
    }

    private void renderPlayLines() {
        linesRow.removeAllViews();
        if (detail == null) return;
        for (int i = 0; i < detail.playLines.size(); i++) {
            final int idx = i;
            Models.PlayLine line = detail.playLines.get(i);
            Button btn = Theme.makeChipButton(this, line.flag + " (" + line.episodes.size() + ")", i == selectedLineIdx);
            btn.setOnClickListener(v -> {
                selectedLineIdx = idx;
                if (selectedEpIdx >= line.episodes.size()) selectedEpIdx = 0;
                rangeIdx = 0;
                renderPlayLines();
                renderEpisodes();
                resolveAndStartPreview();
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.rightMargin = Theme.dp(this, 8);
            linesRow.addView(btn, lp);
        }
    }

    private void renderEpisodes() {
        rangesRow.removeAllViews();
        episodesGrid.removeAllViews();
        if (detail == null || detail.playLines.isEmpty()) return;
        Models.PlayLine line = detail.playLines.get(selectedLineIdx);
        int total = line.episodes.size();
        if (total == 0) return;

        int pageSize = 20;
        int rangeCount = (total + pageSize - 1) / pageSize;
        if (rangeIdx >= rangeCount) rangeIdx = 0;

        if (rangeCount > 1) {
            for (int r = 0; r < rangeCount; r++) {
                final int rIdx = r;
                int start = r * pageSize + 1;
                int end = Math.min(total, (r + 1) * pageSize);
                Button rb = Theme.makeChipButton(this, start + "-" + end, r == rangeIdx);
                rb.setOnClickListener(v -> {
                    rangeIdx = rIdx;
                    renderEpisodes();
                });
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.rightMargin = Theme.dp(this, 8);
                rangesRow.addView(rb, lp);
            }
        }

        int start = rangeIdx * pageSize;
        int end = Math.min(total, start + pageSize);
        int cols = BuildConfig.IS_TV ? 6 : 4;

        LinearLayout currentRow = null;
        int col = 0;
        for (int pos = start; pos < end; pos++) {
            final int realIdx = reverseEpisodes ? (total - 1 - pos) : pos;
            Models.EpisodeItem ep = line.episodes.get(realIdx);
            if (col == 0) {
                currentRow = new LinearLayout(this);
                currentRow.setOrientation(LinearLayout.HORIZONTAL);
                LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                rlp.bottomMargin = Theme.dp(this, 8);
                episodesGrid.addView(currentRow, rlp);
            }
            Button epBtn = Theme.makeChipButton(this, ep.name, realIdx == selectedEpIdx);
            epBtn.setOnClickListener(v -> {
                selectedEpIdx = realIdx;
                renderEpisodes();
                openFullscreenForEpisode(realIdx);
            });
            LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            if (col < cols - 1) elp.rightMargin = Theme.dp(this, 8);
            currentRow.addView(epBtn, elp);
            col = (col + 1) % cols;
        }
        if (currentRow != null && col > 0) {
            while (col < cols) {
                currentRow.addView(new View(this), new LinearLayout.LayoutParams(0, 1, 1f));
                col++;
            }
        }
    }

    private void resolveAndStartPreview() {
        if (detail == null || detail.playLines.isEmpty()) return;
        Models.PlayLine line = detail.playLines.get(selectedLineIdx);
        if (selectedEpIdx >= line.episodes.size()) selectedEpIdx = 0;
        Models.EpisodeItem ep = line.episodes.get(selectedEpIdx);

        previewLoading.setVisibility(View.VISIBLE);
        previewHint.setText("正在解析：" + line.flag + " · " + ep.name);
        previewResolvedUrl = "";

        Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
        Models.SiteItem site = repo != null ? repo.findSite(detail.siteKey) : null;
        HybridSpiderService.get().resolvePlay(this, site, line.flag, ep.url, new HybridSpiderService.ResultCallback<Models.PlayResolved>() {
            @Override
            public void onSuccess(Models.PlayResolved data) {
                if (isFinishing()) return;
                previewResolvedUrl = data.url;
                previewHeaders = data.headers != null ? data.headers : new HashMap<>();
                startPreviewExo(previewResolvedUrl, previewHeaders);
            }

            @Override
            public void onError(String message) {
                if (isFinishing()) return;
                previewLoading.setVisibility(View.GONE);
                previewHint.setText("解析失败（可点击下方切换线路或全站换源）：" + message);
            }
        });
    }

    private void startPreviewExo(String url, HashMap<String, String> headers) {
        startPreviewExo(url, headers, false);
    }

    private void startPreviewExo(String url, HashMap<String, String> headers, boolean useProxy) {
        releasePreviewPlayer();
        previewPlayer = ExoPlayerHolder.create(this, headers);
        previewView.setPlayer(previewPlayer);
        previewPlayer.addListener(new Player.Listener() {
            @Override
            public void onPlaybackStateChanged(int state) {
                if (state == Player.STATE_READY) {
                    previewLoading.setVisibility(View.GONE);
                    previewHint.setText("播放中 · 点击画面进入全屏");
                } else if (state == Player.STATE_BUFFERING) {
                    previewLoading.setVisibility(View.VISIBLE);
                }
            }

            @Override
            public void onPlayerError(@NonNull PlaybackException error) {
                if (!useProxy && !dev.dragonfly.android.core.WebViewSniffer.isLocalProxyUrl(url)) {
                    previewHint.setText("直连失败，自动切换本地媒体代理重试...");
                    startPreviewExo(url, headers, true);
                    return;
                }
                previewLoading.setVisibility(View.GONE);
                previewHint.setText("小窗加载失败，点击全屏将启用外部播放或换源");
            }
        });
        previewPlayer.setMediaItem(ExoPlayerHolder.buildMediaItem(url, headers, useProxy));
        if (resumeMs > 2000L) {
            previewPlayer.seekTo(resumeMs);
            resumeMs = 0L;
        }
        previewPlayer.prepare();
        previewPlayer.play();
    }

    private void openFullscreenPlayer() {
        if (detail == null || detail.playLines.isEmpty()) {
            Toast.makeText(this, "当前暂无可播线路，请稍候或选择上方匹配片源", Toast.LENGTH_SHORT).show();
            return;
        }
        long pos = previewPlayer != null ? Math.max(0L, previewPlayer.getCurrentPosition()) : resumeMs;
        releasePreviewPlayer();
        PlayerActivity.launch(this, detail, selectedLineIdx, selectedEpIdx, pos, previewResolvedUrl, previewHeaders);
    }

    private void openFullscreenForEpisode(int epIdx) {
        if (detail == null || detail.playLines.isEmpty()) return;
        releasePreviewPlayer();
        PlayerActivity.launch(this, detail, selectedLineIdx, epIdx, 0L, null, null);
    }

    private void toggleFavorite() {
        if (detail == null) return;
        try {
            JSONObject obj = new JSONObject();
            obj.put("id", detail.siteKey + "::" + detail.vodId);
            obj.put("site_key", detail.siteKey);
            obj.put("vod_id", detail.vodId);
            obj.put("title", detail.title);
            obj.put("poster", detail.poster);
            obj.put("remarks", detail.remarks);
            obj.put("created_at", System.currentTimeMillis() / 1000L);
            CoreBridge.toggleFavorite(obj.toString(), (ok, env, err) -> {
                if (ok && env != null) {
                    boolean nowFav = env.optBoolean("data", false);
                    favBtn.setText(nowFav ? "★ 已收藏" : "☆ 收藏");
                    Theme.styleChip(DetailActivity.this, favBtn, nowFav);
                    Toast.makeText(DetailActivity.this, nowFav ? "已加入收藏" : "已取消收藏", Toast.LENGTH_SHORT).show();
                }
            });
        } catch (Throwable ignored) {
        }
    }

    private void releasePreviewPlayer() {
        if (previewPlayer != null) {
            try {
                previewPlayer.release();
            } catch (Throwable ignored) {
            }
            previewPlayer = null;
        }
    }

    @Override
    protected void onPause() {
        super.onPause();
        if (previewPlayer != null && previewPlayer.isPlaying()) {
            previewPlayer.pause();
        }
    }

    @Override
    protected void onDestroy() {
        releasePreviewPlayer();
        super.onDestroy();
    }
}
