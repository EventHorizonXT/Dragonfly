import { expect, open, test } from "nsh/test";

test("Playback iOS keeps the video host through native controls, gestures and live", async () => {
  const app = await open(".", { width: 390, height: 844, platform: "ios" });
  await app.press("id:mobile-btn-load-demo");
  await app.waitFor("id:mobile-vod-1002");
  await app.press("id:mobile-vod-1002");
  await app.waitFor("id:mobile-episode-0");
  await app.press("id:mobile-episode-0");
  await app.waitFor("id:mobile-player-stage-hit");
  await app.press("id:mobile-background-playback");
  await app.waitFor("后台听剧：开");
  await app.press("id:mobile-btn-ios-native-pip");
  await app.waitFor("id:mobile-return-custom-hud");
  expect(app.shows("id:mobile-player-stage-hit")).toBe(false);
  expect(app.shows("id:mobile-player-hud")).toBe(false);
  await app.press("id:mobile-return-custom-hud");
  await app.waitFor("id:mobile-player-stage-hit");
  const tap = async () => app.touch([{ id: 1, actions: [
    { type: "down", target: "id:mobile-player-stage-hit" }, { type: "up" },
  ] }]);
  await tap();
  await tap();
  await app.waitFor("已暂停");
  await app.wait(300);
  expect(app.shows("id:mobile-player-hud")).toBe(true);
  await app.press("id:mobile-portrait-toggle");
  await app.press("id:mobile-portrait-subtitle");
  await app.waitFor("id:mobile-pt-subtitle-url");
  await app.press("id:mobile-btn-landscape");
  await app.waitFor("id:mobile-ls-tune");
  await app.press("id:mobile-btn-ios-native-pip");
  await app.waitFor("id:mobile-return-custom-hud");
  expect(app.shows("id:mobile-ls-tune")).toBe(false);
  await app.press("id:mobile-return-custom-hud");
  await app.press("id:mobile-ls-subtitle");
  await app.waitFor("id:mobile-ls-subtitle-url");
  expect(app.shows("id:native-video-host-gen-1")).toBe(true);
  await app.keyboard.press("Escape");
  await app.press("id:mobile-btn-exit-landscape");
  await app.press("id:mobile-player-back");
  await app.waitFor("id:mobile-detail-back");
  await app.press("id:mobile-detail-back");
  await app.press("id:mobile-tab-live");
  await app.waitFor("id:mobile-live-ios-native-pip");
  await app.press("id:mobile-live-ios-native-pip");
  await app.waitFor("id:mobile-return-custom-hud");
  expect(app.shows("id:mobile-live-landscape")).toBe(false);
  await app.press("id:mobile-return-custom-hud");
  await app.waitFor("id:mobile-live-background-playback");
  expect(app.shows("id:native-video-host-gen-2")).toBe(true);
});

test("Playback desktop persists markers across episodes and validates subtitle links", async () => {
  const app = await open(".", { width: 1280, height: 820, platform: "macos" });
  await app.press("id:btn-empty-load-demo");
  await app.waitFor("id:vod-card-1002");
  await app.press("id:vod-card-1002");
  await app.waitFor("id:episode-btn-0");
  await app.press("id:episode-btn-0");
  await app.waitFor("id:player-video-stage");
  await app.press("id:btn-player-seek-forward");
  await app.waitFor("进度 00:30 / 45:00 · 状态 播放中");
  await app.press("id:btn-player-inspector");
  await app.press("id:inspector-tab-decoder");
  await app.waitFor("id:inspector-skip-intro");
  expect(app.shows("id:inspector-audio-tracks")).toBe(false);
  await app.press("id:inspector-skip-intro");
  await app.waitFor("片头 00:30 · 片尾 00:00");
  await app.press("id:inspector-tab-episodes");
  await app.press("id:inspector-ep-1");
  await app.waitFor("已自动续播至 00:30");
  await app.press("id:inspector-tab-decoder");
  await app.waitFor("片头 00:30 · 片尾 00:00");
  await app.press("id:inspector-skip-clear");
  await app.waitFor("片头 00:00 · 片尾 00:00");
  await app.press("id:inspector-tab-subtitles");
  await app.type("id:inspector-subtitle-url", "file:///invalid.srt");
  await app.press("id:inspector-subtitle-url-import");
  await app.waitFor("字幕链接无效，请输入 http:// 或 https:// 地址");
  expect(app.shows("id:native-video-host-gen-1")).toBe(true);
});

test("Playback iPad live retains one host through fullscreen and native controls", async () => {
  const app = await open(".", { width: 1194, height: 834, platform: "ios" });
  await app.press("id:mobile-btn-load-demo");
  await app.waitFor("id:mobile-vod-1002");
  await app.press("id:mobile-tab-live");
  await app.waitFor("id:mobile-live-landscape");
  await app.press("id:mobile-live-background-playback");
  await app.waitFor("后台听剧：开");
  await app.press("id:mobile-live-landscape");
  await app.waitFor("id:mobile-live-exit-ls");
  await app.press("id:mobile-live-ios-native-pip");
  await app.waitFor("id:mobile-return-custom-hud");
  expect(app.shows("id:mobile-live-exit-ls")).toBe(false);
  await app.press("id:mobile-return-custom-hud");
  await app.press("id:mobile-live-exit-ls");
  await app.waitFor("id:mobile-live-landscape");
  expect(app.shows("后台听剧：开")).toBe(true);
  expect(app.shows("id:native-video-host-gen-1")).toBe(true);
});

test("Playback Windows adds a subtitle link without changing the video host", async () => {
  const app = await open(".", { width: 1280, height: 820, platform: "windows" });
  await app.press("id:btn-empty-load-demo");
  await app.waitFor("id:vod-card-1002");
  await app.press("id:vod-card-1002");
  await app.waitFor("id:episode-btn-0");
  await app.press("id:episode-btn-0");
  await app.waitFor("id:player-video-stage");
  await app.press("id:btn-player-inspector");
  await app.press("id:inspector-tab-subtitles");
  // The loopback discard port keeps this UI test independent of an external subtitle server.
  await app.type("id:inspector-subtitle-url", "http://127.0.0.1:9/dragonfly.srt?rev=2");
  await app.press("id:inspector-subtitle-url-import");
  await app.waitFor("dragonfly.srt");
  await app.press("id:inspector-sub-off");
  expect(app.shows("id:native-video-host-gen-1")).toBe(true);
});

test("Restoring mini playback discards a same-title browsed source before switching", async () => {
  const app = await open(".", { width: 1280, height: 820, platform: "macos" });
  await app.press("id:btn-empty-load-demo");
  await app.waitFor("id:vod-card-1002");
  await app.press("id:vod-card-1002");
  await app.waitFor("id:episode-btn-0");
  await app.press("id:episode-btn-0");
  await app.waitFor("id:btn-player-mini");
  await app.press("id:btn-player-mini");
  await app.waitFor("id:source-tab-极速M3U8");
  await app.press("id:source-tab-极速M3U8");
  await app.press("id:btn-mini-restore");
  await app.waitFor("id:player-switch-source-极速M3U8");
  await app.press("id:player-switch-source-极速M3U8");
  await app.waitFor("已切换至「极速M3U8」并续播 00:00");
});
