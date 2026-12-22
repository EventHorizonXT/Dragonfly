# OmniBox HarmonyOS Next Thin Shell (`apps/harmony-app`)

Zero-business-logic ArkTS / ArkUI shell styled with **Nocturne Cinema** tokens (`#09090B` obsidian canvas, `#E5A93C` cinema amber, concentric radii) and wired directly to the shared Rust core (`crates/core-ffi`).

## Architecture
- `entry/src/main/ets/bridge/OmniBoxBridge.ets` — Strictly thin async wrapper around `libomnibox_napi.so`. Zero HTTP calls or TVBox parsing in ArkTS.
- `entry/src/main/cpp/napi_init.cpp` — N-API C++ shim dispatching every `omnibox_*` FFI call off the ArkUI main thread via `napi_create_async_work`, streaming incremental search events through `napi_threadsafe_function`, and freeing every returned string via `omnibox_free_string`.
- `entry/src/main/ets/pages/Index.ets` — Floating 4-tab glass dock (`发现` / `搜索` / `直播` / `我的`), Discover grid, Aggregate Search, Detail sheet, History, Repo import, and encrypted WebDAV sync.
- `entry/src/main/ets/pages/PlayerPage.ets` — ArkUI `XComponent` + `@ohos.multimedia.media.AVPlayer` with resume `position_ms`, source switching with resume, and 5-second throttled `saveHistory`.

## Build & Integration Steps
1. Install the Rust HarmonyOS target:
   ```bash
   rustup target add aarch64-unknown-linux-ohos
   ```
2. Export your DevEco Studio OpenHarmony NDK path and build `libcore_ffi.so`:
   ```bash
   export OHOS_NDK_HOME=/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/native
   ./apps/harmony-app/scripts/build_ohos_core.sh
   ```
   This copies:
   - `target/aarch64-unknown-linux-ohos/release/libcore_ffi.so` → `entry/libs/arm64-v8a/`
   - `crates/core-ffi/include/omnibox_ffi.h` → `entry/src/main/cpp/include/`
3. Open `apps/harmony-app/` in **DevEco Studio**, configure signing, and run on an HarmonyOS Next phone/tablet/TV emulator or device.
