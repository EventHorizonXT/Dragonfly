#ifndef OMNIBOX_FFI_H
#define OMNIBOX_FFI_H

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef void (*omnibox_search_callback_t)(const char *event_json, void *user_data);

void omnibox_free_string(char *ptr);
char *omnibox_init_app(const char *data_dir);
char *omnibox_get_state(void);

char *omnibox_sync_repo(const char *url);
char *omnibox_sync_repo_named(const char *url, const char *custom_name);
char *omnibox_activate_repo(const char *repo_id);
char *omnibox_rename_repo(const char *repo_id, const char *new_name);
char *omnibox_delete_repo(const char *repo_id);
char *omnibox_set_home_site(const char *repo_id, const char *site_key);

char *omnibox_get_home(const char *site_key);
char *omnibox_get_category(const char *site_key, const char *tid, uint32_t page);
char *omnibox_get_category_filtered(const char *site_key, const char *tid, uint32_t page, const char *filters_json);
char *omnibox_search_stream(const char *keyword, uint32_t page, omnibox_search_callback_t callback, void *user_data);
char *omnibox_search_json(const char *keyword, uint32_t page);
char *omnibox_get_detail(const char *site_key, const char *vod_id);
char *omnibox_resolve_play(const char *site_key, const char *flag, const char *url);

char *omnibox_save_history(const char *history_json);
char *omnibox_get_history(const char *site_key, const char *vod_id);
char *omnibox_list_history(uint32_t limit, uint32_t offset);
char *omnibox_delete_history(const char *site_key, const char *vod_id);
char *omnibox_clear_history(void);

char *omnibox_is_favorite(const char *site_key, const char *vod_id);
char *omnibox_list_favorites(uint32_t limit, uint32_t offset);
char *omnibox_toggle_favorite(const char *favorite_json);

char *omnibox_list_site_rules(void);
char *omnibox_upsert_site_rule(const char *rule_json);

char *omnibox_load_live(const char *url);
char *omnibox_get_epg_current_next(const char *channel_name, const char *date_ymd, int64_t now_ts);
char *omnibox_probe_live_urls(const char *urls_json, const char *headers_json);

char *omnibox_proxy_stream(const char *url, const char *headers_json, bool is_live);
char *omnibox_proxy_image(const char *url);

char *omnibox_get_kv(const char *key);
char *omnibox_set_kv(const char *key, const char *value);
char *omnibox_set_kv_batch(const char *entries_json);
char *omnibox_set_remote_jar_bridge(const char *url, const char *pin);
char *omnibox_sync_webdav(const char *config_json, const char *device_id);
char *omnibox_export_logs(uint32_t limit);

char *omnibox_update_get_prefs(void);
char *omnibox_update_set_prefs(const char *prefs_json);
char *omnibox_update_check(const char *current_version, uint64_t build_code, const char *platform, const char *route_override);
char *omnibox_update_start_download(const char *asset_json, const char *dest_dir, const char *route_override);
char *omnibox_update_poll_download(uint64_t task_id);
char *omnibox_update_cancel_download(uint64_t task_id);

#ifdef __cplusplus
}
#endif

#endif /* OMNIBOX_FFI_H */
