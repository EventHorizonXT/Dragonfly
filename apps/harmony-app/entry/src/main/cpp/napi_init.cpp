/**
 * HarmonyOS Next N-API C++ shim bridging ArkTS <-> `crates/core-ffi` (`omnibox_ffi.h`).
 * Every Rust call executes off the ArkUI main thread via `napi_create_async_work`,
 * and every returned UTF-8 JSON buffer is freed via `omnibox_free_string`.
 */
#include <cstdint>
#include <string>
#include <vector>

#include "napi/native_api.h"
#include "omnibox_ffi.h"

namespace {

std::string ReadStringArg(napi_env env, napi_value value) {
  if (value == nullptr) {
    return {};
  }
  napi_valuetype type = napi_undefined;
  if (napi_typeof(env, value, &type) != napi_ok || type != napi_string) {
    return {};
  }
  size_t length = 0;
  if (napi_get_value_string_utf8(env, value, nullptr, 0, &length) != napi_ok) {
    return {};
  }
  std::string out(length, '\0');
  if (length > 0) {
    napi_get_value_string_utf8(env, value, out.data(), length + 1, &length);
  }
  return out;
}

uint32_t ReadUint32Arg(napi_env env, napi_value value) {
  uint32_t out = 0;
  napi_get_value_uint32(env, value, &out);
  return out;
}

uint64_t ReadUint64Arg(napi_env env, napi_value value) {
  if (value == nullptr) {
    return 0;
  }
  napi_valuetype type = napi_undefined;
  if (napi_typeof(env, value, &type) != napi_ok || type != napi_number) {
    return 0;
  }
  int64_t signed_val = 0;
  if (napi_get_value_int64(env, value, &signed_val) != napi_ok || signed_val <= 0) {
    return 0;
  }
  return static_cast<uint64_t>(signed_val);
}

std::string TakeRustString(char *ptr) {
  if (ptr == nullptr) {
    return R"({"ok":false,"error":"null pointer from core-ffi"})";
  }
  std::string out(ptr);
  omnibox_free_string(ptr);
  return out;
}

struct AsyncJsonWork {
  napi_async_work work = nullptr;
  napi_deferred deferred = nullptr;
  std::string arg0;
  std::string arg1;
  std::string arg2;
  uint32_t u0 = 0;
  uint32_t u1 = 0;
  uint64_t u64 = 0;
  std::string result_json;
  napi_threadsafe_function tsfn = nullptr;
};

void CompleteAsyncJson(napi_env env, napi_status /*status*/, void *data) {
  auto *ctx = static_cast<AsyncJsonWork *>(data);
  napi_value js_result = nullptr;
  napi_create_string_utf8(env, ctx->result_json.c_str(), ctx->result_json.size(), &js_result);
  napi_resolve_deferred(env, ctx->deferred, js_result);
  if (ctx->tsfn != nullptr) {
    napi_release_threadsafe_function(ctx->tsfn, napi_tsfn_release);
  }
  napi_delete_async_work(env, ctx->work);
  delete ctx;
}

napi_value QueueAsync(napi_env env, AsyncJsonWork *ctx, const char *name,
                      napi_async_execute_callback exec_fn) {
  napi_value promise = nullptr;
  if (napi_create_promise(env, &ctx->deferred, &promise) != napi_ok) {
    if (ctx->tsfn != nullptr) {
      napi_release_threadsafe_function(ctx->tsfn, napi_tsfn_abort);
    }
    delete ctx;
    return nullptr;
  }
  napi_value resource_name = nullptr;
  napi_create_string_utf8(env, name, NAPI_AUTO_LENGTH, &resource_name);
  if (napi_create_async_work(env, nullptr, resource_name, exec_fn, CompleteAsyncJson, ctx,
                             &ctx->work) != napi_ok) {
    napi_value err_str = nullptr;
    napi_create_string_utf8(env, R"({"ok":false,"error":"failed to create async work"})",
                             NAPI_AUTO_LENGTH, &err_str);
    napi_resolve_deferred(env, ctx->deferred, err_str);
    if (ctx->tsfn != nullptr) {
      napi_release_threadsafe_function(ctx->tsfn, napi_tsfn_abort);
    }
    delete ctx;
    return promise;
  }
  if (napi_queue_async_work(env, ctx->work) != napi_ok) {
    napi_value err_str = nullptr;
    napi_create_string_utf8(env, R"({"ok":false,"error":"failed to queue async work"})",
                             NAPI_AUTO_LENGTH, &err_str);
    napi_resolve_deferred(env, ctx->deferred, err_str);
    if (ctx->tsfn != nullptr) {
      napi_release_threadsafe_function(ctx->tsfn, napi_tsfn_abort);
    }
    napi_delete_async_work(env, ctx->work);
    delete ctx;
    return promise;
  }
  return promise;
}

void CallSearchJsCallback(napi_env env, napi_value js_cb, void * /*context*/, void *data) {
  auto *payload = static_cast<std::string *>(data);
  if (env != nullptr && js_cb != nullptr) {
    napi_value undefined = nullptr;
    napi_get_undefined(env, &undefined);
    napi_value js_str = nullptr;
    napi_create_string_utf8(env, payload->c_str(), payload->size(), &js_str);
    napi_call_function(env, undefined, js_cb, 1, &js_str, nullptr);
  }
  delete payload;
}

void SearchEventTrampoline(const char *event_json, void *user_data) {
  auto *tsfn = static_cast<napi_threadsafe_function>(user_data);
  if (tsfn == nullptr || event_json == nullptr) {
    return;
  }
  auto *heap_json = new std::string(event_json);
  if (napi_call_threadsafe_function(tsfn, heap_json, napi_tsfn_nonblocking) != napi_ok) {
    delete heap_json;
  }
}

napi_value InitApp(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value args[1];
  napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
  auto *ctx = new AsyncJsonWork();
  ctx->arg0 = (argc >= 1) ? ReadStringArg(env, args[0]) : "";
  return QueueAsync(env, ctx, "omnibox_init_app", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    c->result_json = TakeRustString(omnibox_init_app(c->arg0.c_str()));
  });
}

napi_value GetState(napi_env env, napi_callback_info /*info*/) {
  auto *ctx = new AsyncJsonWork();
  return QueueAsync(env, ctx, "omnibox_get_state", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    c->result_json = TakeRustString(omnibox_get_state());
  });
}

napi_value SetHomeSite(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value args[2];
  napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
  auto *ctx = new AsyncJsonWork();
  ctx->arg0 = (argc >= 1) ? ReadStringArg(env, args[0]) : "";
  ctx->arg1 = (argc >= 2) ? ReadStringArg(env, args[1]) : "";
  return QueueAsync(env, ctx, "omnibox_set_home_site", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    c->result_json = TakeRustString(omnibox_set_home_site(c->arg0.c_str(), c->arg1.c_str()));
  });
}

napi_value SyncRepo(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value args[1];
  napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
  auto *ctx = new AsyncJsonWork();
  ctx->arg0 = (argc >= 1) ? ReadStringArg(env, args[0]) : "";
  return QueueAsync(env, ctx, "omnibox_sync_repo", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    c->result_json = TakeRustString(omnibox_sync_repo(c->arg0.c_str()));
  });
}

napi_value GetHome(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value args[1];
  napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
  auto *ctx = new AsyncJsonWork();
  ctx->arg0 = (argc >= 1) ? ReadStringArg(env, args[0]) : "";
  return QueueAsync(env, ctx, "omnibox_get_home", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    c->result_json = TakeRustString(omnibox_get_home(c->arg0.c_str()));
  });
}

napi_value SearchStream(napi_env env, napi_callback_info info) {
  size_t argc = 3;
  napi_value args[3];
  napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
  auto *ctx = new AsyncJsonWork();
  ctx->arg0 = (argc >= 1) ? ReadStringArg(env, args[0]) : "";
  ctx->u0 = (argc >= 2) ? ReadUint32Arg(env, args[1]) : 1;

  if (argc >= 3) {
    napi_value res_name = nullptr;
    napi_create_string_utf8(env, "omnibox_search_cb", NAPI_AUTO_LENGTH, &res_name);
    napi_create_threadsafe_function(env, args[2], nullptr, res_name, 0, 1, nullptr, nullptr,
                                    nullptr, CallSearchJsCallback, &ctx->tsfn);
  }

  return QueueAsync(env, ctx, "omnibox_search_stream", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    c->result_json = TakeRustString(
        omnibox_search_stream(c->arg0.c_str(), c->u0,
                              c->tsfn != nullptr ? SearchEventTrampoline : nullptr, c->tsfn));
  });
}

napi_value GetDetail(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value args[2];
  napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
  auto *ctx = new AsyncJsonWork();
  ctx->arg0 = (argc >= 1) ? ReadStringArg(env, args[0]) : "";
  ctx->arg1 = (argc >= 2) ? ReadStringArg(env, args[1]) : "";
  return QueueAsync(env, ctx, "omnibox_get_detail", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    c->result_json = TakeRustString(omnibox_get_detail(c->arg0.c_str(), c->arg1.c_str()));
  });
}

napi_value ResolvePlay(napi_env env, napi_callback_info info) {
  size_t argc = 3;
  napi_value args[3];
  napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
  auto *ctx = new AsyncJsonWork();
  ctx->arg0 = (argc >= 1) ? ReadStringArg(env, args[0]) : "";
  ctx->arg1 = (argc >= 2) ? ReadStringArg(env, args[1]) : "";
  ctx->arg2 = (argc >= 3) ? ReadStringArg(env, args[2]) : "";
  return QueueAsync(env, ctx, "omnibox_resolve_play", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    c->result_json =
        TakeRustString(omnibox_resolve_play(c->arg0.c_str(), c->arg1.c_str(), c->arg2.c_str()));
  });
}

napi_value SaveHistory(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value args[1];
  napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
  auto *ctx = new AsyncJsonWork();
  ctx->arg0 = (argc >= 1) ? ReadStringArg(env, args[0]) : "";
  return QueueAsync(env, ctx, "omnibox_save_history", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    c->result_json = TakeRustString(omnibox_save_history(c->arg0.c_str()));
  });
}

napi_value ListHistory(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value args[2];
  napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
  auto *ctx = new AsyncJsonWork();
  ctx->u0 = (argc >= 1) ? ReadUint32Arg(env, args[0]) : 50;
  ctx->u1 = (argc >= 2) ? ReadUint32Arg(env, args[1]) : 0;
  return QueueAsync(env, ctx, "omnibox_list_history", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    c->result_json = TakeRustString(omnibox_list_history(c->u0, c->u1));
  });
}

napi_value SyncWebDav(napi_env env, napi_callback_info info) {
  size_t argc = 2;
  napi_value args[2];
  napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
  auto *ctx = new AsyncJsonWork();
  ctx->arg0 = (argc >= 1) ? ReadStringArg(env, args[0]) : "";
  ctx->arg1 = (argc >= 2) ? ReadStringArg(env, args[1]) : "omnibox-harmony";
  return QueueAsync(env, ctx, "omnibox_sync_webdav", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    c->result_json = TakeRustString(omnibox_sync_webdav(c->arg0.c_str(), c->arg1.c_str()));
  });
}

napi_value UpdateGetPrefs(napi_env env, napi_callback_info /*info*/) {
  auto *ctx = new AsyncJsonWork();
  return QueueAsync(env, ctx, "omnibox_update_get_prefs", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    c->result_json = TakeRustString(omnibox_update_get_prefs());
  });
}

napi_value UpdateSetPrefs(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value args[1];
  napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
  auto *ctx = new AsyncJsonWork();
  ctx->arg0 = (argc >= 1) ? ReadStringArg(env, args[0]) : "";
  return QueueAsync(env, ctx, "omnibox_update_set_prefs", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    c->result_json = TakeRustString(omnibox_update_set_prefs(c->arg0.c_str()));
  });
}

napi_value UpdateCheck(napi_env env, napi_callback_info info) {
  size_t argc = 4;
  napi_value args[4];
  napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
  auto *ctx = new AsyncJsonWork();
  ctx->arg0 = (argc >= 1) ? ReadStringArg(env, args[0]) : "";
  ctx->u64 = (argc >= 2) ? ReadUint64Arg(env, args[1]) : 0;
  ctx->arg1 = (argc >= 3) ? ReadStringArg(env, args[2]) : "";
  ctx->arg2 = (argc >= 4) ? ReadStringArg(env, args[3]) : "";
  return QueueAsync(env, ctx, "omnibox_update_check", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    const char *route_override = c->arg2.empty() ? nullptr : c->arg2.c_str();
    c->result_json = TakeRustString(
        omnibox_update_check(c->arg0.c_str(), c->u64, c->arg1.c_str(), route_override));
  });
}

napi_value UpdateStartDownload(napi_env env, napi_callback_info info) {
  size_t argc = 3;
  napi_value args[3];
  napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
  auto *ctx = new AsyncJsonWork();
  ctx->arg0 = (argc >= 1) ? ReadStringArg(env, args[0]) : "";
  ctx->arg1 = (argc >= 2) ? ReadStringArg(env, args[1]) : "";
  ctx->arg2 = (argc >= 3) ? ReadStringArg(env, args[2]) : "";
  return QueueAsync(env, ctx, "omnibox_update_start_download", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    const char *route_override = c->arg2.empty() ? nullptr : c->arg2.c_str();
    c->result_json = TakeRustString(
        omnibox_update_start_download(c->arg0.c_str(), c->arg1.c_str(), route_override));
  });
}

napi_value UpdatePollDownload(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value args[1];
  napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
  auto *ctx = new AsyncJsonWork();
  ctx->u64 = (argc >= 1) ? ReadUint64Arg(env, args[0]) : 0;
  return QueueAsync(env, ctx, "omnibox_update_poll_download", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    c->result_json = TakeRustString(omnibox_update_poll_download(c->u64));
  });
}

napi_value UpdateCancelDownload(napi_env env, napi_callback_info info) {
  size_t argc = 1;
  napi_value args[1];
  napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
  auto *ctx = new AsyncJsonWork();
  ctx->u64 = (argc >= 1) ? ReadUint64Arg(env, args[0]) : 0;
  return QueueAsync(env, ctx, "omnibox_update_cancel_download", [](napi_env, void *data) {
    auto *c = static_cast<AsyncJsonWork *>(data);
    c->result_json = TakeRustString(omnibox_update_cancel_download(c->u64));
  });
}

napi_value InitModule(napi_env env, napi_value exports) {
  napi_property_descriptor desc[] = {
      {"initApp", nullptr, InitApp, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"getState", nullptr, GetState, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"setHomeSite", nullptr, SetHomeSite, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"syncRepo", nullptr, SyncRepo, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"getHome", nullptr, GetHome, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"searchStream", nullptr, SearchStream, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"getDetail", nullptr, GetDetail, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"resolvePlay", nullptr, ResolvePlay, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"saveHistory", nullptr, SaveHistory, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"listHistory", nullptr, ListHistory, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"syncWebDav", nullptr, SyncWebDav, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"updateGetPrefs", nullptr, UpdateGetPrefs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"updateSetPrefs", nullptr, UpdateSetPrefs, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"updateCheck", nullptr, UpdateCheck, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"updateStartDownload", nullptr, UpdateStartDownload, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"updatePollDownload", nullptr, UpdatePollDownload, nullptr, nullptr, nullptr, napi_default, nullptr},
      {"updateCancelDownload", nullptr, UpdateCancelDownload, nullptr, nullptr, nullptr, napi_default, nullptr},
  };
  napi_define_properties(env, exports, sizeof(desc) / sizeof(desc[0]), desc);
  return exports;
}

napi_module omnibox_module = {
    .nm_version = 1,
    .nm_flags = 0,
    .nm_filename = nullptr,
    .nm_register_func = InitModule,
    .nm_modname = "omnibox_napi",
    .nm_priv = nullptr,
    .reserved = {0},
};

}  // namespace

extern "C" __attribute__((constructor)) void RegisterOmniBoxModule(void) {
  napi_module_register(&omnibox_module);
}
