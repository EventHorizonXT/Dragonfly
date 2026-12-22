/*
 * JNI bridge for Dragonfly Android 4.4+ TV thin shell (`dev.dragonfly.tv.legacy.CoreBridge`).
 * Delegates all business logic to the 100% shared Rust `crates/core-ffi` C-ABI.
 */

#include <jni.h>
#include <stdint.h>
#include <stdlib.h>

extern void omnibox_free_string(char *ptr);
extern char *omnibox_init_app(const char *data_dir);
extern char *omnibox_get_state(void);
extern char *omnibox_sync_repo(const char *url);
extern char *omnibox_get_home(const char *site_key);
extern char *omnibox_get_category(const char *site_key, const char *tid, uint32_t page);
extern char *omnibox_search_json(const char *keyword, uint32_t page);
extern char *omnibox_get_detail(const char *site_key, const char *vod_id);
extern char *omnibox_resolve_play(const char *site_key, const char *flag, const char *url);
extern char *omnibox_save_history(const char *history_json);
extern char *omnibox_list_history(uint32_t limit, uint32_t offset);
extern char *omnibox_list_favorites(uint32_t limit, uint32_t offset);
extern char *omnibox_toggle_favorite(const char *favorite_json);
extern char *omnibox_load_live(const char *url);
extern char *omnibox_sync_webdav(const char *config_json, const char *device_id);

static jstring take_rust_json(JNIEnv *env, char *raw) {
    if (raw == NULL) {
        return (*env)->NewStringUTF(env, "{\"ok\":false,\"error\":\"null native response\"}");
    }
    jstring out = (*env)->NewStringUTF(env, raw);
    omnibox_free_string(raw);
    return out;
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeInitApp(JNIEnv *env, jclass cls, jstring dataDir) {
    (void)cls;
    const char *dir = dataDir ? (*env)->GetStringUTFChars(env, dataDir, NULL) : NULL;
    char *res = omnibox_init_app(dir);
    if (dir) (*env)->ReleaseStringUTFChars(env, dataDir, dir);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeGetState(JNIEnv *env, jclass cls) {
    (void)cls;
    return take_rust_json(env, omnibox_get_state());
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeSyncRepo(JNIEnv *env, jclass cls, jstring url) {
    (void)cls;
    const char *u = url ? (*env)->GetStringUTFChars(env, url, NULL) : NULL;
    char *res = omnibox_sync_repo(u);
    if (u) (*env)->ReleaseStringUTFChars(env, url, u);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeGetHome(JNIEnv *env, jclass cls, jstring siteKey) {
    (void)cls;
    const char *k = siteKey ? (*env)->GetStringUTFChars(env, siteKey, NULL) : NULL;
    char *res = omnibox_get_home(k);
    if (k) (*env)->ReleaseStringUTFChars(env, siteKey, k);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeGetCategory(JNIEnv *env, jclass cls, jstring siteKey, jstring tid, jint page) {
    (void)cls;
    const char *k = siteKey ? (*env)->GetStringUTFChars(env, siteKey, NULL) : NULL;
    const char *t = tid ? (*env)->GetStringUTFChars(env, tid, NULL) : NULL;
    char *res = omnibox_get_category(k, t, (uint32_t)(page > 0 ? page : 1));
    if (k) (*env)->ReleaseStringUTFChars(env, siteKey, k);
    if (t) (*env)->ReleaseStringUTFChars(env, tid, t);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeSearchJson(JNIEnv *env, jclass cls, jstring keyword, jint page) {
    (void)cls;
    const char *kw = keyword ? (*env)->GetStringUTFChars(env, keyword, NULL) : NULL;
    char *res = omnibox_search_json(kw, (uint32_t)(page > 0 ? page : 1));
    if (kw) (*env)->ReleaseStringUTFChars(env, keyword, kw);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeGetDetail(JNIEnv *env, jclass cls, jstring siteKey, jstring vodId) {
    (void)cls;
    const char *k = siteKey ? (*env)->GetStringUTFChars(env, siteKey, NULL) : NULL;
    const char *v = vodId ? (*env)->GetStringUTFChars(env, vodId, NULL) : NULL;
    char *res = omnibox_get_detail(k, v);
    if (k) (*env)->ReleaseStringUTFChars(env, siteKey, k);
    if (v) (*env)->ReleaseStringUTFChars(env, vodId, v);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeResolvePlay(JNIEnv *env, jclass cls, jstring siteKey, jstring flag, jstring url) {
    (void)cls;
    const char *k = siteKey ? (*env)->GetStringUTFChars(env, siteKey, NULL) : NULL;
    const char *f = flag ? (*env)->GetStringUTFChars(env, flag, NULL) : NULL;
    const char *u = url ? (*env)->GetStringUTFChars(env, url, NULL) : NULL;
    char *res = omnibox_resolve_play(k, f, u);
    if (k) (*env)->ReleaseStringUTFChars(env, siteKey, k);
    if (f) (*env)->ReleaseStringUTFChars(env, flag, f);
    if (u) (*env)->ReleaseStringUTFChars(env, url, u);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeSaveHistory(JNIEnv *env, jclass cls, jstring historyJson) {
    (void)cls;
    const char *j = historyJson ? (*env)->GetStringUTFChars(env, historyJson, NULL) : NULL;
    char *res = omnibox_save_history(j);
    if (j) (*env)->ReleaseStringUTFChars(env, historyJson, j);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeListHistory(JNIEnv *env, jclass cls, jint limit, jint offset) {
    (void)cls;
    uint32_t lim = limit > 0 ? (uint32_t)limit : 50;
    uint32_t off = offset > 0 ? (uint32_t)offset : 0;
    return take_rust_json(env, omnibox_list_history(lim, off));
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeListFavorites(JNIEnv *env, jclass cls, jint limit, jint offset) {
    (void)cls;
    uint32_t lim = limit > 0 ? (uint32_t)limit : 50;
    uint32_t off = offset > 0 ? (uint32_t)offset : 0;
    return take_rust_json(env, omnibox_list_favorites(lim, off));
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeToggleFavorite(JNIEnv *env, jclass cls, jstring favJson) {
    (void)cls;
    const char *j = favJson ? (*env)->GetStringUTFChars(env, favJson, NULL) : NULL;
    char *res = omnibox_toggle_favorite(j);
    if (j) (*env)->ReleaseStringUTFChars(env, favJson, j);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeLoadLive(JNIEnv *env, jclass cls, jstring url) {
    (void)cls;
    const char *u = url ? (*env)->GetStringUTFChars(env, url, NULL) : NULL;
    char *res = omnibox_load_live(u);
    if (u) (*env)->ReleaseStringUTFChars(env, url, u);
    return take_rust_json(env, res);
}

JNIEXPORT jstring JNICALL
Java_dev_dragonfly_tv_legacy_CoreBridge_nativeSyncWebdav(JNIEnv *env, jclass cls, jstring cfgJson, jstring deviceId) {
    (void)cls;
    const char *c = cfgJson ? (*env)->GetStringUTFChars(env, cfgJson, NULL) : NULL;
    const char *d = deviceId ? (*env)->GetStringUTFChars(env, deviceId, NULL) : NULL;
    char *res = omnibox_sync_webdav(c, d);
    if (c) (*env)->ReleaseStringUTFChars(env, cfgJson, c);
    if (d) (*env)->ReleaseStringUTFChars(env, deviceId, d);
    return take_rust_json(env, res);
}
