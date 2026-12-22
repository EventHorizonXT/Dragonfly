#ifndef OMNIBOX_FFI_H
#define OMNIBOX_FFI_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef void (*omnibox_search_callback_t)(const char *event_json, void *user_data);

void omnibox_free_string(char *ptr);
char *omnibox_init_app(const char *data_dir);
char *omnibox_sync_repo(const char *url);
char *omnibox_get_home(const char *site_key);
char *omnibox_search_stream(const char *keyword, uint32_t page, omnibox_search_callback_t callback, void *user_data);
char *omnibox_get_detail(const char *site_key, const char *vod_id);
char *omnibox_resolve_play(const char *site_key, const char *flag, const char *url);
char *omnibox_save_history(const char *history_json);
char *omnibox_list_history(uint32_t limit, uint32_t offset);
char *omnibox_sync_webdav(const char *config_json, const char *device_id);

#ifdef __cplusplus
}
#endif

#endif /* OMNIBOX_FFI_H */
