// OmniBox Phase 2 Desktop MVP end-to-end headless UI trace test.
// Run with: `nsh test apps/nsh-app --trace`
import { expect, open, test } from "nsh/test";

test("Desktop MVP full flow: import -> switch source -> browse -> aggregate search -> detail & episode -> play & persist progress -> live switch", async () => {
  const app = await open(".", {
    width: 1280,
    height: 820,
    platform: "macos",
  });

  // 1. Open repo modal and import built-in fixture subscription
  await app.waitFor("欢迎使用 Dragonfly（蜻蜓）桌面端");
  await app.press("id:btn-open-repo-modal");
  await app.waitFor("订阅仓库配置");
  await app.press("id:btn-load-demo-repo");

  // 2. Verify initial JSON CMS posters & built-in spam site filtering
  await app.waitFor("流浪地球2");
  expect(app.texts()).toContain("三体");
  expect(app.texts()).not.toContain("澳门新葡京影院");

  // 3. Switch site to XML CMS and QuickJS CatVod spider and verify posters load
  await app.press("id:site-chip-cms_xml_classic");
  await app.waitFor("星际穿越");
  expect(app.texts()).toContain("漫长的季节");

  await app.press("id:site-chip-catvod_js_demo");
  await app.waitFor("流浪地球2");
  expect(app.texts()).toContain("三体");

  // 4. Switch back and run concurrent aggregate search (CMS JSON + XML + QuickJS!)
  await app.press("id:site-chip-cms_json_hd");
  await app.waitFor("流浪地球2");
  await app.type("id:input-global-search", "三体");
  await app.press("id:btn-global-search");
  await app.waitFor("id:search-card-cms_json_hd-1002");

  // 5. Open VOD detail, favorite it, and start Episode 1 playback
  await app.press("id:search-card-cms_json_hd-1002");
  await app.waitFor("id:detail-title");
  expect(app.texts()).toContain("导演：杨磊");
  await app.press("id:btn-toggle-favorite");
  await app.waitFor("text:已收藏");
  await app.press("id:episode-btn-0");

  // 6. Verify playback, seek +30s, seamless source switch with resume, pause, and SQLite history persistence
  await app.waitFor("id:player-video-stage");
  await app.waitFor("进度 00:00 / 45:00 · 状态 播放中");
  await app.press("id:btn-player-seek-forward");
  await app.waitFor("进度 00:30 / 45:00 · 状态 播放中");
  await app.press("id:player-switch-source-极速M3U8");
  await app.waitFor("已切换至「极速M3U8」并续播 00:30");
  await app.press("id:btn-player-toggle");
  await app.waitFor("进度 00:30 / 45:00 · 状态 已暂停");

  // Verify persisted progress in Watch History & Favorites
  await app.press("id:nav-history");
  await app.waitFor("id:history-item-1002");
  expect(app.texts().join(" ")).toContain("极速M3U8");
  expect(app.texts().join(" ")).toContain("00:30");

  await app.press("id:nav-favorites");
  await app.waitFor("id:favorite-item-1002");

  // 7. Switch to Live IPTV, verify EPG, switch channels, and probe stream latency
  await app.press("id:nav-live");
  await app.waitFor("直播：CCTV-1 综合");
  await app.waitFor("正在播出：新闻联播");
  await app.press("id:live-channel-1");
  await app.waitFor("直播：CCTV-5 体育");
  await app.press("id:btn-live-prev");
  await app.waitFor("直播：CCTV-1 综合");
  await app.press("id:btn-probe-channel");
  await app.waitFor("并发测速结果（按首包耗时升序）");

  // 8. Settings page rolling log export check
  await app.press("id:nav-settings");
  await app.waitFor("运行日志（本地滚动日志，自动脱敏凭据）");
  await app.press("id:btn-export-logs");
  await app.waitUntil(() => app.texts().some((t) => t.includes("已导出")));
});

test("Privacy actions require confirmation and sharing starts disabled", async () => {
  const app = await open(".", { width: 1280, height: 820, platform: "macos" });
  await app.waitFor("id:nav-settings");
  await app.press("id:nav-settings");
  await app.waitFor("id:privacy-clear-logs");
  expect(app.texts().join(" ")).toContain("诊断共享已关闭");
  expect(app.texts()).not.toContain("上传本次摘要");
  await app.press("id:privacy-forget-webdav");
  await app.waitFor("id:privacy-cancel");
  await app.press("id:privacy-cancel");
  await app.press("id:privacy-clear-logs");
  await app.waitFor("id:privacy-confirm");
  await app.press("id:privacy-confirm");
  await app.waitFor("已清除本机运行日志");
  await app.press("id:privacy-export");
  await app.waitUntil(() => app.texts().some((t) => t.includes("omnibox-diagnostics-")));
});

test("Desktop shortcuts, collapsible sidebar, and layout override", async () => {
  const app = await open(".", {
    width: 1280,
    height: 820,
    platform: "macos",
  });

  // Collapse and expand sidebar
  await app.press("id:btn-toggle-sidebar");
  await app.waitFor("label:展开侧栏");
  await app.press("id:btn-toggle-sidebar");
  await app.waitFor("label:收起侧栏");

  // Load demo subscription and enter player
  await app.press("id:btn-empty-load-demo");
  await app.waitFor("三体");
  await app.press("id:vod-card-1002");
  await app.waitFor("id:episode-btn-0");
  await app.press("id:episode-btn-0");
  await app.waitFor("进度 00:00 / 45:00 · 状态 播放中");

  // Keyboard shortcuts: Right (+10s), Space (pause), F (fullscreen), Escape (exit fullscreen -> back)
  await app.keyboard.press("ArrowRight");
  await app.waitFor("进度 00:10 / 45:00 · 状态 播放中");
  await app.keyboard.press("Space");
  await app.waitFor("进度 00:10 / 45:00 · 状态 已暂停");
  await app.keyboard.press("f");
  await app.waitFor("全屏");
  await app.keyboard.press("Escape");
  await app.waitFor("标准窗口");
  await app.keyboard.press("Escape");
  await app.waitFor("id:detail-title");
});

test("Nocturne Cinema design system: appearance, glass intensity, reduce transparency, toast dismiss, and WebDAV UI", async () => {
  const app = await open(".", {
    width: 1280,
    height: 820,
    platform: "macos",
  });

  // Trigger demo repo load to produce a floating toast banner, then dismiss it
  await app.press("id:btn-empty-load-demo");
  await app.waitFor("三体");
  await app.waitFor("id:status-banner");
  await app.press("id:btn-dismiss-toast");

  // Jump to Search using Cmd+K shortcut
  await app.keyboard.press("Meta+k");
  await app.waitFor("id:search-status-label");

  // Open Settings and exercise Appearance, Glass preset, Reduce Transparency, and WebDAV controls
  await app.press("id:nav-settings");
  await app.waitFor("外观与显示");
  await app.press("id:btn-appearance-light");
  await app.press("id:btn-appearance-dark");
  await app.press("id:btn-glass-light");
  await app.press("id:btn-glass-rich");
  await app.press("id:btn-glass-standard");
  await app.press("id:toggle-reduce-transparency");
  await app.press("id:toggle-reduce-transparency");
  await app.waitFor("WebDAV 跨端同步（加密存储）");
  await app.waitFor("id:input-webdav-password");
  await app.press("id:btn-webdav-sync");
  await app.waitFor("请先填写 WebDAV 服务器地址");
});

test("TV FongMi remote framework: home tiles & site switch -> 2D grid -> detail ranges & preview -> auto-hide player OSD -> 2-pane keyboard search -> LAN QR push -> 3-col live drawer & line switch", async () => {
  const app = await open(".", {
    width: 1280,
    height: 720,
    platform: "macos",
  });

  // 1. Switch to TV layout from collapsed developer preview in Settings and press Back to land on FongMi TV Home
  await app.press("id:nav-settings");
  await app.press("id:btn-toggle-dev-layout");
  await app.waitFor("id:btn-layout-tv");
  await app.press("id:btn-layout-tv");
  await app.waitFor("id:tv-root");
  await app.keyboard.press("Escape");
  await app.waitFor("id:tv-home-toolbar");

  // 2. Load demo subscription via TV onboarding button
  await app.press("id:tv-btn-load-demo");
  await app.waitFor("流浪地球2");
  await app.waitFor("沙丘2");

  // 3. Pure D-Pad site switching on FongMi top toolbar (Up -> SiteBar -> Right -> XML -> Left -> JSON)
  await app.keyboard.press("ArrowUp");
  await app.keyboard.press("ArrowRight");
  await app.waitFor("星际穿越");
  await app.keyboard.press("ArrowLeft");
  await app.waitFor("流浪地球2");
  await app.keyboard.press("ArrowDown"); // Back to HomeFuncTiles

  // 4. Navigate down to 5-col Poster Wall, pick 三体 (index 1) and open FongMi Detail
  await app.keyboard.press("ArrowDown"); // HomeCategories
  await app.keyboard.press("ArrowDown"); // HomeGrid index 0 (流浪地球2)
  await app.keyboard.press("ArrowRight"); // HomeGrid index 1 (三体)
  await app.keyboard.press("Enter");
  await app.waitFor("id:tv-detail-title");
  await app.waitFor("id:tv-detail-preview");
  await app.waitFor("id:tv-detail-ranges"); // 24 episodes -> 1-20 & 21-24 range tabs

  // 5. Enter Fullscreen Player from DetailPreview, test direct hidden-OSD seek & ↓ OSD reveal & two-step Esc
  await app.keyboard.press("Enter");
  await app.waitFor("id:tv-player-stage");
  await app.keyboard.press("ArrowRight"); // Direct +30s seek while OSD is hidden
  await app.waitFor("00:30 / 45:00");
  await app.keyboard.press("ArrowDown"); // Reveal bottom vector-icon OSD
  await app.waitFor("id:tv-player-osd");
  await app.keyboard.press("Escape"); // First Back hides OSD, stays in player
  await app.waitFor("id:tv-player-stage");
  await app.keyboard.press("Escape"); // Second Back returns to Detail
  await app.waitFor("id:tv-detail-title");
  await app.keyboard.press("Escape"); // Return to Home
  await app.waitFor("id:tv-home-toolbar");

  // 6. Test 2-Pane Remote Keyboard Search (key press + backspace + hot chip aggregate search)
  await app.press("id:tv-tile-search");
  await app.waitFor("id:tv-search-root");
  await app.waitFor("id:tv-search-alnum-grid");
  await app.keyboard.press("Enter"); // Types 'A' on default focused key
  await app.waitFor("A");
  await app.press("id:tv-kb-backspace");
  await app.press("id:tv-search-hot-0"); // Searches "三体" across all sites
  await app.waitFor("id:tv-search-card-cms_json_hd-1002");
  await app.keyboard.press("Escape");
  await app.waitFor("id:tv-home-toolbar");

  // 7. Test LAN QR Push modal
  await app.press("id:tv-tile-push");
  await app.waitFor("id:tv-push-modal");
  await app.waitUntil(() => app.texts().some((t) => t.includes("http://")));
  await app.keyboard.press("Escape");

  // 8. Test Fullscreen Live TV: 3-column left drawer + backup line switch + direct digit zap
  await app.press("id:tv-tile-live");
  await app.waitFor("id:tv-live-stage");
  await app.keyboard.press("Enter");
  await app.waitFor("id:tv-live-drawer");
  await app.keyboard.press("ArrowLeft"); // Groups column
  await app.keyboard.press("ArrowRight"); // Channels column
  await app.keyboard.press("ArrowRight"); // EPG & Lines column
  await app.keyboard.press("Escape"); // Close drawer

  await app.keyboard.press("ArrowRight"); // Switch backup stream line
  await app.waitFor("线路 2/2");
  await app.keyboard.press("2"); // Direct digit zap -> CCTV-5 体育
  await app.waitFor("频道直达: 2");
  await app.waitFor("CCTV-5 体育");

  // 9. Open TV Quick Menu with 'm', verify streamlined TV actions (no UI-mode switcher) and close cleanly
  await app.keyboard.press("m");
  await app.waitFor("id:tv-menu-overlay");
  await app.waitFor("id:tv-menu-push");
  await app.waitFor("id:tv-menu-repo");
  expect(app.shows("id:tv-menu-layout-desktop")).toBe(false);
  await app.press("id:tv-menu-close");
  await app.waitUntil(() => !app.shows("id:tv-menu-overlay"));
});

test("Mobile Pocket Liquid Glass flow: auto iOS detection -> 4-tab dock -> portrait/landscape gestures -> live drawer -> mine hub", async () => {
  const app = await open(".", {
    width: 390,
    height: 844,
    platform: "ios",
  });

  // Verify automatic iOS Mobile detection & floating 4-tab dock
  await app.waitFor("id:mobile-root");
  await app.waitFor("id:mobile-tab-discover");
  await app.waitFor("id:mobile-tab-search");
  await app.waitFor("id:mobile-tab-live");
  await app.waitFor("id:mobile-tab-mine");

  // Import demo repo
  await app.press("id:mobile-btn-load-demo");
  await app.waitFor("三体");

  // Search tab -> aggregate search -> open detail
  await app.press("id:mobile-tab-search");
  await app.type("id:mobile-input-search", "三体");
  await app.press("id:mobile-btn-search");
  await app.waitFor("id:mobile-search-card-cms_json_hd-1002");
  await app.press("id:mobile-search-card-cms_json_hd-1002");
  await app.waitFor("id:mobile-detail-title");

  // Start playback in Portrait mode -> toggle Landscape -> test gesture controls + PiP + Cast
  await app.press("id:mobile-episode-0");
  await app.waitFor("id:mobile-player-portrait");
  await app.press("id:mobile-btn-pip");
  await app.waitFor("已开启画中画模式");
  await app.press("id:mobile-btn-cast");
  await app.waitFor("正在搜索局域网投屏设备...");
  await app.press("id:mobile-btn-landscape");
  await app.waitFor("id:mobile-player-landscape");
  await app.press("id:mobile-ls-tune");
  await app.waitFor("id:mobile-gesture-bright-up");
  await app.press("id:mobile-gesture-bright-up");
  await app.waitFor("亮度 90%");
  await app.press("id:mobile-gesture-vol-down");
  await app.waitFor("音量 90%");
  await app.press("id:mobile-gesture-2x");
  await app.waitFor("2.0× 倍速");
  await app.press("id:mobile-btn-exit-landscape");
  await app.waitFor("id:mobile-player-portrait");
  await app.press("id:mobile-player-back");
  await app.waitFor("id:mobile-detail-title");
  await app.press("id:mobile-detail-back");

  // Live tab: portrait -> landscape -> open right channel drawer
  await app.press("id:mobile-tab-live");
  await app.waitFor("id:mobile-live-channel-name");
  await app.press("id:mobile-live-landscape");
  await app.press("id:mobile-btn-live-drawer");
  await app.waitFor("id:mobile-live-drawer");
  await app.press("id:mobile-close-live-drawer");
  await app.press("id:mobile-live-exit-ls");

  // Mine tab: verify history, developer layout toggle, and switch to desktop
  await app.press("id:mobile-tab-mine");
  await app.waitFor("id:mobile-history-1002");
  await app.press("id:btn-toggle-dev-layout");
  await app.waitFor("id:btn-layout-desktop");
  await app.press("id:btn-layout-desktop");
  await app.waitFor("id:desktop-root");
});

test("Desktop & Mobile parity: friendly site names, stripped HTML synopsis, 20-ep ranges, reverse sort, ep-21 source switch, and live backup lines", async () => {
  const app = await open(".", {
    width: 1280,
    height: 820,
    platform: "macos",
  });

  await app.press("id:btn-empty-load-demo");
  await app.waitFor("流浪地球2");
  // No raw internal site keys leaked in visible texts
  const homeTexts = app.texts().join(" ");
  expect(homeTexts).not.toContain("cms_json_hd");
  expect(homeTexts).not.toContain("cms_xml_classic");
  expect(homeTexts).not.toContain("catvod_js_demo");
  expect(homeTexts).toContain("极速蓝光资源");

  // Open 三体 Detail: stripped HTML synopsis, 20-ep ranges, reverse sort, play ep 21
  await app.press("id:vod-card-1002");
  await app.waitFor("id:desktop-detail-synopsis");
  const detailTexts = app.texts().join(" ");
  expect(detailTexts).toContain("2007年");
  expect(detailTexts).not.toContain("<p>");
  expect(detailTexts).not.toContain("</p>");

  // Reverse sort -> range 24-5, then back to forward -> 21-24 -> pick index 20 (第21集)
  await app.press("id:desktop-detail-sort");
  await app.waitFor("24-5");
  await app.press("id:desktop-detail-sort");
  await app.waitFor("21-24");
  await app.press("id:desktop-detail-range-1");
  await app.waitFor("id:episode-btn-20");
  await app.press("id:episode-btn-20");
  await app.waitFor("id:player-video-stage");
  await app.press("id:btn-player-seek-forward");
  await app.waitFor("进度 00:30 / 45:00 · 状态 播放中");
  // Non-first-episode source switch preserves episode 21 (HD21) & 00:30!
  await app.press("id:player-switch-source-极速M3U8");
  await app.waitFor("已切换至「极速M3U8」并续播 00:30");
  expect(app.texts().join(" ")).toContain("HD21");

  // Return to Discover and confirm Continue Watching row is visible
  await app.press("id:nav-discover");
  await app.waitFor("id:desktop-continue-row");
  await app.waitFor("id:desktop-continue-cms_json_hd-1002");

  // Live IPTV: verify EPG next, backup line 1/2 -> 2/2, CCTV-5 1/1
  await app.press("id:nav-live");
  await app.waitFor("id:desktop-live-line-status");
  await app.waitFor("线路 1/2");
  expect(app.texts().join(" ")).toContain("天气预报");
  await app.press("id:desktop-live-line-1");
  await app.waitFor("线路 2/2");
  await app.press("id:live-channel-1");
  await app.waitFor("线路 1/1");
});

test("Stage 3 regressions: paused ep-21 source switch, nested detail back, search draft separation, ep-20 next range sync", async () => {
  const app = await open(".", {
    width: 1280,
    height: 820,
    platform: "macos",
  });

  await app.press("id:btn-empty-load-demo");
  await app.waitFor("三体");

  // 1. Paused ep-21 source switch keeps Paused and single Play resumes to Playing
  await app.press("id:vod-card-1002");
  await app.waitFor("id:desktop-detail-range-1");
  await app.press("id:desktop-detail-range-1");
  await app.press("id:episode-btn-20");
  await app.waitFor("进度 00:00 / 45:00 · 状态 播放中");
  await app.press("id:btn-player-toggle");
  await app.waitFor("进度 00:00 / 45:00 · 状态 已暂停");
  await app.press("id:player-switch-source-极速M3U8");
  await app.waitFor("已切换至「极速M3U8」并续播 00:00");
  expect(app.texts().join(" ")).toContain("状态 已暂停");
  await app.press("id:btn-player-toggle");
  await app.waitFor("进度 00:00 / 45:00 · 状态 播放中");

  // 2. Return to detail, verify ep-20 -> Next -> Back shows ep-20 in range 21-24
  await app.keyboard.press("Escape");
  await app.waitFor("id:detail-title");
  await app.press("id:desktop-detail-range-0");
  await app.waitFor("id:episode-btn-19");
  await app.press("id:episode-btn-19");
  await app.waitFor("id:player-video-stage");
  await app.press("id:desktop-player-next");
  await app.waitUntil(() => app.texts().some((t) => t.includes("HD21")));
  await app.keyboard.press("Escape");
  await app.waitFor("id:episode-btn-20");

  // 3. Nested Detail: 三体 -> 换源搜片 -> edit draft without submit -> open 星际穿越 -> Back -> Back restores 三体
  await app.press("id:desktop-detail-change-source");
  await app.waitFor("聚合搜索：「三体」");
  await app.type("id:input-global-search", "未提交草稿");
  expect(app.texts().join(" ")).toContain("聚合搜索：「三体」");
  expect(app.texts().join(" ")).not.toContain("聚合搜索：「未提交草稿」");

  await app.press("id:btn-global-search");
  await app.waitFor("聚合搜索：「三体未提交草稿」");
  await app.press("id:nav-discover");
  await app.press("id:site-chip-cms_xml_classic");
  await app.waitFor("星际穿越");
  await app.press("id:vod-card-2001");
  await app.waitFor("id:detail-title");
  expect(app.texts().join(" ")).toContain("星际穿越");
  await app.press("id:desktop-detail-change-source");
  await app.waitFor("id:search-status-label");
  await app.press("id:nav-discover");
  await app.press("id:site-chip-cms_json_hd");
  await app.waitFor("三体");
  await app.press("id:vod-card-1002");
  await app.waitFor("id:detail-title");
  expect(app.texts().join(" ")).toContain("三体");
  await app.press("id:desktop-detail-change-source");
  await app.waitFor("id:search-card-cms_json_hd-1002");
  await app.keyboard.press("Escape");
  await app.waitFor("id:detail-title");
  expect(app.texts().join(" ")).toContain("三体");
});

test("Stage 3 clock timers: 3.6s Toast auto-dismiss and 4s Desktop/Mobile HUD auto-hide", async () => {
  const app = await open(".", {
    width: 1280,
    height: 820,
    platform: "macos",
    clock: {},
  });

  await app.press("id:btn-empty-load-demo");
  await app.waitFor("三体");
  await app.waitFor("id:status-banner");
  // Toast stays visible before 3.6s and disappears after
  await app.wait(2000);
  expect(app.shows("id:status-banner")).toBe(true);
  await app.wait(2000);
  expect(app.shows("id:status-banner")).toBe(false);

  // Desktop Player HUD auto-hides after 4s while playing
  await app.press("id:vod-card-1002");
  await app.waitFor("id:episode-btn-0");
  await app.press("id:episode-btn-0");
  await app.waitFor("id:desktop-player-hud-host");
  await app.wait(4500);
  expect(app.shows("id:desktop-player-hud-host")).toBe(false);
  // Tap stage reveals HUD again
  await app.press("id:desktop-player-stage-hit");
  await app.waitFor("id:desktop-player-hud-host");

  // Switch to Mobile shell via developer preview disclosure and verify HUD auto-hide in portrait & landscape
  await app.press("id:btn-player-back");
  await app.press("id:nav-settings");
  await app.press("id:btn-toggle-dev-layout");
  await app.waitFor("id:btn-layout-mobile");
  await app.press("id:btn-layout-mobile");
  await app.waitFor("id:mobile-root");
  await app.press("id:mobile-tab-discover");
  await app.waitFor("id:mobile-vod-1002");
  await app.press("id:mobile-vod-1002");
  await app.waitFor("id:mobile-episode-0");
  await app.press("id:mobile-episode-0");
  await app.waitFor("id:mobile-player-hud");
  await app.wait(4500);
  expect(app.shows("id:mobile-player-hud")).toBe(false);
  // Reveal via real finger tap on gesture layer and check landscape auto-hide too
  await app.touch([
    {
      id: 1,
      actions: [
        { type: "down", target: "id:mobile-player-stage-hit" },
        { type: "up" },
      ],
    },
  ]);
  await app.waitFor("id:mobile-player-hud");
  await app.press("id:mobile-btn-landscape");
  await app.waitFor("id:mobile-player-landscape");
  await app.wait(4500);
  expect(app.shows("id:mobile-player-hud")).toBe(false);
});

test("Stage 3 Mobile: cast toast clears landscape toggle (390x844 & 844x390), stage drag seek, live drawer groups & probe, narrow Desktop & reduced transparency", async () => {
  // 1. Mobile 390x844: Discover tab selected state + Cast -> Landscape -> mobile-ls-toggle clickable without toast overlap
  const mApp = await open(".", {
    width: 390,
    height: 844,
    platform: "ios",
  });
  await mApp.waitFor("id:mobile-tab-discover");
  expect(mApp.accessibility("id:mobile-tab-discover")?.selected).toBe(true);
  await mApp.press("id:mobile-btn-load-demo");
  await mApp.waitFor("三体");
  await mApp.press("id:mobile-tab-search");
  await mApp.type("id:mobile-input-search", "三体");
  await mApp.press("id:mobile-btn-search");
  await mApp.waitFor("id:mobile-search-card-cms_json_hd-1002");
  await mApp.press("id:mobile-search-card-cms_json_hd-1002");
  await mApp.waitFor("id:mobile-episode-0");
  await mApp.press("id:mobile-episode-0");
  await mApp.waitFor("id:mobile-player-portrait");
  // Horizontal drag on stage seeks forward
  await mApp.drag("id:mobile-player-stage-hit", { x: 90, y: 0 }, { hold: 20 });
  await mApp.waitUntil(() => mApp.texts().some((t) => !t.startsWith("00:00") && t.includes(":")));
  await mApp.press("id:mobile-btn-cast");
  await mApp.waitFor("id:status-banner");
  await mApp.press("id:mobile-btn-landscape");
  await mApp.waitFor("id:mobile-ls-toggle");
  await mApp.press("id:mobile-ls-toggle");
  await mApp.waitFor("id:mobile-player-hud");
  await mApp.press("id:mobile-btn-exit-landscape");
  await mApp.waitFor("id:mobile-player-portrait");
  await mApp.press("id:mobile-player-back");
  await mApp.press("id:mobile-detail-back");

  // 2. Mobile Mine: reduce_transparency disables glass intensity buttons
  await mApp.press("id:mobile-tab-mine");
  await mApp.press("id:toggle-reduce-transparency");
  await mApp.waitFor("减弱透明度已开启，浓度设置已保留（暂不可调）。");
  expect(mApp.enabled("id:btn-glass-light")).toBe(false);

  // 3. Landscape 844x390: live drawer group selector & probe button
  const lApp = await open(".", {
    width: 844,
    height: 390,
    platform: "ios",
  });
  await lApp.press("id:mobile-btn-load-demo");
  await lApp.waitFor("三体");
  await lApp.press("id:mobile-tab-live");
  await lApp.waitFor("id:mobile-live-landscape");
  await lApp.press("id:mobile-live-landscape");
  await lApp.press("id:mobile-btn-live-drawer");
  await lApp.waitFor("id:mobile-drawer-group-1");
  await lApp.press("id:mobile-drawer-group-1");
  await lApp.waitFor("卫视频道");
  await lApp.waitFor("湖南卫视");
  await lApp.press("id:mobile-drawer-ch-0");
  await lApp.waitUntil(() => !lApp.shows("id:mobile-live-drawer"));
  await lApp.press("id:mobile-btn-live-drawer");
  await lApp.waitFor("id:mobile-close-live-drawer");
  await lApp.press("id:mobile-close-live-drawer");
  await lApp.waitUntil(() => !lApp.shows("id:mobile-live-drawer"));

  // 4. Desktop 1024x720: auto-collapsed sidebar announces 展开侧栏 & reduced transparency disables glass
  const d1024 = await open(".", {
    width: 1024,
    height: 720,
    platform: "macos",
  });
  await d1024.waitFor("label:展开侧栏");
  await d1024.press("id:nav-settings");
  await d1024.press("id:toggle-reduce-transparency");
  await d1024.waitFor("减弱透明度已开启，浓度设置已保留（暂不可调）。");
  expect(d1024.enabled("id:btn-glass-rich")).toBe(false);

  // 5. Narrow 390x844 Desktop: overlay drawer nav + layout buttons fit inside 390px width
  const d390 = await open(".", {
    width: 390,
    height: 844,
    platform: "macos",
  });
  await d390.press("id:btn-toggle-sidebar");
  await d390.press("id:nav-settings");
  await d390.press("id:btn-toggle-dev-layout");
  await d390.waitFor("id:btn-layout-mobile");
  for (const id of [
    "id:btn-layout-auto",
    "id:btn-layout-desktop",
    "id:btn-layout-tv",
    "id:btn-layout-mobile",
  ]) {
    const box = d390.layout(id);
    expect(box).not.toBeNull();
    expect(box!.x + box!.width).toBeLessThanOrEqual(391);
  }
});

test("Centered repo modal proportions, local file picker, TVBox storeHouse DC JSON import, and Player Inspector HUD click", async () => {
  const app = await open(".", {
    width: 1280,
    height: 820,
    platform: "macos",
  });

  // 1. Open repo modal and verify centered card bounds (never blown up to 1280x820 fullscreen)
  await app.press("id:btn-open-repo-modal");
  await app.waitFor("id:desktop-repo-modal-card");
  await app.waitFor("id:btn-pick-local-config");
  const cardBox = app.layout("id:desktop-repo-modal-card");
  expect(cardBox).not.toBeNull();
  expect(cardBox!.width).toBeLessThanOrEqual(585);
  expect(cardBox!.height).toBeLessThanOrEqual(645);
  expect(cardBox!.x).toBeGreaterThan(240);

  // 2. Paste real-world TVBox DC storeHouse JSON directly and verify multi-repo sub-list renders
  const dcJson = JSON.stringify({
    storeHouse: [
      { sourceName: "饭太硬线路", sourceUrl: "http://127.0.0.1:9/fan.json" },
      { sourceName: "肥猫备用仓", sourceUrl: "http://127.0.0.1:9/feimao.json" },
    ],
  });
  await app.type("id:input-repo-url", dcJson);
  await app.press("id:btn-import-repo");
  await app.waitFor("选择多仓子线路（共 2 条）");
  await app.waitFor("id:sub-repo-0");
  await app.waitFor("id:sub-repo-1");

  // 3. Load built-in demo subscription, open player, and click Inspector button cleanly inside HUD
  await app.press("id:btn-load-demo-repo");
  await app.waitFor("三体");
  await app.press("id:vod-card-1002");
  await app.waitFor("id:episode-btn-0");
  await app.press("id:episode-btn-0");
  await app.waitFor("id:btn-player-inspector");
  await app.press("id:btn-player-inspector");
  await app.waitFor("id:desktop-player-inspector");
  expect(app.texts()).toContain("剧集与播放参数");
});

test("FongMi-grade repo management: custom name import, direct M3U live import, rename, and delete with clean fallback", async () => {
  const app = await open(".", {
    width: 1280,
    height: 820,
    platform: "macos",
  });

  // 1. Open repo modal, type custom name + paste single-line live TVBox JSON (with inline M3U data URL) -> auto-opens Live!
  const m3uB64 = Buffer.from(
    "#EXTM3U\n#EXTINF:-1 group-title=\"央视频道\",CCTV-6 电影\nhttp://127.0.0.1:9/cctv6.m3u8\n",
    "utf8",
  ).toString("base64");
  const liveOnlyJson = JSON.stringify({
    lives: [{ name: "央视直连", url: `data:text/plain;base64,${m3uB64}` }],
  });

  await app.press("id:btn-open-repo-modal");
  await app.waitFor("id:input-repo-name");
  await app.type("id:input-repo-name", "我的央视直播");
  await app.type("id:input-repo-url", liveOnlyJson);
  await app.press("id:btn-import-repo");
  await app.waitFor("直播：CCTV-6 电影");
  expect(app.texts()).toContain("我的央视直播");

  // 2. Re-open repo modal, rename saved repo to "蜂蜜自用直播", and verify instant update
  await app.press("id:btn-open-repo-modal");
  await app.waitFor("已保存的配置（共 1 个 · 点击切换，右侧改名/刷新/删除）");
  await app.press("label:编辑名称与地址");
  await app.waitFor("id:btn-save-repo-edit");
  await app.clear("id:input-repo-name");
  await app.type("id:input-repo-name", "蜂蜜自用直播");
  await app.press("id:btn-save-repo-edit");
  await app.waitFor("蜂蜜自用直播");

  // 3. Delete the only saved repo -> HIG-02 requires confirmation; Cancel preserves, Confirm cleanly resets!
  await app.press("label:删除配置");
  await app.waitFor("id:confirm-delete-repo-dialog");
  await app.press("id:btn-cancel-delete-repo");
  await app.waitUntil(() => !app.shows("id:confirm-delete-repo-dialog"));
  expect(app.texts()).toContain("蜂蜜自用直播");

  await app.press("label:删除配置");
  await app.waitFor("id:confirm-delete-repo-dialog");
  await app.press("id:btn-confirm-delete-repo");
  await app.waitUntil(() => !app.shows("id:confirm-delete-repo-dialog"));
  await app.waitFor("配置源");
  expect(app.texts()).not.toContain("蜂蜜自用直播");
  await app.press("id:btn-close-repo-modal");
  await app.waitFor("已删除配置「蜂蜜自用直播」");
  await app.press("id:nav-discover");
  await app.waitFor("欢迎使用 Dragonfly（蜻蜓）桌面端");
});

test("iPad 1024x768 responsive layout: top floating tab bar, multi-col Discover, keyboard player shortcuts, 2-col Live split, and progressive disclosure Mine", async () => {
  const ipad = await open(".", {
    width: 1024,
    height: 768,
    platform: "ios",
  });

  await ipad.waitFor("id:mobile-root");
  await ipad.press("id:mobile-btn-load-demo");
  await ipad.waitFor("id:mobile-vod-1002");

  // Apple HIG iPadOS 26: top-center floating Liquid Glass capsule tab bar (y < 100, centered)
  const dockBox = ipad.layout("id:mobile-dock");
  expect(dockBox).not.toBeNull();
  expect(dockBox!.y).toBeLessThan(100);

  // Verify 5-column tablet poster grid (card 0 & card 4 on the same first row)
  const card0 = ipad.layout("id:mobile-vod-1001");
  const card4 = ipad.layout("id:mobile-vod-1005");
  expect(card0).not.toBeNull();
  expect(card4).not.toBeNull();
  expect(Math.abs(card0!.y - card4!.y)).toBeLessThanOrEqual(4);

  // Open Detail on iPad, enter Player, and verify Apple HIG hardware keyboard shortcuts
  await ipad.press("id:mobile-vod-1002");
  await ipad.waitFor("id:mobile-detail-title");
  await ipad.waitFor("id:mobile-episode-0");
  await ipad.press("id:mobile-episode-0");
  await ipad.waitFor("id:mobile-player-portrait");
  await ipad.keyboard.press("ArrowRight");
  await ipad.waitUntil(() => ipad.texts().some((t) => t.includes("00:30")));
  await ipad.keyboard.press("Space");
  await ipad.waitFor("已暂停 · 进度已保存 (00:30)");
  await ipad.keyboard.press("f");
  await ipad.waitFor("id:mobile-player-landscape");
  await ipad.keyboard.press("Escape");
  await ipad.waitFor("id:mobile-player-portrait");
  await ipad.keyboard.press("Escape");
  await ipad.waitFor("id:mobile-detail-title");
  await ipad.press("id:mobile-detail-back");

  // Open Live on iPad and verify 2-column split (stage left, channel directory right)
  await ipad.press("id:mobile-tab-live");
  await ipad.waitFor("id:mobile-live-channel-name");
  await ipad.waitFor("id:mobile-live-ch-0");
  const chNameBox = ipad.layout("id:mobile-live-channel-name");
  const chRowBox = ipad.layout("id:mobile-live-ch-0");
  expect(chNameBox).not.toBeNull();
  expect(chRowBox).not.toBeNull();
  expect(chRowBox!.x).toBeGreaterThan(chNameBox!.x + 200);

  // Open Mine on iPad and verify clean Settings without exposed UI-type switcher + Progressive Disclosure + QR Login
  await ipad.press("id:mobile-tab-mine");
  await ipad.waitFor("外观与显示");
  await ipad.waitFor("id:btn-appearance-system");
  expect(ipad.shows("id:btn-layout-tv")).toBe(false);
  expect(ipad.shows("id:input-cloud-quark")).toBe(false);
  await ipad.press("id:btn-toggle-cloud-drive-card");
  await ipad.waitFor("id:input-cloud-quark");
  await ipad.waitFor("id:btn-qr-cloud-quark");
  await ipad.press("id:btn-qr-cloud-quark");
  await ipad.waitFor("id:cloud-qr-modal-card");
  await ipad.waitFor("夸克网盘 · 扫码登录");
  // Verify real async Loading -> Waiting reactive transition updates status & renders copy button
  await ipad.waitFor("等待扫码");
  await ipad.waitFor("id:btn-cloud-qr-copy");
  await ipad.press("id:btn-cloud-qr-refresh");
  await ipad.waitFor("等待扫码");
  await ipad.waitFor("id:cloud-qr-code-box");
  await ipad.waitFor("id:btn-cloud-qr-copy");
  await ipad.keyboard.press("Escape");
  await ipad.waitUntil(() => !ipad.shows("id:cloud-qr-modal-card"));
});

test("Apple HIG honors upgrades: System appearance, Cmd+, / Cmd+1..5 / M / [/], inline search clear, and Live ★ Favorites group", async () => {
  const app = await open(".", {
    width: 1280,
    height: 820,
    platform: "macos",
  });

  await app.press("id:btn-empty-load-demo");
  await app.waitFor("流浪地球2");

  // 1. Apple HIG Search Fields: inline Clear `×` appears when typing and clears draft
  expect(app.shows("id:btn-clear-search")).toBe(false);
  await app.type("id:input-global-search", "奥本海默");
  await app.waitFor("id:btn-clear-search");
  await app.press("id:btn-clear-search");
  await app.waitUntil(() => !app.shows("id:btn-clear-search"));

  // 2. Apple HIG Settings & Dark Mode: Cmd+, opens Settings -> 3-way System/Dark/Light segmented control
  await app.keyboard.press("Meta+,");
  await app.waitFor("外观与显示");
  await app.waitFor("id:btn-appearance-system");
  await app.press("id:btn-appearance-system");
  await app.press("id:btn-appearance-dark");

  // 3. Apple HIG Live Viewing Apps: Cmd+3 -> Live -> Star channel -> ★ 收藏 group appears & filters
  await app.keyboard.press("Meta+3");
  await app.waitFor("直播：CCTV-1 综合");
  await app.waitFor("id:live-fav-channel-0");
  await app.press("id:live-fav-channel-0");
  await app.waitFor("id:live-group-favorites");
  await app.press("id:live-group-favorites");
  await app.waitFor("id:live-channel-0");

  // 4. Apple HIG Keyboard shortcuts: Cmd+1 Discover -> Player -> ] (1.25x) & M (mute)
  await app.keyboard.press("Meta+1");
  await app.waitFor("流浪地球2");
  await app.press("id:vod-card-1002");
  await app.waitFor("id:episode-btn-0");
  await app.press("id:episode-btn-0");
  await app.waitFor("id:player-video-stage");
  await app.keyboard.press("]");
  await app.waitFor("倍速已切换为 1.25x");
  await app.keyboard.press("m");
  await app.waitFor("已静音");
});

test("Apple TV continuity: native video host NEVER remounts across Fullscreen, Mini PiP, Inspector/Subtitles, and Mobile Portrait/Landscape", async () => {
  // 1. Desktop macOS: Standard -> Fullscreen -> Inspector/Subtitles -> Exit Fullscreen -> Mini PiP -> Restore Window
  const desktop = await open(".", {
    width: 1280,
    height: 820,
    platform: "macos",
  });
  await desktop.press("id:btn-empty-load-demo");
  await desktop.waitFor("流浪地球2");
  await desktop.press("id:vod-card-1002");
  await desktop.waitFor("id:episode-btn-0");
  await desktop.press("id:episode-btn-0");
  await desktop.waitFor("id:player-video-stage");
  await desktop.waitFor("id:native-video-host-gen-1");

  // Toggle Fullscreen on -> SAME video host gen-1 (ZERO AVPlayer teardown!)
  await desktop.press("id:btn-player-fullscreen");
  await desktop.waitFor("退出全屏");
  expect(desktop.shows("id:native-video-host-gen-1")).toBe(true);
  expect(desktop.shows("id:native-video-host-gen-2")).toBe(false);

  // Open Inspector & switch to Subtitles tab while fullscreen -> STILL gen-1!
  await desktop.press("id:btn-player-inspector");
  await desktop.waitFor("id:desktop-player-inspector");
  await desktop.press("id:inspector-tab-subtitles");
  expect(desktop.shows("id:native-video-host-gen-1")).toBe(true);
  expect(desktop.shows("id:native-video-host-gen-2")).toBe(false);

  // Exit Fullscreen -> STILL gen-1!
  await desktop.press("id:btn-player-back");
  await desktop.waitFor("返回详情");
  expect(desktop.shows("id:native-video-host-gen-1")).toBe(true);
  expect(desktop.shows("id:native-video-host-gen-2")).toBe(false);

  // Close Inspector -> STILL gen-1!
  await desktop.press("id:btn-player-inspector");
  await desktop.waitUntil(() => !desktop.shows("id:desktop-player-inspector"));
  expect(desktop.shows("id:native-video-host-gen-1")).toBe(true);

  // Enter Mini PiP -> STILL gen-1!
  await desktop.press("id:btn-player-mini");
  await desktop.waitFor("id:desktop-mini-player");
  expect(desktop.shows("id:native-video-host-gen-1")).toBe(true);
  expect(desktop.shows("id:native-video-host-gen-2")).toBe(false);

  // Restore Window from Mini PiP -> STILL gen-1!
  await desktop.press("id:btn-mini-restore");
  await desktop.waitFor("id:desktop-player-hud-host");
  expect(desktop.shows("id:native-video-host-gen-1")).toBe(true);
  expect(desktop.shows("id:native-video-host-gen-2")).toBe(false);

  // Rapid consecutive 0ms seeks + pause accumulate cleanly without swallowing or remounting
  await desktop.press("id:btn-player-seek-forward");
  await desktop.press("id:btn-player-seek-forward");
  await desktop.waitFor("进度 01:00 / 45:00 · 状态 播放中");
  await desktop.press("id:btn-player-toggle");
  await desktop.waitFor("进度 01:00 / 45:00 · 状态 已暂停");
  expect(desktop.shows("id:native-video-host-gen-1")).toBe(true);

  // Mini PiP -> start another episode directly from Detail -> clears mini mode & fullscreen hides sidebar cleanly!
  await desktop.press("id:btn-player-mini");
  await desktop.waitFor("id:desktop-mini-player");
  await desktop.waitFor("id:episode-btn-1");
  await desktop.press("id:episode-btn-1");
  await desktop.waitFor("标准窗口");
  expect(desktop.shows("id:desktop-mini-player")).toBe(false);
  expect(desktop.shows("id:native-video-host-gen-1")).toBe(true);
  await desktop.press("id:btn-player-fullscreen");
  await desktop.waitFor("退出全屏");
  expect(desktop.shows("id:nav-live")).toBe(false); // sidebar hidden in fullscreen!
  await desktop.press("id:btn-player-back");
  await desktop.waitFor("返回详情");

  // Mini PiP -> navigate directly to Live -> cleanly stops VOD mini player without bleeding into Live!
  await desktop.press("id:btn-player-mini");
  await desktop.waitFor("id:desktop-mini-player");
  await desktop.keyboard.press("Meta+3");
  await desktop.waitFor("id:live-active-channel");
  expect(desktop.shows("id:desktop-mini-player")).toBe(false);
  await desktop.waitFor("id:native-video-host-gen-2");
  await desktop.press("id:btn-toggle-live-sidebar");
  expect(desktop.shows("id:native-video-host-gen-2")).toBe(true);
  expect(desktop.shows("id:native-video-host-gen-3")).toBe(false);
  await desktop.keyboard.press("f");
  await desktop.waitFor("退出全屏");
  expect(desktop.shows("id:native-video-host-gen-2")).toBe(true);
  expect(desktop.shows("id:native-video-host-gen-3")).toBe(false);
  await desktop.press("id:btn-toggle-live-sidebar");
  expect(desktop.shows("id:native-video-host-gen-2")).toBe(true);
  await desktop.keyboard.press("f");
  expect(desktop.shows("id:native-video-host-gen-2")).toBe(true);
  expect(desktop.shows("id:native-video-host-gen-3")).toBe(false);

  // 2. Mobile iOS: Portrait -> Fullscreen Landscape -> Subtitle Drawer -> Exit Landscape -> SAME gen-1!
  const mobile = await open(".", {
    width: 390,
    height: 844,
    platform: "ios",
  });
  await mobile.press("id:mobile-btn-load-demo");
  await mobile.waitFor("三体");
  await mobile.press("id:mobile-tab-search");
  await mobile.type("id:mobile-input-search", "三体");
  await mobile.press("id:mobile-btn-search");
  await mobile.waitFor("id:mobile-search-card-cms_json_hd-1002");
  await mobile.press("id:mobile-search-card-cms_json_hd-1002");
  await mobile.waitFor("id:mobile-detail-title");
  await mobile.press("id:mobile-episode-0");
  await mobile.waitFor("id:mobile-player-portrait");
  await mobile.waitFor("id:native-video-host-gen-1");

  // Portrait -> Landscape Fullscreen -> STILL gen-1!
  await mobile.press("id:mobile-btn-landscape");
  await mobile.waitFor("id:mobile-player-landscape");
  expect(mobile.shows("id:native-video-host-gen-1")).toBe(true);
  expect(mobile.shows("id:native-video-host-gen-2")).toBe(false);

  // Open Landscape Subtitle Drawer -> STILL gen-1!
  await mobile.press("id:mobile-ls-subtitle");
  await mobile.waitFor("id:mobile-ls-ep-drawer");
  expect(mobile.shows("id:native-video-host-gen-1")).toBe(true);
  expect(mobile.shows("id:native-video-host-gen-2")).toBe(false);

  // Close drawer & return to Portrait -> STILL gen-1!
  await mobile.keyboard.press("Escape");
  await mobile.waitUntil(() => !mobile.shows("id:mobile-ls-ep-drawer"));
  await mobile.press("id:mobile-btn-exit-landscape");
  await mobile.waitFor("id:mobile-player-portrait");
  expect(mobile.shows("id:native-video-host-gen-1")).toBe(true);
  expect(mobile.shows("id:native-video-host-gen-2")).toBe(false);

  // Mobile Live: Portrait -> Landscape -> Drawer -> Exit Landscape -> single live host (gen-2)
  await mobile.press("id:mobile-player-back");
  await mobile.waitFor("id:mobile-detail-title");
  await mobile.press("id:mobile-detail-back");
  await mobile.press("id:mobile-tab-live");
  await mobile.waitFor("id:mobile-live-channel-name");
  await mobile.waitFor("id:native-video-host-gen-2");
  await mobile.press("id:mobile-live-landscape");
  await mobile.waitFor("id:mobile-live-exit-ls");
  expect(mobile.shows("id:native-video-host-gen-2")).toBe(true);
  expect(mobile.shows("id:native-video-host-gen-3")).toBe(false);
  await mobile.press("id:mobile-btn-live-drawer");
  await mobile.waitFor("id:mobile-live-drawer");
  expect(mobile.shows("id:native-video-host-gen-2")).toBe(true);
  await mobile.press("id:mobile-close-live-drawer");
  await mobile.press("id:mobile-live-exit-ls");
  await mobile.waitFor("id:mobile-live-channel-name");
  expect(mobile.shows("id:native-video-host-gen-2")).toBe(true);
  expect(mobile.shows("id:native-video-host-gen-3")).toBe(false);
});

test("In-App Update Engine: Desktop 3-route selector, modal download fallback & SHA-256 verification, Mobile iOS IPA modal, and TV flat update modal", async () => {
  // 1. Desktop Settings: 3 parallel routes with gh-proxy.com selected by default
  const desktop = await open(".", {
    width: 1280,
    height: 820,
    platform: "macos",
  });
  await desktop.press("id:nav-settings");
  await desktop.waitFor("id:settings-update-card");
  await desktop.waitFor("gh-proxy.com 加速（默认）");
  await desktop.waitFor("ghproxy.net 加速");
  await desktop.waitFor("GitHub 官方直连");

  expect(desktop.accessibility("id:update-route-gh-proxy-com")?.selected).toBe(true);
  expect(desktop.accessibility("id:update-route-gh-proxy-net")?.selected).toBe(false);
  expect(desktop.accessibility("id:update-route-github-direct")?.selected).toBe(false);

  // Switch between all 3 routes in Settings and verify immediate selection update
  await desktop.press("id:update-route-gh-proxy-net");
  await desktop.waitUntil(
    () => desktop.accessibility("id:update-route-gh-proxy-net")?.selected === true,
  );
  expect(desktop.accessibility("id:update-route-gh-proxy-com")?.selected).toBe(false);

  await desktop.press("id:update-route-github-direct");
  await desktop.waitUntil(
    () => desktop.accessibility("id:update-route-github-direct")?.selected === true,
  );
  expect(desktop.accessibility("id:update-route-gh-proxy-net")?.selected).toBe(false);

  await desktop.press("id:update-route-gh-proxy-com");
  await desktop.waitUntil(
    () => desktop.accessibility("id:update-route-gh-proxy-com")?.selected === true,
  );

  // Click 检查更新 -> checks INLINE inside Settings (Apple HIG: NO redundant modal popup!)
  await desktop.press("id:settings-check-update-btn");
  await desktop.waitFor("id:update-inline-panel");
  await desktop.waitFor("id:update-release-notes");
  await desktop.waitFor("id:update-download-btn");
  expect(desktop.shows("id:update-modal-card")).toBe(false);

  // Download inline with default gh-proxy.com -> falls back to ghproxy.net and completes with verified SHA-256
  await desktop.press("id:update-download-btn");
  await desktop.waitFor("id:update-verified-badge");
  await desktop.waitFor("id:update-open-installer-btn");
  await desktop.waitFor("id:update-reveal-btn");
  const inlineTexts = desktop.texts().join(" ");
  expect(inlineTexts).toContain("gh-proxy.com");
  expect(inlineTexts).toContain("ghproxy.net");
  expect(inlineTexts).toContain("打开安装包");
  expect(inlineTexts).toContain("在访达中显示");

  // Trigger open installer & reveal buttons inline
  await desktop.press("id:update-open-installer-btn");
  await desktop.press("id:update-reveal-btn");

  // Explicit 「弹窗详情」 still opens the modal cleanly and syncs route switches
  await desktop.press("id:settings-open-update-modal-btn");
  await desktop.waitFor("id:update-modal-card");
  await desktop.waitFor("id:update-modal-route-gh-proxy-com");
  await desktop.waitFor("id:update-modal-route-gh-proxy-net");
  await desktop.waitFor("id:update-modal-route-github-direct");
  await desktop.press("id:update-modal-route-github-direct");
  await desktop.waitUntil(
    () => desktop.accessibility("id:update-modal-route-github-direct")?.selected === true,
  );
  await desktop.keyboard.press("Escape");
  await desktop.waitUntil(() => !desktop.shows("id:update-modal-card"));

  // 2. Mobile iOS Settings: update card, 3 parallel routes, and INLINE iOS IPA sideload hint (no popup!)
  const mobile = await open(".", {
    width: 390,
    height: 844,
    platform: "ios",
  });
  await mobile.waitFor("id:mobile-root");
  await mobile.press("id:mobile-tab-mine");
  await mobile.waitFor("id:mobile-update-card");
  await mobile.scroll("id:mobile-update-card", 320);
  expect(mobile.accessibility("id:mobile-update-route-gh-proxy-com")?.selected).toBe(true);
  await mobile.press("id:mobile-update-route-github-direct");
  await mobile.waitUntil(
    () => mobile.accessibility("id:mobile-update-route-github-direct")?.selected === true,
  );
  await mobile.press("id:mobile-check-update-btn");
  await mobile.waitFor("id:update-inline-panel");
  await mobile.waitFor("id:update-ios-sideload-hint");
  await mobile.waitFor("id:update-download-ipa-btn");
  expect(mobile.shows("id:update-modal-card")).toBe(false);
  expect(mobile.texts().join(" ")).toContain(".ipa");
  await mobile.press("id:update-download-ipa-btn");

  // 3. TV Leanback Settings & flat Update Modal
  await desktop.press("id:btn-toggle-dev-layout");
  await desktop.waitFor("id:btn-layout-tv");
  await desktop.press("id:btn-layout-tv");
  await desktop.waitFor("id:tv-root");
  await desktop.waitFor("id:tv-settings-update");
  await desktop.waitFor("id:tv-settings-update-route");
  await desktop.waitFor("id:tv-settings-live-autoplay");
  await desktop.waitFor("id:tv-update-route-gh-proxy-com");
  await desktop.waitFor("id:tv-update-route-gh-proxy-net");
  await desktop.waitFor("id:tv-update-route-github-direct");
  await desktop.press("id:tv-settings-update");
  await desktop.waitFor("id:tv-update-modal");
  await desktop.waitFor("id:tv-update-modal-route-gh-proxy-com");
  // Reopening TV update modal with a completed download must preserve install actions without clobbering
  await desktop.waitFor("打开安装包");
  await desktop.waitFor("在访达中显示");
  await desktop.keyboard.press("Escape");
  await desktop.waitUntil(() => !desktop.shows("id:tv-update-modal"));
});

test("HIG Polish: Live auto-play toggle (standby vs auto-play) & iOS orientation-lock landscape rotation + 180° flip", async () => {
  // 1. Desktop: disable live auto-play in Settings -> entering Live shows standby Play CTA
  //    Verify bottom Play button (L03), highlighted standby line click (H06), and TV Back teardown + re-entry (H08/M04)
  const desktop = await open(".", {
    width: 1280,
    height: 820,
    platform: "macos",
  });
  await desktop.press("id:btn-empty-load-demo");
  await desktop.waitFor("三体");
  await desktop.press("id:nav-settings");
  await desktop.waitFor("id:toggle-live-auto-play");
  await desktop.press("id:toggle-live-auto-play");
  await desktop.waitFor("已关闭：进入直播页需手动点击播放");

  // 1a. Standby -> clicking bottom Play starts live playback cleanly
  await desktop.press("id:nav-live");
  await desktop.waitFor("id:desktop-live-autoplay-toggle");
  await desktop.waitFor("id:desktop-live-manual-play");
  await desktop.press("id:desktop-live-bottom-play");
  await desktop.waitUntil(() => !desktop.shows("id:desktop-live-manual-play"));

  // 1b. Leave Live & re-enter in standby -> strictly require highlighted line 0 (H06) to start playback!
  await desktop.press("id:nav-discover");
  await desktop.waitFor("三体");
  await desktop.press("id:nav-live");
  await desktop.waitFor("id:desktop-live-manual-play");
  await desktop.waitFor("id:desktop-live-line-0");
  await desktop.press("id:desktop-live-line-0");
  await desktop.waitUntil(() => !desktop.shows("id:desktop-live-manual-play"));

  // 1b-2. H08: Rapid enter -> immediate exit -> re-enter Live keeps channel catalog intact in standby!
  await desktop.press("id:nav-discover");
  await desktop.waitFor("三体");
  await desktop.press("id:nav-live");
  await desktop.press("id:nav-discover");
  await desktop.waitFor("三体");
  await desktop.press("id:nav-live");
  await desktop.waitFor("id:desktop-live-manual-play");
  await desktop.waitFor("id:desktop-live-line-0");

  // 1c. H08 + M04: Switch to TV mode while live_auto_play is OFF -> TV Live enters standby ->
  //     Space starts playback -> Escape (Back) tears down live -> re-entering TV Live stays in standby!
  await desktop.press("id:nav-settings");
  await desktop.waitFor("id:btn-toggle-dev-layout");
  await desktop.press("id:btn-toggle-dev-layout");
  await desktop.waitFor("id:btn-layout-tv");
  await desktop.press("id:btn-layout-tv");
  await desktop.waitFor("id:tv-root");
  await desktop.waitFor("id:tv-settings-back");
  await desktop.press("id:tv-settings-back");
  await desktop.waitFor("id:tv-tile-live");
  await desktop.press("id:tv-tile-live");
  await desktop.waitFor("id:tv-live-standby-cta");
  await desktop.keyboard.press("Space");
  await desktop.waitUntil(() => !desktop.shows("id:tv-live-standby-cta"));
  await desktop.keyboard.press("Escape");
  await desktop.waitFor("id:tv-tile-live");
  await desktop.press("id:tv-tile-live");
  await desktop.waitFor("id:tv-live-standby-cta");

  // 2. Mobile iOS: Live auto-play OFF standby + hardware orientation-lock landscape guard & 180° flip on Live and VOD
  const mobile = await open(".", {
    width: 390,
    height: 844,
    platform: "ios",
  });
  await mobile.press("id:mobile-btn-load-demo");
  await mobile.waitFor("三体");
  await mobile.press("id:mobile-tab-mine");
  await mobile.waitFor("id:mobile-toggle-live-auto-play");
  await mobile.press("id:mobile-toggle-live-auto-play");
  await mobile.waitFor("已关闭：进入直播页需手动点击播放");

  await mobile.press("id:mobile-tab-live");
  await mobile.waitFor("id:mobile-live-autoplay-toggle");
  await mobile.waitFor("id:mobile-live-manual-play");

  // M04 + H10 + H11: Enter hardware landscape EVEN WHILE IN STANDBY -> deterministic LandscapeLeft (1)
  // AND standby Play CTA remains available in landscape -> flip 180° (1 -> 2 -> 1) -> exit restores Portrait!
  expect(mobile.shows("id:ios-landscape-orientation-guard-1")).toBe(false);
  await mobile.press("id:mobile-live-landscape");
  await mobile.waitFor("id:ios-landscape-orientation-guard-1");
  await mobile.waitFor("id:mobile-live-landscape-manual-play");
  await mobile.press("id:mobile-live-landscape-manual-play");
  await mobile.waitUntil(() => !mobile.shows("id:mobile-live-landscape-manual-play"));
  await mobile.waitFor("id:mobile-live-flip-orientation");
  await mobile.press("id:mobile-live-flip-orientation");
  await mobile.waitFor("id:ios-landscape-orientation-guard-2");
  await mobile.press("id:mobile-live-flip-orientation");
  await mobile.waitFor("id:ios-landscape-orientation-guard-1");
  await mobile.press("id:mobile-live-exit-ls");
  await mobile.waitFor("id:ios-portrait-restore-guard");
  await mobile.waitUntil(
    () =>
      !mobile.shows("id:ios-landscape-orientation-guard-1") &&
      !mobile.shows("id:ios-landscape-orientation-guard-2"),
  );

  // Mobile VOD: always-visible portrait landscape button enters deterministic LandscapeLeft (1) ->
  // flip 180° (1 -> 2) -> exit explicitly mounts Portrait restore guard;
  // also verify H10: keyboard shortcut navigating away from landscape resets orientation + mounts Portrait guard!
  await mobile.press("id:mobile-tab-search");
  await mobile.type("id:mobile-input-search", "三体");
  await mobile.press("id:mobile-btn-search");
  await mobile.waitFor("id:mobile-search-card-cms_json_hd-1002");
  await mobile.press("id:mobile-search-card-cms_json_hd-1002");
  await mobile.waitFor("id:mobile-detail-title");
  await mobile.press("id:mobile-episode-0");
  await mobile.waitFor("id:mobile-player-portrait");
  await mobile.waitFor("id:mobile-portrait-btn-landscape");
  await mobile.press("id:mobile-portrait-btn-landscape");
  await mobile.waitFor("id:mobile-player-landscape");
  await mobile.waitFor("id:ios-landscape-orientation-guard-1");
  await mobile.waitFor("id:mobile-ls-flip-orientation");
  await mobile.press("id:mobile-ls-flip-orientation");
  await mobile.waitFor("id:ios-landscape-orientation-guard-2");
  await mobile.press("id:mobile-btn-exit-landscape");
  await mobile.waitFor("id:mobile-player-portrait");
  await mobile.waitFor("id:ios-portrait-restore-guard");
  await mobile.waitUntil(
    () =>
      !mobile.shows("id:ios-landscape-orientation-guard-1") &&
      !mobile.shows("id:ios-landscape-orientation-guard-2"),
  );

  // Re-enter landscape and leave directly via keyboard shortcut (Meta+K -> Search) -> H10 must reset landscape!
  await mobile.press("id:mobile-portrait-btn-landscape");
  await mobile.waitFor("id:ios-landscape-orientation-guard-1");
  await mobile.keyboard.press("Meta+k");
  await mobile.waitFor("id:mobile-input-search");
  await mobile.waitFor("id:ios-portrait-restore-guard");
  await mobile.waitUntil(
    () =>
      !mobile.shows("id:ios-landscape-orientation-guard-1") &&
      !mobile.shows("id:ios-landscape-orientation-guard-2"),
  );

  // 3. L03 + H08: Brand-new cold instance (unwarmed catalog, zero prior plays):
  //    disable live_auto_play -> load demo repo (kicking off async initial catalog fetch) ->
  //    immediately enter Live & exit back to Discover before waiting -> re-enter Live ->
  //    channel catalog resolves intact in standby (manual Play CTA + highlighted line 0)!
  const coldDesktop = await open(".", {
    width: 1280,
    height: 820,
    platform: "macos",
  });
  await coldDesktop.press("id:nav-settings");
  await coldDesktop.waitFor("id:toggle-live-auto-play");
  await coldDesktop.press("id:toggle-live-auto-play");
  await coldDesktop.waitFor("已关闭：进入直播页需手动点击播放");
  await coldDesktop.press("id:nav-discover");
  await coldDesktop.press("id:btn-empty-load-demo");
  // Immediately enter Live & exit back to Discover while initial catalog fetch is still cold/in-flight!
  await coldDesktop.press("id:nav-live");
  await coldDesktop.press("id:nav-discover");
  await coldDesktop.waitFor("三体");
  // Re-enter Live -> catalog MUST be intact in standby (NOT stranded empty and NOT auto-playing!)
  await coldDesktop.press("id:nav-live");
  await coldDesktop.waitFor("CCTV-1 综合");
  await coldDesktop.waitFor("id:desktop-live-manual-play");
  await coldDesktop.waitFor("id:desktop-live-line-0");
});

test("HIG Remediation Audit: TV Clear History cancel-default confirm, temporary TV preview exit, 8-button TV OSD, and narrow Desktop drawer", async () => {
  // 1. Desktop temporary TV preview -> Settings exposes exit CTA -> restores Desktop shell cleanly (HIG-03)
  const app = await open(".", {
    width: 1280,
    height: 820,
    platform: "macos",
  });
  await app.press("id:btn-empty-load-demo");
  await app.waitFor("三体");
  await app.press("id:nav-settings");
  await app.waitFor("id:btn-toggle-dev-layout");
  await app.press("id:btn-toggle-dev-layout");
  await app.waitFor("id:btn-layout-tv");
  await app.press("id:btn-layout-tv");
  await app.waitFor("id:tv-root");
  // In TV Settings during temporary preview, exit preview CTA MUST be visible and return to Desktop!
  await app.waitFor("id:btn-tv-exit-layout-preview");

  // 2. TV Player OSD (HIG-74: Subtitle visible; Danmaku hidden when current stream has no danmaku sources!)
  await app.press("id:tv-settings-back");
  await app.waitFor("id:tv-home-toolbar");
  await app.press("id:tv-vod-card-1002");
  await app.waitFor("id:tv-detail-preview");
  await app.press("id:tv-detail-preview");
  await app.waitFor("id:tv-player-stage");
  await app.keyboard.press("ArrowDown");
  await app.waitFor("id:tv-player-osd");
  await app.waitFor("id:tv-player-subtitle");
  if (app.shows("id:tv-player-danmaku")) {
    throw new Error("HIG-74: tv-player-danmaku must stay hidden when no danmaku source exists");
  }
  await app.keyboard.press("Escape"); // Hide OSD
  await app.keyboard.press("Escape"); // Back to Detail
  await app.keyboard.press("Escape"); // Back to Home
  await app.waitFor("id:tv-tile-history");

  // Enter TV History -> press Clear History -> Cancel dialog opens with Cancel focused -> Enter preserves history!
  await app.press("id:tv-tile-history");
  await app.waitFor("id:tv-history-1002");
  await app.press("id:tv-btn-clear-history");
  await app.waitFor("id:tv-confirm-dialog");
  await app.keyboard.press("Enter"); // Default focus MUST be Cancel (idx 0)!
  await app.waitUntil(() => !app.shows("id:tv-confirm-dialog"));
  await app.waitFor("id:tv-history-1002");

  // Now open confirmation again and explicitly Confirm Clear -> empties history cleanly
  await app.press("id:tv-btn-clear-history");
  await app.waitFor("id:tv-confirm-dialog");
  await app.press("id:tv-confirm-clear-history");
  await app.waitUntil(() => !app.shows("id:tv-confirm-dialog"));
  await app.waitFor("暂无观看记录，播放任意影片后将自动记录续播进度");

  // Return to Home -> Settings -> Exit temporary TV preview -> back to Desktop shell!
  await app.keyboard.press("Escape");
  await app.waitFor("id:tv-tile-settings");
  await app.press("id:tv-tile-settings");
  await app.waitFor("id:btn-tv-exit-layout-preview");
  await app.press("id:btn-tv-exit-layout-preview");
  await app.waitFor("id:nav-discover");
});

test("HIG Round 3 regressions: narrow->wide desktop drawer auto-dismiss (R2-HIG-09) & blank bridge URL guard (HIG-23)", async () => {
  // 1. Open narrow Desktop window (<1100px), enter player, open overlay sidebar drawer, resize wide (>=1100px) ->
  //    drawer auto-dismisses so Space toggles playback instead of being intercepted by a hidden flag (R2-HIG-09)!
  const app = await open(".", {
    width: 900,
    height: 720,
    platform: "macos",
  });
  await app.press("id:btn-empty-load-demo");
  await app.waitFor("三体");
  await app.press("id:vod-card-1002");
  await app.waitFor("id:episode-btn-0");
  await app.press("id:episode-btn-0");
  await app.waitFor("进度 00:00 / 45:00 · 状态 播放中");
  await app.press("id:btn-toggle-sidebar");
  await app.waitFor("id:nav-settings");
  await app.setViewport(1280, 720);
  // Space MUST toggle playback immediately (NOT swallowed by stale desktop_sidebar_drawer_open flag!)
  await app.keyboard.press("Space");
  await app.waitFor("进度 00:00 / 45:00 · 状态 已暂停");
  // Navigate to Settings -> expand LAN JAR bridge card -> HIG-23: Disconnect preserves saved config & blank URL never clears!
  await app.press("id:nav-settings");
  await app.waitFor("id:btn-toggle-jar-bridge-card");
  await app.press("id:btn-toggle-jar-bridge-card");
  await app.waitFor("id:input-jar-bridge-url");
  await app.waitFor("id:btn-save-jar-bridge");
  await app.type("id:input-jar-bridge-url", "http://192.168.1.99:9978");
  await app.press("id:btn-save-jar-bridge");
  await app.waitFor(
    "已保存并启用局域网安卓爬虫桥：http://192.168.1.99:9978/t4（待验证，将在加载 JAR 站点时连接验证）",
  );
  await app.press("id:btn-clear-jar-bridge");
  await app.waitFor("已断开本次连接（已保存的节点地址与 PIN 仍保留，随时可重连）");
  // Forget opens confirmation dialog rather than wiping silently
  await app.press("id:btn-forget-jar-bridge");
  await app.waitFor("id:confirm-forget-bridge-dialog");
  await app.press("id:btn-cancel-forget-bridge");
  await app.waitUntil(() => !app.shows("id:confirm-forget-bridge-dialog"));

  // HIG-23 Round 4: Saving a PIN shows explicit Clear PIN button; re-saving with blank PIN
  // strictly preserves the saved PIN; Clear PIN requires confirmation before removing it!
  await app.type("id:input-jar-bridge-pin", "123456");
  await app.press("id:btn-save-jar-bridge");
  await app.waitFor("id:btn-clear-jar-bridge-pin");
  // Re-save with empty PIN input -> saved PIN must remain intact!
  await app.press("id:btn-save-jar-bridge");
  await app.waitFor("id:btn-clear-jar-bridge-pin");
  // Explicit Clear PIN -> cancel preserves -> confirm clears PIN while keeping URL
  await app.press("id:btn-clear-jar-bridge-pin");
  await app.waitFor("id:confirm-clear-bridge-pin-dialog");
  await app.press("id:btn-cancel-clear-bridge-pin");
  await app.waitUntil(() => !app.shows("id:confirm-clear-bridge-pin-dialog"));
  await app.waitFor("id:btn-clear-jar-bridge-pin");
  await app.press("id:btn-clear-jar-bridge-pin");
  await app.waitFor("id:confirm-clear-bridge-pin-dialog");
  await app.press("id:btn-confirm-clear-bridge-pin");
  await app.waitUntil(() => !app.shows("id:confirm-clear-bridge-pin-dialog"));
  await app.waitUntil(() => !app.shows("id:btn-clear-jar-bridge-pin"));
});

test("HIG Round 4 regressions: TV 400x280 scrollable RepoModal (HIG-71) & cross-repo search reset (R3-HIG-07)", async () => {
  const app = await open(".", {
    width: 400,
    height: 280,
    platform: "macos",
  });
  await app.press("id:btn-empty-load-demo");
  await app.waitFor("三体");
  // Switch into ephemeral TV preview at 400x280
  await app.press("id:btn-toggle-sidebar");
  await app.waitFor("id:nav-settings");
  await app.press("id:nav-settings");
  await app.waitFor("id:btn-toggle-dev-layout");
  await app.press("id:btn-toggle-dev-layout");
  await app.waitFor("id:btn-layout-tv");
  await app.press("id:btn-layout-tv");
  await app.waitFor("id:tv-root");
  // Open TV Repo Modal on 400x280 -> inputs, primary actions, AND saved repo items stay reachable in unified scroll!
  await app.waitFor("id:tv-settings-repo");
  await app.press("id:tv-settings-repo");
  await app.waitFor("id:tv-repo-modal-card");
  await app.waitFor("id:input-repo-name");
  await app.waitFor("id:btn-import-repo");
  await app.keyboard.press("Escape");
  await app.waitUntil(() => !app.shows("id:tv-repo-modal-card"));
  await app.setViewport(1280, 720);
  await app.press("id:tv-settings-back");
  await app.waitFor("id:tv-home-toolbar");

  // R3-HIG-07: Run a zero-hit TV search, then reload/switch repo -> stale zero-hits state must be cleared!
  await app.press("id:tv-tile-search");
  await app.waitFor("id:tv-search-root");
  // Default focus in TV Search is 'A' (kb_idx=6); type 'AAA' via Enter, move up+right to Search key (kb_idx=4) & press Enter!
  await app.keyboard.press("Enter");
  await app.keyboard.press("Enter");
  await app.keyboard.press("Enter");
  await app.keyboard.press("ArrowUp");
  await app.keyboard.press("ArrowRight");
  await app.keyboard.press("ArrowRight");
  await app.keyboard.press("ArrowRight");
  await app.keyboard.press("ArrowRight");
  await app.keyboard.press("Enter");
  await app.waitFor("id:tv-search-results-grid");
  await app.keyboard.press("Escape"); // Back to Home
  await app.waitFor("id:tv-tile-settings");
  await app.press("id:tv-tile-settings");
  await app.waitFor("id:tv-settings-demo");
  await app.press("id:tv-settings-demo"); // Reloads demo repo -> calls apply_loaded_repo -> resets search state!
  await app.waitFor("id:tv-settings-back");
  await app.press("id:tv-settings-back");
  await app.waitFor("id:tv-tile-search");
  await app.press("id:tv-tile-search");
  await app.waitFor("id:tv-search-initial-state");
  if (app.shows("id:tv-search-zero-hits") || app.shows("id:tv-search-all-failed")) {
    throw new Error("R3-HIG-07: stale search result status leaked across repo reload");
  }
});

test("HIG Round 5 regressions: node-bound bridge PIN isolation (R4-HIG-01) & mobile 44pt touch targets (R4-HIG-09)", async () => {
  // 1. R4-HIG-01 (P0): Switching LAN bridge URL from Node A to Node B with blank PIN must auto-clear Node A's PIN!
  const desktop = await open(".", {
    width: 1280,
    height: 800,
    platform: "macos",
  });
  await desktop.press("id:nav-settings");
  await desktop.waitFor("id:btn-toggle-jar-bridge-card");
  await desktop.press("id:btn-toggle-jar-bridge-card");
  await desktop.waitFor("id:input-jar-bridge-url");
  await desktop.type("id:input-jar-bridge-url", "http://192.168.1.99:9978");
  await desktop.type("id:input-jar-bridge-pin", "123456");
  await desktop.press("id:btn-save-jar-bridge");
  await desktop.waitFor("id:btn-clear-jar-bridge-pin");

  // Switch target URL to foreign Node B while leaving PIN blank (bare root auto-normalizes to /t4, R6-HIG-04)
  await desktop.clear("id:input-jar-bridge-url");
  await desktop.type("id:input-jar-bridge-url", "http://192.168.1.100:9978");
  await desktop.press("id:btn-save-jar-bridge");
  await desktop.waitFor(
    "已切换至新节点：http://192.168.1.100:9978/t4（原节点配对码已自动清除，待验证）",
  );
  await desktop.waitUntil(() => !desktop.shows("id:btn-clear-jar-bridge-pin"));

  // 2. R4-HIG-09: Verify >= 44pt touch target height on iOS mobile bridge controls & repo inputs
  const mobile = await open(".", {
    width: 390,
    height: 844,
    platform: "ios",
  });
  await mobile.press("id:mobile-tab-mine");
  await mobile.waitFor("id:btn-toggle-jar-bridge-card");
  await mobile.press("id:btn-toggle-jar-bridge-card");
  await mobile.waitFor("id:input-jar-bridge-url");
  await mobile.type("id:input-jar-bridge-url", "http://192.168.1.8:9978");
  await mobile.type("id:input-jar-bridge-pin", "654321");
  await mobile.press("id:btn-save-jar-bridge");
  await mobile.waitFor("id:btn-clear-jar-bridge-pin");

  for (const tid of [
    "id:input-jar-bridge-url",
    "id:input-jar-bridge-pin",
    "id:btn-clear-jar-bridge-pin",
    "id:btn-forget-jar-bridge",
    "id:btn-clear-jar-bridge",
    "id:btn-save-jar-bridge",
  ]) {
    const box = mobile.layout(tid);
    expect(box).not.toBeNull();
    expect(box!.height).toBeGreaterThanOrEqual(44);
  }

  // Also check Repo Modal inputs on iOS mobile meet >= 44pt touch height
  await mobile.press("id:mobile-tab-discover");
  await mobile.waitFor("id:mobile-btn-repo");
  await mobile.press("id:mobile-btn-repo");
  await mobile.waitFor("id:input-repo-name");
  for (const tid of ["id:input-repo-name", "id:input-repo-url"]) {
    const box = mobile.layout(tid);
    expect(box).not.toBeNull();
    expect(box!.height).toBeGreaterThanOrEqual(44);
  }
});

test("HIG Round 6 regressions: uppercase HTTPS bridge URL & invalid scheme rejection preserve PIN (R5-HIG-04)", async () => {
  const desktop = await open(".", {
    width: 1280,
    height: 800,
    platform: "macos",
  });
  await desktop.press("id:nav-settings");
  await desktop.waitFor("id:btn-toggle-jar-bridge-card");
  await desktop.press("id:btn-toggle-jar-bridge-card");
  await desktop.waitFor("id:input-jar-bridge-url");

  // Save https:// node with PIN
  await desktop.type("id:input-jar-bridge-url", "https://192.168.1.88:9978");
  await desktop.type("id:input-jar-bridge-pin", "246810");
  await desktop.press("id:btn-save-jar-bridge");
  await desktop.waitFor("id:btn-clear-jar-bridge-pin");

  // Re-save with uppercase HTTPS:// and blank PIN -> must preserve PIN on same node (normalized to /t4)!
  await desktop.clear("id:input-jar-bridge-url");
  await desktop.type("id:input-jar-bridge-url", "HTTPS://192.168.1.88:9978");
  await desktop.press("id:btn-save-jar-bridge");
  await desktop.waitFor(
    "已保存并启用局域网安卓爬虫桥：https://192.168.1.88:9978/t4（待验证，将在加载 JAR 站点时连接验证）",
  );
  expect(desktop.shows("id:btn-clear-jar-bridge-pin")).toBe(true);

  // Enter unsupported ftp:// scheme -> rejected BEFORE deleting saved PIN!
  await desktop.clear("id:input-jar-bridge-url");
  await desktop.type("id:input-jar-bridge-url", "ftp://192.168.1.88:9978");
  await desktop.press("id:btn-save-jar-bridge");
  await desktop.waitFor("安卓节点地址仅支持 http:// 或 https:// 协议");
  expect(desktop.shows("id:btn-clear-jar-bridge-pin")).toBe(true);
});
