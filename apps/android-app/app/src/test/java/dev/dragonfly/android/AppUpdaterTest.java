package dev.dragonfly.android;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.json.JSONObject;
import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.File;
import java.io.RandomAccessFile;
import java.nio.file.Files;

import dev.dragonfly.android.core.AppUpdater;

public class AppUpdaterTest {

    @Rule
    public TemporaryFolder tempFolder = new TemporaryFolder();

    @Test
    public void routesHaveExactThreeParallelOptionsWithGhProxyComDefault() {
        assertArrayEquals(
                new String[]{
                        AppUpdater.ROUTE_GH_PROXY_COM,
                        AppUpdater.ROUTE_GH_PROXY_NET,
                        AppUpdater.ROUTE_GITHUB_DIRECT
                },
                AppUpdater.ALL_ROUTES);

        assertEquals("gh_proxy_com", AppUpdater.UpdatePrefs.defaults().downloadRoute);
        assertEquals("gh-proxy.com 加速（默认）", AppUpdater.routeTitle(AppUpdater.ROUTE_GH_PROXY_COM));
        assertEquals("ghproxy.net 加速", AppUpdater.routeTitle(AppUpdater.ROUTE_GH_PROXY_NET));
        assertEquals("GitHub 官方直连", AppUpdater.routeTitle(AppUpdater.ROUTE_GITHUB_DIRECT));

        assertEquals("gh-proxy.com", AppUpdater.routeShortName(AppUpdater.ROUTE_GH_PROXY_COM));
        assertEquals("ghproxy.net", AppUpdater.routeShortName(AppUpdater.ROUTE_GH_PROXY_NET));
        assertEquals("GitHub", AppUpdater.routeShortName(AppUpdater.ROUTE_GITHUB_DIRECT));

        assertEquals(
                "失败/超时/断流/校验不通过时自动回退 ghproxy.net → GitHub",
                AppUpdater.routeDescription(AppUpdater.ROUTE_GH_PROXY_COM));
        assertEquals(
                "失败/超时/断流/校验不通过时自动回退 gh-proxy.com → GitHub",
                AppUpdater.routeDescription(AppUpdater.ROUTE_GH_PROXY_NET));
        assertEquals(
                "仅直连 GitHub，不走任何第三方镜像",
                AppUpdater.routeDescription(AppUpdater.ROUTE_GITHUB_DIRECT));
    }

    @Test
    public void normalizeRouteHandlesAliasesAndFallbacksToGhProxyCom() {
        assertEquals(AppUpdater.ROUTE_GH_PROXY_COM, AppUpdater.normalizeRoute(null));
        assertEquals(AppUpdater.ROUTE_GH_PROXY_COM, AppUpdater.normalizeRoute(""));
        assertEquals(AppUpdater.ROUTE_GH_PROXY_COM, AppUpdater.normalizeRoute("unknown_mirror"));
        assertEquals(AppUpdater.ROUTE_GH_PROXY_COM, AppUpdater.normalizeRoute("  GH_PROXY_COM "));
        assertEquals(AppUpdater.ROUTE_GH_PROXY_NET, AppUpdater.normalizeRoute("gh_proxy_net"));
        assertEquals(AppUpdater.ROUTE_GH_PROXY_NET, AppUpdater.normalizeRoute("ghproxy.net"));
        assertEquals(AppUpdater.ROUTE_GITHUB_DIRECT, AppUpdater.normalizeRoute("github_direct"));
        assertEquals(AppUpdater.ROUTE_GITHUB_DIRECT, AppUpdater.normalizeRoute("DIRECT"));
    }

    @Test
    public void platformKeyMatchesMobileAndUniversalTvFlavors() {
        assertEquals("android_mobile", AppUpdater.platformKey(false));
        assertEquals("android_tv_universal", AppUpdater.platformKey(true));
    }

    @Test
    public void updatePrefsJsonRoundTripAndImmutableHelpers() throws Exception {
        AppUpdater.UpdatePrefs def = AppUpdater.UpdatePrefs.fromJson(null);
        assertEquals(AppUpdater.ROUTE_GH_PROXY_COM, def.downloadRoute);
        assertTrue(def.autoCheck);
        assertNull(def.skippedVersion);
        assertNull(def.lastCheckedAt);

        JSONObject raw = new JSONObject(
                "{\"download_route\":\"gh_proxy_net\",\"auto_check\":false,"
                        + "\"skipped_version\":\"v26.12.26\",\"last_checked_at\":1766700000}");
        AppUpdater.UpdatePrefs parsed = AppUpdater.UpdatePrefs.fromJson(raw);
        assertEquals(AppUpdater.ROUTE_GH_PROXY_NET, parsed.downloadRoute);
        assertFalse(parsed.autoCheck);
        assertEquals("v26.12.26", parsed.skippedVersion);
        assertEquals(Long.valueOf(1766700000L), parsed.lastCheckedAt);

        AppUpdater.UpdatePrefs updated = parsed
                .withRoute(AppUpdater.ROUTE_GITHUB_DIRECT)
                .withAutoCheck(true)
                .withSkippedVersion(null)
                .withLastCheckedAt(1766709999L);
        JSONObject serialized = updated.toJson();
        assertEquals("github_direct", serialized.getString("download_route"));
        assertTrue(serialized.getBoolean("auto_check"));
        assertTrue(serialized.isNull("skipped_version"));
        assertEquals(1766709999L, serialized.getLong("last_checked_at"));
    }

    @Test
    public void updateCheckInfoParsesRustPayloadAndBestBrowserUrl() throws Exception {
        JSONObject payload = new JSONObject(
                "{"
                        + "\"current_version\":\"26.12.25\","
                        + "\"latest_version\":\"26.12.26\","
                        + "\"latest_tag\":\"v26.12.26\","
                        + "\"has_update\":true,"
                        + "\"is_skipped\":false,"
                        + "\"release_notes\":\"- 修复播放卡顿\\n- 优化下载线路\","
                        + "\"published_at\":\"2026-12-26T08:00:00Z\","
                        + "\"html_url\":\"https://github.com/EventHorizonXT/Dragonfly/releases/tag/v26.12.26\","
                        + "\"asset\":{"
                        + "  \"name\":\"Dragonfly-TV-26.12.26-android-universal.apk\","
                        + "  \"download_url\":\"https://github.com/EventHorizonXT/Dragonfly/releases/download/v26.12.26/Dragonfly-TV-26.12.26-android-universal.apk\","
                        + "  \"size\":31457280,"
                        + "  \"sha256\":\"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\""
                        + "},"
                        + "\"routed_download_url\":\"https://gh-proxy.com/https://github.com/EventHorizonXT/Dragonfly/releases/download/v26.12.26/Dragonfly-TV-26.12.26-android-universal.apk\","
                        + "\"can_direct_download\":true,"
                        + "\"selected_route\":\"gh_proxy_com\","
                        + "\"resolved_route\":\"gh_proxy_net\","
                        + "\"checked_at\":1766736000"
                        + "}");

        AppUpdater.UpdateCheckInfo info = AppUpdater.UpdateCheckInfo.fromJson(payload);
        assertNotNull(info);
        assertEquals("26.12.25", info.currentVersion);
        assertEquals("26.12.26", info.latestVersion);
        assertEquals("v26.12.26", info.latestTag);
        assertTrue(info.hasUpdate);
        assertFalse(info.isSkipped);
        assertTrue(info.canDirectDownload);
        assertEquals(AppUpdater.ROUTE_GH_PROXY_COM, info.selectedRoute);
        assertEquals(AppUpdater.ROUTE_GH_PROXY_NET, info.resolvedRoute);
        assertEquals("2026-12-26", AppUpdater.formatPublishedDate(info.publishedAt));
        assertNotNull(info.asset);
        assertEquals("Dragonfly-TV-26.12.26-android-universal.apk", info.asset.name);
        assertEquals(31457280L, info.asset.size);
        assertEquals("0123456789ab…89abcdef", AppUpdater.shortSha256Preview(info.asset.sha256));
        assertTrue(info.bestBrowserUrl().startsWith("https://gh-proxy.com/"));
        assertTrue(AppUpdater.buildBrowserUrlForRoute(info, AppUpdater.ROUTE_GH_PROXY_NET)
                .startsWith("https://ghproxy.net/https://github.com/"));
        assertEquals(
                info.asset.downloadUrl,
                AppUpdater.buildBrowserUrlForRoute(info, AppUpdater.ROUTE_GITHUB_DIRECT));

        JSONObject assetRoundTrip = info.asset.toJson();
        assertEquals(info.asset.name, assetRoundTrip.getString("name"));
        assertEquals(info.asset.downloadUrl, assetRoundTrip.getString("download_url"));
        assertEquals(info.asset.size, assetRoundTrip.getLong("size"));
        assertEquals(info.asset.sha256, assetRoundTrip.getString("sha256"));

        // B02: Without trusted official SHA-256, browser handoff must keep ONLY the official release page!
        JSONObject missingShaPayload = new JSONObject(payload.toString());
        missingShaPayload.getJSONObject("asset").put("sha256", JSONObject.NULL);
        missingShaPayload.put("can_direct_download", false);
        AppUpdater.UpdateCheckInfo missingShaInfo = AppUpdater.UpdateCheckInfo.fromJson(missingShaPayload);
        assertNotNull(missingShaInfo);
        assertFalse(missingShaInfo.canDirectDownload);
        assertNull(missingShaInfo.asset.sha256);
        assertEquals(
                missingShaInfo.htmlUrl,
                AppUpdater.buildBrowserUrlForRoute(missingShaInfo, AppUpdater.ROUTE_GH_PROXY_COM));
        assertEquals(
                missingShaInfo.htmlUrl,
                AppUpdater.buildBrowserUrlForRoute(missingShaInfo, AppUpdater.ROUTE_GH_PROXY_NET));
        assertEquals(
                missingShaInfo.htmlUrl,
                AppUpdater.buildBrowserUrlForRoute(missingShaInfo, AppUpdater.ROUTE_GITHUB_DIRECT));

        // R3-01: Completed verified download for release A MUST NEVER match release B (with or without B's digest)!
        JSONObject releaseBWithShaJson = new JSONObject(payload.toString());
        releaseBWithShaJson.put("latest_version", "26.12.27");
        releaseBWithShaJson.put("latest_tag", "v26.12.27");
        releaseBWithShaJson.getJSONObject("asset").put("name", "Dragonfly-TV-26.12.27-android-universal.apk");
        releaseBWithShaJson.getJSONObject("asset").put("sha256", "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210");
        AppUpdater.UpdateCheckInfo releaseBWithSha = AppUpdater.UpdateCheckInfo.fromJson(releaseBWithShaJson);

        JSONObject releaseBNoShaJson = new JSONObject(releaseBWithShaJson.toString());
        releaseBNoShaJson.getJSONObject("asset").put("sha256", JSONObject.NULL);
        releaseBNoShaJson.put("can_direct_download", false);
        AppUpdater.UpdateCheckInfo releaseBNoSha = AppUpdater.UpdateCheckInfo.fromJson(releaseBNoShaJson);

        AppUpdater.UpdateProgressInfo completedA = new AppUpdater.UpdateProgressInfo(
                10L,
                AppUpdater.STATE_COMPLETED,
                AppUpdater.ROUTE_GH_PROXY_COM,
                AppUpdater.ROUTE_GH_PROXY_COM,
                info.asset.name,
                info.asset.size,
                info.asset.size,
                0L,
                "/tmp/A.apk",
                info.asset.sha256,
                info.asset.sha256,
                false,
                "ok",
                null,
                null);
        assertTrue(AppUpdater.matchesReleaseTask(info, info));
        assertTrue(AppUpdater.matchesCompletedProgress(info, completedA, info));
        assertFalse(AppUpdater.matchesReleaseTask(info, releaseBWithSha));
        assertFalse(AppUpdater.matchesCompletedProgress(info, completedA, releaseBWithSha));
        assertFalse(AppUpdater.matchesReleaseTask(info, releaseBNoSha));
        assertFalse(AppUpdater.matchesCompletedProgress(info, completedA, releaseBNoSha));

        // R3-01: Empty tag must NEVER match even if version/asset/sha happen to be equal
        JSONObject missingTagJson = new JSONObject(payload.toString());
        missingTagJson.put("latest_tag", "");
        AppUpdater.UpdateCheckInfo missingTagInfo = AppUpdater.UpdateCheckInfo.fromJson(missingTagJson);
        assertFalse(AppUpdater.matchesReleaseTask(missingTagInfo, missingTagInfo));
        assertFalse(AppUpdater.matchesReleaseTask(info, missingTagInfo));

        // R3-01: Automatic OS installer handoff must be suppressed when a DIFFERENT release B
        // (with or without digest) is focused in Settings or Details while background task A finishes!
        assertTrue(AppUpdater.shouldAutoLaunchInstaller(info, completedA, info, null));
        assertTrue(AppUpdater.shouldAutoLaunchInstaller(info, completedA, info, info));
        assertFalse(AppUpdater.shouldAutoLaunchInstaller(info, completedA, releaseBWithSha, null));
        assertFalse(AppUpdater.shouldAutoLaunchInstaller(info, completedA, releaseBNoSha, null));
        assertFalse(AppUpdater.shouldAutoLaunchInstaller(info, completedA, info, releaseBWithSha));
        assertFalse(AppUpdater.shouldAutoLaunchInstaller(info, completedA, info, releaseBNoSha));

        // R4-02 + R3-01 + H05 + R5-04: Rechecking the SAME release A preserves its verified Install action
        // across check-in-flight and A -> A resolution ONLY while the cached APK actually exists on disk!
        File cachedApkA = tempFolder.newFile("Dragonfly-TV-26.12.26-android-universal.apk");
        try (RandomAccessFile cached = new RandomAccessFile(cachedApkA, "rw")) {
            cached.setLength(info.asset.size);
        }
        AppUpdater.UpdateProgressInfo completedAOnDisk = new AppUpdater.UpdateProgressInfo(
                10L,
                AppUpdater.STATE_COMPLETED,
                AppUpdater.ROUTE_GH_PROXY_COM,
                AppUpdater.ROUTE_GH_PROXY_COM,
                info.asset.name,
                info.asset.size,
                info.asset.size,
                0L,
                cachedApkA.getAbsolutePath(),
                info.asset.sha256,
                info.asset.sha256,
                false,
                "ok",
                null,
                null);
        assertTrue(AppUpdater.isVerifiedApkFileReady(completedAOnDisk));
        assertTrue(AppUpdater.matchesCompletedProgressOnDisk(info, completedAOnDisk, info));
        assertTrue(AppUpdater.shouldPreserveTerminalTaskAcrossCheck(info, completedAOnDisk, null, true));
        assertTrue(AppUpdater.shouldPreserveTerminalTaskAcrossCheck(info, completedAOnDisk, info, false));
        assertFalse(AppUpdater.shouldPreserveTerminalTaskAcrossCheck(info, completedAOnDisk, releaseBWithSha, false));
        assertFalse(AppUpdater.shouldPreserveTerminalTaskAcrossCheck(info, completedAOnDisk, releaseBNoSha, false));
        assertFalse(AppUpdater.shouldPreserveTerminalTaskAcrossCheck(info, completedAOnDisk, null, false));

        // R5-04: Once the cached APK disappears from disk, retention & on-disk match MUST return false
        // so both inline Settings and Details dialog consistently restore Download!
        assertTrue(cachedApkA.delete());
        assertFalse(AppUpdater.isVerifiedApkFileReady(completedAOnDisk));
        assertFalse(AppUpdater.matchesCompletedProgressOnDisk(info, completedAOnDisk, info));
        assertFalse(AppUpdater.shouldPreserveTerminalTaskAcrossCheck(info, completedAOnDisk, null, true));
        assertFalse(AppUpdater.shouldPreserveTerminalTaskAcrossCheck(info, completedAOnDisk, info, false));

        AppUpdater.UpdateProgressInfo failedA = new AppUpdater.UpdateProgressInfo(
                11L, AppUpdater.STATE_FAILED, AppUpdater.ROUTE_GH_PROXY_COM, AppUpdater.ROUTE_GH_PROXY_COM,
                info.asset.name, 0L, info.asset.size, 0L, null, null, null, false, "failed", "err", null);
        assertFalse(AppUpdater.shouldPreserveTerminalTaskAcrossCheck(info, failedA, null, true));
        assertFalse(AppUpdater.shouldPreserveTerminalTaskAcrossCheck(info, failedA, info, false));
    }

    @Test
    public void updateProgressInfoParsesAttemptsAndFallbackSummary() throws Exception {
        JSONObject payload = new JSONObject(
                "{"
                        + "\"task_id\":42,"
                        + "\"state\":\"downloading\","
                        + "\"selected_route\":\"gh_proxy_com\","
                        + "\"active_route\":\"gh_proxy_net\","
                        + "\"asset_name\":\"Dragonfly-Mobile-26.12.26-android.apk\","
                        + "\"downloaded_bytes\":15728640,"
                        + "\"total_bytes\":31457280,"
                        + "\"speed_bytes_per_sec\":2097152,"
                        + "\"saved_path\":null,"
                        + "\"verified_sha256\":null,"
                        + "\"cache_hit\":false,"
                        + "\"status_message\":\"正在通过 ghproxy.net 下载...\","
                        + "\"error\":null,"
                        + "\"attempts\":["
                        + "  {\"route\":\"gh_proxy_com\",\"succeeded\":false,\"failure_kind\":\"timeout\",\"message\":\"connect timeout\",\"elapsed_ms\":8000}"
                        + "]"
                        + "}");

        AppUpdater.UpdateProgressInfo prog = AppUpdater.UpdateProgressInfo.fromJson(payload);
        assertNotNull(prog);
        assertEquals(42L, prog.taskId);
        assertEquals(AppUpdater.STATE_DOWNLOADING, prog.state);
        assertFalse(prog.isTerminal());
        assertEquals(AppUpdater.ROUTE_GH_PROXY_COM, prog.selectedRoute);
        assertEquals(AppUpdater.ROUTE_GH_PROXY_NET, prog.activeRoute);
        assertEquals(50, AppUpdater.computePercent(prog.downloadedBytes, prog.totalBytes));
        assertEquals(1, prog.attempts.size());
        assertEquals("timeout", prog.attempts.get(0).failureKind);
        assertEquals("gh-proxy.com 超时 → 已回退 ghproxy.net", prog.buildFallbackSummary());

        JSONObject completedJson = new JSONObject(payload.toString());
        completedJson.put("state", "completed");
        completedJson.put("saved_path", "/data/cache/updates/Dragonfly.apk");
        completedJson.put("computed_sha256", "abcdef1234567890abcdef1234567890abcdef1234567890abcdef1234567890");
        completedJson.put("verified_sha256", "abcdef1234567890abcdef1234567890abcdef1234567890abcdef1234567890");
        AppUpdater.UpdateProgressInfo done = AppUpdater.UpdateProgressInfo.fromJson(completedJson);
        assertTrue(done.isTerminal());
        assertTrue(done.isSha256Verified());
        assertEquals("abcdef1234567890abcdef1234567890abcdef1234567890abcdef1234567890", done.computedSha256);
        assertEquals("abcdef1234567890abcdef1234567890abcdef1234567890abcdef1234567890", done.verifiedSha256);
        assertEquals("gh-proxy.com 超时 → 已通过 ghproxy.net 完成", done.buildFallbackSummary());

        // B02: Unverified digest (computed_sha256 present, verified_sha256 null) MUST NOT report verified!
        JSONObject unverifiedJson = new JSONObject(payload.toString());
        unverifiedJson.put("state", "completed");
        unverifiedJson.put("saved_path", "/data/cache/updates/Dragonfly.apk");
        unverifiedJson.put("computed_sha256", "deadbeef1234567890abcdef12345678");
        unverifiedJson.put("verified_sha256", JSONObject.NULL);
        AppUpdater.UpdateProgressInfo unverified = AppUpdater.UpdateProgressInfo.fromJson(unverifiedJson);
        assertTrue(unverified.isTerminal());
        assertFalse(unverified.isSha256Verified());
        assertEquals("deadbeef1234567890abcdef12345678", unverified.computedSha256);
        assertNull(unverified.verifiedSha256);
    }

    @Test
    public void shouldRunAutoCheckRespectsEnabledFlagAndSixHourThrottle() {
        long now = 1_766_700_000L;

        assertTrue(AppUpdater.shouldRunAutoCheck(null, now));
        assertTrue(AppUpdater.shouldRunAutoCheck(AppUpdater.UpdatePrefs.defaults(), now));

        AppUpdater.UpdatePrefs disabled = new AppUpdater.UpdatePrefs(
                AppUpdater.ROUTE_GH_PROXY_COM, false, null, null);
        assertFalse(AppUpdater.shouldRunAutoCheck(disabled, now));

        // Checked 1 hour ago -> throttled
        AppUpdater.UpdatePrefs recent = new AppUpdater.UpdatePrefs(
                AppUpdater.ROUTE_GH_PROXY_COM, true, null, now - 3600L);
        assertFalse(AppUpdater.shouldRunAutoCheck(recent, now));

        // Checked 5h59m59s ago -> still throttled
        AppUpdater.UpdatePrefs almostDue = new AppUpdater.UpdatePrefs(
                AppUpdater.ROUTE_GH_PROXY_COM, true, null, now - (AppUpdater.AUTO_CHECK_INTERVAL_SEC - 1L));
        assertFalse(AppUpdater.shouldRunAutoCheck(almostDue, now));

        // Checked exactly 6h ago -> due
        AppUpdater.UpdatePrefs due = new AppUpdater.UpdatePrefs(
                AppUpdater.ROUTE_GH_PROXY_COM, true, null, now - AppUpdater.AUTO_CHECK_INTERVAL_SEC);
        assertTrue(AppUpdater.shouldRunAutoCheck(due, now));

        // Clock jumped backwards -> allow check
        AppUpdater.UpdatePrefs futureTs = new AppUpdater.UpdatePrefs(
                AppUpdater.ROUTE_GH_PROXY_COM, true, null, now + 7200L);
        assertTrue(AppUpdater.shouldRunAutoCheck(futureTs, now));
    }

    @Test
    public void formattingAndTerminalStateHelpersWorkCleanly() {
        assertEquals("0 B", AppUpdater.formatBytes(-5));
        assertEquals("0 B", AppUpdater.formatBytes(0));
        assertEquals("512 B", AppUpdater.formatBytes(512));
        assertEquals("1.5 KB", AppUpdater.formatBytes(1536));
        assertEquals("10.0 MB", AppUpdater.formatBytes(10L * 1024L * 1024L));
        assertEquals("1.50 GB", AppUpdater.formatBytes(1610612736L));

        assertEquals("--", AppUpdater.formatSpeed(0));
        assertEquals("--", AppUpdater.formatSpeed(-100));
        assertEquals("2.0 MB/s", AppUpdater.formatSpeed(2L * 1024L * 1024L));

        assertEquals(0, AppUpdater.computePercent(0, 0));
        assertEquals(0, AppUpdater.computePercent(-10, 100));
        assertEquals(0, AppUpdater.computePercent(50, 0));
        assertEquals(25, AppUpdater.computePercent(25, 100));
        assertEquals(100, AppUpdater.computePercent(120, 100));

        assertTrue(AppUpdater.isTerminalState("completed"));
        assertTrue(AppUpdater.isTerminalState("FAILED"));
        assertTrue(AppUpdater.isTerminalState("cancelled"));
        assertFalse(AppUpdater.isTerminalState("queued"));
        assertFalse(AppUpdater.isTerminalState("downloading"));
        assertFalse(AppUpdater.isTerminalState("verifying"));
        assertFalse(AppUpdater.isTerminalState("switching_route"));
        assertFalse(AppUpdater.isTerminalState(null));
    }

    @Test
    public void installerRechecksCurrentBytesAfterPermissionAndColdStart() throws Exception {
        File dir = tempFolder.newFolder("updates");
        File apk = new File(dir, "Dragonfly-Mobile-v26.12.29-android.apk");
        // Known SHA-256 vector ("abc") stands in for downloaded bytes in this JVM-only test.
        String hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        Files.write(apk.toPath(), new byte[]{'a','b','c'});
        JSONObject asset = new JSONObject().put("name", apk.getName()).put("size", 3).put("sha256", hash);
        JSONObject release = new JSONObject().put("latest_tag", "v26.12.29").put("asset", asset);
        AppUpdater.UpdateCheckInfo target = AppUpdater.UpdateCheckInfo.fromJson(release);
        JSONObject raw = new JSONObject().put("state", "completed").put("asset_name", apk.getName())
                .put("total_bytes", 3).put("downloaded_bytes", 3).put("saved_path", apk.getAbsolutePath())
                .put("computed_sha256", hash).put("verified_sha256", hash);
        AppUpdater.UpdateProgressInfo progress = AppUpdater.UpdateProgressInfo.fromJson(raw);
        AppUpdater.PendingInstall install = AppUpdater.PendingInstall.forDownload(dir, target, progress);
        assertNotNull(install);
        assertEquals(apk.getCanonicalFile(), install.verifyFile(dir));
        AppUpdater.PendingInstall restored = AppUpdater.PendingInstall.restore(install.serialize());
        assertNotNull(restored);
        assertTrue(restored.matches(target));
        assertEquals(apk.getCanonicalFile(), restored.verifyFile(dir));
        assertNull(AppUpdater.PendingInstall.restore(apk.getAbsolutePath()));
        assertNull(AppUpdater.PendingInstall.restore(new JSONObject(install.serialize()).put("name", "../other.apk").toString()));
        assertNull(AppUpdater.PendingInstall.restore(new JSONObject(install.serialize()).put("sha256", "").toString()));
        assertNull(AppUpdater.PendingInstall.restore(new JSONObject(install.serialize()).put("size", 0).toString()));

        release.put("latest_tag", "v26.12.30");
        assertFalse(restored.matches(AppUpdater.UpdateCheckInfo.fromJson(release)));
        release.put("latest_tag", "v26.12.29");
        asset.put("sha256", "0" + hash.substring(1));
        assertFalse(restored.matches(AppUpdater.UpdateCheckInfo.fromJson(release)));
        assertNull(AppUpdater.PendingInstall.forDownload(dir, AppUpdater.UpdateCheckInfo.fromJson(release), progress));
        raw.put("computed_sha256", "0" + hash.substring(1));
        assertNull(AppUpdater.PendingInstall.forDownload(dir, target, AppUpdater.UpdateProgressInfo.fromJson(raw)));
        raw.put("computed_sha256", JSONObject.NULL);
        assertFalse(AppUpdater.UpdateProgressInfo.fromJson(raw).isSha256Verified());
        raw.put("computed_sha256", hash.substring(0, 32)).put("verified_sha256", hash.substring(0, 32));
        assertFalse(AppUpdater.UpdateProgressInfo.fromJson(raw).isSha256Verified());
        raw.put("computed_sha256", "1234").put("verified_sha256", "1234");
        assertFalse(AppUpdater.UpdateProgressInfo.fromJson(raw).isSha256Verified());

        Files.write(apk.toPath(), new byte[]{'a','b','d'});
        assertNull(install.verifyFile(dir)); // Same name and length, different contents.
        assertNull(restored.verifyFile(dir));
        Files.write(apk.toPath(), new byte[]{'a'});
        assertFalse(AppUpdater.isVerifiedApkFileReady(progress));
        assertNull(restored.verifyFile(dir));
        Files.delete(apk.toPath());
        assertNull(restored.verifyFile(dir));
        File outside = tempFolder.newFile("outside.apk");
        Files.write(outside.toPath(), new byte[]{'a','b','c'});
        Files.createSymbolicLink(apk.toPath(), outside.toPath());
        assertNull(restored.verifyFile(dir));
        Files.delete(apk.toPath());
        Files.write(apk.toPath(), new byte[]{'a','b','c'});
        assertNotNull(AppUpdater.PendingInstall.forDownload(dir, target, progress).verifyFile(dir));
    }

    @Test
    public void isSafePendingApkPathValidatesContainmentAndRejectsTraversal() throws Exception {
        File updatesDir = tempFolder.newFolder("updates");
        File validApk = new File(updatesDir, "Dragonfly-Mobile-26.12.26-android.apk");
        assertTrue(validApk.createNewFile());

        File nestedDir = new File(updatesDir, "sub");
        assertTrue(nestedDir.mkdirs());
        File nestedApk = new File(nestedDir, "Dragonfly-TV-26.12.26-android-universal.apk");
        assertTrue(nestedApk.createNewFile());

        File nonApk = new File(updatesDir, "notes.txt");
        assertTrue(nonApk.createNewFile());

        File outsideApk = tempFolder.newFile("outside.apk");
        File siblingPrefixDir = tempFolder.newFolder("updates_evil");
        File siblingPrefixApk = new File(siblingPrefixDir, "evil.apk");
        assertTrue(siblingPrefixApk.createNewFile());

        assertTrue(AppUpdater.isSafePendingApkPath(updatesDir, validApk));
        assertTrue(AppUpdater.isSafePendingApkPath(updatesDir, nestedApk));

        // Reject traversal (`../outside.apk`), outside files, sibling prefix collisions, dirs, non-apks, missing, nulls
        File traversal = new File(updatesDir, "../outside.apk");
        assertFalse(AppUpdater.isSafePendingApkPath(updatesDir, traversal));
        assertFalse(AppUpdater.isSafePendingApkPath(updatesDir, outsideApk));
        assertFalse(AppUpdater.isSafePendingApkPath(updatesDir, siblingPrefixApk));
        assertFalse(AppUpdater.isSafePendingApkPath(updatesDir, updatesDir));
        assertFalse(AppUpdater.isSafePendingApkPath(updatesDir, nestedDir));
        assertFalse(AppUpdater.isSafePendingApkPath(updatesDir, nonApk));
        assertFalse(AppUpdater.isSafePendingApkPath(updatesDir, new File(updatesDir, "missing.apk")));
        assertFalse(AppUpdater.isSafePendingApkPath(null, validApk));
        assertFalse(AppUpdater.isSafePendingApkPath(updatesDir, null));
    }
}
