/*
 * JNI bridge for Dragonfly Android (Mobile + TV) connecting Java/ExoPlayer/JarLoader
 * to the 100% shared Rust `crates/core-ffi` C-ABI (`libdragonfly_core.so`).
 *
 * UTF-8 Safety (fixes P0-01):
 * NEVER calls JNI `NewStringUTF` or `GetStringUTFChars` (which use Modified UTF-8 and
 * SIGABRT on Android ART when encountering 4-byte UTF-8 emojis like 👽🔥🎬 common in
 * Chinese TVBox configs). Converts strictly between standard UTF-8 and UTF-16 `jchar`.
 */

#include <jni.h>
#include <stdint.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>

extern void omnibox_free_string(char *ptr);
extern char *omnibox_init_app(const char *data_dir);
extern char *omnibox_get_state(void);
extern char *omnibox_sync_repo(const char *url);
extern char *omnibox_sync_repo_named(const char *url, const char *custom_name);
extern char *omnibox_activate_repo(const char *repo_id);
extern char *omnibox_rename_repo(const char *repo_id, const char *new_name);
extern char *omnibox_delete_repo(const char *repo_id);
extern char *omnibox_set_home_site(const char *repo_id, const char *site_key);
extern char *omnibox_get_kv(const char *key);
extern char *omnibox_set_kv(const char *key, const char *value);
extern char *omnibox_set_kv_batch(const char *entries_json);
extern char *omnibox_proxy_stream(const char *url, const char *headers_json, bool is_live);
extern char *omnibox_proxy_image(const char *url);
extern char *omnibox_get_home(const char *site_key);
extern char *omnibox_get_category(const char *site_key, const char *tid, uint32_t page);
extern char *omnibox_get_category_filtered(const char *site_key, const char *tid, uint32_t page, const char *filters_json);
extern char *omnibox_search_json(const char *keyword, uint32_t page);
extern char *omnibox_get_detail(const char *site_key, const char *vod_id);
extern char *omnibox_resolve_play(const char *site_key, const char *flag, const char *url);
extern char *omnibox_save_history(const char *history_json);
extern char *omnibox_list_history(uint32_t limit, uint32_t offset);
extern char *omnibox_delete_history(const char *site_key, const char *vod_id);
extern char *omnibox_clear_history(void);
extern char *omnibox_list_favorites(uint32_t limit, uint32_t offset);
extern char *omnibox_toggle_favorite(const char *favorite_json);
extern char *omnibox_load_live(const char *url);
extern char *omnibox_sync_webdav(const char *config_json, const char *device_id);
extern char *omnibox_update_get_prefs(void);
extern char *omnibox_update_set_prefs(const char *prefs_json);
extern char *omnibox_update_check(const char *current_version, uint64_t build_code, const char *platform, const char *route_override);
extern char *omnibox_update_start_download(const char *asset_json, const char *dest_dir, const char *route_override);
extern char *omnibox_update_poll_download(uint64_t task_id);
extern char *omnibox_update_cancel_download(uint64_t task_id);

/* Decodes standard UTF-8 (including 4-byte supplementary emojis) to Java UTF-16 jstring. */
static jstring utf8_to_jstring(JNIEnv *env, const char *src) {
    if (src == NULL) {
        static const jchar kNullErr[] = {
            '{','"','o','k','"',':','f','a','l','s','e',',',
            '"','e','r','r','o','r','"',':','"','n','u','l','l','"','}'
        };
        return (*env)->NewString(env, kNullErr, (jsize)(sizeof(kNullErr) / sizeof(jchar)));
    }
    size_t byte_len = strlen(src);
    jchar *buf = (jchar *)malloc((byte_len + 1) * sizeof(jchar));
    if (buf == NULL) {
        return (*env)->NewString(env, NULL, 0);
    }
    size_t i = 0;
    jsize out_len = 0;
    const unsigned char *s = (const unsigned char *)src;
    while (i < byte_len) {
        uint32_t cp = 0;
        unsigned char c = s[i];
        if (c < 0x80) {
            cp = c;
            i += 1;
        } else if ((c & 0xE0) == 0xC0 && i + 1 < byte_len) {
            cp = ((uint32_t)(c & 0x1F) << 6) | (uint32_t)(s[i + 1] & 0x3F);
            i += 2;
        } else if ((c & 0xF0) == 0xE0 && i + 2 < byte_len) {
            cp = ((uint32_t)(c & 0x0F) << 12)
               | ((uint32_t)(s[i + 1] & 0x3F) << 6)
               | (uint32_t)(s[i + 2] & 0x3F);
            i += 3;
        } else if ((c & 0xF8) == 0xF0 && i + 3 < byte_len) {
            cp = ((uint32_t)(c & 0x07) << 18)
               | ((uint32_t)(s[i + 1] & 0x3F) << 12)
               | ((uint32_t)(s[i + 2] & 0x3F) << 6)
               | (uint32_t)(s[i + 3] & 0x3F);
            i += 4;
        } else {
            cp = 0xFFFD;
            i += 1;
        }
        if (cp <= 0xFFFF) {
            buf[out_len++] = (jchar)cp;
        } else if (cp <= 0x10FFFF) {
            cp -= 0x10000;
            buf[out_len++] = (jchar)(0xD800 + (cp >> 10));
            buf[out_len++] = (jchar)(0xDC00 + (cp & 0x3FF));
        } else {
            buf[out_len++] = 0xFFFD;
        }
    }
    jstring result = (*env)->NewString(env, buf, out_len);
    free(buf);
    return result;
}

/* Encodes Java UTF-16 jstring (including surrogate pairs) to heap-allocated standard UTF-8. */
static char *jstring_to_utf8(JNIEnv *env, jstring jstr) {
    if (jstr == NULL) return NULL;
    jsize len = (*env)->GetStringLength(env, jstr);
    const jchar *chars = (*env)->GetStringChars(env, jstr, NULL);
    if (chars == NULL) return NULL;

    char *out = (char *)malloc((size_t)len * 4 + 1);
    if (out == NULL) {
        (*env)->ReleaseStringChars(env, jstr, chars);
        return NULL;
    }
    size_t pos = 0;
    for (jsize i = 0; i < len; i++) {
        uint32_t cp = chars[i];
        if (cp >= 0xD800 && cp <= 0xDBFF && i + 1 < len) {
            uint32_t lo = chars[i + 1];
            if (lo >= 0xDC00 && lo <= 0xDFFF) {
                cp = 0x10000 + (((cp - 0xD800) << 10) | (lo - 0xDC00));
                i++;
            }
        }
        if (cp < 0x80) {
            out[pos++] = (char)cp;
        } else if (cp < 0x800) {
            out[pos++] = (char)(0xC0 | (cp >> 6));
            out[pos++] = (char)(0x80 | (cp & 0x3F));
        } else if (cp < 0x10000) {
            out[pos++] = (char)(0xE0 | (cp >> 12));
            out[pos++] = (char)(0x80 | ((cp >> 6) & 0x3F));
            out[pos++] = (char)(0x80 | (cp & 0x3F));
        } else {
            out[pos++] = (char)(0xF0 | (cp >> 18));
            out[pos++] = (char)(0x80 | ((cp >> 12) & 0x3F));
            out[pos++] = (char)(0x80 | ((cp >> 6) & 0x3F));
            out[pos++] = (char)(0x80 | (cp & 0x3F));
        }
    }
    out[pos] = '\0';
    (*env)->ReleaseStringChars(env, jstr, chars);
    return out;
}

static jstring take_rust_json(JNIEnv *env, char *raw) {
    jstring out = utf8_to_jstring(env, raw);
    if (raw != NULL) {
        omnibox_free_string(raw);
    }
    return out;
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeInitApp(JNIEnv *env, jclass cls, jstring dataDir) {
    (void)cls;
    char *dir = jstring_to_utf8(env, dataDir);
    char *res = omnibox_init_app(dir);
    free(dir);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeGetState(JNIEnv *env, jclass cls) {
    (void)cls;
    return take_rust_json(env, omnibox_get_state());
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeSyncRepoNamed(JNIEnv *env, jclass cls, jstring url, jstring customName) {
    (void)cls;
    char *u = jstring_to_utf8(env, url);
    char *n = jstring_to_utf8(env, customName);
    char *res = omnibox_sync_repo_named(u, n);
    free(u);
    free(n);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeActivateRepo(JNIEnv *env, jclass cls, jstring repoId) {
    (void)cls;
    char *id = jstring_to_utf8(env, repoId);
    char *res = omnibox_activate_repo(id);
    free(id);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeRenameRepo(JNIEnv *env, jclass cls, jstring repoId, jstring newName) {
    (void)cls;
    char *id = jstring_to_utf8(env, repoId);
    char *n = jstring_to_utf8(env, newName);
    char *res = omnibox_rename_repo(id, n);
    free(id);
    free(n);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeDeleteRepo(JNIEnv *env, jclass cls, jstring repoId) {
    (void)cls;
    char *id = jstring_to_utf8(env, repoId);
    char *res = omnibox_delete_repo(id);
    free(id);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeSetHomeSite(JNIEnv *env, jclass cls, jstring repoId, jstring siteKey) {
    (void)cls;
    char *rid = jstring_to_utf8(env, repoId);
    char *sk = jstring_to_utf8(env, siteKey);
    char *res = omnibox_set_home_site(rid, sk);
    free(rid);
    free(sk);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeGetKv(JNIEnv *env, jclass cls, jstring key) {
    (void)cls;
    char *k = jstring_to_utf8(env, key);
    char *res = omnibox_get_kv(k);
    free(k);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeSetKv(JNIEnv *env, jclass cls, jstring key, jstring value) {
    (void)cls;
    char *k = jstring_to_utf8(env, key);
    char *v = jstring_to_utf8(env, value);
    char *res = omnibox_set_kv(k, v);
    free(k);
    free(v);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeSetKvBatch(JNIEnv *env, jclass cls, jstring entriesJson) {
    (void)cls;
    char *j = jstring_to_utf8(env, entriesJson);
    char *res = omnibox_set_kv_batch(j);
    free(j);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeProxyStream(JNIEnv *env, jclass cls, jstring url, jstring headersJson, jboolean isLive) {
    (void)cls;
    char *u = jstring_to_utf8(env, url);
    char *h = jstring_to_utf8(env, headersJson);
    char *res = omnibox_proxy_stream(u, h, isLive == JNI_TRUE);
    free(u);
    free(h);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeGetHome(JNIEnv *env, jclass cls, jstring siteKey) {
    (void)cls;
    char *k = jstring_to_utf8(env, siteKey);
    char *res = omnibox_get_home(k);
    free(k);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeGetCategory(JNIEnv *env, jclass cls, jstring siteKey, jstring tid, jint page) {
    (void)cls;
    char *k = jstring_to_utf8(env, siteKey);
    char *t = jstring_to_utf8(env, tid);
    char *res = omnibox_get_category(k, t, (uint32_t)(page > 0 ? page : 1));
    free(k);
    free(t);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeGetCategoryFiltered(JNIEnv *env, jclass cls, jstring siteKey, jstring tid, jint page, jstring filtersJson) {
    (void)cls;
    char *k = jstring_to_utf8(env, siteKey);
    char *t = jstring_to_utf8(env, tid);
    char *f = jstring_to_utf8(env, filtersJson);
    char *res = omnibox_get_category_filtered(k, t, (uint32_t)(page > 0 ? page : 1), f);
    free(k);
    free(t);
    free(f);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeSearchJson(JNIEnv *env, jclass cls, jstring keyword, jint page) {
    (void)cls;
    char *kw = jstring_to_utf8(env, keyword);
    char *res = omnibox_search_json(kw, (uint32_t)(page > 0 ? page : 1));
    free(kw);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeGetDetail(JNIEnv *env, jclass cls, jstring siteKey, jstring vodId) {
    (void)cls;
    char *k = jstring_to_utf8(env, siteKey);
    char *v = jstring_to_utf8(env, vodId);
    char *res = omnibox_get_detail(k, v);
    free(k);
    free(v);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeResolvePlay(JNIEnv *env, jclass cls, jstring siteKey, jstring flag, jstring url) {
    (void)cls;
    char *k = jstring_to_utf8(env, siteKey);
    char *f = jstring_to_utf8(env, flag);
    char *u = jstring_to_utf8(env, url);
    char *res = omnibox_resolve_play(k, f, u);
    free(k);
    free(f);
    free(u);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeSaveHistory(JNIEnv *env, jclass cls, jstring historyJson) {
    (void)cls;
    char *j = jstring_to_utf8(env, historyJson);
    char *res = omnibox_save_history(j);
    free(j);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeListHistory(JNIEnv *env, jclass cls, jint limit, jint offset) {
    (void)cls;
    uint32_t lim = limit > 0 ? (uint32_t)limit : 50;
    uint32_t off = offset > 0 ? (uint32_t)offset : 0;
    return take_rust_json(env, omnibox_list_history(lim, off));
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeDeleteHistory(JNIEnv *env, jclass cls, jstring siteKey, jstring vodId) {
    (void)cls;
    char *k = jstring_to_utf8(env, siteKey);
    char *v = jstring_to_utf8(env, vodId);
    char *res = omnibox_delete_history(k, v);
    free(k);
    free(v);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeClearHistory(JNIEnv *env, jclass cls) {
    (void)cls;
    return take_rust_json(env, omnibox_clear_history());
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeListFavorites(JNIEnv *env, jclass cls, jint limit, jint offset) {
    (void)cls;
    uint32_t lim = limit > 0 ? (uint32_t)limit : 50;
    uint32_t off = offset > 0 ? (uint32_t)offset : 0;
    return take_rust_json(env, omnibox_list_favorites(lim, off));
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeToggleFavorite(JNIEnv *env, jclass cls, jstring favJson) {
    (void)cls;
    char *j = jstring_to_utf8(env, favJson);
    char *res = omnibox_toggle_favorite(j);
    free(j);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeLoadLive(JNIEnv *env, jclass cls, jstring url) {
    (void)cls;
    char *u = jstring_to_utf8(env, url);
    char *res = omnibox_load_live(u);
    free(u);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeProxyImage(JNIEnv *env, jclass cls, jstring url) {
    (void)cls;
    char *u = jstring_to_utf8(env, url);
    char *res = omnibox_proxy_image(u);
    free(u);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeSyncWebdav(JNIEnv *env, jclass cls, jstring cfgJson, jstring deviceId) {
    (void)cls;
    char *c = jstring_to_utf8(env, cfgJson);
    char *d = jstring_to_utf8(env, deviceId);
    char *res = omnibox_sync_webdav(c, d);
    free(c);
    free(d);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeUpdateGetPrefs(JNIEnv *env, jclass cls) {
    (void)cls;
    return take_rust_json(env, omnibox_update_get_prefs());
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeUpdateSetPrefs(JNIEnv *env, jclass cls, jstring prefsJson) {
    (void)cls;
    char *p = jstring_to_utf8(env, prefsJson);
    char *res = omnibox_update_set_prefs(p);
    free(p);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeUpdateCheck(JNIEnv *env, jclass cls, jstring currentVersion, jlong buildCode, jstring platform, jstring routeOverride) {
    (void)cls;
    char *ver = jstring_to_utf8(env, currentVersion);
    char *plat = jstring_to_utf8(env, platform);
    char *route = jstring_to_utf8(env, routeOverride);
    uint64_t bc = buildCode > 0 ? (uint64_t)buildCode : 0;
    char *res = omnibox_update_check(ver, bc, plat, route);
    free(ver);
    free(plat);
    free(route);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeUpdateStartDownload(JNIEnv *env, jclass cls, jstring assetJson, jstring destDir, jstring routeOverride) {
    (void)cls;
    char *asset = jstring_to_utf8(env, assetJson);
    char *dest = jstring_to_utf8(env, destDir);
    char *route = jstring_to_utf8(env, routeOverride);
    char *res = omnibox_update_start_download(asset, dest, route);
    free(asset);
    free(dest);
    free(route);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeUpdatePollDownload(JNIEnv *env, jclass cls, jlong taskId) {
    (void)cls;
    uint64_t tid = taskId > 0 ? (uint64_t)taskId : 0;
    return take_rust_json(env, omnibox_update_poll_download(tid));
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_android_core_CoreBridge_nativeUpdateCancelDownload(JNIEnv *env, jclass cls, jlong taskId) {
    (void)cls;
    uint64_t tid = taskId > 0 ? (uint64_t)taskId : 0;
    return take_rust_json(env, omnibox_update_cancel_download(tid));
}

/* ============================================================================
 * Android 4.4 (API 19) Legacy TV Shell JNI aliases (`dev.dragonfly.tv.legacy.CoreBridge`)
 * Bundled into the SAME `libdragonfly_core.so` so ONE Universal Android TV APK
 * runs seamlessly on Android 4.4 (API 19, 32-bit) through Android 15 (64/32-bit).
 * ============================================================================ */

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeInitApp(JNIEnv *env, jclass cls, jstring dataDir) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeInitApp(env, cls, dataDir);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeGetState(JNIEnv *env, jclass cls) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeGetState(env, cls);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeSyncRepo(JNIEnv *env, jclass cls, jstring url) {
    (void)cls;
    char *u = jstring_to_utf8(env, url);
    char *res = omnibox_sync_repo(u);
    free(u);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeSyncRepoNamed(JNIEnv *env, jclass cls, jstring url, jstring customName) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeSyncRepoNamed(env, cls, url, customName);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeActivateRepo(JNIEnv *env, jclass cls, jstring repoId) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeActivateRepo(env, cls, repoId);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeRenameRepo(JNIEnv *env, jclass cls, jstring repoId, jstring newName) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeRenameRepo(env, cls, repoId, newName);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeDeleteRepo(JNIEnv *env, jclass cls, jstring repoId) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeDeleteRepo(env, cls, repoId);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeSetHomeSite(JNIEnv *env, jclass cls, jstring repoId, jstring siteKey) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeSetHomeSite(env, cls, repoId, siteKey);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeProxyStream(JNIEnv *env, jclass cls, jstring url, jstring headersJson, jboolean isLive) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeProxyStream(env, cls, url, headersJson, isLive);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeProxyImage(JNIEnv *env, jclass cls, jstring url) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeProxyImage(env, cls, url);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeGetHome(JNIEnv *env, jclass cls, jstring siteKey) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeGetHome(env, cls, siteKey);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeGetCategory(JNIEnv *env, jclass cls, jstring siteKey, jstring tid, jint page) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeGetCategory(env, cls, siteKey, tid, page);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeSearchJson(JNIEnv *env, jclass cls, jstring keyword, jint page) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeSearchJson(env, cls, keyword, page);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeGetDetail(JNIEnv *env, jclass cls, jstring siteKey, jstring vodId) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeGetDetail(env, cls, siteKey, vodId);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeResolvePlay(JNIEnv *env, jclass cls, jstring siteKey, jstring flag, jstring url) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeResolvePlay(env, cls, siteKey, flag, url);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeSaveHistory(JNIEnv *env, jclass cls, jstring historyJson) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeSaveHistory(env, cls, historyJson);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeListHistory(JNIEnv *env, jclass cls, jint limit, jint offset) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeListHistory(env, cls, limit, offset);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeListFavorites(JNIEnv *env, jclass cls, jint limit, jint offset) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeListFavorites(env, cls, limit, offset);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeToggleFavorite(JNIEnv *env, jclass cls, jstring favJson) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeToggleFavorite(env, cls, favJson);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeLoadLive(JNIEnv *env, jclass cls, jstring url) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeLoadLive(env, cls, url);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeUpdateGetPrefs(JNIEnv *env, jclass cls) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeUpdateGetPrefs(env, cls);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeUpdateSetPrefs(JNIEnv *env, jclass cls, jstring prefsJson) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeUpdateSetPrefs(env, cls, prefsJson);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeUpdateCheck(JNIEnv *env, jclass cls, jstring currentVersion, jlong buildCode, jstring platform, jstring routeOverride) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeUpdateCheck(env, cls, currentVersion, buildCode, platform, routeOverride);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeUpdateStartDownload(JNIEnv *env, jclass cls, jstring assetJson, jstring destDir, jstring routeOverride) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeUpdateStartDownload(env, cls, assetJson, destDir, routeOverride);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeUpdatePollDownload(JNIEnv *env, jclass cls, jlong taskId) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeUpdatePollDownload(env, cls, taskId);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeUpdateCancelDownload(JNIEnv *env, jclass cls, jlong taskId) {
    return Java_dev_dragonfly_android_core_CoreBridge_nativeUpdateCancelDownload(env, cls, taskId);
}
