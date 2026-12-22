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
  await app.waitFor("★ 已收藏");
  await app.press("id:episode-btn-0");

  // 6. Verify playback, seek +30s, seamless source switch with resume, pause, and SQLite history persistence
  await app.waitFor("id:player-video-stage");
  await app.waitFor("进度 00:00 / 45:00 · 状态 Playing");
  await app.press("id:btn-player-seek-forward");
  await app.waitFor("进度 00:30 / 45:00 · 状态 Playing");
  await app.press("id:player-switch-source-极速M3U8");
  await app.waitFor("已切换至「极速M3U8」并续播 00:30");
  await app.press("id:btn-player-toggle");
  await app.waitFor("进度 00:30 / 45:00 · 状态 Paused");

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

test("Desktop shortcuts, collapsible sidebar, and layout override", async () => {
  const app = await open(".", {
    width: 1280,
    height: 820,
    platform: "macos",
  });

  // Collapse and expand sidebar
  await app.press("id:btn-toggle-sidebar");
  await app.waitFor("»");
  await app.press("id:btn-toggle-sidebar");
  await app.waitFor("«");

  // Load demo subscription and enter player
  await app.press("id:btn-empty-load-demo");
  await app.waitFor("三体");
  await app.press("id:vod-card-1002");
  await app.waitFor("id:episode-btn-0");
  await app.press("id:episode-btn-0");
  await app.waitFor("进度 00:00 / 45:00 · 状态 Playing");

  // Keyboard shortcuts: Right (+10s), Space (pause), F (fullscreen), Escape (exit fullscreen -> back)
  await app.keyboard.press("ArrowRight");
  await app.waitFor("进度 00:10 / 45:00 · 状态 Playing");
  await app.keyboard.press("Space");
  await app.waitFor("进度 00:10 / 45:00 · 状态 Paused");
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
  await app.waitFor("界面形态与外观");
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

  // 1. Switch to TV layout from Settings and press Back to land on FongMi TV Home
  await app.press("id:nav-settings");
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

  // 9. Open TV Quick Menu with 'm' and switch back to Desktop cleanly
  await app.keyboard.press("m");
  await app.waitFor("id:tv-menu-overlay");
  await app.press("id:tv-menu-layout-desktop");
  await app.waitFor("id:desktop-root");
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

  // Mine tab: verify history, layout controls, and switch to desktop
  await app.press("id:mobile-tab-mine");
  await app.waitFor("id:mobile-history-1002");
  await app.press("id:btn-layout-desktop");
  await app.waitFor("id:desktop-root");
});
