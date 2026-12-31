package dev.dragonfly.tv.legacy;

import dev.dragonfly.tv.legacy.LegacyPlaybackPolicy.Key;
import dev.dragonfly.tv.legacy.LegacyPlaybackPolicy.PlayerLifecycleState;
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
    public static final String EXTRA_INTRO_SKIP_MS = "intro_skip_ms";
    public static final String EXTRA_OUTRO_SKIP_MS = "outro_skip_ms";
    public static final String EXTRA_SUBTITLES_JSON = "subtitles_json";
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
    private boolean skipOutroThisEpisode;
    private final LegacyPlaybackPolicy policy = new LegacyPlaybackPolicy();
    private AudioManager audio;
    private boolean focusHeld, noisyRegistered, foreground, destroyed;
    private int epResolveSeq, pendingEpisode = -1, subtitleReqSeq, selectedAudio = -1;
    private int aspectMode, selectedExternal = -1, subtitleOffsetMs;
    private int seekTarget = -1;
    private float baseSpeed = 1f;
    private boolean subtitlesOff;
    private LegacySubtitleParser cues;
    private JSONArray subtitles = new JSONArray();
    private Runnable reconnect;
    private final android.content.BroadcastReceiver noisy = new android.content.BroadcastReceiver() {
        @Override public void onReceive(android.content.Context c, Intent intent) {
            if (AudioManager.ACTION_AUDIO_BECOMING_NOISY.equals(intent.getAction()) && !destroyed && (!policy.terminal() || pendingEpisode >= 0)) {
                handleKey(Key.PAUSE);
            }
        }
    };
    private final AudioManager.OnAudioFocusChangeListener focusListener = new AudioManager.OnAudioFocusChangeListener() {
        @Override public void onAudioFocusChange(int change) {
            if (destroyed || !focusHeld) return;
            if (change == AudioManager.AUDIOFOCUS_GAIN) {
                boolean resume = policy.gain();
                applyVolume();
                if (resume && isLive && reconnect != null && policy.mayReconnect(foreground, surfaceReady)) {
                    startPlayback();
                } else if (resume) startOutput();
            } else if (change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK) {
                policy.audioDucked = true;
                applyVolume();
            } else if (change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT || change == AudioManager.AUDIOFOCUS_LOSS) {
                policy.interrupt(change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT);
                if (pendingEpisode >= 0 && policy.terminal() && change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) {
                    policy.interruptedByAudio = !policy.userPaused;
                }
                pauseOutput();
                if (change == AudioManager.AUDIOFOCUS_LOSS) {
                    cancelPendingReconnect();
                    abandonFocus();
                }
            }
        }
    };

    private void applyVolume() {
        if (mediaPlayer == null) return;
        float volume = policy.effectiveVolume();
        try { mediaPlayer.setVolume(volume, volume); } catch (RuntimeException ignored) {}
    }

    private void abandonFocus() {
        if (focusHeld) {
            focusHeld = false;
            try { audio.abandonAudioFocus(focusListener); } catch (RuntimeException ignored) {}
        }
        policy.interruptedByAudio = false;
        policy.audioDucked = false;
    }

    private void startOutput() {
        if (mediaPlayer == null || !policy.mayStart(foreground && !isFinishing(), surfaceReady)) return;
        try {
            if (!focusHeld) {
                focusHeld = audio != null && audio.requestAudioFocus(focusListener, AudioManager.STREAM_MUSIC,
                        AudioManager.AUDIOFOCUS_GAIN) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
            }
            if (!focusHeld) {
                policy.userPaused = true;
                showToast("音频暂被占用，请稍后按确认键继续");
                return;
            }
            applyVolume();
            mediaPlayer.start();
            applySpeed(false);
            showOsd();
        } catch (RuntimeException ex) {
            failPlayback("无法开始播放，请按确认键重试");
        }
    }

    private void pauseOutput() {
        if (policy.state == PlayerLifecycleState.READY && mediaPlayer != null) {
            try { mediaPlayer.pause(); } catch (RuntimeException ignored) {}
            saveCurrent();
        }
        showOsd();
    }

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
            if (foreground && !destroyed) ui.postDelayed(this, 250);
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        setVolumeControlStream(AudioManager.STREAM_MUSIC);

        parseIntent(getIntent());
        buildUi();
        audio = (AudioManager) getSystemService(AUDIO_SERVICE);
        try {
            registerReceiver(noisy, new android.content.IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY));
            noisyRegistered = true;
        } catch (RuntimeException ignored) {}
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

        policy.introMs = Math.max(0L, in.getLongExtra(EXTRA_INTRO_SKIP_MS, 0L));
        policy.outroMs = Math.max(0L, in.getLongExtra(EXTRA_OUTRO_SKIP_MS, 0L));
        try { subtitles = new JSONArray(safe(in.getStringExtra(EXTRA_SUBTITLES_JSON))); }
        catch (org.json.JSONException ignored) {}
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
                showOsd();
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

    private boolean owns(MediaPlayer mp, int seq) {
        return foreground && !destroyed && !isFinishing() && mp == mediaPlayer && seq == playReqSeq;
    }

    private void startPlayback() {
        if (!foreground || destroyed || isFinishing() || !surfaceReady) return;
        releasePlayer();
        if (currentUrl.isEmpty()) {
            failPlayback("播放地址为空，请返回换源");
            return;
        }
        policy.state = PlayerLifecycleState.PREPARING;
        final int seq = playReqSeq;
        final String rawUrl = currentUrl;
        final String headersJson = headersToJson(currentHeaders);
        final boolean direct = forceDirectWithoutProxy;
        showToast("正在缓冲：" + currentTitle);
        new Thread(new Runnable() {
            @Override public void run() {
                String proxied = direct ? null : CoreBridge.proxyStreamSync(rawUrl, headersJson, isLive);
                String target = proxied == null || proxied.isEmpty() ? rawUrl : proxied;
                ui.post(new Runnable() {
                    @Override public void run() {
                        if (seq == playReqSeq && foreground && surfaceReady && !destroyed && !isFinishing()) {
                            startMediaPlayerOnUi(target, seq);
                        }
                    }
                });
            }
        }, "legacy-media-url").start();
    }

    private void startMediaPlayerOnUi(String url, int seq) {
        try {
            MediaPlayer player = new MediaPlayer();
            mediaPlayer = player;
            player.setDisplay(surfaceHolder);
            player.setAudioStreamType(AudioManager.STREAM_MUSIC);
            player.setOnTimedTextListener(new MediaPlayer.OnTimedTextListener() {
                @Override public void onTimedText(MediaPlayer mp, android.media.TimedText text) {
                    if (!owns(mp, seq) || selectedTimedTextTrack < 0 || policy.terminal()) return;
                    renderSubtitle(text == null ? "" : safe(text.getText()).trim());
                }
            });
            player.setOnVideoSizeChangedListener(new MediaPlayer.OnVideoSizeChangedListener() {
                @Override public void onVideoSizeChanged(MediaPlayer mp, int w, int h) {
                    if (owns(mp, seq)) fitVideoAspect(w, h);
                }
            });
            player.setOnSeekCompleteListener(new MediaPlayer.OnSeekCompleteListener() {
                @Override public void onSeekComplete(MediaPlayer mp) {
                    if (owns(mp, seq)) seekTarget = -1;
                }
            });
            player.setOnPreparedListener(new MediaPlayer.OnPreparedListener() {
                @Override public void onPrepared(MediaPlayer mp) {
                    if (!owns(mp, seq) || policy.state != PlayerLifecycleState.PREPARING) return;
                    try {
                        policy.state = PlayerLifecycleState.READY;
                        hasPreparedCurrent = true;
                        liveFailedLines = 0;
                        fitVideoAspect(mp.getVideoWidth(), mp.getVideoHeight());
                        applyVolume();
                        if (!isLive) {
                            int duration = mp.getDuration();
                            long start = policy.startPosition(resumeMs, duration);
                            resumeMs = start;
                            if (start > 0) seekPlayer((int) Math.min(Integer.MAX_VALUE, start));
                            updateVodProgressUi((int) start, duration);
                        }
                        restoreTracks(mp);
                        startOutput();
                        showOsd();
                    } catch (RuntimeException e) {
                        failPlayback("视频准备失败，请按确认键重试");
                    }
                }
            });
            player.setOnCompletionListener(new MediaPlayer.OnCompletionListener() {
                @Override public void onCompletion(MediaPlayer mp) {
                    if (!owns(mp, seq) || policy.state != PlayerLifecycleState.READY) return;
                    if (!isLive) {
                        finishEpisode(true);
                        return;
                    }
                    releasePlayer();
                    policy.state = PlayerLifecycleState.IDLE;
                    int expected = playReqSeq;
                    reconnect = new Runnable() {
                        @Override public void run() {
                            if (expected == playReqSeq && !isFinishing() && !destroyed
                                    && policy.mayReconnect(foreground, surfaceReady)) startPlayback();
                        }
                    };
                    showToast("直播流中断，正在自动重连…");
                    ui.postDelayed(reconnect, 1500);
                }
            });
            player.setOnErrorListener(new MediaPlayer.OnErrorListener() {
                @Override public boolean onError(MediaPlayer mp, int what, int extra) {
                    if (!owns(mp, seq)) return true;
                    if (isLive && !policy.userPaused && ++liveFailedLines < liveTotalLines) {
                        selectLiveChannelState(liveGroupIndex, liveChannelIndex, liveLineIndex + 1);
                        startPlayback();
                    } else {
                        failPlayback(extra == MediaPlayer.MEDIA_ERROR_IO || extra == MediaPlayer.MEDIA_ERROR_TIMED_OUT
                                ? "网络中断，按确认键重试" : "播放失败，按确认键重试或菜单键切换播放方式");
                    }
                    return true;
                }
            });
            if (!url.startsWith("http://127.0.0.1") && !currentHeaders.isEmpty()) {
                player.setDataSource(this, Uri.parse(url), new HashMap<String, String>(currentHeaders));
            } else {
                player.setDataSource(this, Uri.parse(url));
            }
            player.prepareAsync();
        } catch (Exception e) {
            failPlayback("启动失败，按确认键重试或返回换源");
        }
    }

    private void failPlayback(String reason) {
        // The player may already be in Error. Retain the last confirmed position or seek target.
        if (!isLive && hasPreparedCurrent && seekTarget >= 0) resumeMs = seekTarget;
        policy.state = PlayerLifecycleState.ERROR;
        releasePlayer();
        abandonFocus();
        osdMeta.setText(reason);
        showOsd();
        showToast(reason);
    }

    private void finishEpisode(boolean natural) {
        MediaPlayer mp = mediaPlayer;
        if (mp == null || isLive || policy.state != PlayerLifecycleState.READY) return;
        int duration = 0, pos = (int) resumeMs;
        try {
            duration = mp.getDuration();
            pos = mp.getCurrentPosition();
        } catch (RuntimeException ignored) {}
        if (!policy.consumeEnd(pos, duration, natural)) return;
        if (!natural) {
            try { mp.pause(); } catch (RuntimeException ignored) {}
        }
        int end = duration > 0 ? duration : pos;
        persistWatchHistory(end, duration);
        resumeMs = 0;
        releasePlayer();
        // Keep focus during an automatic handoff so ducking and interruptions follow the session.
        osdProgress.setProgress(osdProgress.getMax());
        osdMeta.setText(episodeName + "   " + formatTime(end) + " / " + formatTime(end) + "   已播完 · 按确认键重播本集");
        showOsd();
        if (pendingEpisode >= 0) return;
        if (episodeIndex + 1 < episodes.length() && !policy.userPaused) switchVodEpisode(episodeIndex + 1);
        else {
            abandonFocus();
            showToast("已播完 · 按确认键重播本集");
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
        if (aspectMode == 1) videoRatio = screenRatio;
        if (aspectMode == 2) videoRatio = 16f / 9f;
        if (aspectMode == 3) videoRatio = 4f / 3f;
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

    private int selectedEpisode() {
        return pendingEpisode >= 0 ? pendingEpisode : episodeIndex;
    }

    private void cancelEpisodeRequest() {
        ++epResolveSeq;
        pendingEpisode = -1;
    }

    private void switchVodEpisode(final int nextIdx) {
        final JSONObject ep = episodes.optJSONObject(nextIdx);
        if (ep == null) {
            showToast("已经是首集或末集");
            if (policy.terminal() && pendingEpisode < 0) abandonFocus();
            return;
        }
        final int request = ++epResolveSeq;
        pendingEpisode = nextIdx;
        final String epName = ep.optString("name", "第" + (nextIdx + 1) + "集");
        final String epUrl = ep.optString("url", "");
        showToast("正在解析 " + epName + "…");
        LegacyPlayResolver.resolve(this, siteKey, playFlag, epUrl,
                getIntent().getStringExtra(LegacyPlayResolver.SITE),
                getIntent().getStringExtra(LegacyPlayResolver.REPO_JAR), new LegacyPlayResolver.Result() {
            @Override public void accept(JSONObject data, String error) {
                if (!LegacyPlaybackPolicy.current(request, epResolveSeq, foreground && !destroyed && !isFinishing())) return;
                pendingEpisode = -1;
                if (data == null) {
                    if (policy.terminal()) abandonFocus();
                    showToast(policy.state == PlayerLifecycleState.COMPLETED
                            ? "下一集解析失败 · 确认重播本集，菜单重新选集" : "选集解析失败，请稍后重试");
                    return;
                }
                saveCurrent();
                releasePlayer();
                episodeIndex = nextIdx;
                episodeName = epName;
                resumeMs = lastSavedMs = 0;
                policy.resetEpisode();
                skipOutroThisEpisode = false;
                policy.state = PlayerLifecycleState.IDLE;
                currentUrl = LegacyProxyServer.normalizeProxyScheme(data.optString("url"));
                currentHeaders = parseHeaders(LegacyPlayResolver.headers(data));
                subtitles = LegacyPlayResolver.subtitles(data);
                selectedAudio = selectedExternal = -1;
                subtitleOffsetMs = 0;
                cues = null;
                osdProgress.setProgress(0);
                refreshOsdText();
                startPlayback();
            }
        });
    }

    private void saveCurrent() {
        if (isLive || !hasPreparedCurrent || mediaPlayer == null || policy.state != PlayerLifecycleState.READY) return;
        try {
            int pos = seekTarget >= 0 ? seekTarget : mediaPlayer.getCurrentPosition();
            int duration = mediaPlayer.getDuration();
            if (!policy.maySave(false, true, pos, duration)) return;
            lastSavedMs = resumeMs = pos;
            updateVodProgressUi(pos, duration);
            persistWatchHistory(pos, duration);
        } catch (RuntimeException ignored) {}
    }

    private void updateVodProgressUi(int posMs, int durMs) {
        if (isLive || durMs <= 0 || osdProgress == null || osdMeta == null) return;
        int clamped = Math.max(0, Math.min(durMs, posMs));
        osdProgress.setProgress((int) ((clamped * 1000L) / durMs));
        String hint = policy.userPaused
                ? "   [已暂停 · ←/→ 快进退 · OK 继续]"
                : "   [←/→ 快进退 · OK 暂停 · ↑/↓ 选集]";
        osdMeta.setText(episodeName + "   " + formatTime(clamped) + " / " + formatTime(durMs) + hint);
    }

    private void updatePlaybackTick() {
        if (isFinishing() || destroyed || mediaPlayer == null || policy.state != PlayerLifecycleState.READY || seekTarget >= 0) return;
        try {
            int pos = mediaPlayer.getCurrentPosition();
            if (cues != null) renderSubtitle(cues.textAt(pos, subtitleOffsetMs));
            if (isLive || !mediaPlayer.isPlaying()) return;
            if (pos >= 0) resumeMs = pos;
            int dur = mediaPlayer.getDuration();
            if (!policy.introSkipApplied && dur > 0) {
                long target = policy.startPosition(pos, dur);
                if (target > pos) {
                    seekPlayer((int) target);
                    return;
                }
            }
            if (!skipOutroThisEpisode && !policy.outroSkipApplied && policy.outroMs > 0 && policy.validMarkers(dur)
                    && pos >= dur - policy.outroMs) {
                finishEpisode(false);
                return;
            }
            updateVodProgressUi(pos, dur);
            if (Math.abs(pos - lastSavedMs) >= 5000) {
                lastSavedMs = pos;
                persistWatchHistory(pos, dur);
            }
        } catch (RuntimeException ignored) {}
    }

    private void persistWatchHistory(long posMs, long durMs) {
        if (!policy.maySave(isLive, hasPreparedCurrent, posMs, durMs) || siteKey.length() == 0 || vodId.length() == 0) return;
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
            h.put("intro_skip_ms", policy.introMs);
            h.put("outro_skip_ms", policy.outroMs);
            h.put("updated_at", System.currentTimeMillis() / 1000L);
            CoreBridge.saveHistory(h.toString(), null);
        } catch (Throwable ignored) {}
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (menuOverlay != null && menuOverlay.getVisibility() == View.VISIBLE) {
            if (keyCode == KeyEvent.KEYCODE_BACK || keyCode == KeyEvent.KEYCODE_MENU) {
                menuOverlay.setVisibility(View.GONE);
                showOsd();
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
                if (event.getRepeatCount() != 0) return true;
                if (isLive) {
                    openLiveDrawer();
                } else {
                    handleKey(Key.TOGGLE);
                }
                return true;
            // HIG-83: Dedicated media keys control playback only (never open Live channel drawer)
            case KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE:
                if (event.getRepeatCount() == 0) handleKey(Key.TOGGLE);
                return true;
            case KeyEvent.KEYCODE_MEDIA_PLAY:
                handleKey(Key.PLAY);
                return true;
            case KeyEvent.KEYCODE_MEDIA_PAUSE:
                handleKey(Key.PAUSE);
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
                    switchVodEpisode(selectedEpisode() - 1);
                }
                return true;
            case KeyEvent.KEYCODE_DPAD_DOWN:
            case KeyEvent.KEYCODE_CHANNEL_DOWN:
                if (isLive) {
                    selectLiveChannelState(liveGroupIndex, liveChannelIndex + 1, 0);
                    startPlayback();
                } else {
                    switchVodEpisode(selectedEpisode() + 1);
                }
                return true;
            case KeyEvent.KEYCODE_BACK:
                finish();
                return true;
            default:
                return super.onKeyDown(keyCode, event);
        }
    }

    private void renderSubtitle(String text) {
        if (text.contentEquals(subtitleHud.getText())) return;
        subtitleHud.setText(text);
        subtitleHud.setVisibility(text.isEmpty() ? View.GONE : View.VISIBLE);
        updateSubtitleBottomMargin();
    }

    private void clearSubtitle() {
        ++subtitleReqSeq;
        if (mediaPlayer != null && selectedTimedTextTrack >= 0) {
            try { mediaPlayer.deselectTrack(selectedTimedTextTrack); } catch (RuntimeException ignored) {}
        }
        selectedExternal = selectedTimedTextTrack = -1;
        subtitlesOff = true;
        cues = null;
        renderSubtitle("");
    }

    private void selectEmbedded(int id) {
        clearSubtitle();
        try {
            mediaPlayer.selectTrack(id);
            selectedTimedTextTrack = id;
            subtitlesOff = false;
        } catch (RuntimeException e) { showToast("设备不支持该字幕轨"); }
    }

    private void restoreTracks(MediaPlayer mp) {
        try {
            MediaPlayer.TrackInfo[] tracks = mp.getTrackInfo();
            int firstAudio = -1;
            for (int i = 0; i < tracks.length; i++) {
                int type = tracks[i].getTrackType();
                if (type == MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_AUDIO && firstAudio < 0) firstAudio = i;
                if (!subtitlesOff && selectedExternal < 0 && selectedTimedTextTrack < 0
                        && type == MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_TIMEDTEXT) selectEmbedded(i);
            }
            if (selectedAudio >= 0 && selectedAudio < tracks.length &&
                    tracks[selectedAudio].getTrackType() == MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_AUDIO) {
                mp.selectTrack(selectedAudio);
            } else {
                selectedAudio = firstAudio;
                if (android.os.Build.VERSION.SDK_INT >= 21) {
                    int current = (Integer) MediaPlayer.class.getMethod("getSelectedTrack", int.class)
                            .invoke(mp, MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_AUDIO);
                    if (current >= 0) selectedAudio = current;
                }
            }
        } catch (Exception ignored) {}
        if (selectedExternal >= 0 && cues == null) loadSubtitle(selectedExternal);
    }

    private void loadSubtitle(int index) {
        JSONObject sub = subtitles.optJSONObject(index);
        if (sub == null || mediaPlayer == null || !hasPreparedCurrent) {
            showToast("请等待影片准备完成");
            return;
        }
        clearSubtitle();
        selectedExternal = index;
        subtitlesOff = false;
        final String raw = sub.optString("url");
        final int stream = playReqSeq, request = subtitleReqSeq;
        final MediaPlayer owner = mediaPlayer;
        showToast("正在载入外挂字幕…");
        new Thread(new Runnable() {
            @Override public void run() {
                try {
                    String url = CoreBridge.proxyStreamSync(raw, "{}", false);
                    LegacySubtitleParser parsed = new LegacySubtitleParser(downloadSubtitle(url));
                    if (parsed.isEmpty()) throw new java.io.IOException("empty");
                    ui.post(new Runnable() {
                        @Override public void run() {
                            if (!owns(owner, stream) || request != subtitleReqSeq) return;
                            cues = parsed;
                            showToast("外挂字幕已加载");
                            updatePlaybackTick();
                        }
                    });
                } catch (Exception e) {
                    ui.post(new Runnable() {
                        @Override public void run() {
                            if (!owns(owner, stream) || request != subtitleReqSeq) return;
                            clearSubtitle();
                            showToast("字幕无法加载，请检查链接或选择 SRT / VTT 字幕");
                        }
                    });
                }
            }
        }, "legacy-subtitles").start();
    }

    private static String downloadSubtitle(String url) throws java.io.IOException {
        java.net.HttpURLConnection connection = (java.net.HttpURLConnection) new java.net.URL(url).openConnection();
        connection.setConnectTimeout(8000);
        connection.setReadTimeout(12000);
        try {
            java.io.InputStream input = connection.getInputStream();
            try {
                java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
                byte[] buf = new byte[8192];
                int count;
                while ((count = input.read(buf)) != -1) {
                    if (out.size() + count > 2 * 1024 * 1024) throw new java.io.IOException("too large");
                    out.write(buf, 0, count);
                }
                return out.toString("UTF-8");
            } finally { input.close(); }
        } finally { connection.disconnect(); }
    }

    private void applySpeed(boolean notify) {
        if (android.os.Build.VERSION.SDK_INT < 23) {
            if (notify) showToast("当前老系统不支持倍速，建议升级或使用外部播放器");
            return;
        }
        if (mediaPlayer == null || policy.state != PlayerLifecycleState.READY) return;
        try {
            // setPlaybackParams can start paused audio. Apply only after a focus-approved start.
            if (!mediaPlayer.isPlaying()) return;
            Object params = MediaPlayer.class.getMethod("getPlaybackParams").invoke(mediaPlayer);
            Class<?> type = params.getClass();
            type.getMethod("setSpeed", float.class).invoke(params, baseSpeed);
            MediaPlayer.class.getMethod("setPlaybackParams", type).invoke(mediaPlayer, params);
            if (notify) showToast("当前倍速 " + baseSpeed + "×");
        } catch (Exception e) {
            baseSpeed = 1f;
            if (notify) showToast("当前设备不支持此倍速");
        }
    }

    private void editMarker(boolean intro, boolean clear) {
        if (mediaPlayer == null || policy.state != PlayerLifecycleState.READY) {
            showToast("请先播放影片");
            return;
        }
        try {
            int duration = mediaPlayer.getDuration();
            int pos = seekTarget >= 0 ? seekTarget : mediaPlayer.getCurrentPosition();
            long value = clear ? 0 : (intro ? pos : duration - pos);
            if (!clear && (value <= 0 || !LegacyPlaybackPolicy.validMarkers(duration,
                    intro ? value : policy.introMs, intro ? policy.outroMs : value))) {
                showToast("时长无效或片头与片尾重叠");
                return;
            }
            if (intro) {
                policy.introMs = value;
                policy.introSkipApplied = true;
            } else {
                policy.outroMs = value;
                // Suppress the threshold for this episode, but still allow natural completion.
                skipOutroThisEpisode = !clear;
            }
            saveCurrent();
            showToast((intro ? "片头 " : "片尾 ") + formatTime((int) value));
        } catch (RuntimeException e) { showToast("暂时无法读取进度"); }
    }

    private void menuItem(List<String> labels, String title, boolean selected, Runnable action) {
        labels.add((selected ? "● " : "   ") + title);
        final int seq = playReqSeq;
        menuActions.add(new Runnable() {
            @Override public void run() {
                if (seq == playReqSeq && foreground && !isFinishing()) action.run();
            }
        });
    }

    private void showMenu(List<String> labels, int selection) {
        ui.removeCallbacks(hideOsdTask);
        menuListView.setAdapter(makeTvListAdapter(labels));
        menuOverlay.setVisibility(View.VISIBLE);
        menuListView.requestFocus();
        menuListView.setSelection(selection);
    }

    private void showEpisodes() {
        List<String> labels = new ArrayList<String>();
        menuActions.clear();
        for (int i = 0; i < episodes.length(); i++) {
            final int index = i;
            JSONObject ep = episodes.optJSONObject(i);
            menuItem(labels, ep == null ? "不可用" : ep.optString("name", "第" + (i + 1) + "集"),
                    i == episodeIndex, new Runnable() { @Override public void run() { switchVodEpisode(index); } });
        }
        showMenu(labels, episodeIndex);
    }

    private void openTvQuickMenu() {
        List<String> labels = new ArrayList<String>();
        menuActions.clear();
        if (!isLive) {
            if (episodes.length() > 1) menuItem(labels, "选集 · " + episodeName, false, new Runnable() { @Override public void run() { showEpisodes(); } });
            menuItem(labels, "设当前位置为片头 · " + formatTime((int) policy.introMs), false, new Runnable() { @Override public void run() { editMarker(true, false); } });
            menuItem(labels, "设剩余时间为片尾 · " + formatTime((int) policy.outroMs), false, new Runnable() { @Override public void run() { editMarker(false, false); } });
            menuItem(labels, "清除片头", false, new Runnable() { @Override public void run() { editMarker(true, true); } });
            menuItem(labels, "清除片尾", false, new Runnable() { @Override public void run() { editMarker(false, true); } });
        }
        menuItem(labels, "关闭字幕", selectedTimedTextTrack < 0 && selectedExternal < 0, new Runnable() { @Override public void run() { clearSubtitle(); } });
        if (mediaPlayer != null && hasPreparedCurrent) {
            try {
                MediaPlayer.TrackInfo[] tracks = mediaPlayer.getTrackInfo();
                for (int i = 0; i < tracks.length; i++) {
                    final int id = i;
                    int type = tracks[i].getTrackType();
                    String label = " #" + (id + 1) + " · " + safe(tracks[i].getLanguage());
                    if (type == MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_AUDIO) {
                        menuItem(labels, "音轨" + label, selectedAudio == id, new Runnable() {
                            @Override public void run() {
                                try {
                                    mediaPlayer.selectTrack(id);
                                    selectedAudio = id;
                                    showToast("已切换音轨" + label);
                                } catch (RuntimeException ex) { showToast("切换音轨失败"); }
                            }
                        });
                    } else if (type == MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_TIMEDTEXT || type == 4) {
                        // MEDIA_TRACK_TYPE_SUBTITLE is public only from API 21.
                        menuItem(labels, "内嵌字幕" + label, selectedTimedTextTrack == id, new Runnable() { @Override public void run() { selectEmbedded(id); } });
                    }
                }
            } catch (RuntimeException ignored) {}
        }
        for (int i = 0; i < subtitles.length(); i++) {
            final int id = i;
            JSONObject sub = subtitles.optJSONObject(i);
            if (sub != null) menuItem(labels, "外挂字幕 · " + sub.optString("name"), selectedExternal == id, new Runnable() { @Override public void run() { loadSubtitle(id); } });
        }
        for (int delta : new int[]{-500, 500, 0}) {
            String text = delta == 0 ? "重置偏移" : (delta > 0 ? "+0.5s" : "-0.5s");
            menuItem(labels, "外挂字幕 " + text + " · 当前 " + subtitleOffsetMs / 1000f + "s", false, new Runnable() {
                @Override public void run() {
                    subtitleOffsetMs = delta == 0 ? 0 : subtitleOffsetMs + delta;
                    updatePlaybackTick();
                    showToast("字幕偏移 " + subtitleOffsetMs / 1000f + "s");
                }
            });
        }
        String[] ratios = {"自适应", "铺满全屏", "16:9", "4:3"};
        for (int i = 0; i < ratios.length; i++) {
            final int mode = i;
            menuItem(labels, "比例 · " + ratios[i], aspectMode == i, new Runnable() {
                @Override public void run() {
                    aspectMode = mode;
                    if (mediaPlayer != null && hasPreparedCurrent) fitVideoAspect(mediaPlayer.getVideoWidth(), mediaPlayer.getVideoHeight());
                }
            });
        }
        for (float speed : new float[]{0.5f, 0.75f, 1f, 1.25f, 1.5f, 2f}) {
            menuItem(labels, "倍速 · " + speed + "×", speed == baseSpeed, new Runnable() {
                @Override public void run() {
                    if (android.os.Build.VERSION.SDK_INT >= 23) baseSpeed = speed;
                    applySpeed(true);
                }
            });
        }
        for (boolean direct : new boolean[]{false, true}) {
            menuItem(labels, direct ? "系统原生 + 直连播放" : "系统原生 + 本地代理（推荐）",
                    forceDirectWithoutProxy == direct, new Runnable() {
                @Override public void run() {
                    forceDirectWithoutProxy = direct;
                    if (!policy.terminal()) {
                        saveCurrent();
                        startPlayback();
                    } else showToast("播放方式已切换，按确认键重试");
                }
            });
        }
        menuItem(labels, "调用外部播放器（MX / VLC / Kodi）", false, new Runnable() { @Override public void run() { openExternalPlayer(); } });
        showMenu(labels, 0);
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

    private void handleKey(Key key) {
        boolean playing = false;
        try { playing = hasPreparedCurrent && mediaPlayer != null && mediaPlayer.isPlaying(); }
        catch (RuntimeException ignored) {}
        if (key == Key.PAUSE && policy.terminal() && pendingEpisode >= 0) {
            policy.userPaused = true;
            abandonFocus();
            return;
        }
        LegacyPlaybackPolicy.Action action = policy.key(key, playing, reconnect != null);
        if (action == LegacyPlaybackPolicy.Action.NONE) return;
        if (action == LegacyPlaybackPolicy.Action.PAUSE_PENDING_RECONNECT) {
            cancelPendingReconnect();
            abandonFocus();
            showToast("已暂停，按播放/暂停键继续");
            return;
        }
        if (action == LegacyPlaybackPolicy.Action.PAUSE) {
            policy.userPaused = true;
            pauseOutput();
            abandonFocus();
            showToast("已暂停");
            return;
        }
        // A transient loss keeps the listener registered, not the right to start new output.
        if (policy.interruptedByAudio) abandonFocus();
        policy.userPaused = false;
        policy.interruptedByAudio = false;
        if (policy.terminal()) {
            cancelEpisodeRequest();
            if (isLive) liveFailedLines = 0;
            if (action == LegacyPlaybackPolicy.Action.REPLAY) {
                policy.resetEpisode();
                skipOutroThisEpisode = false;
                resumeMs = lastSavedMs = 0;
                osdProgress.setProgress(0);
            }
            policy.state = PlayerLifecycleState.IDLE;
        }
        if (policy.state == PlayerLifecycleState.IDLE) startPlayback();
        else startOutput();
        showOsd();
    }

    private void seekPlayer(int position) {
        mediaPlayer.seekTo(position);
        seekTarget = position;
        renderSubtitle("");
    }

    private void seekBy(int deltaMs) {
        if (policy.state != PlayerLifecycleState.READY || mediaPlayer == null) return;
        try {
            int dur = mediaPlayer.getDuration();
            if (dur <= 0) return;
            int next = Math.max(0, Math.min(dur - 1000, (seekTarget >= 0 ? seekTarget : mediaPlayer.getCurrentPosition()) + deltaMs));
            seekPlayer(next);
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

    private void cancelPendingReconnect() {
        if (reconnect != null) {
            ui.removeCallbacks(reconnect);
            reconnect = null;
        }
    }

    private void releasePlayer() {
        ++playReqSeq;
        ++subtitleReqSeq;
        cancelPendingReconnect();
        if (menuOverlay != null) menuOverlay.setVisibility(View.GONE);
        if (subtitleHud != null) renderSubtitle("");
        selectedTimedTextTrack = seekTarget = -1;
        hasPreparedCurrent = false;
        MediaPlayer old = mediaPlayer;
        mediaPlayer = null;
        if (!policy.terminal()) policy.state = PlayerLifecycleState.IDLE;
        if (old != null) {
            try { old.release(); } catch (RuntimeException ignored) {}
        }
    }

    private void restoreVisiblePlayer() {
        if (isLive && policy.userPaused) return;
        if (foreground && surfaceReady && !policy.terminal() && policy.state == PlayerLifecycleState.IDLE
                && mediaPlayer == null && !currentUrl.isEmpty()) startPlayback();
    }

    @Override public void surfaceCreated(SurfaceHolder holder) {
        surfaceReady = true;
        restoreVisiblePlayer();
    }

    @Override public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {}

    @Override public void surfaceDestroyed(SurfaceHolder holder) {
        surfaceReady = false;
        saveCurrent();
        releasePlayer();
        abandonFocus();
    }

    @Override protected void onResume() {
        super.onResume();
        foreground = true;
        ui.removeCallbacks(tickTask);
        ui.post(tickTask);
        restoreVisiblePlayer();
    }

    @Override protected void onPause() {
        foreground = false;
        cancelEpisodeRequest();
        ui.removeCallbacksAndMessages(null);
        digitBuffer.setLength(0);
        digitHud.setVisibility(View.GONE);
        statusToast.setVisibility(View.GONE);
        saveCurrent();
        releasePlayer();
        abandonFocus();
        super.onPause();
    }

    @Override protected void onDestroy() {
        destroyed = true;
        cancelEpisodeRequest();
        ui.removeCallbacksAndMessages(null);
        releasePlayer();
        abandonFocus();
        if (noisyRegistered) {
            try { unregisterReceiver(noisy); } catch (RuntimeException ignored) {}
        }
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
        Iterator<?> keys = obj.keys();
        while (keys.hasNext()) {
            String k = String.valueOf(keys.next());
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
