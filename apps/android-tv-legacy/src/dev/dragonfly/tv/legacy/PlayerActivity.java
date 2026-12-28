package dev.dragonfly.tv.legacy;

import android.app.Activity;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Typeface;
import android.media.AudioManager;
import android.media.MediaPlayer;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.AdapterView;
import android.widget.ArrayAdapter;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.ProgressBar;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.Iterator;
import java.util.List;
import java.util.Map;

/**
 * Full-screen hardware-accelerated VOD & Live IPTV player for Android 4.4+ TV boxes.
 *
 * VOD keys:
 *  - DPAD_CENTER / ENTER: Play/Pause + toggle OSD
 *  - DPAD_LEFT / RIGHT: Seek -15s / +15s
 *  - DPAD_UP / DOWN: Previous / Next episode
 *
 * Live keys:
 *  - DPAD_UP / DOWN or CH+/CH-: Instant channel zap
 *  - DPAD_LEFT / CENTER / MENU: Toggle dual-column Group + Channel drawer
 *  - DPAD_RIGHT: Switch backup stream line
 *  - 0..9 numeric keys: Direct channel number jump
 */
public class PlayerActivity extends Activity implements SurfaceHolder.Callback {
    public static final String EXTRA_MODE = "mode"; // "vod" | "live"
    public static final String EXTRA_TITLE = "title";
    public static final String EXTRA_URL = "url";
    public static final String EXTRA_HEADERS_JSON = "headers_json";
    public static final String EXTRA_SITE_KEY = "site_key";
    public static final String EXTRA_VOD_ID = "vod_id";
    public static final String EXTRA_POSTER = "poster";
    public static final String EXTRA_PLAY_FLAG = "play_flag";
    public static final String EXTRA_EPISODE_INDEX = "episode_index";
    public static final String EXTRA_EPISODE_NAME = "episode_name";
    public static final String EXTRA_EPISODES_JSON = "episodes_json";
    public static final String EXTRA_RESUME_MS = "resume_ms";
    public static final String EXTRA_LIVE_GROUPS_JSON = "live_groups_json";
    public static final String EXTRA_LIVE_GROUP_INDEX = "live_group_index";
    public static final String EXTRA_LIVE_CHANNEL_INDEX = "live_channel_index";

    private final Handler ui = new Handler(Looper.getMainLooper());
    private SurfaceView surfaceView;
    private SurfaceHolder surfaceHolder;
    private MediaPlayer mediaPlayer;
    private boolean surfaceReady = false;

    private LinearLayout osdBar;
    private TextView osdTitle;
    private TextView osdMeta;
    private ProgressBar osdProgress;
    private TextView statusToast;
    private TextView digitHud;
    private TextView subtitleHud;

    // Centered TV D-pad Quick Menu (Subtitles + Engine/Proxy)
    private FrameLayout menuOverlay;
    private ListView menuListView;
    private final List<Runnable> menuActions = new ArrayList<Runnable>();
    private boolean forceDirectWithoutProxy = false;
    private int selectedTimedTextTrack = -1;

    // Dual-column Live drawer
    private LinearLayout liveDrawer;
    private ListView groupListView;
    private ListView channelListView;

    private boolean isLive = false;
    private String currentTitle = "";
    private String currentUrl = "";
    private Map<String, String> currentHeaders = new HashMap<String, String>();

    // VOD state
    private String siteKey = "";
    private String vodId = "";
    private String poster = "";
    private String playFlag = "";
    private int episodeIndex = 0;
    private String episodeName = "";
    private long resumeMs = 0;
    private JSONArray episodes = new JSONArray();
    private long lastSavedMs = 0;
    private boolean hasPreparedCurrent = false;
    // HIG-42: Track explicit pause vs lifecycle backgrounding so returning resumes idempotently
    private boolean userPaused = false;
    private boolean resumePlaybackOnReturn = false;
    private boolean playbackStarting = false;

    // Live state
    private JSONArray liveGroups = new JSONArray();
    private int liveGroupIndex = 0;
    private int liveChannelIndex = 0;
    private int liveLineIndex = 0;
    private int liveTotalLines = 1;
    private int liveFailedLines = 0;
    private volatile int playReqSeq = 0;
    private final StringBuilder digitBuffer = new StringBuilder();

    private final Runnable hideOsdTask = new Runnable() {
        @Override
        public void run() {
            if (osdBar != null) {
                osdBar.setVisibility(View.GONE);
                updateSubtitleBottomMargin();
            }
        }
    };

    private final Runnable hideToastTask = new Runnable() {
        @Override
        public void run() {
            if (statusToast != null) {
                statusToast.setVisibility(View.GONE);
            }
        }
    };

    private final Runnable commitDigitsTask = new Runnable() {
        @Override
        public void run() {
            commitLiveDigits();
        }
    };

    private final Runnable tickTask = new Runnable() {
        @Override
        public void run() {
            updatePlaybackTick();
            ui.postDelayed(this, 1000);
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        setVolumeControlStream(AudioManager.STREAM_MUSIC);

        parseIntent(getIntent());
        buildUi();
        ui.postDelayed(tickTask, 1000);
    }

    private void parseIntent(Intent in) {
        isLive = "live".equals(in.getStringExtra(EXTRA_MODE));
        currentTitle = safe(in.getStringExtra(EXTRA_TITLE));
        currentUrl = safe(in.getStringExtra(EXTRA_URL));
        currentHeaders = parseHeaders(in.getStringExtra(EXTRA_HEADERS_JSON));
        siteKey = safe(in.getStringExtra(EXTRA_SITE_KEY));
        vodId = safe(in.getStringExtra(EXTRA_VOD_ID));
        poster = safe(in.getStringExtra(EXTRA_POSTER));
        playFlag = safe(in.getStringExtra(EXTRA_PLAY_FLAG));
        episodeIndex = in.getIntExtra(EXTRA_EPISODE_INDEX, 0);
        episodeName = safe(in.getStringExtra(EXTRA_EPISODE_NAME));
        resumeMs = in.getLongExtra(EXTRA_RESUME_MS, 0L);

        String epsRaw = in.getStringExtra(EXTRA_EPISODES_JSON);
        if (epsRaw != null && epsRaw.length() > 0) {
            try { episodes = new JSONArray(epsRaw); } catch (Throwable ignored) {}
        }

        String liveRaw = in.getStringExtra(EXTRA_LIVE_GROUPS_JSON);
        if (liveRaw != null && liveRaw.length() > 0) {
            try { liveGroups = new JSONArray(liveRaw); } catch (Throwable ignored) {}
        }
        liveGroupIndex = in.getIntExtra(EXTRA_LIVE_GROUP_INDEX, 0);
        liveChannelIndex = in.getIntExtra(EXTRA_LIVE_CHANNEL_INDEX, 0);
        if (isLive && currentUrl.length() == 0) {
            selectLiveChannelState(liveGroupIndex, liveChannelIndex, 0);
        }
    }

    private void buildUi() {
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.BLACK);

        surfaceView = new SurfaceView(this);
        FrameLayout.LayoutParams svLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.CENTER);
        root.addView(surfaceView, svLp);
        surfaceHolder = surfaceView.getHolder();
        surfaceHolder.addCallback(this);

        int safeH = TvTheme.safeH(this);
        int safeV = TvTheme.safeV(this);

        // Top-right numeric channel jump HUD (HIG-15: 5% TV overscan safe area)
        digitHud = new TextView(this);
        digitHud.setTextColor(TvTheme.ACCENT_AMBER);
        digitHud.setTextSize(36);
        digitHud.setTypeface(Typeface.MONOSPACE, Typeface.BOLD);
        digitHud.setPadding(TvTheme.dp(this, 20), TvTheme.dp(this, 10), TvTheme.dp(this, 20), TvTheme.dp(this, 10));
        digitHud.setBackground(TvTheme.borderedBox(this, 0xDD090A0D, TvTheme.ACCENT_AMBER, 8, 2));
        digitHud.setVisibility(View.GONE);
        FrameLayout.LayoutParams digLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP | Gravity.RIGHT);
        digLp.setMargins(0, safeV, safeH, 0);
        root.addView(digitHud, digLp);

        // Top-center status toast (HIG-15)
        statusToast = new TextView(this);
        statusToast.setTextColor(TvTheme.TEXT_PRIMARY);
        statusToast.setTextSize(16);
        statusToast.setPadding(TvTheme.dp(this, 18), TvTheme.dp(this, 10), TvTheme.dp(this, 18), TvTheme.dp(this, 10));
        statusToast.setBackground(TvTheme.borderedBox(this, 0xE614171F, TvTheme.BORDER_SUB, 8, 1));
        statusToast.setVisibility(View.GONE);
        FrameLayout.LayoutParams toastLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP | Gravity.CENTER_HORIZONTAL);
        toastLp.setMargins(safeH, safeV, safeH, 0);
        root.addView(statusToast, toastLp);

        // Subtitle overlay for embedded timed-text tracks (HIG-41: dynamically lifted above OSD)
        subtitleHud = new TextView(this);
        subtitleHud.setTextColor(0xFFF8FAFC);
        subtitleHud.setTextSize(22);
        subtitleHud.setTypeface(Typeface.DEFAULT_BOLD);
        subtitleHud.setGravity(Gravity.CENTER);
        subtitleHud.setBackgroundColor(0xA6080B12);
        subtitleHud.setPadding(TvTheme.dp(this, 16), TvTheme.dp(this, 6), TvTheme.dp(this, 16), TvTheme.dp(this, 6));
        subtitleHud.setVisibility(View.GONE);
        FrameLayout.LayoutParams subLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        subLp.setMargins(safeH, 0, safeH, safeV + TvTheme.dp(this, 16));
        root.addView(subtitleHud, subLp);

        // Bottom flat Cinema OSD bar (HIG-15: 5% TV overscan safe insets)
        osdBar = new LinearLayout(this);
        osdBar.setOrientation(LinearLayout.VERTICAL);
        osdBar.setBackgroundColor(0xE6090A0D);
        osdBar.setPadding(safeH, TvTheme.dp(this, 16), safeH, Math.max(TvTheme.dp(this, 18), safeV));
        osdBar.addOnLayoutChangeListener(new View.OnLayoutChangeListener() {
            @Override
            public void onLayoutChange(View v, int left, int top, int right, int bottom,
                                       int oldLeft, int oldTop, int oldRight, int oldBottom) {
                updateSubtitleBottomMargin();
            }
        });

        osdTitle = new TextView(this);
        osdTitle.setTextColor(TvTheme.TEXT_PRIMARY);
        osdTitle.setTextSize(20);
        osdTitle.setTypeface(Typeface.DEFAULT_BOLD);
        osdBar.addView(osdTitle);

        osdMeta = new TextView(this);
        osdMeta.setTextColor(TvTheme.TEXT_MUTED);
        osdMeta.setTextSize(14);
        osdMeta.setPadding(0, TvTheme.dp(this, 4), 0, TvTheme.dp(this, 10));
        osdBar.addView(osdMeta);

        osdProgress = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        osdProgress.setMax(1000);
        osdBar.addView(osdProgress, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, TvTheme.dp(this, 6)));

        FrameLayout.LayoutParams osdLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM);
        root.addView(osdBar, osdLp);

        // Dual-column Live drawer (left side, flat high-contrast, HIG-15 overscan safe area)
        liveDrawer = new LinearLayout(this);
        liveDrawer.setOrientation(LinearLayout.HORIZONTAL);
        liveDrawer.setBackgroundColor(0xF20D1017);
        liveDrawer.setVisibility(View.GONE);
        liveDrawer.setPadding(safeH, safeV, TvTheme.dp(this, 16), safeV);

        groupListView = new ListView(this);
        groupListView.setDividerHeight(TvTheme.dp(this, 4));
        groupListView.setSelector(TvTheme.focusableBox(this, 0x00000000, TvTheme.BG_ACTIVE, 6, 2));

        channelListView = new ListView(this);
        channelListView.setDividerHeight(TvTheme.dp(this, 4));
        channelListView.setSelector(TvTheme.focusableBox(this, 0x00000000, TvTheme.BG_ACTIVE, 6, 2));

        LinearLayout.LayoutParams glp = new LinearLayout.LayoutParams(TvTheme.dp(this, 180), ViewGroup.LayoutParams.MATCH_PARENT);
        glp.rightMargin = TvTheme.dp(this, 12);
        liveDrawer.addView(groupListView, glp);
        liveDrawer.addView(channelListView, new LinearLayout.LayoutParams(TvTheme.dp(this, 260), ViewGroup.LayoutParams.MATCH_PARENT));

        FrameLayout.LayoutParams drLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.LEFT);
        root.addView(liveDrawer, drLp);

        // Centered gray-dimmed TV Quick Menu overlay (Subtitles + Player Engine)
        menuOverlay = new FrameLayout(this);
        menuOverlay.setBackgroundColor(0xCC12161F);
        menuOverlay.setVisibility(View.GONE);
        LinearLayout menuCard = new LinearLayout(this);
        menuCard.setOrientation(LinearLayout.VERTICAL);
        menuCard.setBackground(TvTheme.borderedBox(this, 0xF5111622, TvTheme.ACCENT_AMBER, 12, 2));
        menuCard.setPadding(TvTheme.dp(this, 20), TvTheme.dp(this, 16), TvTheme.dp(this, 20), TvTheme.dp(this, 16));
        TextView menuTitle = new TextView(this);
        menuTitle.setText("字幕与播放器设置（方向键选择 · 确认执行）");
        menuTitle.setTextColor(TvTheme.TEXT_PRIMARY);
        menuTitle.setTextSize(18);
        menuTitle.setTypeface(Typeface.DEFAULT_BOLD);
        menuTitle.setPadding(0, 0, 0, TvTheme.dp(this, 10));
        menuCard.addView(menuTitle);
        menuListView = new ListView(this);
        menuListView.setDividerHeight(TvTheme.dp(this, 4));
        menuListView.setSelector(TvTheme.focusableBox(this, 0x00000000, TvTheme.BG_ACTIVE, 8, 2));
        menuListView.setOnItemClickListener(new AdapterView.OnItemClickListener() {
            @Override
            public void onItemClick(AdapterView<?> p, View v, int pos, long id) {
                menuOverlay.setVisibility(View.GONE);
                if (pos >= 0 && pos < menuActions.size()) {
                    menuActions.get(pos).run();
                }
            }
        });
        menuCard.addView(menuListView, new LinearLayout.LayoutParams(TvTheme.dp(this, 460), TvTheme.dp(this, 320)));
        menuOverlay.addView(menuCard, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));
        root.addView(menuOverlay, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        if (isLive) {
            setupLiveDrawer();
            osdProgress.setVisibility(View.GONE);
        }

        setContentView(root);
        refreshOsdText();
        showOsd();
    }

    private void setupLiveDrawer() {
        List<String> gNames = new ArrayList<String>();
        for (int i = 0; i < liveGroups.length(); i++) {
            JSONObject g = liveGroups.optJSONObject(i);
            gNames.add(g != null ? g.optString("name", "默认分组") : "默认分组");
        }
        groupListView.setAdapter(makeTvListAdapter(gNames));
        groupListView.setOnItemSelectedListener(new AdapterView.OnItemSelectedListener() {
            @Override
            public void onItemSelected(AdapterView<?> p, View v, int pos, long id) {
                populateChannelList(pos);
            }
            @Override
            public void onNothingSelected(AdapterView<?> p) {}
        });
        groupListView.setOnItemClickListener(new AdapterView.OnItemClickListener() {
            @Override
            public void onItemClick(AdapterView<?> p, View v, int pos, long id) {
                populateChannelList(pos);
                channelListView.requestFocus();
            }
        });
        channelListView.setOnItemClickListener(new AdapterView.OnItemClickListener() {
            @Override
            public void onItemClick(AdapterView<?> p, View v, int pos, long id) {
                int gIdx = Math.max(0, groupListView.getSelectedItemPosition());
                selectLiveChannelState(gIdx, pos, 0);
                liveDrawer.setVisibility(View.GONE);
                startPlayback();
            }
        });
        populateChannelList(liveGroupIndex);
    }

    /** HIG-43: Compute 0-based global offset so displayed channel numbers match digit-key jump 1:1. */
    private int groupGlobalOffset(int gIdx) {
        int offset = 0;
        for (int g = 0; g < gIdx && g < liveGroups.length(); g++) {
            JSONObject grp = liveGroups.optJSONObject(g);
            JSONArray chs = grp != null ? grp.optJSONArray("channels") : null;
            if (chs != null) offset += chs.length();
        }
        return offset;
    }

    private void populateChannelList(int gIdx) {
        List<String> names = new ArrayList<String>();
        JSONObject g = liveGroups.optJSONObject(gIdx);
        int baseOffset = groupGlobalOffset(gIdx);
        if (g != null) {
            JSONArray chs = g.optJSONArray("channels");
            if (chs != null) {
                for (int i = 0; i < chs.length(); i++) {
                    JSONObject c = chs.optJSONObject(i);
                    names.add((baseOffset + i + 1) + ". " + (c != null ? c.optString("name", "频道") : "频道"));
                }
            }
        }
        channelListView.setAdapter(makeTvListAdapter(names));
    }

    private ArrayAdapter<String> makeTvListAdapter(List<String> items) {
        return new ArrayAdapter<String>(this, android.R.layout.simple_list_item_1, items) {
            @Override
            public View getView(int position, View convertView, ViewGroup parent) {
                TextView tv = (TextView) super.getView(position, convertView, parent);
                tv.setTextColor(TvTheme.TEXT_PRIMARY);
                tv.setTextSize(16);
                tv.setPadding(TvTheme.dp(PlayerActivity.this, 12), TvTheme.dp(PlayerActivity.this, 10),
                        TvTheme.dp(PlayerActivity.this, 12), TvTheme.dp(PlayerActivity.this, 10));
                tv.setSingleLine(true);
                return tv;
            }
        };
    }

    private void selectLiveChannelState(int gIdx, int cIdx, int lineIdx) {
        if (liveGroups.length() == 0) {
            return;
        }
        liveGroupIndex = (gIdx % liveGroups.length() + liveGroups.length()) % liveGroups.length();
        JSONObject g = liveGroups.optJSONObject(liveGroupIndex);
        if (g == null) return;
        JSONArray chs = g.optJSONArray("channels");
        if (chs == null || chs.length() == 0) return;
        liveChannelIndex = (cIdx % chs.length() + chs.length()) % chs.length();
        JSONObject ch = chs.optJSONObject(liveChannelIndex);
        if (ch == null) return;

        JSONArray urls = ch.optJSONArray("urls");
        int totalLines = urls != null ? urls.length() : 0;
        if (totalLines > 0) {
            liveTotalLines = totalLines;
            liveLineIndex = (lineIdx % totalLines + totalLines) % totalLines;
            currentUrl = urls.optString(liveLineIndex, "");
        } else {
            liveTotalLines = 1;
            liveLineIndex = 0;
            currentUrl = ch.optString("url", "");
        }
        if (lineIdx == 0) {
            liveFailedLines = 0;
        }
        currentTitle = ch.optString("name", "直播频道");
        JSONObject hdr = ch.optJSONObject("headers");
        currentHeaders = hdr != null ? parseHeadersObj(hdr) : new HashMap<String, String>();
        refreshOsdText();
    }

    private void startPlayback() {
        releasePlayer();
        if (!surfaceReady || currentUrl.length() == 0) {
            showToast("播放地址为空，无法起播");
            return;
        }
        final int seq = ++playReqSeq;
        final String rawUrl = currentUrl;
        final boolean liveMode = isLive;
        final String headersJson = headersToJson(currentHeaders);
        final boolean useDirect = forceDirectWithoutProxy;
        userPaused = false;
        resumePlaybackOnReturn = false;
        playbackStarting = true;
        // HIG-40: Concise user-facing buffering status without internal proxy jargon
        showToast("正在缓冲：" + currentTitle);

        new Thread(new Runnable() {
            @Override
            public void run() {
                final String proxied = useDirect ? null : CoreBridge.proxyStreamSync(rawUrl, headersJson, liveMode);
                final String targetUrl = (proxied != null && proxied.length() > 0) ? proxied : rawUrl;
                ui.post(new Runnable() {
                    @Override
                    public void run() {
                        if (seq != playReqSeq || !surfaceReady || isFinishing()) {
                            return;
                        }
                        playbackStarting = false;
                        startMediaPlayerOnUi(targetUrl, targetUrl.startsWith("http://127.0.0.1"));
                    }
                });
            }
        }).start();
    }

    private void startMediaPlayerOnUi(String playUrl, boolean viaLocalProxy) {
        releasePlayer();
        if (!surfaceReady || playUrl == null || playUrl.length() == 0) {
            return;
        }
        try {
            mediaPlayer = new MediaPlayer();
            selectedTimedTextTrack = -1;
            if (subtitleHud != null) subtitleHud.setVisibility(View.GONE);
            mediaPlayer.setDisplay(surfaceHolder);
            mediaPlayer.setAudioStreamType(AudioManager.STREAM_MUSIC);
            mediaPlayer.setOnTimedTextListener(new MediaPlayer.OnTimedTextListener() {
                @Override
                public void onTimedText(MediaPlayer mp, final android.media.TimedText text) {
                    ui.post(new Runnable() {
                        @Override
                        public void run() {
                            if (subtitleHud == null) return;
                            String s = (text != null && text.getText() != null) ? text.getText().trim() : "";
                            if (s.length() == 0) {
                                subtitleHud.setVisibility(View.GONE);
                            } else {
                                subtitleHud.setText(s);
                                subtitleHud.setVisibility(View.VISIBLE);
                                updateSubtitleBottomMargin();
                            }
                        }
                    });
                }
            });
            if (!viaLocalProxy && !currentHeaders.isEmpty()) {
                mediaPlayer.setDataSource(this, Uri.parse(playUrl), currentHeaders);
            } else {
                mediaPlayer.setDataSource(this, Uri.parse(playUrl));
            }
            mediaPlayer.setOnPreparedListener(new MediaPlayer.OnPreparedListener() {
                @Override
                public void onPrepared(MediaPlayer mp) {
                    hasPreparedCurrent = true;
                    liveFailedLines = 0;
                    fitVideoAspect(mp.getVideoWidth(), mp.getVideoHeight());
                    if (!isLive && resumeMs > 3000 && mp.getDuration() > 0 && resumeMs < mp.getDuration() - 5000) {
                        mp.seekTo((int) resumeMs);
                    }
                    mp.start();
                    try {
                        MediaPlayer.TrackInfo[] infos = mp.getTrackInfo();
                        for (int i = 0; i < infos.length; i++) {
                            if (infos[i].getTrackType() == MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_TIMEDTEXT) {
                                mp.selectTrack(i);
                                selectedTimedTextTrack = i;
                                break;
                            }
                        }
                    } catch (Throwable ignored) {}
                    showToast("正在播放：" + currentTitle);
                    showOsd();
                }
            });
            mediaPlayer.setOnCompletionListener(new MediaPlayer.OnCompletionListener() {
                @Override
                public void onCompletion(MediaPlayer mp) {
                    if (!isLive && episodeIndex + 1 < episodes.length()) {
                        switchVodEpisode(episodeIndex + 1);
                    } else if (isLive) {
                        showToast("直播流中断，正在自动重连...");
                        ui.postDelayed(new Runnable() {
                            @Override
                            public void run() { startPlayback(); }
                        }, 1500);
                    }
                }
            });
            mediaPlayer.setOnErrorListener(new MediaPlayer.OnErrorListener() {
                @Override
                public boolean onError(MediaPlayer mp, int what, int extra) {
                    if (isLive && liveTotalLines > 1 && liveFailedLines < liveTotalLines - 1) {
                        liveFailedLines++;
                        selectLiveChannelState(liveGroupIndex, liveChannelIndex, liveLineIndex + 1);
                        showToast("当前线路不可用，自动切换线路 #" + (liveLineIndex + 1));
                        startPlayback();
                        return true;
                    }
                    // HIG-40: Human-friendly playback error without raw engine codes
                    String reason = (extra == MediaPlayer.MEDIA_ERROR_IO
                            || extra == MediaPlayer.MEDIA_ERROR_TIMED_OUT)
                            ? "网络连接中断或超时"
                            : (extra == MediaPlayer.MEDIA_ERROR_UNSUPPORTED
                            || extra == MediaPlayer.MEDIA_ERROR_MALFORMED
                            ? "当前视频格式不受本机硬件解码支持"
                            : "当前视频暂时无法播放");
                    showToast(reason + "，请按菜单键切换播放方式或返回换源");
                    return true;
                }
            });
            mediaPlayer.prepareAsync();
        } catch (Throwable t) {
            showToast("播放启动失败：" + TvTheme.humanizeError(t.getMessage(), "请重试或返回换源"));
        }
    }

    private void openExternalPlayer() {
        String target = currentUrl != null ? currentUrl.trim() : "";
        if (target.length() == 0) {
            showToast("当前没有可外部播放的地址");
            return;
        }
        try {
            String proxied = CoreBridge.proxyStreamSync(target, headersToJson(currentHeaders), isLive);
            String finalUrl = (proxied != null && proxied.length() > 0) ? proxied : target;
            Intent ext = new Intent(Intent.ACTION_VIEW);
            ext.setDataAndType(Uri.parse(finalUrl), "video/*");
            ext.putExtra("title", currentTitle);
            startActivity(Intent.createChooser(ext, "选择外部播放器（MX Player / VLC / Kodi）"));
        } catch (Throwable t) {
            showToast("未找到可用的外部播放器");
        }
    }

    private static String headersToJson(Map<String, String> map) {
        if (map == null || map.isEmpty()) return "{}";
        try {
            JSONObject obj = new JSONObject();
            for (Map.Entry<String, String> e : map.entrySet()) {
                obj.put(e.getKey(), e.getValue());
            }
            return obj.toString();
        } catch (Throwable ignored) {
            return "{}";
        }
    }

    private void fitVideoAspect(int videoW, int videoH) {
        if (videoW <= 0 || videoH <= 0 || surfaceView == null) return;
        int screenW = getResources().getDisplayMetrics().widthPixels;
        int screenH = getResources().getDisplayMetrics().heightPixels;
        float videoRatio = (float) videoW / (float) videoH;
        float screenRatio = (float) screenW / (float) screenH;
        int targetW = screenW;
        int targetH = screenH;
        if (videoRatio > screenRatio) {
            targetH = Math.round(screenW / videoRatio);
        } else {
            targetW = Math.round(screenH * videoRatio);
        }
        ViewGroup.LayoutParams lp = surfaceView.getLayoutParams();
        lp.width = targetW;
        lp.height = targetH;
        surfaceView.setLayoutParams(lp);
    }

    private void switchVodEpisode(final int nextIdx) {
        if (nextIdx < 0 || nextIdx >= episodes.length()) {
            showToast("已经是首集或末集");
            return;
        }
        JSONObject ep = episodes.optJSONObject(nextIdx);
        if (ep == null) return;
        final String epName = ep.optString("name", "第" + (nextIdx + 1) + "集");
        final String epUrl = ep.optString("url", "");
        showToast("正在解析 " + epName + "...");
        CoreBridge.resolvePlay(siteKey, playFlag, epUrl, new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                if (!ok || env == null) {
                    showToast("选集解析失败：" + TvTheme.humanizeError(error, "请稍后重试或切换其他线路"));
                    return;
                }
                JSONObject data = env.optJSONObject("data");
                if (data == null) return;
                episodeIndex = nextIdx;
                episodeName = epName;
                resumeMs = 0;
                lastSavedMs = 0;
                hasPreparedCurrent = false;
                currentUrl = data.optString("url", epUrl);
                JSONObject hdr = data.optJSONObject("headers");
                currentHeaders = hdr != null ? parseHeadersObj(hdr) : new HashMap<String, String>();
                refreshOsdText();
                startPlayback();
            }
        });
    }

    private void updateVodProgressUi(int posMs, int durMs) {
        if (isLive || durMs <= 0 || osdProgress == null || osdMeta == null) return;
        int clamped = Math.max(0, Math.min(durMs, posMs));
        osdProgress.setProgress((int) ((clamped * 1000L) / durMs));
        String hint = userPaused
                ? "   [已暂停 · ←/→ 快进退 · OK 继续]"
                : "   [←/→ 快进退 · OK 暂停 · ↑/↓ 选集]";
        osdMeta.setText(episodeName + "   " + formatTime(clamped) + " / " + formatTime(durMs) + hint);
    }

    private void updatePlaybackTick() {
        if (mediaPlayer == null) return;
        try {
            if (!mediaPlayer.isPlaying()) return;
            if (!isLive) {
                int pos = mediaPlayer.getCurrentPosition();
                int dur = mediaPlayer.getDuration();
                if (dur > 0) {
                    updateVodProgressUi(pos, dur);
                }
                if (Math.abs(pos - lastSavedMs) >= 5000) {
                    lastSavedMs = pos;
                    persistWatchHistory(pos, dur);
                }
            }
        } catch (Throwable ignored) {}
    }

    private void persistWatchHistory(long posMs, long durMs) {
        if (isLive || siteKey.length() == 0 || vodId.length() == 0) return;
        try {
            JSONObject h = new JSONObject();
            h.put("id", siteKey + "::" + vodId);
            h.put("site_key", siteKey);
            h.put("vod_id", vodId);
            h.put("title", currentTitle);
            if (poster.length() > 0) h.put("poster", poster);
            h.put("play_flag", playFlag);
            h.put("episode_index", episodeIndex);
            h.put("episode_name", episodeName);
            h.put("position_ms", Math.max(0L, posMs));
            h.put("duration_ms", Math.max(0L, durMs));
            h.put("intro_skip_ms", 0);
            h.put("outro_skip_ms", 0);
            h.put("updated_at", System.currentTimeMillis() / 1000L);
            CoreBridge.saveHistory(h.toString(), null);
        } catch (Throwable ignored) {}
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (menuOverlay != null && menuOverlay.getVisibility() == View.VISIBLE) {
            if (keyCode == KeyEvent.KEYCODE_BACK || keyCode == KeyEvent.KEYCODE_MENU) {
                menuOverlay.setVisibility(View.GONE);
                return true;
            }
            return super.onKeyDown(keyCode, event);
        }
        if (isLive && liveDrawer.getVisibility() == View.VISIBLE) {
            if (keyCode == KeyEvent.KEYCODE_BACK || keyCode == KeyEvent.KEYCODE_MENU) {
                liveDrawer.setVisibility(View.GONE);
                return true;
            }
            return super.onKeyDown(keyCode, event);
        }

        if (isLive && keyCode >= KeyEvent.KEYCODE_0 && keyCode <= KeyEvent.KEYCODE_9) {
            int digit = keyCode - KeyEvent.KEYCODE_0;
            if (digitBuffer.length() < 4) {
                digitBuffer.append(digit);
            }
            digitHud.setText("CH " + digitBuffer.toString());
            digitHud.setVisibility(View.VISIBLE);
            ui.removeCallbacks(commitDigitsTask);
            ui.postDelayed(commitDigitsTask, 1200);
            return true;
        }

        switch (keyCode) {
            case KeyEvent.KEYCODE_DPAD_CENTER:
            case KeyEvent.KEYCODE_ENTER:
                if (isLive) {
                    openLiveDrawer();
                } else {
                    togglePause();
                }
                return true;
            // HIG-83: Dedicated media keys control playback only (never open Live channel drawer)
            case KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE:
                togglePause();
                return true;
            case KeyEvent.KEYCODE_MEDIA_PLAY:
                if (mediaPlayer == null) {
                    if (surfaceReady && currentUrl.length() > 0) {
                        userPaused = false;
                        startPlayback();
                    }
                } else {
                    try {
                        if (!mediaPlayer.isPlaying()) {
                            userPaused = false;
                            mediaPlayer.start();
                            showToast("继续播放");
                        }
                    } catch (Throwable ignored) {}
                }
                showOsd();
                return true;
            case KeyEvent.KEYCODE_MEDIA_PAUSE:
                if (mediaPlayer != null) {
                    try {
                        if (mediaPlayer.isPlaying()) {
                            userPaused = true;
                            mediaPlayer.pause();
                            showToast("已暂停");
                        }
                    } catch (Throwable ignored) {}
                }
                showOsd();
                return true;
            case KeyEvent.KEYCODE_MENU:
                openTvQuickMenu();
                return true;
            case KeyEvent.KEYCODE_DPAD_LEFT:
                if (isLive) {
                    openLiveDrawer();
                } else {
                    seekBy(-15000);
                }
                return true;
            case KeyEvent.KEYCODE_DPAD_RIGHT:
                if (isLive) {
                    selectLiveChannelState(liveGroupIndex, liveChannelIndex, liveLineIndex + 1);
                    showToast("切换线路 #" + (liveLineIndex + 1));
                    startPlayback();
                } else {
                    seekBy(15000);
                }
                return true;
            case KeyEvent.KEYCODE_DPAD_UP:
            case KeyEvent.KEYCODE_CHANNEL_UP:
                if (isLive) {
                    selectLiveChannelState(liveGroupIndex, liveChannelIndex - 1, 0);
                    startPlayback();
                } else {
                    switchVodEpisode(episodeIndex - 1);
                }
                return true;
            case KeyEvent.KEYCODE_DPAD_DOWN:
            case KeyEvent.KEYCODE_CHANNEL_DOWN:
                if (isLive) {
                    selectLiveChannelState(liveGroupIndex, liveChannelIndex + 1, 0);
                    startPlayback();
                } else {
                    switchVodEpisode(episodeIndex + 1);
                }
                return true;
            case KeyEvent.KEYCODE_BACK:
                finish();
                return true;
            default:
                return super.onKeyDown(keyCode, event);
        }
    }

    private void openTvQuickMenu() {
        List<String> labels = new ArrayList<String>();
        menuActions.clear();

        // 1. Embedded subtitle tracks
        labels.add((selectedTimedTextTrack < 0 ? "● " : "   ") + "字幕：关闭内嵌字幕");
        menuActions.add(new Runnable() {
            @Override
            public void run() {
                if (mediaPlayer != null && selectedTimedTextTrack >= 0) {
                    try { mediaPlayer.deselectTrack(selectedTimedTextTrack); } catch (Throwable ignored) {}
                }
                selectedTimedTextTrack = -1;
                if (subtitleHud != null) subtitleHud.setVisibility(View.GONE);
                showToast("已关闭字幕");
            }
        });
        if (mediaPlayer != null && hasPreparedCurrent) {
            try {
                MediaPlayer.TrackInfo[] infos = mediaPlayer.getTrackInfo();
                int subIdx = 0;
                for (int i = 0; i < infos.length; i++) {
                    if (infos[i].getTrackType() == MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_TIMEDTEXT) {
                        final int trackId = i;
                        subIdx++;
                        String lang = infos[i].getLanguage();
                        final String subName = "内嵌字幕 #" + subIdx
                                + (lang != null && lang.length() > 0 && !"und".equals(lang) ? " (" + lang + ")" : "");
                        labels.add((selectedTimedTextTrack == trackId ? "● " : "   ") + "字幕：" + subName);
                        menuActions.add(new Runnable() {
                            @Override
                            public void run() {
                                try {
                                    if (subtitleHud != null) {
                                        subtitleHud.setText("");
                                        subtitleHud.setVisibility(View.GONE);
                                    }
                                    mediaPlayer.selectTrack(trackId);
                                    selectedTimedTextTrack = trackId;
                                    showToast("已切换：" + subName);
                                } catch (Throwable t) {
                                    showToast("切换字幕失败");
                                }
                            }
                        });
                    }
                }
            } catch (Throwable ignored) {}
        }

        // 2. Player engine & proxy options
        labels.add((!forceDirectWithoutProxy ? "● " : "   ") + "内核：系统原生 + 本地代理（推荐）");
        menuActions.add(new Runnable() {
            @Override
            public void run() {
                forceDirectWithoutProxy = false;
                if (mediaPlayer != null && hasPreparedCurrent && !isLive) {
                    try { resumeMs = mediaPlayer.getCurrentPosition(); } catch (Throwable ignored) {}
                }
                startPlayback();
            }
        });
        labels.add((forceDirectWithoutProxy ? "● " : "   ") + "内核：系统原生 + 直连播放");
        menuActions.add(new Runnable() {
            @Override
            public void run() {
                forceDirectWithoutProxy = true;
                if (mediaPlayer != null && hasPreparedCurrent && !isLive) {
                    try { resumeMs = mediaPlayer.getCurrentPosition(); } catch (Throwable ignored) {}
                }
                startPlayback();
            }
        });
        labels.add("   内核：调用外部播放器（MX / VLC / Kodi）");
        menuActions.add(new Runnable() {
            @Override
            public void run() {
                openExternalPlayer();
            }
        });

        menuListView.setAdapter(makeTvListAdapter(labels));
        menuOverlay.setVisibility(View.VISIBLE);
        menuListView.requestFocus();
    }

    private void openLiveDrawer() {
        liveDrawer.setVisibility(View.VISIBLE);
        groupListView.setSelection(liveGroupIndex);
        populateChannelList(liveGroupIndex);
        channelListView.setSelection(liveChannelIndex);
        channelListView.requestFocus();
    }

    private void commitLiveDigits() {
        String s = digitBuffer.toString();
        digitBuffer.setLength(0);
        digitHud.setVisibility(View.GONE);
        if (s.length() == 0) return;
        try {
            int target = Integer.parseInt(s) - 1;
            int offset = 0;
            for (int g = 0; g < liveGroups.length(); g++) {
                JSONObject grp = liveGroups.optJSONObject(g);
                JSONArray chs = grp != null ? grp.optJSONArray("channels") : null;
                int len = chs != null ? chs.length() : 0;
                if (target >= offset && target < offset + len) {
                    selectLiveChannelState(g, target - offset, 0);
                    startPlayback();
                    return;
                }
                offset += len;
            }
            showToast("未找到频道 #" + (target + 1));
        } catch (Throwable ignored) {}
    }

    private void togglePause() {
        // HIG-42: If MediaPlayer was released while Surface persisted, OK/Play idempotently restarts
        if (mediaPlayer == null) {
            if (surfaceReady && currentUrl.length() > 0) {
                userPaused = false;
                startPlayback();
                showOsd();
            }
            return;
        }
        try {
            if (mediaPlayer.isPlaying()) {
                userPaused = true;
                mediaPlayer.pause();
                showToast("已暂停");
            } else {
                userPaused = false;
                mediaPlayer.start();
                showToast("继续播放");
            }
            if (!isLive && hasPreparedCurrent) {
                int dur = mediaPlayer.getDuration();
                if (dur > 0) updateVodProgressUi(mediaPlayer.getCurrentPosition(), dur);
            }
            showOsd();
        } catch (Throwable ignored) {}
    }

    private void seekBy(int deltaMs) {
        if (mediaPlayer == null) return;
        try {
            int dur = mediaPlayer.getDuration();
            if (dur <= 0) return;
            int next = Math.max(0, Math.min(dur - 1000, mediaPlayer.getCurrentPosition() + deltaMs));
            mediaPlayer.seekTo(next);
            // HIG-84: Immediately refresh OSD timestamp, progress bar, and watch history even while paused
            resumeMs = next;
            lastSavedMs = next;
            updateVodProgressUi(next, dur);
            persistWatchHistory(next, dur);
            showOsd();
            showToast((deltaMs > 0 ? "快进 " : "快退 ") + formatTime(next));
        } catch (Throwable ignored) {}
    }

    private void refreshOsdText() {
        if (osdTitle == null) return;
        if (isLive) {
            osdTitle.setText("● LIVE  " + currentTitle);
            osdMeta.setText("线路 #" + (liveLineIndex + 1) + "   [↑/↓ 换台 · OK/← 频道表 · → 换线 · 0-9 数字直达]");
        } else {
            osdTitle.setText(currentTitle + (episodeName.length() > 0 ? " · " + episodeName : ""));
            osdMeta.setText("[←/→ 快进退 15s · OK 暂停/恢复 · ↑/↓ 选集 · 菜单 字幕/内核 · 返回退出]");
        }
    }

    /** HIG-41: Dynamically lift subtitles above visible bottom OSD and restore when hidden. */
    private void updateSubtitleBottomMargin() {
        if (subtitleHud == null) return;
        ViewGroup.LayoutParams rawLp = subtitleHud.getLayoutParams();
        if (!(rawLp instanceof FrameLayout.LayoutParams)) return;
        FrameLayout.LayoutParams lp = (FrameLayout.LayoutParams) rawLp;
        int safeH = TvTheme.safeH(this);
        int safeV = TvTheme.safeV(this);
        int baseBottom = safeV + TvTheme.dp(this, 16);
        int bottom = baseBottom;
        if (osdBar != null && osdBar.getVisibility() == View.VISIBLE) {
            int osdH = osdBar.getHeight();
            if (osdH <= 0) {
                osdBar.measure(
                        View.MeasureSpec.makeMeasureSpec(
                                getResources().getDisplayMetrics().widthPixels, View.MeasureSpec.AT_MOST),
                        View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED));
                osdH = osdBar.getMeasuredHeight();
            }
            bottom = Math.max(baseBottom, osdH + TvTheme.dp(this, 14));
        }
        if (lp.bottomMargin != bottom || lp.leftMargin != safeH || lp.rightMargin != safeH) {
            lp.setMargins(safeH, 0, safeH, bottom);
            subtitleHud.setLayoutParams(lp);
        }
    }

    private void showOsd() {
        if (osdBar == null) return;
        osdBar.setVisibility(View.VISIBLE);
        updateSubtitleBottomMargin();
        ui.removeCallbacks(hideOsdTask);
        ui.postDelayed(hideOsdTask, 4500);
    }

    private void showToast(String msg) {
        if (statusToast == null) return;
        statusToast.setText(msg);
        statusToast.setVisibility(View.VISIBLE);
        ui.removeCallbacks(hideToastTask);
        ui.postDelayed(hideToastTask, 2800);
    }

    private void releasePlayer() {
        playReqSeq++;
        playbackStarting = false;
        if (mediaPlayer != null) {
            try {
                if (!isLive && hasPreparedCurrent) {
                    int pos = mediaPlayer.getCurrentPosition();
                    if (pos > 0) {
                        resumeMs = pos;
                        persistWatchHistory(pos, mediaPlayer.getDuration());
                    }
                }
                mediaPlayer.stop();
            } catch (Throwable ignored) {}
            try { mediaPlayer.release(); } catch (Throwable ignored) {}
            mediaPlayer = null;
            hasPreparedCurrent = false;
        }
    }

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        surfaceReady = true;
        // HIG-42: Idempotent playback restore when Surface is created or recreated
        if (mediaPlayer == null && !playbackStarting && !userPaused && currentUrl.length() > 0) {
            resumePlaybackOnReturn = false;
            startPlayback();
        }
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {}

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        surfaceReady = false;
        releasePlayer();
    }

    @Override
    protected void onResume() {
        super.onResume();
        // HIG-42: Restore prior playback state if Surface persisted across onPause/onResume
        if (surfaceReady && mediaPlayer == null && !playbackStarting && resumePlaybackOnReturn
                && !userPaused && currentUrl.length() > 0) {
            resumePlaybackOnReturn = false;
            startPlayback();
        }
    }

    @Override
    protected void onPause() {
        super.onPause();
        resumePlaybackOnReturn = !userPaused && (mediaPlayer != null || playbackStarting || currentUrl.length() > 0);
        releasePlayer();
    }

    @Override
    protected void onDestroy() {
        ui.removeCallbacksAndMessages(null);
        releasePlayer();
        super.onDestroy();
    }

    private static String safe(String s) {
        return s == null ? "" : s;
    }

    private static Map<String, String> parseHeaders(String json) {
        if (json == null || json.length() == 0) return new HashMap<String, String>();
        try {
            return parseHeadersObj(new JSONObject(json));
        } catch (Throwable ignored) {
            return new HashMap<String, String>();
        }
    }

    private static Map<String, String> parseHeadersObj(JSONObject obj) {
        Map<String, String> map = new HashMap<String, String>();
        Iterator<String> keys = obj.keys();
        while (keys.hasNext()) {
            String k = keys.next();
            String v = obj.optString(k, "");
            if (v.length() > 0) map.put(k, v);
        }
        return map;
    }

    private static String formatTime(int ms) {
        int totalSec = Math.max(0, ms / 1000);
        int h = totalSec / 3600;
        int m = (totalSec % 3600) / 60;
        int s = totalSec % 60;
        if (h > 0) {
            return String.format("%d:%02d:%02d", h, m, s);
        }
        return String.format("%02d:%02d", m, s);
    }
}
