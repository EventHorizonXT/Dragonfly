package dev.dragonfly.android.core;

import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.provider.Settings;

import androidx.core.content.FileProvider;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.Locale;

/**
 * Shared Android Mobile + TV in-app update model, route metadata, formatting helpers,
 * and cross-API (API 19–35) APK download directory / installer intent utilities.
 *
 * Pure data & formatting helpers depend only on standard JDK + {@code org.json} so they
 * can be tested directly on the JVM without an Android runtime.
 */
public final class AppUpdater {
    public static final String ROUTE_GH_PROXY_COM = "gh_proxy_com";
    public static final String ROUTE_GH_PROXY_NET = "gh_proxy_net";
    public static final String ROUTE_GITHUB_DIRECT = "github_direct";

    public static final String[] ALL_ROUTES = new String[]{
            ROUTE_GH_PROXY_COM,
            ROUTE_GH_PROXY_NET,
            ROUTE_GITHUB_DIRECT
    };

    public static final String PLATFORM_ANDROID_MOBILE = "android_mobile";
    public static final String PLATFORM_ANDROID_TV_UNIVERSAL = "android_tv_universal";

    public static final String STATE_QUEUED = "queued";
    public static final String STATE_DOWNLOADING = "downloading";
    public static final String STATE_VERIFYING = "verifying";
    public static final String STATE_SWITCHING_ROUTE = "switching_route";
    public static final String STATE_COMPLETED = "completed";
    public static final String STATE_FAILED = "failed";
    public static final String STATE_CANCELLED = "cancelled";

    public static final long AUTO_CHECK_INTERVAL_SEC = 6L * 3600L;

    private static final String APK_MIME_TYPE = "application/vnd.android.package-archive";

    private AppUpdater() {
    }

    public static String normalizeRoute(String raw) {
        if (raw == null) {
            return ROUTE_GH_PROXY_COM;
        }
        String norm = raw.trim().toLowerCase(Locale.US);
        if (norm.equals(ROUTE_GH_PROXY_NET) || norm.equals("ghproxy.net") || norm.equals("gh-proxy.net")) {
            return ROUTE_GH_PROXY_NET;
        }
        if (norm.equals(ROUTE_GITHUB_DIRECT) || norm.equals("github") || norm.equals("direct")) {
            return ROUTE_GITHUB_DIRECT;
        }
        return ROUTE_GH_PROXY_COM;
    }

    public static String routeTitle(String route) {
        String norm = normalizeRoute(route);
        if (ROUTE_GH_PROXY_NET.equals(norm)) {
            return "ghproxy.net 加速";
        }
        if (ROUTE_GITHUB_DIRECT.equals(norm)) {
            return "GitHub 官方直连";
        }
        return "gh-proxy.com 加速（默认）";
    }

    public static String routeShortName(String route) {
        String norm = normalizeRoute(route);
        if (ROUTE_GH_PROXY_NET.equals(norm)) {
            return "ghproxy.net";
        }
        if (ROUTE_GITHUB_DIRECT.equals(norm)) {
            return "GitHub";
        }
        return "gh-proxy.com";
    }

    public static String routeDescription(String route) {
        String norm = normalizeRoute(route);
        if (ROUTE_GH_PROXY_NET.equals(norm)) {
            return "失败/超时/断流/校验不通过时自动回退 gh-proxy.com → GitHub";
        }
        if (ROUTE_GITHUB_DIRECT.equals(norm)) {
            return "仅直连 GitHub，不走任何第三方镜像";
        }
        return "失败/超时/断流/校验不通过时自动回退 ghproxy.net → GitHub";
    }

    public static String failureKindLabel(String failureKind) {
        if (failureKind == null || failureKind.trim().isEmpty()) {
            return "失败";
        }
        switch (failureKind.trim().toLowerCase(Locale.US)) {
            case "timeout":
                return "超时";
            case "stalled":
                return "断流";
            case "verification_failed":
                return "校验不通过";
            case "http_error":
                return "请求失败";
            case "cancelled":
                return "已取消";
            case "io_error":
                return "写入失败";
            default:
                return "失败";
        }
    }

    public static String platformKey(boolean isTv) {
        return isTv ? PLATFORM_ANDROID_TV_UNIVERSAL : PLATFORM_ANDROID_MOBILE;
    }

    public static boolean shouldRunAutoCheck(UpdatePrefs prefs, long nowEpochSec) {
        if (prefs == null) {
            return true;
        }
        if (!prefs.autoCheck) {
            return false;
        }
        if (prefs.lastCheckedAt == null || prefs.lastCheckedAt <= 0L) {
            return true;
        }
        if (nowEpochSec < prefs.lastCheckedAt) {
            return true;
        }
        return (nowEpochSec - prefs.lastCheckedAt) >= AUTO_CHECK_INTERVAL_SEC;
    }

    public static String formatBytes(long bytes) {
        if (bytes <= 0L) {
            return "0 B";
        }
        if (bytes < 1024L) {
            return bytes + " B";
        }
        double kb = bytes / 1024.0;
        if (kb < 1024.0) {
            return String.format(Locale.US, "%.1f KB", kb);
        }
        double mb = kb / 1024.0;
        if (mb < 1024.0) {
            return String.format(Locale.US, "%.1f MB", mb);
        }
        double gb = mb / 1024.0;
        return String.format(Locale.US, "%.2f GB", gb);
    }

    public static String formatSpeed(long bps) {
        if (bps <= 0L) {
            return "--";
        }
        return formatBytes(bps) + "/s";
    }

    public static int computePercent(long downloaded, long total) {
        if (total <= 0L || downloaded <= 0L) {
            return 0;
        }
        if (downloaded >= total) {
            return 100;
        }
        long pct = (downloaded * 100L) / total;
        if (pct < 0L) return 0;
        if (pct > 100L) return 100;
        return (int) pct;
    }

    public static boolean isTerminalState(String state) {
        if (state == null) {
            return false;
        }
        String norm = state.trim().toLowerCase(Locale.US);
        return STATE_COMPLETED.equals(norm)
                || STATE_FAILED.equals(norm)
                || STATE_CANCELLED.equals(norm);
    }

    public static String shortSha256Preview(String sha256) {
        if (sha256 == null) {
            return "";
        }
        String trimmed = sha256.trim();
        if (trimmed.isEmpty()) {
            return "";
        }
        if (trimmed.length() > 20) {
            return trimmed.substring(0, 12) + "…" + trimmed.substring(trimmed.length() - 8);
        }
        return trimmed;
    }

    public static String formatPublishedDate(String publishedAt) {
        if (publishedAt == null) {
            return "";
        }
        String trimmed = publishedAt.trim();
        if (trimmed.length() >= 10 && trimmed.charAt(4) == '-' && trimmed.charAt(7) == '-') {
            return trimmed.substring(0, 10);
        }
        return trimmed;
    }

    private static String optNullableString(JSONObject obj, String key) {
        if (obj == null || !obj.has(key) || obj.isNull(key)) {
            return null;
        }
        String val = obj.optString(key, "");
        String trimmed = val != null ? val.trim() : "";
        return trimmed.isEmpty() ? null : trimmed;
    }

    private static Long optNullableLong(JSONObject obj, String key) {
        if (obj == null || !obj.has(key) || obj.isNull(key)) {
            return null;
        }
        long val = obj.optLong(key, 0L);
        return val > 0L ? val : null;
    }

    public static final class UpdatePrefs {
        public final String downloadRoute;
        public final boolean autoCheck;
        public final String skippedVersion;
        public final Long lastCheckedAt;

        public UpdatePrefs(String downloadRoute, boolean autoCheck, String skippedVersion, Long lastCheckedAt) {
            this.downloadRoute = normalizeRoute(downloadRoute);
            this.autoCheck = autoCheck;
            this.skippedVersion = (skippedVersion != null && !skippedVersion.trim().isEmpty())
                    ? skippedVersion.trim()
                    : null;
            this.lastCheckedAt = (lastCheckedAt != null && lastCheckedAt > 0L) ? lastCheckedAt : null;
        }

        public static UpdatePrefs defaults() {
            return new UpdatePrefs(ROUTE_GH_PROXY_COM, true, null, null);
        }

        public static UpdatePrefs fromJson(JSONObject obj) {
            if (obj == null) {
                return defaults();
            }
            String route = normalizeRoute(obj.optString("download_route", ROUTE_GH_PROXY_COM));
            boolean autoCheck = obj.optBoolean("auto_check", true);
            String skipped = optNullableString(obj, "skipped_version");
            Long lastChecked = optNullableLong(obj, "last_checked_at");
            return new UpdatePrefs(route, autoCheck, skipped, lastChecked);
        }

        public JSONObject toJson() {
            JSONObject obj = new JSONObject();
            try {
                obj.put("download_route", downloadRoute);
                obj.put("auto_check", autoCheck);
                obj.put("skipped_version", skippedVersion != null ? skippedVersion : JSONObject.NULL);
                obj.put("last_checked_at", lastCheckedAt != null ? lastCheckedAt : JSONObject.NULL);
            } catch (JSONException ignored) {
            }
            return obj;
        }

        public UpdatePrefs withRoute(String route) {
            return new UpdatePrefs(route, autoCheck, skippedVersion, lastCheckedAt);
        }

        public UpdatePrefs withAutoCheck(boolean enabled) {
            return new UpdatePrefs(downloadRoute, enabled, skippedVersion, lastCheckedAt);
        }

        public UpdatePrefs withSkippedVersion(String version) {
            return new UpdatePrefs(downloadRoute, autoCheck, version, lastCheckedAt);
        }

        public UpdatePrefs withLastCheckedAt(Long epochSec) {
            return new UpdatePrefs(downloadRoute, autoCheck, skippedVersion, epochSec);
        }
    }

    public static final class UpdateAssetInfo {
        public final String name;
        public final String downloadUrl;
        public final long size;
        public final String sha256;

        public UpdateAssetInfo(String name, String downloadUrl, long size, String sha256) {
            this.name = name != null ? name : "";
            this.downloadUrl = downloadUrl != null ? downloadUrl : "";
            this.size = Math.max(0L, size);
            this.sha256 = (sha256 != null && !sha256.trim().isEmpty()) ? sha256.trim() : null;
        }

        public static UpdateAssetInfo fromJson(JSONObject obj) {
            if (obj == null) {
                return null;
            }
            String name = obj.optString("name", "").trim();
            String url = obj.optString("download_url", "").trim();
            if (name.isEmpty() && url.isEmpty()) {
                return null;
            }
            long size = Math.max(0L, obj.optLong("size", 0L));
            String sha = optNullableString(obj, "sha256");
            return new UpdateAssetInfo(name, url, size, sha);
        }

        public JSONObject toJson() {
            JSONObject obj = new JSONObject();
            try {
                obj.put("name", name);
                obj.put("download_url", downloadUrl);
                obj.put("size", size);
                obj.put("sha256", sha256 != null ? sha256 : JSONObject.NULL);
            } catch (JSONException ignored) {
            }
            return obj;
        }
    }

    public static final class UpdateCheckInfo {
        public final String currentVersion;
        public final String latestVersion;
        public final String latestTag;
        public final boolean hasUpdate;
        public final boolean isSkipped;
        public final String releaseNotes;
        public final String publishedAt;
        public final String htmlUrl;
        public final UpdateAssetInfo asset;
        public final String routedDownloadUrl;
        public final boolean canDirectDownload;
        public final String selectedRoute;
        public final String resolvedRoute;
        public final long checkedAt;

        public UpdateCheckInfo(
                String currentVersion,
                String latestVersion,
                String latestTag,
                boolean hasUpdate,
                boolean isSkipped,
                String releaseNotes,
                String publishedAt,
                String htmlUrl,
                UpdateAssetInfo asset,
                String routedDownloadUrl,
                boolean canDirectDownload,
                String selectedRoute,
                String resolvedRoute,
                long checkedAt) {
            this.currentVersion = currentVersion != null ? currentVersion : "";
            this.latestVersion = latestVersion != null ? latestVersion : "";
            this.latestTag = latestTag != null ? latestTag : "";
            this.hasUpdate = hasUpdate;
            this.isSkipped = isSkipped;
            this.releaseNotes = releaseNotes != null ? releaseNotes : "";
            this.publishedAt = publishedAt;
            this.htmlUrl = htmlUrl != null ? htmlUrl : "";
            this.asset = asset;
            this.routedDownloadUrl = routedDownloadUrl;
            this.canDirectDownload = canDirectDownload;
            this.selectedRoute = normalizeRoute(selectedRoute);
            this.resolvedRoute = normalizeRoute(resolvedRoute);
            this.checkedAt = Math.max(0L, checkedAt);
        }

        public static UpdateCheckInfo fromJson(JSONObject obj) {
            if (obj == null) {
                return null;
            }
            JSONObject assetObj = obj.optJSONObject("asset");
            UpdateAssetInfo asset = UpdateAssetInfo.fromJson(assetObj);
            return new UpdateCheckInfo(
                    obj.optString("current_version", ""),
                    obj.optString("latest_version", ""),
                    obj.optString("latest_tag", ""),
                    obj.optBoolean("has_update", false),
                    obj.optBoolean("is_skipped", false),
                    obj.optString("release_notes", ""),
                    optNullableString(obj, "published_at"),
                    obj.optString("html_url", ""),
                    asset,
                    optNullableString(obj, "routed_download_url"),
                    obj.optBoolean("can_direct_download", false),
                    obj.optString("selected_route", ROUTE_GH_PROXY_COM),
                    obj.optString("resolved_route", ROUTE_GH_PROXY_COM),
                    obj.optLong("checked_at", 0L)
            );
        }

        public String bestBrowserUrl() {
            return buildBrowserUrlForRoute(this, selectedRoute);
        }
    }

    /**
     * Computes the browser-openable download URL honoring the currently selected route
     * (ensuring {@code github_direct} NEVER routes through a third-party mirror, and B02:
     * when trusted official SHA-256 metadata is unavailable, falls back strictly to the
     * official GitHub Releases page instead of constructing a third-party mirror link).
     */
    public static String buildBrowserUrlForRoute(UpdateCheckInfo info, String route) {
        if (info == null) {
            return "";
        }
        String norm = normalizeRoute(route);
        boolean hasTrustedSha = info.asset != null
                && info.asset.sha256 != null
                && !info.asset.sha256.trim().isEmpty();
        if (!hasTrustedSha) {
            return info.htmlUrl != null ? info.htmlUrl : "";
        }
        if (!info.asset.downloadUrl.isEmpty()) {
            String canonical = info.asset.downloadUrl;
            if (ROUTE_GH_PROXY_COM.equals(norm)) {
                return canonical.startsWith("https://gh-proxy.com/") ? canonical : ("https://gh-proxy.com/" + canonical);
            }
            if (ROUTE_GH_PROXY_NET.equals(norm)) {
                return canonical.startsWith("https://ghproxy.net/") ? canonical : ("https://ghproxy.net/" + canonical);
            }
            return canonical;
        }
        if (!ROUTE_GITHUB_DIRECT.equals(norm) && info.routedDownloadUrl != null && !info.routedDownloadUrl.isEmpty()) {
            return info.routedDownloadUrl;
        }
        return info.htmlUrl != null ? info.htmlUrl : "";
    }

    /**
     * R3-01: Returns true only when two release check results represent the exact same
     * non-empty release tag, matched asset name, and trusted official SHA-256 digest.
     */
    public static boolean matchesReleaseTask(UpdateCheckInfo taskTarget, UpdateCheckInfo currentInfo) {
        if (taskTarget == null || currentInfo == null) return false;
        String tagA = taskTarget.latestTag != null ? taskTarget.latestTag.trim() : "";
        String tagB = currentInfo.latestTag != null ? currentInfo.latestTag.trim() : "";
        if (tagA.isEmpty() || !tagA.equalsIgnoreCase(tagB)) return false;
        if (taskTarget.asset == null || currentInfo.asset == null) return false;
        if (taskTarget.asset.name.isEmpty() || !taskTarget.asset.name.equals(currentInfo.asset.name)) return false;
        String shaA = taskTarget.asset.sha256 != null ? taskTarget.asset.sha256.trim() : "";
        String shaB = currentInfo.asset.sha256 != null ? currentInfo.asset.sha256.trim() : "";
        return !shaA.isEmpty() && shaA.equalsIgnoreCase(shaB);
    }

    /**
     * R3-01: Returns true only when a completed, SHA-256-verified download progress belongs
     * strictly to {@code currentInfo}'s exact non-empty release tag, asset name, and official SHA-256.
     */
    public static boolean matchesCompletedProgress(
            UpdateCheckInfo taskTarget,
            UpdateProgressInfo progress,
            UpdateCheckInfo currentInfo) {
        if (!matchesReleaseTask(taskTarget, currentInfo)) return false;
        if (progress == null || !STATE_COMPLETED.equals(progress.state) || !progress.isSha256Verified()) {
            return false;
        }
        if (currentInfo.asset == null || currentInfo.asset.sha256 == null) return false;
        return progress.assetName.equals(currentInfo.asset.name)
                && progress.verifiedSha256.trim().equalsIgnoreCase(currentInfo.asset.sha256.trim());
    }

    /** Cheap UI readiness check only. PendingInstall.verifyFile performs the final hash off-thread. */
    public static boolean isVerifiedApkFileReady(UpdateProgressInfo progress) {
        if (progress == null || !STATE_COMPLETED.equals(progress.state) || !progress.isSha256Verified()) {
            return false;
        }
        if (progress.savedPath == null || progress.savedPath.trim().isEmpty()) {
            return false;
        }
        File apk = new File(progress.savedPath);
        return progress.totalBytes > 0 && progress.downloadedBytes == progress.totalBytes
                && apk.getName().equals(progress.assetName) && apk.isFile()
                && apk.length() == progress.totalBytes;
    }

    /** Persist the trusted release identity across permission prompts, never a bare filesystem path. */
    public static final class PendingInstall {
        private final String tag;
        private final String name;
        private final String sha256;
        private final long size;

        private PendingInstall(String tag, String name, String sha256, long size) {
            this.tag = tag;
            this.name = name;
            this.sha256 = sha256;
            this.size = size;
        }

        private boolean valid() {
            return !tag.trim().isEmpty() && name.endsWith(".apk") && name.indexOf('/') < 0
                    && name.indexOf('\\') < 0 && name.indexOf('\0') < 0
                    && size > 0 && sha256.matches("[0-9a-fA-F]{64}");
        }

        public static PendingInstall forDownload(File dir, UpdateCheckInfo target, UpdateProgressInfo p) {
            if (dir == null || !matchesCompletedProgressOnDisk(target, p, target)
                    || !new File(dir, p.assetName).getAbsolutePath().equals(p.savedPath)) return null;
            PendingInstall install = new PendingInstall(target.latestTag, p.assetName, p.verifiedSha256, p.totalBytes);
            return install.valid() && install.matches(target) ? install : null;
        }

        public boolean matches(UpdateCheckInfo release) {
            return release != null && tag.equals(release.latestTag) && release.asset != null
                    && name.equals(release.asset.name) && sha256.equalsIgnoreCase(release.asset.sha256)
                    && (release.asset.size == 0 || release.asset.size == size);
        }

        public String serialize() throws JSONException {
            return new JSONObject().put("tag", tag).put("name", name)
                    .put("sha256", sha256).put("size", size).toString();
        }

        public static PendingInstall restore(String stored) {
            if (stored == null) return null;
            try {
                JSONObject obj = new JSONObject(stored);
                PendingInstall install = new PendingInstall(obj.getString("tag"), obj.getString("name"),
                        obj.getString("sha256"), obj.getLong("size"));
                return install.valid() ? install : null;
            } catch (JSONException ignored) {
                return null; // Fail closed for older, path-only records.
            }
        }

        /** Always re-read the current APK immediately before installer handoff, including after restore. */
        public File verifyFile(File dir) {
            if (dir == null) return null;
            try {
                File file = new File(dir.getCanonicalFile(), name);
                if (!isSafePendingApkPath(dir, file) || !file.equals(file.getCanonicalFile())
                        || file.length() != size) return null;
                long modified = file.lastModified();
                MessageDigest digest = MessageDigest.getInstance("SHA-256");
                byte[] buffer = new byte[64 * 1024];
                long read = 0L;
                try (FileInputStream input = new FileInputStream(file)) {
                    int bytes;
                    while ((bytes = input.read(buffer)) != -1) {
                        read += bytes;
                        if (read > size || Thread.currentThread().isInterrupted()) return null;
                        digest.update(buffer, 0, bytes);
                    }
                }
                if (read != size || file.lastModified() != modified || file.length() != size
                        || !file.equals(file.getCanonicalFile())) return null;
                StringBuilder actual = new StringBuilder(64);
                for (byte b : digest.digest()) {
                    actual.append(Character.forDigit((b >> 4) & 15, 16));
                    actual.append(Character.forDigit(b & 15, 16));
                }
                return sha256.equalsIgnoreCase(actual.toString()) ? file : null;
            } catch (IOException | SecurityException | NoSuchAlgorithmException ignored) {
                return null;
            }
        }
    }

    /**
     * R3-01 + R5-04: Shared check requiring matching release tag, asset name, official SHA-256,
     * AND physical presence of the cached APK file on disk.
     */
    public static boolean matchesCompletedProgressOnDisk(
            UpdateCheckInfo taskTarget,
            UpdateProgressInfo progress,
            UpdateCheckInfo currentInfo) {
        return matchesCompletedProgress(taskTarget, progress, currentInfo)
                && isVerifiedApkFileReady(progress);
    }

    /**
     * R3-01: Gates automatic OS installer handoff so completing background download A NEVER
     * pops up A's installer while the user is viewing a different release B (even if B lacks a digest).
     */
    public static boolean shouldAutoLaunchInstaller(
            UpdateCheckInfo taskTarget,
            UpdateProgressInfo progress,
            UpdateCheckInfo focusedCheck,
            UpdateCheckInfo activeDialogInfo) {
        if (!matchesCompletedProgress(taskTarget, progress, taskTarget)) return false;
        if (focusedCheck != null && !matchesReleaseTask(taskTarget, focusedCheck)) return false;
        if (activeDialogInfo != null && !matchesReleaseTask(taskTarget, activeDialogInfo)) return false;
        return true;
    }

    /**
     * R4-02 + R3-01 + H05 + R5-04: Decides whether a terminal download task should be retained across
     * check-state transitions, requiring the cached APK file to still exist on disk.
     */
    public static boolean shouldPreserveTerminalTaskAcrossCheck(
            UpdateCheckInfo taskTarget,
            UpdateProgressInfo progress,
            UpdateCheckInfo nextCheck,
            boolean checkInFlight) {
        return shouldPreserveTerminalTaskAcrossCheck(
                taskTarget, progress, nextCheck, checkInFlight, isVerifiedApkFileReady(progress));
    }

    public static boolean shouldPreserveTerminalTaskAcrossCheck(
            UpdateCheckInfo taskTarget,
            UpdateProgressInfo progress,
            UpdateCheckInfo nextCheck,
            boolean checkInFlight,
            boolean cachedFileExists) {
        if (progress == null || taskTarget == null || !cachedFileExists) return false;
        if (!matchesCompletedProgress(taskTarget, progress, taskTarget)) {
            return false;
        }
        if (checkInFlight) {
            return true;
        }
        return nextCheck != null && matchesCompletedProgress(taskTarget, progress, nextCheck);
    }

    public static final class AttemptInfo {
        public final String route;
        public final boolean succeeded;
        public final String failureKind;
        public final String message;
        public final long elapsedMs;

        public AttemptInfo(String route, boolean succeeded, String failureKind, String message, long elapsedMs) {
            this.route = normalizeRoute(route);
            this.succeeded = succeeded;
            this.failureKind = failureKind;
            this.message = message != null ? message : "";
            this.elapsedMs = Math.max(0L, elapsedMs);
        }

        public static AttemptInfo fromJson(JSONObject obj) {
            if (obj == null) {
                return null;
            }
            return new AttemptInfo(
                    obj.optString("route", ROUTE_GH_PROXY_COM),
                    obj.optBoolean("succeeded", false),
                    optNullableString(obj, "failure_kind"),
                    obj.optString("message", ""),
                    obj.optLong("elapsed_ms", 0L)
            );
        }
    }

    public static final class UpdateProgressInfo {
        public final long taskId;
        public final String state;
        public final String selectedRoute;
        public final String activeRoute;
        public final String assetName;
        public final long downloadedBytes;
        public final long totalBytes;
        public final long speedBytesPerSec;
        public final String savedPath;
        public final String computedSha256;
        public final String verifiedSha256;
        public final boolean cacheHit;
        public final String statusMessage;
        public final String error;
        public final List<AttemptInfo> attempts;

        public UpdateProgressInfo(
                long taskId,
                String state,
                String selectedRoute,
                String activeRoute,
                String assetName,
                long downloadedBytes,
                long totalBytes,
                long speedBytesPerSec,
                String savedPath,
                String verifiedSha256,
                boolean cacheHit,
                String statusMessage,
                String error,
                List<AttemptInfo> attempts) {
            this(
                    taskId,
                    state,
                    selectedRoute,
                    activeRoute,
                    assetName,
                    downloadedBytes,
                    totalBytes,
                    speedBytesPerSec,
                    savedPath,
                    verifiedSha256,
                    verifiedSha256,
                    cacheHit,
                    statusMessage,
                    error,
                    attempts);
        }

        public UpdateProgressInfo(
                long taskId,
                String state,
                String selectedRoute,
                String activeRoute,
                String assetName,
                long downloadedBytes,
                long totalBytes,
                long speedBytesPerSec,
                String savedPath,
                String computedSha256,
                String verifiedSha256,
                boolean cacheHit,
                String statusMessage,
                String error,
                List<AttemptInfo> attempts) {
            this.taskId = Math.max(0L, taskId);
            this.state = state != null ? state.trim().toLowerCase(Locale.US) : STATE_QUEUED;
            this.selectedRoute = normalizeRoute(selectedRoute);
            this.activeRoute = normalizeRoute(activeRoute);
            this.assetName = assetName != null ? assetName : "";
            this.downloadedBytes = Math.max(0L, downloadedBytes);
            this.totalBytes = Math.max(0L, totalBytes);
            this.speedBytesPerSec = Math.max(0L, speedBytesPerSec);
            this.savedPath = savedPath;
            this.computedSha256 = computedSha256;
            this.verifiedSha256 = verifiedSha256;
            this.cacheHit = cacheHit;
            this.statusMessage = statusMessage != null ? statusMessage : "";
            this.error = error;
            this.attempts = attempts != null
                    ? Collections.unmodifiableList(new ArrayList<>(attempts))
                    : Collections.emptyList();
        }

        /** B02: Only returns true when SHA-256 was actually verified against trusted release metadata. */
        public boolean isSha256Verified() {
            return verifiedSha256 != null && verifiedSha256.matches("[0-9a-fA-F]{64}")
                    && verifiedSha256.equalsIgnoreCase(computedSha256);
        }

        public static UpdateProgressInfo fromJson(JSONObject obj) {
            if (obj == null) {
                return null;
            }
            List<AttemptInfo> parsedAttempts = new ArrayList<>();
            JSONArray arr = obj.optJSONArray("attempts");
            if (arr != null) {
                for (int i = 0; i < arr.length(); i++) {
                    AttemptInfo item = AttemptInfo.fromJson(arr.optJSONObject(i));
                    if (item != null) {
                        parsedAttempts.add(item);
                    }
                }
            }
            return new UpdateProgressInfo(
                    obj.optLong("task_id", 0L),
                    obj.optString("state", STATE_QUEUED),
                    obj.optString("selected_route", ROUTE_GH_PROXY_COM),
                    obj.optString("active_route", ROUTE_GH_PROXY_COM),
                    obj.optString("asset_name", ""),
                    obj.optLong("downloaded_bytes", 0L),
                    obj.optLong("total_bytes", 0L),
                    obj.optLong("speed_bytes_per_sec", 0L),
                    optNullableString(obj, "saved_path"),
                    optNullableString(obj, "computed_sha256"),
                    optNullableString(obj, "verified_sha256"),
                    obj.optBoolean("cache_hit", false),
                    obj.optString("status_message", ""),
                    optNullableString(obj, "error"),
                    parsedAttempts
            );
        }

        public boolean isTerminal() {
            return isTerminalState(state);
        }

        public String buildFallbackSummary() {
            if (attempts.isEmpty()) {
                return "";
            }
            StringBuilder sb = new StringBuilder();
            int failedCount = 0;
            for (AttemptInfo a : attempts) {
                if (!a.succeeded) {
                    if (failedCount > 0) {
                        sb.append(" · ");
                    }
                    sb.append(routeShortName(a.route))
                            .append(" ")
                            .append(failureKindLabel(a.failureKind));
                    failedCount++;
                }
            }
            if (failedCount == 0) {
                return "";
            }
            if (STATE_COMPLETED.equals(state)) {
                sb.append(" → 已通过 ").append(routeShortName(activeRoute)).append(" 完成");
            } else if (!STATE_FAILED.equals(state) && !STATE_CANCELLED.equals(state)
                    && !activeRoute.equals(attempts.get(attempts.size() - 1).route)) {
                sb.append(" → 已回退 ").append(routeShortName(activeRoute));
            }
            return sb.toString();
        }
    }

    /**
     * Validates that {@code candidate} resolves canonically inside {@code updateDir}
     * (rejecting {@code updateDir} itself, sibling-prefix tricks, {@code ..} traversal,
     * and symlinks escaping {@code updateDir}) and points to an existing {@code .apk} file.
     */
    public static boolean isSafePendingApkPath(File updateDir, File candidate) {
        if (updateDir == null || candidate == null) {
            return false;
        }
        try {
            File dirCanonical = updateDir.getCanonicalFile();
            File candCanonical = candidate.getCanonicalFile();
            if (!candCanonical.isFile()) {
                return false;
            }
            String name = candCanonical.getName().toLowerCase(Locale.US);
            if (!name.endsWith(".apk")) {
                return false;
            }
            String dirPath = dirCanonical.getPath();
            String prefix = dirPath.endsWith(File.separator) ? dirPath : (dirPath + File.separator);
            return candCanonical.getPath().startsWith(prefix);
        } catch (Throwable ignored) {
            return false;
        }
    }

    // =========================================================================
    // Android Runtime Helpers (API 19–35)
    // =========================================================================

    /**
     * Resolves a writable APK update directory compatible with both FileProvider (API 24+)
     * and legacy world-readable PackageInstaller {@code file://} URIs (API 19–23).
     */
    public static File resolveUpdateDownloadDir(Context ctx) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            File dir = new File(ctx.getCacheDir(), "updates");
            if (!dir.exists()) {
                //noinspection ResultOfMethodCallIgnored
                dir.mkdirs();
            }
            return dir;
        }

        File extCache = ctx.getExternalCacheDir();
        if (extCache != null) {
            File extDir = new File(extCache, "updates");
            if (extDir.exists() || extDir.mkdirs()) {
                return extDir;
            }
        }

        File cacheDir = ctx.getCacheDir();
        File dir = new File(cacheDir, "updates");
        if (!dir.exists()) {
            //noinspection ResultOfMethodCallIgnored
            dir.mkdirs();
        }
        //noinspection ResultOfMethodCallIgnored
        cacheDir.setExecutable(true, false);
        //noinspection ResultOfMethodCallIgnored
        dir.setExecutable(true, false);
        //noinspection ResultOfMethodCallIgnored
        dir.setReadable(true, false);
        return dir;
    }

    /** Returns {@code true} on Android 8.0+ (API 26+) if "Install unknown apps" is not yet granted. */
    public static boolean needsUnknownSourcesPermission(Context ctx) {
        return Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                && !ctx.getPackageManager().canRequestPackageInstalls();
    }

    /** Builds the system settings intent to grant {@code REQUEST_INSTALL_PACKAGES} on API 26+. */
    public static Intent buildUnknownSourcesSettingsIntent(Context ctx) {
        return new Intent(
                Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                Uri.parse("package:" + ctx.getPackageName())
        );
    }

    /**
     * Builds the system APK install intent:
     * - API 24+: {@link FileProvider} {@code content://} URI + {@code FLAG_GRANT_READ_URI_PERMISSION}
     * - API 19–23: world-readable {@code file://} URI
     */
    public static Intent buildInstallApkIntent(Context ctx, File apkFile) {
        Intent intent = new Intent(Intent.ACTION_VIEW);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            Uri contentUri = FileProvider.getUriForFile(
                    ctx,
                    ctx.getPackageName() + ".fileprovider",
                    apkFile
            );
            intent.setDataAndType(contentUri, APK_MIME_TYPE);
            intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
        } else {
            File parent = apkFile.getParentFile();
            if (parent != null) {
                //noinspection ResultOfMethodCallIgnored
                parent.setExecutable(true, false);
                //noinspection ResultOfMethodCallIgnored
                parent.setReadable(true, false);
                File grandParent = parent.getParentFile();
                if (grandParent != null) {
                    //noinspection ResultOfMethodCallIgnored
                    grandParent.setExecutable(true, false);
                }
            }
            //noinspection ResultOfMethodCallIgnored
            apkFile.setReadable(true, false);
            intent.setDataAndType(Uri.fromFile(apkFile), APK_MIME_TYPE);
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        }
        return intent;
    }
}
