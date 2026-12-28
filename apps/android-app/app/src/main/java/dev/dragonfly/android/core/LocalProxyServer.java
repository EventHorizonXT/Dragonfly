package dev.dragonfly.android.core;

import android.content.Context;
import android.net.wifi.WifiInfo;
import android.net.wifi.WifiManager;
import android.util.Base64;
import android.util.Log;

import java.io.BufferedInputStream;
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.Collections;
import java.util.Enumeration;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;

import fi.iki.elonen.NanoHTTPD;
import okhttp3.Call;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.ResponseBody;

/**
 * Embedded local HTTP server on port 9978..9999 (matching FongMi/TV & TVBox standard):
 * 1. `/proxy?...`  -> Dispatches into `JarLoader.proxyInvoke(params)` (MANDATORY for 饭太硬/王二小/肥猫!)
 * 2. `/media?...`  -> Header-injecting, M3U8-rewriting, fake-PNG-TS-unwrapping proxy for ExoPlayer/SystemPlayer
 * 3. `/img?...`    -> Anti-hotlink poster image proxy (Douban Referer!)
 * 4. `/action` + `/` -> LAN Push web page so phone can push config URLs or search keywords to TV!
 */
public final class LocalProxyServer extends NanoHTTPD {
    private static final String TAG = "LocalProxyServer";
    private static volatile LocalProxyServer sInstance;
    private static volatile int sPort = 9978;
    private static volatile PushListener sPushListener;
    private static volatile Context sAppContext;

    /** R4-HIG-05 + R6-HIG-06: Immutable LAN bridge configuration published atomically across Web and Native entries. */
    public static final class LanBridgeState {
        public final boolean enabled;
        public final String pin;
        /** Monotonically incremented ONLY when `pin` actually changes (SET/CLEAR), never on KEEP toggle (R6-HIG-06). */
        public final long pinVersion;

        public LanBridgeState(boolean enabled, String pin) {
            this(enabled, pin, 0L);
        }

        public LanBridgeState(boolean enabled, String pin, long pinVersion) {
            this.enabled = enabled;
            this.pin = pin != null ? pin.trim() : "";
            this.pinVersion = pinVersion;
        }
    }

    /** Field-level intent patch so concurrent Web & Native edits never clobber untouched fields (R4-HIG-05). */
    public enum PinPatchKind {
        KEEP,
        SET,
        CLEAR
    }

    public static final class LanBridgeCommitResult {
        public final boolean ok;
        public final LanBridgeState state;

        public LanBridgeCommitResult(boolean ok, LanBridgeState state) {
            this.ok = ok;
            this.state = state;
        }
    }

    public static final class LanBridgeLoadResult {
        public final boolean ok;
        public final LanBridgeState state;

        public LanBridgeLoadResult(boolean ok, LanBridgeState state) {
            this.ok = ok;
            this.state = state;
        }
    }

    /** Storage abstraction for LAN bridge config (allows deterministic partial-read-failure unit tests, R5-HIG-03). */
    public interface LanBridgeStorage {
        CoreBridge.KvReadResult readKv(String key);
        boolean writeBatch(Map<String, String> entries);
    }

    private static final LanBridgeStorage DEFAULT_LAN_BRIDGE_STORAGE = new LanBridgeStorage() {
        @Override
        public CoreBridge.KvReadResult readKv(String key) {
            return CoreBridge.getKvResultSync(key);
        }

        @Override
        public boolean writeBatch(Map<String, String> entries) {
            return CoreBridge.setKvBatchSync(entries);
        }
    };

    public interface LanBridgeStateListener {
        void onLanBridgeStateChanged(LanBridgeState state);
    }

    public interface LanBridgeCommitCallback {
        void onComplete(LanBridgeCommitResult result);
    }

    private static volatile LanBridgeState sLanBridgeState = new LanBridgeState(false, "", 0L);
    private static volatile boolean sLanBridgeStateInitialized = false;
    private static volatile long sLanBridgePinVersion = 0L;
    private static volatile long sLanBridgeAuthEpoch = 1L;
    private static volatile LanBridgeStorage sLanBridgeStorage = DEFAULT_LAN_BRIDGE_STORAGE;
    private static volatile LanBridgeStateListener sLanBridgeListener;
    private static final ExecutorService LAN_BRIDGE_COMMIT_EXECUTOR =
            Executors.newSingleThreadExecutor();
    private static final Object LAN_BRIDGE_LOCK = new Object();

    // R6-HIG-01 (P0): Resource-scoped, short-lived playback tickets for Android `/proxy` streams
    // returned by authenticated `/t4` bridge responses so NSH can play paired proxied streams
    // WITHOUT ever putting `X-Bridge-Pin` into media headers or leaking credentials to foreign hosts!
    // R8-HIG-05: 15-minute sliding window with a 4-hour hard session cap; any bridge disable or
    // PIN rotation immediately bumps `sLanBridgeAuthEpoch` and revokes all tickets!
    private static final long PROXY_TICKET_TTL_MS = 15L * 60L * 1000L;
    private static final long PROXY_TICKET_MAX_LIFETIME_MS = 4L * 60L * 60L * 1000L;
    private static volatile java.util.function.LongSupplier sClockMs = System::currentTimeMillis;

    public enum ProxyTicketCheck {
        VALID,
        EXPIRED,
        INVALID
    }

    public static void setClockForTest(java.util.function.LongSupplier clock) {
        sClockMs = clock != null ? clock : System::currentTimeMillis;
    }

    private static long nowMs() {
        return sClockMs.getAsLong();
    }

    private static final int MAX_PROXY_TICKETS = 512;
    private static final java.security.SecureRandom PROXY_TICKET_RNG = new java.security.SecureRandom();
    private static final class ProxyTicketEntry {
        final String resourceKey;
        final long authEpoch;
        final long hardExpiresAtMs;
        volatile long expiresAtMs;

        ProxyTicketEntry(String resourceKey, long authEpoch, long expiresAtMs, long hardExpiresAtMs) {
            this.resourceKey = resourceKey;
            this.authEpoch = authEpoch;
            this.expiresAtMs = expiresAtMs;
            this.hardExpiresAtMs = hardExpiresAtMs;
        }
    }
    private static final Map<String, ProxyTicketEntry> PROXY_TICKETS = Collections.synchronizedMap(
            new LinkedHashMap<String, ProxyTicketEntry>(128, 0.75f, true) {
                @Override
                protected boolean removeEldestEntry(Map.Entry<String, ProxyTicketEntry> eldest) {
                    return size() > MAX_PROXY_TICKETS;
                }
            });

    private static final AtomicLong TOKEN_SEQ = new AtomicLong(1);
    private static final ExecutorService RANGE_WORKERS = Executors.newCachedThreadPool();

    /**
     * Returns true when {@code rawUrl} targets a cloud-drive / netdisk CDN (Quark, UC, Aliyun,
     * 115, Baidu, Tianyi, 123, PikPak, Xunlei, etc.) that benefits from multi-threaded Range
     * concurrent prefetch acceleration.
     */
    public static boolean isNetDiskAcceleratableUrl(String rawUrl) {
        if (rawUrl == null || rawUrl.trim().isEmpty()) return false;
        String low = rawUrl.trim().toLowerCase(Locale.ROOT);
        if (!(low.startsWith("http://") || low.startsWith("https://"))) return false;
        String path = low.split("[?#]", 2)[0];
        if (path.endsWith(".m3u8") || path.endsWith(".mpd")) return false;
        if (low.contains("mt=1") || low.contains("dragonfly_mt=1")) return true;
        try {
            String host = new URL(rawUrl.trim()).getHost().toLowerCase(Locale.ROOT);
            return host.contains("quark.cn")
                    || host.contains("ucweb.com")
                    || host.contains("drive.uc.cn")
                    || host.contains("aliyundrive")
                    || host.contains("alipan.com")
                    || host.contains("115cdn")
                    || host.contains("115.com")
                    || host.contains("baidupcs.com")
                    || host.contains("cloud.189.cn")
                    || host.contains("123pan")
                    || host.contains("pikpak")
                    || host.contains("xunlei.com")
                    || host.contains("ctfile.com");
        } catch (Throwable ignored) {
            return false;
        }
    }
    private static final Map<String, MediaEntry> MEDIA_MAP = Collections.synchronizedMap(
            new LinkedHashMap<String, MediaEntry>(128, 0.75f, true) {
                @Override
                protected boolean removeEldestEntry(Map.Entry<String, MediaEntry> eldest) {
                    return size() > 256;
                }
            });
    private static final Map<String, Map<String, String>> IMAGE_HEADERS = Collections.synchronizedMap(
            new LinkedHashMap<String, Map<String, String>>(256, 0.75f, true) {
                @Override
                protected boolean removeEldestEntry(Map.Entry<String, Map<String, String>> eldest) {
                    return size() > 512;
                }
            });

    public interface PushListener {
        void onPushConfig(String name, String url);
        void onPushSearch(String keyword);
        /** HIG-62: Synchronous boolean return so HTTP response reflects actual save outcome. */
        default boolean onPushCloudDrive(CloudDriveStore.Config config, boolean replaceAll) {
            return false;
        }
    }

    private static final class MediaEntry {
        final String url;
        final Map<String, String> headers;

        MediaEntry(String url, Map<String, String> headers) {
            this.url = url;
            this.headers = headers != null ? new HashMap<>(headers) : new HashMap<>();
        }
    }

    private LocalProxyServer(int port) {
        super(port);
    }

    public static synchronized void startIfNeeded(Context context) {
        if (context != null) {
            sAppContext = context.getApplicationContext();
        }
        if (sInstance != null && sInstance.isAlive()) return;
        for (int p = 9978; p <= 9999; p++) {
            try {
                LocalProxyServer srv = new LocalProxyServer(p);
                srv.start(NanoHTTPD.SOCKET_READ_TIMEOUT, false);
                sInstance = srv;
                sPort = p;
                Log.i(TAG, "Started LocalProxyServer on port " + p);
                return;
            } catch (Throwable ignored) {
            }
        }
    }

    public static void setPushListener(PushListener listener) {
        sPushListener = listener;
    }

    public static void setLanBridgeStateListener(LanBridgeStateListener listener) {
        sLanBridgeListener = listener;
    }

    /** Pure merge helper exposed for unit testing cross-entry field-intent patches (R4-HIG-05 + R6-HIG-06). */
    public static LanBridgeState mergeLanBridgePatch(
            LanBridgeState current, Boolean enabledPatch, PinPatchKind pinKind, String newPin) {
        LanBridgeState base = current != null ? current : new LanBridgeState(false, "", 0L);
        boolean nextEnabled = enabledPatch != null ? enabledPatch : base.enabled;
        String nextPin;
        if (pinKind == PinPatchKind.CLEAR) {
            nextPin = "";
        } else if (pinKind == PinPatchKind.SET) {
            nextPin = newPin != null ? newPin.trim() : "";
        } else {
            nextPin = base.pin;
        }
        long nextPinVer = (pinKind != PinPatchKind.KEEP && !nextPin.equals(base.pin))
                ? base.pinVersion + 1L
                : base.pinVersion;
        return new LanBridgeState(nextEnabled, nextPin, nextPinVer);
    }

    /** Test-only hook to exercise partial KV read failures and fail-closed authorization (R5-HIG-03). */
    public static void resetLanBridgeStateForTest(LanBridgeStorage storage) {
        synchronized (LAN_BRIDGE_LOCK) {
            sLanBridgeStorage = storage != null ? storage : DEFAULT_LAN_BRIDGE_STORAGE;
            sLanBridgePinVersion = 0L;
            sLanBridgeAuthEpoch++;
            PROXY_TICKETS.clear();
            sLanBridgeState = new LanBridgeState(false, "", 0L);
            sLanBridgeStateInitialized = false;
        }
    }

    /**
     * R5-HIG-03: Loads initial LAN bridge state from SQLite under LAN_BRIDGE_LOCK, distinguishing
     * absent keys from read errors. If EITHER `lan_bridge_enabled` OR `lan_bridge_pin` fails to
     * read, keeps `sLanBridgeStateInitialized = false` and fails closed (`enabled=false`)!
     */
    public static LanBridgeLoadResult loadLanBridgeStateResultSync() {
        synchronized (LAN_BRIDGE_LOCK) {
            return ensureLanBridgeStateLoadedLocked();
        }
    }

    /** Convenience wrapper returning the cached fail-closed snapshot. */
    public static LanBridgeState loadLanBridgeStateSync() {
        return loadLanBridgeStateResultSync().state;
    }

    public static boolean isLanBridgeStateReady() {
        return sLanBridgeStateInitialized;
    }

    /** Initializes cached state from SQLite on startup under the shared commit lock (R4-HIG-05). */
    public static void setLanBridgeConfig(boolean enabled, String pin) {
        synchronized (LAN_BRIDGE_LOCK) {
            String trimmedPin = pin != null ? pin.trim() : "";
            boolean pinChanged = !trimmedPin.equals(sLanBridgeState.pin);
            if (pinChanged) {
                sLanBridgePinVersion++;
            }
            if (!enabled || pinChanged) {
                sLanBridgeAuthEpoch++;
                PROXY_TICKETS.clear();
            }
            sLanBridgeState = new LanBridgeState(enabled, trimmedPin, sLanBridgePinVersion);
            sLanBridgeStateInitialized = true;
        }
    }

    private static LanBridgeLoadResult ensureLanBridgeStateLoadedLocked() {
        if (sLanBridgeStateInitialized) {
            return new LanBridgeLoadResult(true, sLanBridgeState);
        }
        try {
            LanBridgeStorage storage = sLanBridgeStorage;
            CoreBridge.KvReadResult enRes = storage.readKv("lan_bridge_enabled");
            CoreBridge.KvReadResult pinRes = storage.readKv("lan_bridge_pin");
            if (enRes == null || !enRes.ok || pinRes == null || !pinRes.ok) {
                // R5-HIG-03 (P0): Never mark initialized or publish enabled=true with unreadable PIN!
                sLanBridgeState = new LanBridgeState(false, "", sLanBridgePinVersion);
                sLanBridgeStateInitialized = false;
                return new LanBridgeLoadResult(false, sLanBridgeState);
            }
            boolean en = "1".equals(enRes.value) || "true".equalsIgnoreCase(enRes.value);
            String pin = pinRes.value != null ? pinRes.value.trim() : "";
            sLanBridgeState = new LanBridgeState(en, pin, sLanBridgePinVersion);
            sLanBridgeStateInitialized = true;
            return new LanBridgeLoadResult(true, sLanBridgeState);
        } catch (Throwable ignored) {
            sLanBridgeState = new LanBridgeState(false, "", sLanBridgePinVersion);
            sLanBridgeStateInitialized = false;
            return new LanBridgeLoadResult(false, sLanBridgeState);
        }
    }

    /**
     * R4-HIG-05 + R5-HIG-03 + R6-HIG-01 + R6-HIG-06: Shared serialized commit gate for BOTH Web
     * (`/action?do=bridge`) and Native (`MainActivity` Toggle / Save PIN / Clear PIN). Refuses to
     * merge or write when initial persisted state could not be read reliably; commits both keys
     * atomically in ONE SQLite batch, invalidates proxy playback tickets whenever disabled or PIN
     * rotates, increments `pinVersion` ONLY when PIN changes, and publishes ONE immutable snapshot.
     */
    public static LanBridgeCommitResult commitLanBridgePatchSync(
            Boolean enabledPatch, PinPatchKind pinKind, String newPin) {
        LanBridgeState published = null;
        LanBridgeState snapshotAfter;
        boolean ok;
        synchronized (LAN_BRIDGE_LOCK) {
            LanBridgeLoadResult loaded = ensureLanBridgeStateLoadedLocked();
            if (!loaded.ok) {
                // R5-HIG-03 (P0): Refuse to overwrite DB with partial/KEEP assumptions while storage read fails!
                return new LanBridgeCommitResult(false, sLanBridgeState);
            }
            LanBridgeState target = mergeLanBridgePatch(loaded.state, enabledPatch, pinKind, newPin);
            java.util.LinkedHashMap<String, String> batch = new java.util.LinkedHashMap<>();
            batch.put("lan_bridge_enabled", target.enabled ? "1" : "0");
            batch.put("lan_bridge_pin", target.pin);
            ok = sLanBridgeStorage.writeBatch(batch);
            if (ok) {
                boolean pinChanged = !target.pin.equals(loaded.state.pin);
                if (pinChanged) {
                    sLanBridgePinVersion = target.pinVersion;
                }
                if (!target.enabled || pinChanged) {
                    sLanBridgeAuthEpoch++;
                    PROXY_TICKETS.clear();
                }
                sLanBridgeState = target;
                sLanBridgeStateInitialized = true;
                published = target;
            }
            snapshotAfter = sLanBridgeState;
        }
        if (ok && published != null) {
            LanBridgeStateListener l = sLanBridgeListener;
            if (l != null) {
                l.onLanBridgeStateChanged(published);
            }
        }
        return new LanBridgeCommitResult(ok, snapshotAfter);
    }

    public static void commitLanBridgePatchAsync(
            final Boolean enabledPatch,
            final PinPatchKind pinKind,
            final String newPin,
            final LanBridgeCommitCallback callback) {
        LAN_BRIDGE_COMMIT_EXECUTOR.execute(() -> {
            LanBridgeCommitResult res = commitLanBridgePatchSync(enabledPatch, pinKind, newPin);
            if (callback != null) {
                callback.onComplete(res);
            }
        });
    }

    public static LanBridgeState getLanBridgeState() {
        return sLanBridgeState;
    }

    public static boolean isLanBridgeEnabled() {
        return sLanBridgeState.enabled;
    }

    public static String getLanBridgePin() {
        return sLanBridgeState.pin;
    }

    public static String getLanT4Url(Context context) {
        return getLanBaseUrl(context) + "/t4";
    }

    public static boolean isBridgeAuthorizedForTest(boolean localOnly, Map<String, String> params, Map<String, String> headers) {
        return isBridgeAuthorized(localOnly, params, headers);
    }

    /**
     * R6-HIG-01 (P0): Canonicalizes decoded `/proxy` query parameters (excluding auth/ticket keys)
     * into a deterministic resource identity string so a playback ticket issued for resource A can
     * NEVER authorize a different resource B.
     */
    public static String normalizeProxyResourceKey(Map<String, String> params) {
        if (params == null || params.isEmpty()) return "";
        java.util.TreeMap<String, String> sorted = new java.util.TreeMap<>();
        for (Map.Entry<String, String> e : params.entrySet()) {
            String k = e.getKey();
            if (k == null || k.isEmpty()) continue;
            if ("pt".equalsIgnoreCase(k)
                    || "pin".equalsIgnoreCase(k)
                    || "x-bridge-pin".equalsIgnoreCase(k)) {
                continue;
            }
            sorted.put(k, e.getValue() != null ? e.getValue() : "");
        }
        StringBuilder sb = new StringBuilder();
        for (Map.Entry<String, String> e : sorted.entrySet()) {
            if (sb.length() > 0) sb.append('\0');
            sb.append(e.getKey()).append('=').append(e.getValue());
        }
        return sb.toString();
    }

    private static Map<String, String> parseRawQueryToParams(String rawQuery) {
        Map<String, String> out = new HashMap<>();
        if (rawQuery == null || rawQuery.isEmpty()) return out;
        String normalized = rawQuery
                .replace("\\u0026", "&")
                .replace("\\u003d", "=")
                .replace("\\/", "/");
        String[] parts = normalized.split("&");
        for (String part : parts) {
            if (part.isEmpty()) continue;
            int eq = part.indexOf('=');
            String rawK = eq >= 0 ? part.substring(0, eq) : part;
            String rawV = eq >= 0 ? part.substring(eq + 1) : "";
            try {
                String k = java.net.URLDecoder.decode(rawK, "UTF-8");
                String v = java.net.URLDecoder.decode(rawV, "UTF-8");
                out.put(k, v);
            } catch (Throwable ignored) {
                out.put(rawK, rawV);
            }
        }
        return out;
    }

    /**
     * R6-HIG-01 (P0): Issues a short-lived, resource-scoped playback ticket bound to the current
     * bridge auth epoch & normalized proxy resource query. Returns null when bridge is disabled.
     */
    public static String issueProxyPlaybackTicket(String rawQuery) {
        long epoch;
        synchronized (LAN_BRIDGE_LOCK) {
            if (!sLanBridgeStateInitialized || !sLanBridgeState.enabled) {
                return null;
            }
            epoch = sLanBridgeAuthEpoch;
        }
        String resourceKey = normalizeProxyResourceKey(parseRawQueryToParams(rawQuery));
        byte[] rnd = new byte[16];
        PROXY_TICKET_RNG.nextBytes(rnd);
        StringBuilder hex = new StringBuilder(32);
        for (byte b : rnd) {
            hex.append(String.format(Locale.US, "%02x", b & 0xff));
        }
        String token = hex.toString();
        long now = nowMs();
        PROXY_TICKETS.put(
                token,
                new ProxyTicketEntry(
                        resourceKey,
                        epoch,
                        now + PROXY_TICKET_TTL_MS,
                        now + PROXY_TICKET_MAX_LIFETIME_MS));
        return token;
    }

    /**
     * R6-HIG-01 + R8-HIG-05: Checks a resource-scoped `/proxy` playback ticket:
     * - Returns `VALID` and slides its 15-minute idle window (up to the 4-hour hard ceiling) while
     *   the bridge auth epoch is unchanged and the resource matches;
     * - Returns `EXPIRED` when the ticket timed out while the bridge auth epoch is STILL active
     *   (allowing paired clients to trigger a single bounded re-resolve without leaking PIN);
     * - Returns `INVALID` immediately on bridge disable, PIN rotation, or resource mismatch!
     */
    public static ProxyTicketCheck checkProxyTicket(Map<String, String> params) {
        if (params == null) return ProxyTicketCheck.INVALID;
        String token = params.get("pt");
        if (token == null || token.trim().isEmpty()) return ProxyTicketCheck.INVALID;
        long currentEpoch;
        synchronized (LAN_BRIDGE_LOCK) {
            if (!sLanBridgeStateInitialized || !sLanBridgeState.enabled) {
                return ProxyTicketCheck.INVALID;
            }
            currentEpoch = sLanBridgeAuthEpoch;
        }
        String trimmedToken = token.trim();
        ProxyTicketEntry entry = PROXY_TICKETS.get(trimmedToken);
        if (entry == null) return ProxyTicketCheck.INVALID;
        if (entry.authEpoch != currentEpoch) {
            PROXY_TICKETS.remove(trimmedToken);
            return ProxyTicketCheck.INVALID;
        }
        String reqKey = normalizeProxyResourceKey(params);
        if (!entry.resourceKey.equals(reqKey)) {
            return ProxyTicketCheck.INVALID;
        }
        long now = nowMs();
        if (now > entry.expiresAtMs || now > entry.hardExpiresAtMs) {
            PROXY_TICKETS.remove(trimmedToken);
            return ProxyTicketCheck.EXPIRED;
        }
        entry.expiresAtMs = Math.min(now + PROXY_TICKET_TTL_MS, entry.hardExpiresAtMs);
        return ProxyTicketCheck.VALID;
    }

    /**
     * R6-HIG-01 (P0): Validates a short-lived resource-scoped `/proxy` playback ticket without
     * requiring `X-Bridge-Pin` on media requests. Invalidates immediately on bridge disable or PIN rotation.
     */
    public static boolean isProxyTicketAuthorized(Map<String, String> params) {
        return checkProxyTicket(params) == ProxyTicketCheck.VALID;
    }

    /**
     * R6-HIG-01 (P0): Rewrites loopback `/proxy` & `proxy://` URLs inside an authenticated `/t4`
     * response JSON into `lanBaseUrl + "/proxy?..."` AND appends a short-lived, resource-scoped
     * `&pt=<ticket>` ONLY for this paired bridge's own `/proxy` URLs (never for foreign media URLs!).
     */
    public static String rewriteLanProxyUrlsWithTickets(String rawJson, String lanBaseUrl) {
        if (rawJson == null || rawJson.isEmpty() || lanBaseUrl == null || lanBaseUrl.isEmpty()) {
            return rawJson;
        }
        String localPrefix = getBaseUrl() + "/proxy";
        String lanPrefix = lanBaseUrl + "/proxy";
        String rewritten = rawJson
                .replace(localPrefix.replace("/", "\\/"), lanPrefix)
                .replace(localPrefix, lanPrefix)
                .replace(lanPrefix.replace("/", "\\/"), lanPrefix)
                .replace("proxy:\\/\\/", lanPrefix + "?")
                .replace("proxy://", lanPrefix + "?");
        boolean isLoopbackLan = lanBaseUrl.equals(getBaseUrl());
        if (isLoopbackLan) {
            return rewritten;
        }
        synchronized (LAN_BRIDGE_LOCK) {
            if (!sLanBridgeStateInitialized || !sLanBridgeState.enabled || sLanBridgeState.pin.isEmpty()) {
                return rewritten;
            }
        }
        String marker = lanPrefix + "?";
        StringBuilder out = new StringBuilder(rewritten.length() + 128);
        int cursor = 0;
        while (cursor < rewritten.length()) {
            int idx = rewritten.indexOf(marker, cursor);
            if (idx < 0) {
                out.append(rewritten, cursor, rewritten.length());
                break;
            }
            out.append(rewritten, cursor, idx);
            int queryStart = idx + marker.length();
            int end = queryStart;
            while (end < rewritten.length()) {
                char ch = rewritten.charAt(end);
                if (ch == '"' || ch == '\'' || ch == '\\' || ch == ' ' || ch == '\r'
                        || ch == '\n' || ch == '\t' || ch == '#' || ch == '$' || ch == '<' || ch == '>') {
                    if (ch == '\\' && end + 6 <= rewritten.length()
                            && (rewritten.startsWith("\\u0026", end)
                                    || rewritten.startsWith("\\u003d", end))) {
                        end += 6;
                        continue;
                    }
                    if (ch == '\\' && end + 2 <= rewritten.length()
                            && rewritten.startsWith("\\/", end)) {
                        end += 2;
                        continue;
                    }
                    break;
                }
                end++;
            }
            String rawQuery = rewritten.substring(queryStart, end);
            // R7-HIG-03: Inspect decoded parameter keys strictly for exact `"pt"` (NEVER substring
            // `.contains("pt=")` which falsely matched keys like `opt=`!) and replace any stale/expired `pt`.
            Map<String, String> parsedParams = parseRawQueryToParams(rawQuery);
            if (parsedParams.containsKey("pt") && isProxyTicketAuthorized(parsedParams)) {
                out.append(marker).append(rawQuery);
            } else {
                String cleanedQuery = stripExactQueryParam(rawQuery, "pt");
                String ticket = issueProxyPlaybackTicket(cleanedQuery);
                out.append(marker).append(cleanedQuery);
                if (ticket != null) {
                    if (!cleanedQuery.isEmpty()
                            && !cleanedQuery.endsWith("&")
                            && !cleanedQuery.endsWith("\\u0026")) {
                        out.append('&');
                    }
                    out.append("pt=").append(ticket);
                }
            }
            cursor = end;
        }
        return out.toString();
    }

    /** Removes ONLY query segments whose exact URL-decoded parameter name equals `targetKey` (R7-HIG-03). */
    private static String stripExactQueryParam(String rawQuery, String targetKey) {
        if (rawQuery == null || rawQuery.isEmpty()) return "";
        String normalized = rawQuery
                .replace("\\u0026", "&")
                .replace("\\u003d", "=");
        String[] parts = normalized.split("&", -1);
        StringBuilder sb = new StringBuilder(rawQuery.length());
        for (String part : parts) {
            if (part.isEmpty()) continue;
            int eq = part.indexOf('=');
            String rawK = eq >= 0 ? part.substring(0, eq) : part;
            String decodedK = rawK;
            try {
                decodedK = java.net.URLDecoder.decode(rawK, "UTF-8");
            } catch (Throwable ignored) {
            }
            if (targetKey.equals(decodedK)) {
                continue;
            }
            if (sb.length() > 0) sb.append('&');
            sb.append(part);
        }
        return sb.toString();
    }

    private static boolean isBridgeAuthorized(boolean localOnly, Map<String, String> params, Map<String, String> headers) {
        if (localOnly) return true;
        // R5-HIG-03 (P0): Fail closed whenever persisted bridge state/PIN has not been reliably loaded!
        if (!sLanBridgeStateInitialized) {
            LanBridgeLoadResult loaded = loadLanBridgeStateResultSync();
            if (!loaded.ok || !sLanBridgeStateInitialized) {
                return false;
            }
        }
        LanBridgeState st = sLanBridgeState;
        if (!st.enabled) return false;
        String expected = st.pin;
        if (expected == null || expected.isEmpty()) return true;
        String provided = params != null ? params.get("pin") : null;
        if ((provided == null || provided.isEmpty()) && headers != null) {
            provided = headers.get("x-bridge-pin");
        }
        return expected.equals(provided != null ? provided.trim() : "");
    }

    /**
     * R4-HIG-05: Extracts an optional `enabled` patch from Web `/action?do=bridge` params so an
     * older open Web page that only changed PIN (leaving the checkbox untouched relative to
     * `orig_enabled`) submits `enabledPatch = null` instead of overwriting a newer Native toggle!
     */
    public static Boolean resolveWebBridgeEnabledPatch(Map<String, String> params) {
        if (params == null) return null;
        if (params.containsKey("enabled_patch")) {
            String ep = trimOrEmpty(params.get("enabled_patch"));
            if ("1".equals(ep) || "on".equalsIgnoreCase(ep) || "true".equalsIgnoreCase(ep)) {
                return Boolean.TRUE;
            }
            if ("0".equals(ep) || "off".equalsIgnoreCase(ep) || "false".equalsIgnoreCase(ep)) {
                return Boolean.FALSE;
            }
            return null;
        }
        boolean submittedEnabled = "1".equals(params.get("enabled"))
                || "on".equalsIgnoreCase(params.get("enabled"));
        if (params.containsKey("orig_enabled")) {
            boolean origEnabled = "1".equals(params.get("orig_enabled"))
                    || "on".equalsIgnoreCase(params.get("orig_enabled"));
            return submittedEnabled != origEnabled ? Boolean.valueOf(submittedEnabled) : null;
        }
        return params.containsKey("enabled") ? Boolean.valueOf(submittedEnabled) : null;
    }

    public static int getPort() {
        return sPort;
    }

    public static String getBaseUrl() {
        return "http://127.0.0.1:" + sPort;
    }

    public static String getProxyUrl() {
        return getBaseUrl() + "/proxy";
    }

    public static String normalizeProxyScheme(String rawUrl) {
        if (rawUrl == null) return "";
        String t = rawUrl.trim();
        if (t.startsWith("proxy://")) {
            return getProxyUrl() + "?" + t.substring("proxy://".length());
        }
        return t;
    }

    public static String getLanBaseUrl(Context context) {
        String ip = detectLanIp(context);
        return "http://" + ip + ":" + sPort;
    }

    public static String getLanProxyUrl() {
        return "http://" + detectLanIp(null) + ":" + sPort + "/proxy";
    }

    /**
     * Registers a media URL + custom headers for `/media` proxying (useful for M3U8 with
     * fake PNG-header TS segments or streams needing custom headers in system MediaPlayer).
     */
    public static String registerMedia(String url, Map<String, String> headers) {
        String token = "m" + TOKEN_SEQ.getAndIncrement();
        MEDIA_MAP.put(token, new MediaEntry(url, headers));
        String ext = url.toLowerCase(Locale.ROOT).contains(".m3u8") ? "index.m3u8" : "media.mp4";
        return getBaseUrl() + "/media/" + token + "/" + ext;
    }

    public static String imageProxyUrl(String rawUrl) {
        return imageProxyUrl(rawUrl, null);
    }

    public static String imageProxyUrl(String rawUrl, Map<String, String> extraHeaders) {
        if (rawUrl == null || rawUrl.trim().isEmpty()) return "";
        String t = rawUrl.trim();
        if (!(t.startsWith("http://") || t.startsWith("https://")) || t.startsWith(getBaseUrl())) {
            return t;
        }
        if (extraHeaders != null && !extraHeaders.isEmpty()) {
            IMAGE_HEADERS.put(t, new HashMap<>(extraHeaders));
        }
        String enc = b64UrlEncode(t);
        return getBaseUrl() + "/img?u=" + enc;
    }

    public static boolean isLoopbackRemoteIp(String ip) {
        if (ip == null || ip.isEmpty()) return false;
        return "127.0.0.1".equals(ip)
                || "::1".equals(ip)
                || "0:0:0:0:0:0:0:1".equals(ip)
                || "::ffff:127.0.0.1".equalsIgnoreCase(ip);
    }

    @Override
    public Response serve(IHTTPSession session) {
        String uri = session.getUri();
        Map<String, String> params = new HashMap<>(session.getParms());
        Map<String, String> headers = session.getHeaders();
        String remoteIp = session.getRemoteIpAddress();
        if ((remoteIp == null || remoteIp.isEmpty()) && headers != null) {
            remoteIp = headers.get("remote-addr");
        }
        boolean localOnly = isLoopbackRemoteIp(remoteIp);
        try {
            if ("/health".equals(uri)) {
                return newFixedLengthResponse(Response.Status.OK, "text/plain", "ok");
            }
            if ("/t4".equals(uri) || "/t4/sites".equals(uri)) {
                if (!isBridgeAuthorized(localOnly, params, headers)) {
                    return newFixedLengthResponse(Response.Status.FORBIDDEN, "application/json; charset=utf-8",
                            "{\"error\":\"LAN Spider Bridge disabled or invalid PIN\"}");
                }
                return serveLanT4Bridge(uri, params, localOnly);
            }
            if ("/proxy".equals(uri)) {
                if (!localOnly && !isBridgeAuthorized(false, params, headers)) {
                    ProxyTicketCheck ticketStatus = checkProxyTicket(params);
                    if (ticketStatus == ProxyTicketCheck.EXPIRED) {
                        Response expiredResp = newFixedLengthResponse(
                                Response.Status.UNAUTHORIZED, "text/plain", "proxy ticket expired");
                        expiredResp.addHeader("X-Dragonfly-Ticket-Expired", "1");
                        return expiredResp;
                    }
                    if (ticketStatus != ProxyTicketCheck.VALID) {
                        return newFixedLengthResponse(Response.Status.FORBIDDEN, "text/plain", "loopback only");
                    }
                }
                return serveJarProxy(params, headers);
            }
            if (uri.startsWith("/file/")) {
                if (!localOnly || (headers != null && (headers.containsKey("origin") || headers.containsKey("sec-fetch-site")))) {
                    return newFixedLengthResponse(Response.Status.FORBIDDEN, "text/plain", "loopback only");
                }
                return serveLocalFile(uri.substring("/file/".length()));
            }
            if (uri.startsWith("/media/")) {
                if (!localOnly) return newFixedLengthResponse(Response.Status.FORBIDDEN, "text/plain", "loopback only");
                return serveMedia(uri, headers);
            }
            if ("/seg".equals(uri)) {
                if (!localOnly) return newFixedLengthResponse(Response.Status.FORBIDDEN, "text/plain", "loopback only");
                return serveSegment(params, headers);
            }
            if ("/img".equals(uri)) {
                if (!localOnly) return newFixedLengthResponse(Response.Status.FORBIDDEN, "text/plain", "loopback only");
                return serveImage(params);
            }
            if ("/action".equals(uri)) {
                return serveLanAction(session, params);
            }
            if ("/".equals(uri) || "/push".equals(uri)) {
                return serveLanPushHtml();
            }
            return newFixedLengthResponse(Response.Status.NOT_FOUND, "text/plain", "not found");
        } catch (Throwable t) {
            Log.w(TAG, "Proxy error for " + uri + ": " + t.getMessage());
            return newFixedLengthResponse(Response.Status.INTERNAL_ERROR, "text/plain", String.valueOf(t.getMessage()));
        }
    }

    private Response serveLanT4Bridge(String uri, Map<String, String> params, boolean localOnly) throws Exception {
        Context ctx = sAppContext;
        if (ctx == null) {
            return newFixedLengthResponse(Response.Status.INTERNAL_ERROR, "application/json; charset=utf-8",
                    "{\"error\":\"Android context not ready\"}");
        }
        if ("/t4/sites".equals(uri)) {
            params.remove("site");
        }
        String lanBase = localOnly ? getBaseUrl() : getLanBaseUrl(ctx);
        String json = HybridSpiderService.get().executeT4BridgeSync(ctx, params, lanBase);
        Response r = newFixedLengthResponse(Response.Status.OK, "application/json; charset=utf-8", json);
        r.addHeader("Cache-Control", "no-store");
        return r;
    }

    @SuppressWarnings("unchecked")
    private Response serveJarProxy(Map<String, String> params, Map<String, String> reqHeaders) {
        // R5-HIG-01 + R6-HIG-01: Strip bridge pairing credentials & playback tickets before third-party JAR code!
        params.remove("pt");
        params.remove("pin");
        params.remove("x-bridge-pin");
        params.remove("X-Bridge-Pin");
        if (reqHeaders != null) {
            for (Map.Entry<String, String> h : reqHeaders.entrySet()) {
                if (h.getKey() != null && h.getValue() != null
                        && !"x-bridge-pin".equalsIgnoreCase(h.getKey())
                        && !params.containsKey(h.getKey())) {
                    params.put(h.getKey(), h.getValue());
                }
            }
            // Compatibility: many TVBox / 玩偶哥哥 / 夸克 JAR spiders read capitalized `Range` or `User-Agent`
            String range = reqHeaders.get("range");
            if (range != null && !range.isEmpty() && !params.containsKey("Range")) {
                params.put("Range", range);
            }
            String ua = reqHeaders.get("user-agent");
            if (ua != null && !ua.isEmpty() && !params.containsKey("User-Agent")) {
                params.put("User-Agent", ua);
            }
        }
        Object[] rs = JarLoader.get().proxyInvoke(params);
        if (rs == null || rs.length < 3) {
            return newFixedLengthResponse(Response.Status.NOT_FOUND, "text/plain", "proxy empty");
        }
        int code = (rs[0] instanceof Number) ? ((Number) rs[0]).intValue() : 200;
        String mime = rs[1] != null ? rs[1].toString() : "application/octet-stream";
        Response.Status status = Response.Status.lookup(code);
        if (status == null) status = Response.Status.OK;

        long explicitContentLen = -1L;
        Map<Object, Object> respHdrs = (rs.length >= 4 && rs[3] instanceof Map)
                ? (Map<Object, Object>) rs[3] : null;
        if (respHdrs != null) {
            for (Map.Entry<Object, Object> e : respHdrs.entrySet()) {
                if (e.getKey() != null && e.getValue() != null
                        && "content-length".equalsIgnoreCase(e.getKey().toString())) {
                    try {
                        explicitContentLen = Long.parseLong(e.getValue().toString().trim());
                    } catch (NumberFormatException ignored) {
                    }
                }
            }
        }

        Response resp;
        if (rs[2] instanceof InputStream) {
            InputStream buffered = new BufferedInputStream((InputStream) rs[2], 128 * 1024);
            if (explicitContentLen >= 0L) {
                resp = newFixedLengthResponse(status, mime, buffered, explicitContentLen);
            } else {
                resp = newChunkedResponse(status, mime, buffered);
            }
        } else if (rs[2] instanceof byte[]) {
            byte[] b = (byte[]) rs[2];
            resp = newFixedLengthResponse(status, mime, new ByteArrayInputStream(b), b.length);
        } else {
            String body = rs[2] != null ? rs[2].toString() : "";
            resp = newFixedLengthResponse(status, mime, body);
        }
        if (respHdrs != null) {
            for (Map.Entry<Object, Object> e : respHdrs.entrySet()) {
                if (e.getKey() != null && e.getValue() != null
                        && !"content-length".equalsIgnoreCase(e.getKey().toString())) {
                    resp.addHeader(e.getKey().toString(), e.getValue().toString());
                }
            }
        }
        resp.addHeader("Access-Control-Allow-Origin", "*");
        return resp;
    }

    private static long[] parseByteRangeHeader(String range) {
        if (range == null || range.trim().isEmpty()) return new long[]{0L, -1L};
        String t = range.trim();
        if (!t.regionMatches(true, 0, "bytes=", 0, 6)) return null;
        String spec = t.substring(6).trim();
        if (spec.contains(",")) return null;
        int dash = spec.indexOf('-');
        if (dash < 0) return null;
        try {
            long start = Long.parseLong(spec.substring(0, dash).trim());
            String endStr = spec.substring(dash + 1).trim();
            long end = endStr.isEmpty() ? -1L : Long.parseLong(endStr);
            if (start < 0L || (end >= 0L && end < start)) return null;
            return new long[]{start, end};
        } catch (NumberFormatException ignored) {
            return null;
        }
    }

    /**
     * Strictly parses `Content-Range: bytes <start>-<end>/<total>` (B01).
     * Returns `long[]{start, end, total}` or `null` if malformed / `*` / out of bounds.
     */
    public static long[] parseContentRangeStrict(String cr) {
        if (cr == null) return null;
        String t = cr.trim();
        if (!t.regionMatches(true, 0, "bytes ", 0, 6)) return null;
        String rest = t.substring(6).trim();
        int slash = rest.indexOf('/');
        if (slash <= 0 || slash + 1 >= rest.length()) return null;
        String rangePart = rest.substring(0, slash).trim();
        String totalPart = rest.substring(slash + 1).trim();
        int dash = rangePart.indexOf('-');
        if (dash <= 0 || dash + 1 >= rangePart.length()) return null;
        try {
            long start = Long.parseLong(rangePart.substring(0, dash).trim());
            long end = Long.parseLong(rangePart.substring(dash + 1).trim());
            long total = Long.parseLong(totalPart);
            if (start < 0L || end < start || end >= total) return null;
            return new long[]{start, end, total};
        } catch (NumberFormatException ignored) {
            return null;
        }
    }

    /**
     * Reads an exact, strictly bounded byte slice from an OkHttp response body (B01).
     * Rejects Content-Length mismatches, oversized bodies (preventing OOM if an upstream ignores
     * `Range` and sends a multi-GB file), and premature truncated reads.
     */
    public static byte[] readBoundedExactChunk(okhttp3.ResponseBody body, int expectedLen) throws IOException {
        if (body == null || expectedLen <= 0) {
            throw new IOException("empty or invalid range chunk body");
        }
        long cl = body.contentLength();
        if (cl >= 0L && cl != expectedLen) {
            throw new IOException("range chunk Content-Length mismatch: expected " + expectedLen + ", got " + cl);
        }
        byte[] out = new byte[expectedLen];
        int totalRead = 0;
        java.io.InputStream in = body.byteStream();
        while (totalRead < expectedLen) {
            int n = in.read(out, totalRead, expectedLen - totalRead);
            if (n < 0) {
                throw new IOException("short range chunk: expected " + expectedLen + " bytes, got " + totalRead);
            }
            totalRead += n;
        }
        // Reject any extra trailing byte (upstream sent more than the requested interval).
        if (in.read() != -1) {
            throw new IOException("oversized range chunk: exceeded expected " + expectedLen + " bytes");
        }
        return out;
    }

    /**
     * Sliding-window multi-threaded HTTP Range InputStream (4 concurrent OkHttp workers, 1 MiB chunks,
     * 6-chunk prefetch buffer) multiplying single-connection-throttled NetDisk CDN speeds 3-6x.
     * Cancels every in-flight OkHttp Call immediately on {@link #close()} for instant seeking.
     */
    private static final class MultiThreadRangeInputStream extends InputStream {
        private static final int CHUNK_SIZE = 1024 * 1024;
        private static final int MAX_PREFETCH = 6;

        private final String url;
        private final Map<String, String> headers;
        private final long endByte;
        private final long expectedTotalSize;
        private long nextOffset;
        private byte[] curBuf;
        private int curPos;
        private final ArrayDeque<Future<byte[]>> queue = new ArrayDeque<>(MAX_PREFETCH);
        private final Set<Call> activeCalls = Collections.newSetFromMap(new ConcurrentHashMap<>());
        private final AtomicBoolean closed = new AtomicBoolean(false);

        MultiThreadRangeInputStream(
                String url,
                Map<String, String> headers,
                byte[] firstChunk,
                long startByte,
                long endByte,
                long expectedTotalSize) {
            this.url = url;
            this.headers = headers;
            this.endByte = endByte;
            this.expectedTotalSize = expectedTotalSize;
            this.curBuf = firstChunk != null ? firstChunk : new byte[0];
            this.curPos = 0;
            this.nextOffset = startByte + this.curBuf.length;
            fillPrefetch();
        }

        private void fillPrefetch() {
            while (!closed.get() && queue.size() < MAX_PREFETCH && nextOffset <= endByte) {
                final long s = nextOffset;
                final long e = Math.min(endByte, s + CHUNK_SIZE - 1L);
                nextOffset = e + 1L;
                queue.addLast(RANGE_WORKERS.submit(() -> fetchRangeChunk(s, e)));
            }
        }

        private byte[] fetchRangeChunk(long start, long end) throws IOException {
            long expectedLong = end - start + 1L;
            if (expectedLong <= 0L || expectedLong > CHUNK_SIZE) {
                throw new IOException("invalid range chunk span: " + expectedLong);
            }
            int expectedLen = (int) expectedLong;
            IOException lastErr = null;
            for (int attempt = 0; attempt < 2; attempt++) {
                if (closed.get()) throw new IOException("closed");
                Request.Builder rb = new Request.Builder().url(url);
                boolean hasUa = false;
                for (Map.Entry<String, String> e : headers.entrySet()) {
                    if ("user-agent".equalsIgnoreCase(e.getKey())) hasUa = true;
                    rb.header(e.getKey(), e.getValue());
                }
                if (!hasUa) rb.header("User-Agent", HttpClients.TVBOX_UA);
                rb.header("Range", "bytes=" + start + "-" + end);
                Call call = HttpClients.media().newCall(rb.build());
                activeCalls.add(call);
                if (closed.get()) {
                    call.cancel();
                    activeCalls.remove(call);
                    throw new IOException("closed");
                }
                try (okhttp3.Response resp = call.execute()) {
                    // B01: Strictly require HTTP 206 + exact Content-Range interval + stable total + exact bounded body!
                    if (resp.code() != 206 || resp.body() == null) {
                        lastErr = new IOException("range chunk rejected non-206 HTTP " + resp.code());
                        continue;
                    }
                    long[] cr = parseContentRangeStrict(resp.header("Content-Range"));
                    if (cr == null || cr[0] != start || cr[1] != end || cr[2] != expectedTotalSize) {
                        lastErr = new IOException("unexpected Content-Range '" + resp.header("Content-Range")
                                + "' for bytes=" + start + "-" + end + "/" + expectedTotalSize);
                        continue;
                    }
                    return readBoundedExactChunk(resp.body(), expectedLen);
                } catch (IOException ex) {
                    lastErr = ex;
                } finally {
                    activeCalls.remove(call);
                }
            }
            throw lastErr != null ? lastErr : new IOException("range chunk failed");
        }

        private boolean ensureBuffer() throws IOException {
            while (curPos >= curBuf.length) {
                if (closed.get()) return false;
                Future<byte[]> next = queue.pollFirst();
                if (next == null) return false;
                fillPrefetch();
                try {
                    curBuf = next.get();
                    curPos = 0;
                } catch (Throwable t) {
                    close();
                    if (closed.get() && t instanceof java.util.concurrent.CancellationException) return false;
                    throw new IOException("NetDisk range chunk failed: " + t.getMessage(), t);
                }
            }
            return true;
        }

        @Override
        public int read() throws IOException {
            if (!ensureBuffer()) return -1;
            return curBuf[curPos++] & 0xFF;
        }

        @Override
        public int read(byte[] b, int off, int len) throws IOException {
            if (len <= 0) return 0;
            if (!ensureBuffer()) return -1;
            int avail = curBuf.length - curPos;
            int take = Math.min(avail, len);
            System.arraycopy(curBuf, curPos, b, off, take);
            curPos += take;
            return take;
        }

        @Override
        public void close() {
            if (closed.compareAndSet(false, true)) {
                for (Call c : activeCalls) {
                    try {
                        c.cancel();
                    } catch (Throwable ignored) {
                    }
                }
                activeCalls.clear();
                while (!queue.isEmpty()) {
                    Future<byte[]> f = queue.pollFirst();
                    if (f != null) f.cancel(true);
                }
            }
        }
    }

    private Response tryServeNetDiskMultiThread(MediaEntry entry, String clientRange) {
        long[] parsedRange = parseByteRangeHeader(clientRange);
        if (parsedRange == null) return null;
        long reqStart = parsedRange[0];
        long reqEndOpt = parsedRange[1];
        // Skip tiny probes (e.g. bytes=0-1)
        if (reqEndOpt >= 0L && (reqEndOpt - reqStart) < 512L) return null;

        long firstChunkEnd = (reqEndOpt >= 0L)
                ? Math.min(reqEndOpt, reqStart + 512L * 1024L - 1L)
                : (reqStart + 512L * 1024L - 1L);

        Request.Builder rb = new Request.Builder().url(entry.url);
        boolean hasUa = false;
        for (Map.Entry<String, String> e : entry.headers.entrySet()) {
            if ("user-agent".equalsIgnoreCase(e.getKey())) hasUa = true;
            rb.header(e.getKey(), e.getValue());
        }
        if (!hasUa) rb.header("User-Agent", HttpClients.TVBOX_UA);
        rb.header("Range", "bytes=" + reqStart + "-" + firstChunkEnd);

        try (okhttp3.Response first = HttpClients.media().newCall(rb.build()).execute()) {
            if (first.code() != 206 || first.body() == null) return null;
            String ct = first.header("Content-Type", "application/octet-stream");
            if (ct != null && ct.toLowerCase(Locale.ROOT).contains("mpegurl")) return null;
            long[] probeCr = parseContentRangeStrict(first.header("Content-Range"));
            if (probeCr == null) return null;
            long totalSize = probeCr[2];
            if (totalSize < 2L * 1024L * 1024L || reqStart >= totalSize) return null;
            long expectedFirstEnd = Math.min(firstChunkEnd, totalSize - 1L);
            if (probeCr[0] != reqStart || probeCr[1] != expectedFirstEnd) return null;
            long expectedFirstLenLong = expectedFirstEnd - reqStart + 1L;
            if (expectedFirstLenLong <= 0L || expectedFirstLenLong > 512L * 1024L) return null;

            byte[] firstBytes = readBoundedExactChunk(first.body(), (int) expectedFirstLenLong);
            String finalUrl = first.request().url().toString();
            long effectiveEnd = (reqEndOpt >= 0L)
                    ? Math.min(reqEndOpt, totalSize - 1L)
                    : (totalSize - 1L);
            long contentLen = effectiveEnd - reqStart + 1L;
            MultiThreadRangeInputStream mtStream = new MultiThreadRangeInputStream(
                    finalUrl, entry.headers, firstBytes, reqStart, effectiveEnd, totalSize);
            boolean hasClientRange = clientRange != null && !clientRange.trim().isEmpty();
            Response.Status st = hasClientRange ? Response.Status.PARTIAL_CONTENT : Response.Status.OK;
            Response r = newFixedLengthResponse(st, ct, mtStream, contentLen);
            if (hasClientRange) {
                r.addHeader("Content-Range", "bytes " + reqStart + "-" + effectiveEnd + "/" + totalSize);
            }
            r.addHeader("Accept-Ranges", "bytes");
            r.addHeader("Access-Control-Allow-Origin", "*");
            return r;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private Response serveMedia(String uri, Map<String, String> reqHeaders) throws Exception {
        String rest = uri.substring("/media/".length());
        String token = rest.contains("/") ? rest.substring(0, rest.indexOf('/')) : rest;
        MediaEntry entry = MEDIA_MAP.get(token);
        if (entry == null) {
            return newFixedLengthResponse(Response.Status.NOT_FOUND, "text/plain", "unknown token");
        }
        String range = reqHeaders.get("range");
        if (isNetDiskAcceleratableUrl(entry.url)) {
            Response mtResp = tryServeNetDiskMultiThread(entry, range);
            if (mtResp != null) return mtResp;
        }
        Request.Builder rb = new Request.Builder().url(entry.url);
        boolean hasUa = false;
        for (Map.Entry<String, String> e : entry.headers.entrySet()) {
            if ("user-agent".equalsIgnoreCase(e.getKey())) hasUa = true;
            rb.header(e.getKey(), e.getValue());
        }
        if (!hasUa) rb.header("User-Agent", HttpClients.TVBOX_UA);
        if (range != null && !range.isEmpty()) rb.header("Range", range);

        okhttp3.Response up = HttpClients.media().newCall(rb.build()).execute();
        ResponseBody body = up.body();
        if (!up.isSuccessful() || body == null) {
            up.close();
            return newFixedLengthResponse(Response.Status.INTERNAL_ERROR, "text/plain", "HTTP " + up.code());
        }
        String ct = up.header("Content-Type", "application/octet-stream");
        String finalUrl = up.request().url().toString();
        long contentLen = body.contentLength();
        if (((ct != null && ct.toLowerCase(Locale.ROOT).contains("mpegurl"))
                || finalUrl.toLowerCase(Locale.ROOT).contains(".m3u8"))
                && contentLen <= 8L * 1024L * 1024L) {
            byte[] rawBytes = body.bytes();
            up.close();
            String head = new String(rawBytes, 0, Math.min(rawBytes.length, 64), StandardCharsets.UTF_8);
            if (head.startsWith("\uFEFF")) head = head.substring(1);
            if (head.trim().startsWith("#EXTM3U")) {
                String raw = new String(rawBytes, StandardCharsets.UTF_8);
                if (raw.startsWith("\uFEFF")) raw = raw.substring(1);
                String rewritten = rewriteM3u8(raw, finalUrl, token);
                Response r = newFixedLengthResponse(Response.Status.OK, "application/vnd.apple.mpegurl", rewritten);
                r.addHeader("Cache-Control", "no-cache");
                return r;
            }
            byte[] cleaned = stripFakeImageTsPrefix(rawBytes);
            String mime = cleaned.length != rawBytes.length ? "video/mp2t" : (ct != null ? ct : "application/octet-stream");
            return newFixedLengthResponse(Response.Status.OK, mime, new ByteArrayInputStream(cleaned), cleaned.length);
        }
        Response.Status st = up.code() == 206 ? Response.Status.PARTIAL_CONTENT : Response.Status.OK;
        Response r = contentLen >= 0
                ? newFixedLengthResponse(st, ct, body.byteStream(), contentLen)
                : newChunkedResponse(st, ct, body.byteStream());
        String cr = up.header("Content-Range");
        if (cr != null) r.addHeader("Content-Range", cr);
        r.addHeader("Accept-Ranges", "bytes");
        return r;
    }

    private Response serveSegment(Map<String, String> params, Map<String, String> reqHeaders) throws Exception {
        String token = params.get("t");
        String encUrl = params.get("u");
        if (encUrl == null) return newFixedLengthResponse(Response.Status.BAD_REQUEST, "text/plain", "missing u");
        MediaEntry entry = token != null ? MEDIA_MAP.get(token) : null;
        if (entry == null) {
            return newFixedLengthResponse(Response.Status.FORBIDDEN, "text/plain", "unknown stream token");
        }
        String targetUrl = b64UrlDecode(encUrl);
        if (!(targetUrl.startsWith("http://") || targetUrl.startsWith("https://"))) {
            return newFixedLengthResponse(Response.Status.FORBIDDEN, "text/plain", "bad target");
        }
        Request.Builder rb = new Request.Builder().url(targetUrl);
        boolean hasUa = false;
        for (Map.Entry<String, String> e : entry.headers.entrySet()) {
            if ("user-agent".equalsIgnoreCase(e.getKey())) hasUa = true;
            rb.header(e.getKey(), e.getValue());
        }
        if (!hasUa) rb.header("User-Agent", HttpClients.TVBOX_UA);
        String range = reqHeaders != null ? reqHeaders.get("range") : null;
        if (range != null && !range.isEmpty()) rb.header("Range", range);

        try (okhttp3.Response up = HttpClients.media().newCall(rb.build()).execute()) {
            if (!up.isSuccessful() || up.body() == null) {
                return newFixedLengthResponse(Response.Status.INTERNAL_ERROR, "text/plain", "seg HTTP " + up.code());
            }
            byte[] raw = up.body().bytes();
            String sample = new String(raw, 0, Math.min(raw.length, 64), StandardCharsets.UTF_8);
            if (sample.startsWith("\uFEFF")) sample = sample.substring(1);
            if (sample.trim().startsWith("#EXTM3U")) {
                String text = new String(raw, StandardCharsets.UTF_8);
                if (text.startsWith("\uFEFF")) text = text.substring(1);
                String rewritten = rewriteM3u8(text, up.request().url().toString(), token);
                return newFixedLengthResponse(Response.Status.OK, "application/vnd.apple.mpegurl", rewritten);
            }
            byte[] cleaned = (up.code() == 206) ? raw : stripFakeImageTsPrefix(raw);
            String mime = cleaned.length != raw.length || targetUrl.toLowerCase(Locale.ROOT).contains(".ts")
                    ? "video/mp2t"
                    : up.header("Content-Type", "application/octet-stream");
            Response.Status st = up.code() == 206 ? Response.Status.PARTIAL_CONTENT : Response.Status.OK;
            Response r = newFixedLengthResponse(st, mime, new ByteArrayInputStream(cleaned), cleaned.length);
            String cr = up.header("Content-Range");
            if (cr != null && up.code() == 206) r.addHeader("Content-Range", cr);
            return r;
        }
    }

    private Response serveLocalFile(String relPath) {
        byte[] data = CloudDriveStore.get().resolveFileRequest(relPath);
        if (data == null) {
            return newFixedLengthResponse(Response.Status.NOT_FOUND, "text/plain; charset=utf-8", "file not found");
        }
        String mime = relPath.toLowerCase(Locale.ROOT).endsWith(".json")
                ? "application/json; charset=utf-8"
                : "text/plain; charset=utf-8";
        Response r = newFixedLengthResponse(Response.Status.OK, mime, new ByteArrayInputStream(data), data.length);
        r.addHeader("Cache-Control", "no-store");
        return r;
    }

    private Response serveImage(Map<String, String> params) throws Exception {
        String encUrl = params.get("u");
        if (encUrl == null) return newFixedLengthResponse(Response.Status.BAD_REQUEST, "text/plain", "missing u");
        String targetUrl = b64UrlDecode(encUrl);
        Map<String, String> customHdrs = IMAGE_HEADERS.get(targetUrl);
        String[] candidates = buildImageMirrorCandidates(targetUrl);
        int lastCode = 404;
        for (String candidate : candidates) {
            Request.Builder rb = new Request.Builder().url(candidate);
            boolean hasUa = false;
            boolean hasRef = false;
            if (customHdrs != null) {
                for (Map.Entry<String, String> e : customHdrs.entrySet()) {
                    if ("user-agent".equalsIgnoreCase(e.getKey())) hasUa = true;
                    if ("referer".equalsIgnoreCase(e.getKey())) hasRef = true;
                    rb.header(e.getKey(), e.getValue());
                }
            }
            if (!hasUa) rb.header("User-Agent", HttpClients.BROWSER_UA);
            rb.header("Accept", "image/avif,image/webp,image/apng,image/*,*/*;q=0.8");
            if (!hasRef) {
                String referer = inferImageReferer(candidate);
                if (referer != null) rb.header("Referer", referer);
            }

            try (okhttp3.Response up = HttpClients.get().newCall(rb.build()).execute()) {
                lastCode = up.code();
                if (up.isSuccessful() && up.body() != null) {
                    byte[] data = up.body().bytes();
                    if (data.length > 0) {
                        String ct = up.header("Content-Type", "image/jpeg");
                        Response r = newFixedLengthResponse(Response.Status.OK, ct, new ByteArrayInputStream(data), data.length);
                        r.addHeader("Cache-Control", "public, max-age=3600");
                        return r;
                    }
                }
            } catch (Throwable ignored) {
            }
        }
        return newFixedLengthResponse(Response.Status.NOT_FOUND, "text/plain", "img " + lastCode);
    }

    private static String[] buildImageMirrorCandidates(String url) {
        String low = url.toLowerCase(Locale.ROOT);
        if (low.contains("doubanio.com/")) {
            java.util.LinkedHashSet<String> set = new java.util.LinkedHashSet<>();
            set.add(url);
            set.add(url.replaceFirst("(?i)https?://img\\d+\\.doubanio\\.com", "https://img1.doubanio.com"));
            set.add(url.replaceFirst("(?i)https?://img\\d+\\.doubanio\\.com", "https://img3.doubanio.com"));
            set.add(url.replaceFirst("(?i)https?://img\\d+\\.doubanio\\.com", "https://img9.doubanio.com"));
            return set.toArray(new String[0]);
        }
        return new String[]{url};
    }

    private Response serveLanAction(IHTTPSession session, Map<String, String> params) {
        try {
            if (Method.POST.equals(session.getMethod())) {
                Map<String, String> bodyMap = new HashMap<>();
                session.parseBody(bodyMap);
                params.putAll(session.getParms());
            }
        } catch (Throwable ignored) {
        }
        String doAction = params.get("do");
        PushListener listener = sPushListener;
        if ("config".equalsIgnoreCase(doAction) || "api".equalsIgnoreCase(doAction)) {
            String url = params.get("url");
            String name = params.get("name");
            if (listener == null) {
                return newFixedLengthResponse(Response.Status.SERVICE_UNAVAILABLE,
                        "text/plain; charset=utf-8", "应用推送接收器暂不可用，请打开应用后重试");
            }
            if (url == null || url.trim().isEmpty()) {
                return newFixedLengthResponse(Response.Status.BAD_REQUEST,
                        "text/plain; charset=utf-8", "请填写有效的配置地址后再提交");
            }
            listener.onPushConfig(name != null ? name.trim() : "", url.trim());
            return newFixedLengthResponse(Response.Status.OK, "text/plain; charset=utf-8", "已推送配置到电视");
        } else if ("search".equalsIgnoreCase(doAction)) {
            String kw = params.get("word");
            if (kw == null) kw = params.get("keyword");
            if (listener == null) {
                return newFixedLengthResponse(Response.Status.SERVICE_UNAVAILABLE,
                        "text/plain; charset=utf-8", "应用推送接收器暂不可用，请打开应用后重试");
            }
            if (kw == null || kw.trim().isEmpty()) {
                return newFixedLengthResponse(Response.Status.BAD_REQUEST,
                        "text/plain; charset=utf-8", "请输入搜索关键词后再提交");
            }
            listener.onPushSearch(kw.trim());
            return newFixedLengthResponse(Response.Status.OK, "text/plain; charset=utf-8", "已推送搜索词");
        } else if ("bridge".equalsIgnoreCase(doAction)) {
            Boolean enabledPatch = resolveWebBridgeEnabledPatch(params);
            boolean clearPin = "1".equals(params.get("clear_pin"));
            String rawPin = trimOrEmpty(params.get("pin"));
            // R2-HIG-07: Reject conflicting "clear PIN" + non-empty new PIN submission cleanly
            if (clearPin && !rawPin.isEmpty()) {
                return newFixedLengthResponse(Response.Status.BAD_REQUEST,
                        "text/plain; charset=utf-8", "不能同时输入新 PIN 并勾选清除 PIN，请仅选择一项后重试");
            }
            // R3-HIG-01 + R4-HIG-05 + R5-HIG-03: Serialize Web & Native field-level intents through
            // ONE shared lock and ONE atomic SQLite batch commit; untouched Web fields pass null/KEEP!
            PinPatchKind pinKind = clearPin
                    ? PinPatchKind.CLEAR
                    : (!rawPin.isEmpty() ? PinPatchKind.SET : PinPatchKind.KEEP);
            LanBridgeCommitResult res = commitLanBridgePatchSync(enabledPatch, pinKind, rawPin);
            if (!res.ok) {
                return newFixedLengthResponse(Response.Status.INTERNAL_ERROR,
                        "text/plain; charset=utf-8", "读取或保存局域网节点设置失败，桥接已安全保持原状，请重试");
            }
            LanBridgeState committed = res.state;
            String state = (committed.enabled ? "已开启局域网 T4 爬虫节点" : "已关闭局域网 T4 爬虫节点")
                    + " · PIN：" + (committed.pin.isEmpty() ? "未设置" : "已设置");
            Response resp = newFixedLengthResponse(Response.Status.OK, "text/plain; charset=utf-8", state);
            resp.addHeader("X-Bridge-Enabled", committed.enabled ? "1" : "0");
            resp.addHeader("X-Bridge-Has-Pin", committed.pin.isEmpty() ? "0" : "1");
            return resp;
        } else if ("cloud".equalsIgnoreCase(doAction)) {
            boolean replaceAll = "1".equals(params.get("replace"));
            CloudDriveStore.Config cfg = new CloudDriveStore.Config();
            cfg.quarkCookie = trimOrEmpty(params.get("quark_cookie"));
            cfg.ucCookie = trimOrEmpty(params.get("uc_cookie"));
            cfg.aliToken = trimOrEmpty(params.get("ali_token"));
            cfg.aliOpenToken = trimOrEmpty(params.get("ali_open_token"));
            cfg.cookie115 = trimOrEmpty(params.get("cookie_115"));
            cfg.baiduCookie = trimOrEmpty(params.get("baidu_cookie"));
            cfg.tianyiCookie = trimOrEmpty(params.get("tianyi_cookie"));
            cfg.cookie123 = trimOrEmpty(params.get("cookie_123"));
            cfg.biliCookie = trimOrEmpty(params.get("bili_cookie"));
            // HIG-62: Await real persistence result before reporting success; return 500 on failure!
            if (listener == null) {
                return newFixedLengthResponse(Response.Status.SERVICE_UNAVAILABLE,
                        "text/plain; charset=utf-8", "应用推送接收器暂不可用，请打开应用后重试");
            }
            boolean saved = listener.onPushCloudDrive(cfg, replaceAll);
            if (!saved) {
                return newFixedLengthResponse(Response.Status.INTERNAL_ERROR,
                        "text/plain; charset=utf-8", "保存网盘凭据失败，输入内容已保留，请重试");
            }
            return newFixedLengthResponse(Response.Status.OK,
                    "text/plain; charset=utf-8", "已保存并同步网盘凭据");
        }
        return newFixedLengthResponse(Response.Status.BAD_REQUEST, "text/plain; charset=utf-8", "不支持的推送操作");
    }

    private static String trimOrEmpty(String s) {
        return s == null ? "" : s.trim();
    }

    private static String pickOrKeep(String incoming, String existing) {
        if (incoming == null) return existing != null ? existing : "";
        String t = incoming.trim();
        return t.isEmpty() ? (existing != null ? existing : "") : t;
    }

    private Response serveLanPushHtml() {
        LanBridgeLoadResult loadRes = loadLanBridgeStateResultSync();
        LanBridgeState st = loadRes.state;
        boolean bridgeLoadOk = loadRes.ok;
        boolean hasPin = bridgeLoadOk && st.pin != null && !st.pin.trim().isEmpty();
        String pinHint = hasPin
                ? "已设置访问 PIN（留空保留原值，输入新 PIN 可更新）"
                : "访问 PIN 码（可选，推荐 4 位数字）";
        String bridgeStateBanner = bridgeLoadOk
                ? ("当前状态：" + (st.enabled ? "已开启" : "已关闭")
                        + " · PIN 状态：" + (hasPin ? "已设置" : "未设置")
                        + " · 节点地址：<code>" + getLanBaseUrl(sAppContext) + "/t4</code>")
                : "读取局域网节点配置失败，服务已安全保持关闭，请在设备端重试后刷新此页";
        String html = "<!doctype html><html><head><meta charset='utf-8'><meta name='viewport' content='width=device-width,initial-scale=1'>"
                + "<title>Dragonfly 局域网推送</title><style>body{background:#080a0f;color:#f2f5fa;font-family:-apple-system,sans-serif;padding:20px;max-width:540px;margin:auto}"
                + "h2,h3{margin:16px 0 8px}input,textarea,button{width:100%;box-sizing:border-box;padding:11px 12px;margin:6px 0;border-radius:10px;border:1px solid #253047;background:#10141e;color:#fff;font-size:14px}"
                + "button{background:#4a9eff;color:#06111e;font-weight:700;border:none;cursor:pointer}button:disabled{opacity:.6;cursor:default}"
                + ".msg{display:none;padding:10px 12px;border-radius:10px;margin:10px 0;font-size:13px}.ok{background:#0f2e25;color:#4ade80;border:1px solid #166534}"
                + ".err{background:#2d1217;color:#fca5a5;border:1px solid #7f1d1d}hr{border:none;border-top:1px solid #1d2536;margin:20px 0}</style></head><body>"
                + "<h2>Dragonfly（蜻蜓）推送中心</h2>"
                + "<div id='statusBox' class='msg' role='status'></div>"
                + "<h3>1. 推送点播 / 直播配置</h3>"
                + "<form method='post' action='/action' data-async='1'><input type='hidden' name='do' value='config'>"
                + "<input name='name' placeholder='配置名称（选填，例如：饭太硬）'>"
                + "<input name='url' placeholder='TVBox 配置地址或 M3U 直播地址' required>"
                + "<button type='submit'>推送并导入配置</button></form>"
                + "<hr><h3>2. 远程搜片</h3>"
                + "<form method='post' action='/action' data-async='1'><input type='hidden' name='do' value='search'>"
                + "<input name='word' placeholder='输入片名远程搜片' required>"
                + "<button type='submit'>推送搜片</button></form>"
                + "<hr><h3>3. 预配置网盘凭据（默认留空项保留原值）</h3>"
                + "<form method='post' action='/action' data-async='1'><input type='hidden' name='do' value='cloud'>"
                + "<input type='password' autocomplete='off' name='quark_cookie' placeholder='夸克网盘 Cookie'>"
                + "<input type='password' autocomplete='off' name='uc_cookie' placeholder='UC 网盘 Cookie'>"
                + "<input type='password' autocomplete='off' name='ali_token' placeholder='阿里云盘 32位 Token'>"
                + "<input type='password' autocomplete='off' name='ali_open_token' placeholder='阿里云盘 Open Token（选填）'>"
                + "<input type='password' autocomplete='off' name='cookie_115' placeholder='115 网盘 Cookie'>"
                + "<input type='password' autocomplete='off' name='baidu_cookie' placeholder='百度网盘 Cookie'>"
                + "<input type='password' autocomplete='off' name='tianyi_cookie' placeholder='天翼云盘 Cookie'>"
                + "<input type='password' autocomplete='off' name='cookie_123' placeholder='123 云盘 Cookie / Token'>"
                + "<input type='password' autocomplete='off' name='bili_cookie' placeholder='哔哩哔哩 Cookie'>"
                + "<label style='display:flex;align-items:center;gap:8px;margin:8px 0;font-size:13px;color:#8d99ae'><input type='checkbox' name='replace' value='1' style='width:auto'>覆盖模式（留空项将被清空）</label>"
                + "<button type='submit'>推送网盘配置到本机</button></form>"
                + "<hr><h3>4. 局域网 T4 爬虫节点（让 Mac / Windows / iOS 共享本机 JAR 爬虫）</h3>"
                + "<p id='bridgeStateText' style='color:#94a3b8;font-size:13px'>" + bridgeStateBanner + "</p>"
                + "<form id='bridgeForm' method='post' action='/action' data-async='1'><input type='hidden' name='do' value='bridge'>"
                + "<input id='origEnabledInput' type='hidden' name='orig_enabled' value='" + (st.enabled ? "1" : "0") + "'>"
                + "<label style='display:flex;align-items:center;gap:8px;margin:8px 0;font-size:13px;color:#cbd5e1'><input id='bridgeEnabledCb' type='checkbox' name='enabled' value='1' "
                + (st.enabled ? "checked " : "") + (!bridgeLoadOk ? "disabled " : "") + "style='width:auto'>允许同局域网设备调用本机 Android JAR 爬虫</label>"
                + "<input id='bridgePinInput' type='password' autocomplete='off' name='pin' " + (!bridgeLoadOk ? "disabled " : "") + "placeholder='" + pinHint + "'>"
                + "<label id='clearPinWrap' style='display:" + (hasPin ? "flex" : "none") + ";align-items:center;gap:8px;margin:6px 0;font-size:13px;color:#fca5a5'><input id='clearPinCb' type='checkbox' name='clear_pin' value='1' " + (!bridgeLoadOk ? "disabled " : "") + "style='width:auto'>清除已保存的 PIN 码（与输入新 PIN 互斥）</label>"
                + "<button type='submit'" + (!bridgeLoadOk ? " disabled" : "") + ">保存局域网节点设置</button></form>"
                + "<script>const box=document.getElementById('statusBox');const pinIn=document.getElementById('bridgePinInput');const clrCb=document.getElementById('clearPinCb');const clrWrap=document.getElementById('clearPinWrap');const bState=document.getElementById('bridgeStateText');const enCb=document.getElementById('bridgeEnabledCb');const origEnIn=document.getElementById('origEnabledInput');"
                + "if(pinIn&&clrCb){pinIn.addEventListener('input',()=>{if(pinIn.value.trim().length>0)clrCb.checked=false;});clrCb.addEventListener('change',()=>{if(clrCb.checked)pinIn.value='';});}"
                + "document.querySelectorAll('form[data-async]').forEach(f=>f.addEventListener('submit',async e=>{e.preventDefault();const kind=f.querySelector('input[name=do]').value;"
                + "if(kind==='bridge'&&clrCb&&clrCb.checked&&pinIn&&pinIn.value.trim().length>0){box.textContent='不能同时输入新 PIN 并勾选清除 PIN，请仅选择一项';box.className='msg err';box.style.display='block';return;}"
                + "const btn=f.querySelector('button[type=submit]');const orig=btn.textContent;btn.disabled=true;btn.textContent='提交中...';box.style.display='none';try{let body;if(kind==='bridge'){body=new URLSearchParams();body.set('do','bridge');const curEn=(enCb&&enCb.checked)?'1':'0';const origEn=origEnIn?origEnIn.value:curEn;if(curEn!==origEn)body.set('enabled_patch',curEn);if(clrCb&&clrCb.checked)body.set('clear_pin','1');if(pinIn&&pinIn.value.trim().length>0)body.set('pin',pinIn.value.trim());}else{body=new URLSearchParams(new FormData(f));}const r=await fetch('/action',{method:'POST',body});const txt=await r.text();box.textContent=txt||(r.ok?'已提交':'提交失败');box.className='msg '+(r.ok?'ok':'err');box.style.display='block';if(r.ok){if(kind==='bridge'){const on=r.headers.get('X-Bridge-Enabled')==='1';const hp=r.headers.get('X-Bridge-Has-Pin')==='1';if(enCb)enCb.checked=on;if(origEnIn)origEnIn.value=on?'1':'0';if(pinIn){pinIn.value='';pinIn.placeholder=hp?'已设置访问 PIN（留空保留原值，输入新 PIN 可更新）':'访问 PIN 码（可选，推荐 4 位数字）';}if(clrCb)clrCb.checked=false;if(clrWrap)clrWrap.style.display=hp?'flex':'none';if(bState)bState.innerHTML='当前状态：'+(on?'已开启':'已关闭')+' · PIN 状态：'+(hp?'已设置':'未设置')+' · 节点地址：<code>'+location.origin+'/t4</code>';}else{f.reset();}}}catch(err){box.textContent='网络中断或设备未响应，输入内容已保留，请重试';box.className='msg err';box.style.display='block';}finally{btn.disabled=false;btn.textContent=orig;}}));</script>"
                + "</body></html>";
        return newFixedLengthResponse(Response.Status.OK, "text/html; charset=utf-8", html);
    }

    public static String rewriteM3u8(String manifest, String baseUrl, String token) {
        StringBuilder out = new StringBuilder(manifest.length() + 256);
        URL base = null;
        try {
            base = new URL(baseUrl);
        } catch (Throwable ignored) {
        }
        String[] lines = manifest.split("\\r?\\n");
        for (String line : lines) {
            String trimmed = line.trim();
            if (trimmed.isEmpty()) continue;
            if (trimmed.startsWith("#")) {
                if (trimmed.contains("URI=\"")) {
                    out.append(rewriteUriAttrs(line, base, token)).append('\n');
                } else {
                    out.append(line).append('\n');
                }
            } else {
                String abs = resolveUrl(base, trimmed);
                out.append(getBaseUrl())
                        .append("/seg?t=").append(token)
                        .append("&u=").append(b64UrlEncode(abs))
                        .append('\n');
            }
        }
        return out.toString();
    }

    private static String rewriteUriAttrs(String line, URL base, String token) {
        StringBuilder sb = new StringBuilder();
        int pos = 0;
        while (true) {
            int idx = line.indexOf("URI=\"", pos);
            if (idx < 0) {
                sb.append(line.substring(pos));
                break;
            }
            sb.append(line, pos, idx + 5);
            int end = line.indexOf('"', idx + 5);
            if (end < 0) {
                sb.append(line.substring(idx + 5));
                break;
            }
            String raw = line.substring(idx + 5, end);
            String abs = resolveUrl(base, raw);
            sb.append(getBaseUrl()).append("/seg?t=").append(token).append("&u=").append(b64UrlEncode(abs)).append('"');
            pos = end + 1;
        }
        return sb.toString();
    }

    private static String resolveUrl(URL base, String raw) {
        if (raw.startsWith("http://") || raw.startsWith("https://")) return raw;
        if (base != null) {
            try {
                return new URL(base, raw).toString();
            } catch (Throwable ignored) {
            }
        }
        return raw;
    }

    /**
     * Strips fake PNG/JPEG/GIF/BMP/WebP or garbage header prefixes from disguised MPEG-TS segments.
     */
    public static byte[] stripFakeImageTsPrefix(byte[] bytes) {
        if (bytes == null || bytes.length < 377) return bytes;
        if (bytes[0] == 0x47 && bytes[188] == 0x47) return bytes;
        boolean disguised = (bytes[0] == (byte) 0x89 && bytes[1] == 'P' && bytes[2] == 'N' && bytes[3] == 'G')
                || (bytes[0] == (byte) 0xFF && bytes[1] == (byte) 0xD8 && bytes[2] == (byte) 0xFF)
                || (bytes[0] == 'G' && bytes[1] == 'I' && bytes[2] == 'F')
                || (bytes[0] == 'B' && bytes[1] == 'M')
                || (bytes[0] == 'R' && bytes[1] == 'I' && bytes[2] == 'F' && bytes[3] == 'F');
        if (!disguised) return bytes;
        int limit = Math.min(bytes.length - 377, 65536);
        for (int i = 1; i <= limit; i++) {
            if (bytes[i] == 0x47 && bytes[i + 188] == 0x47 && bytes[i + 376] == 0x47) {
                byte[] out = new byte[bytes.length - i];
                System.arraycopy(bytes, i, out, 0, out.length);
                return out;
            }
        }
        return bytes;
    }

    public static String inferImageReferer(String url) {
        try {
            URL u = new URL(url);
            String host = u.getHost().toLowerCase(Locale.ROOT);
            if (host.contains("douban")) return "https://movie.douban.com/";
            if (host.contains("hdslb.com") || host.contains("bilibili.com")) return "https://www.bilibili.com/";
            return u.getProtocol() + "://" + host + "/";
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static String b64UrlEncode(String s) {
        try {
            return Base64.encodeToString(s.getBytes(StandardCharsets.UTF_8), Base64.URL_SAFE | Base64.NO_WRAP | Base64.NO_PADDING);
        } catch (Throwable ignored) {
            return java.util.Base64.getUrlEncoder().withoutPadding().encodeToString(s.getBytes(StandardCharsets.UTF_8));
        }
    }

    private static String b64UrlDecode(String s) {
        try {
            return new String(Base64.decode(s, Base64.URL_SAFE | Base64.NO_WRAP | Base64.NO_PADDING), StandardCharsets.UTF_8);
        } catch (Throwable ignored) {
            return new String(java.util.Base64.getUrlDecoder().decode(s), StandardCharsets.UTF_8);
        }
    }

    private static String detectLanIp(Context ctx) {
        String fallback = null;
        try {
            Enumeration<NetworkInterface> ifaces = NetworkInterface.getNetworkInterfaces();
            while (ifaces != null && ifaces.hasMoreElements()) {
                NetworkInterface nif = ifaces.nextElement();
                if (!nif.isUp() || nif.isLoopback()) continue;
                String name = nif.getName() != null ? nif.getName().toLowerCase(Locale.ROOT) : "";
                // Skip VPN tunnels & cellular interfaces so TV/Phone LAN Push picks true Wi-Fi/Ethernet IP!
                if (name.startsWith("tun") || name.startsWith("utun") || name.startsWith("ppp")
                        || name.startsWith("rmnet") || name.startsWith("ccmni") || name.startsWith("dummy")) {
                    continue;
                }
                Enumeration<InetAddress> addrs = nif.getInetAddresses();
                while (addrs.hasMoreElements()) {
                    InetAddress addr = addrs.nextElement();
                    if (addr instanceof Inet4Address && !addr.isLoopbackAddress()) {
                        String ip = addr.getHostAddress();
                        if (name.startsWith("wlan") || name.startsWith("eth") || name.startsWith("en")) {
                            return ip;
                        }
                        if (fallback == null) fallback = ip;
                    }
                }
            }
        } catch (Throwable ignored) {
        }
        if (fallback != null) return fallback;
        if (ctx != null) {
            try {
                WifiManager wm = (WifiManager) ctx.getApplicationContext().getSystemService(Context.WIFI_SERVICE);
                if (wm != null) {
                    WifiInfo info = wm.getConnectionInfo();
                    int ip = info != null ? info.getIpAddress() : 0;
                    if (ip != 0) {
                        return String.format(Locale.US, "%d.%d.%d.%d",
                                ip & 0xff, (ip >> 8) & 0xff, (ip >> 16) & 0xff, (ip >> 24) & 0xff);
                    }
                }
            } catch (Throwable ignored) {
            }
        }
        return "127.0.0.1";
    }
}
