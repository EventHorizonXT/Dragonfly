# Dragonfly（蜻蜓）`v26.12.24` 变更记录与 GPT 只读复核交接单

> **目的**：完整记录自 `0589c81`（`v26.12.23_fix5`）以来，覆盖后端重构、跨平台播放器自动回退架构、Android 单包整合、NSH 0.11.0 升级、Apple HIG 全篇 16 项精修与 3 条视觉降噪守则的全部变更，供 GPT 额度恢复后执行**只读复核（Read-Only Audit）**。

---

## 1. 版本与交付矩阵

- **发布版本号**：`v26.12.24`（Workspace / NSH `version = "26.12.24"`，Build / `versionCode = 2612241`）
- **基线对比**：`0589c81` → `f8a7cd8`（后端 Phases B0–B6）→ `v26.12.24` 发布提交
- **精简 6 包交付清单**：
  1. `Dragonfly-Setup-v26.12.24-windows-x64.exe` — Windows x64 安装程序
  2. `Dragonfly-Portable-v26.12.24-windows-x64.zip` — Windows x64 便携绿色版
  3. `Dragonfly-v26.12.24-macos-arm64.dmg` — macOS Apple Silicon (`arm64`) 磁盘映像
  4. `Dragonfly-v26.12.24-ios-universal.ipa` — iPhone + iPad 通用安装包（支持竖/横屏与 iPad 顶部悬浮 Tab）
  5. `Dragonfly-Mobile-v26.12.24-android.apk` — Android 手机 + 平板通用包（`minSdk 21`，`arm64-v8a` + `armeabi-v7a`，含 Media3 1.8.0 + NextLib FFmpeg）
  6. `Dragonfly-TV-v26.12.24-android-universal.apk` — Android TV 4.4–15 通用单包（`minSdk 19`，`arm64-v8a` + `armeabi-v7a`，API 19 32 位与 API 21+ 64/32 位统一分发）

---

## 2. 本次核心变更清单

### 2.1 跨平台播放内核与多级自动回退
- **Desktop（macOS / Windows）& iOS / iPadOS**（[crates/core-player/src/proxy.rs](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/crates/core-player/src/proxy.rs), [apps/nsh-app/src/state/mod.rs](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/nsh-app/src/state/mod.rs)）：
  - 在 `LocalMediaProxy` 新增 `/remux/{token}/stream.mp4` 实时 FFmpeg 转封装端点（`-c:v copy -c:a aac` 输出 fragmented MP4），支持 MKV / AC3 / EAC3 / DTS 等原生 AVPlayer 不兼容封装/音轨的零转码高画质兼容播放。
  - 原生 `<video>` 触发错误时自动尝试切换至 FFmpeg 兼容转封装（单次防死循环 `player_fallback_attempted`），并保留桌面 HUD 手动切换 `原生硬解 / FFmpeg兼容` 及 `外部播放` 按钮。
  - iOS / iPadOS 横屏调校浮层新增 `外部播放（Infuse / VLC）` 兜底入口（通过 `nsh_core::prelude::open_url` 唤起，并在 `Info.plist` 声明 `LSApplicationQueriesSchemes`：`infuse` / `vlc-x-callback` / `nplayer-http` / `nplayer-https`）。
- **Android 5.0–15（Mobile / Tablet / TV API 21+）**（[apps/android-app/app/build.gradle](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/android-app/app/build.gradle), [apps/android-app/app/src/main/java/dev/dragonfly/android/player/ExoPlayerHolder.java](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/android-app/app/src/main/java/dev/dragonfly/android/player/ExoPlayerHolder.java), [PlayerActivity.java](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/android-app/app/src/main/java/dev/dragonfly/android/player/PlayerActivity.java)）：
  - 升级 **Jetpack Media3 1.8.0** 并集成 **NextLib FFmpeg 扩展**（`io.github.anilbeesetti:nextlib-media3ext:1.8.0-0.9.0`），封装 `NextRenderersFactory`。
  - 默认 `DECODER_AUTO`（硬解优先，AC3/EAC3/DTS/TrueHD/FLAC 自动回退 FFmpeg 软解）；解码异常时自动降级 `DECODER_FFMPEG_PREFER` 并串联 `LocalProxyServer`，支持 OSD 实时切换 `智能硬解 / FFmpeg软解`。
- **Android 4.4（API 19，内置于 Universal TV APK）**（[apps/android-tv-legacy/src/dev/dragonfly/tv/legacy/PlayerActivity.java](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/android-tv-legacy/src/dev/dragonfly/tv/legacy/PlayerActivity.java)）：
  - 补齐菜单键唤起系统外部播放器兜底（优先走 Rust `LocalMediaProxy` 代理地址）。

### 2.2 Android 通用单包整合（含 Android 4.4–15 TV 合一）
- **通用 TV 单包**（[apps/android-app/app/src/tv/AndroidManifest.xml](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/android-app/app/src/tv/AndroidManifest.xml), [TvBootActivity.java](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/android-app/app/src/tv/java/dev/dragonfly/android/TvBootActivity.java), [ModernAppInit.java](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/android-app/app/src/main/java/dev/dragonfly/android/ModernAppInit.java)）：
  - 将原先分离的 Android 4.4 32 位包与 Android 5.0–15 现代 TV 包合并为单包（`minSdk 19`，`MultiDexApplication`，v1+v2 双签名）。
  - `DragonflyApp` 在 API < 21 时跳过任何 Media3/OkHttp 类加载，通过 `TvBootActivity` 路由至轻量级原生 API-19 TV 界面；Manifest 显式移除 `androidx.startup.InitializationProvider` 避免冷启动崩溃（已验 `ZERO_PROVIDERS_API19_SAFE`）。
  - `armeabi-v7a/libdragonfly_core.so` 采用 NDK 25 (API 19) + `api19_compat.c` 编译，双导出现代 25 个 + 兼容 20 个 JNI 符号，经 `llvm-readelf` 100% 校验所有动态未定义符号均存在于 Android 4.4 Bionic。
- **Android 手机 + 平板自适应**（[apps/android-app/app/src/main/java/dev/dragonfly/android/ui/MainActivity.java](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/android-app/app/src/main/java/dev/dragonfly/android/ui/MainActivity.java)）：
  - 按屏幕宽度动态调整海报列数与平板双栏直播布局。

### 2.3 NSH 0.11.0 升级 & 全四端 UI/UX（Phase U1 + Apple HIG 16 项精修 + 3 条避雷准则）
- **工具链**：升级 `nsh` CLI 与依赖至 `0.11.0`，迁移 `file_dialog().open_file()`。
- **色彩与视觉降噪**：
  - 统一钛黑与冰雾蓝宝石色系（Dark `#4A9EFF` / Light `#0071E3`），修复浅色模式续播按钮双蓝不一致。
  - **严格材质分层**：液态玻璃仅保留在悬浮顶栏、底部/顶部导航胶囊、播放器 HUD 与 Toast；内容卡片（设置 / 我的 / 直播测速结果 / 海报右键菜单 / 拖放蒙层）零毛玻璃，采用干净 `theme().card` + 1px 发丝线；[design/surface.rs](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/nsh-app/src/design/surface.rs) 阴影强度下调约 35%。
  - **单主按钮克制**：移除 Desktop 侧栏底部冗余蓝卡（仓库入口统一收口到顶栏），将桌面搜索按钮、直播测速按钮、Mine 同步/导出/仓库配置按钮全部降级为静谧单色次级样式。
  - 移除面向普通消费者的 UI 形态切换器，仅在设置底部折叠保留开发者布局预览。
- **Apple TV 级横屏播放器**：
  - [mobile/player.rs](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/nsh-app/src/layouts/mobile/player.rs) 重做为 `GlassKind::MediaGlass` 清透液态玻璃，中心视频无遮挡视野 >75%，亮度/音量/外部播放收纳进右上角悬浮调校层（零布局抖动）。
- **iPadOS 26 适配**：
  - [mobile/dock.rs](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/nsh-app/src/layouts/mobile/dock.rs) 在 iPad 常规宽度（`w >= 700 && h >= 540`）自动切换为顶部居中悬浮液态玻璃胶囊 Tab（图标+标签横向并排），完整释放底部画布；支持 5 列海报墙、8 列选集、满高双栏直播分屏、双列我的页与妙控键盘快捷键。
- **全篇 Apple HIG 进阶 10 项**：
  1. **系统 MediaSession**：[state/mod.rs](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/nsh-app/src/state/mod.rs) 接入 `set_media_metadata` / `set_media_playback_state` / `set_media_action_handler`（锁屏 / 控制中心 / AirPods / Mac 媒体键）。
  2. **三段外观「跟随系统 / 深色 / 浅色」**：[design/tokens.rs](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/nsh-app/src/design/tokens.rs) 新增 `is_store_dark()` 动态响应 `Appearance::System` + `dark()`。
  3. **原生 `ScrollEdgeEffect`**：Desktop 顶栏、iPad 顶部 Tab 与 iPhone 底部浮岛绑定 `scroll_edge_element`。
  4. **原生 Taptic Engine 触感**：关键交互与结果反馈接入 `haptic(...)`。
  5. **搜索框一键清除 `×` + 平台快捷键徽标**：[desktop/topbar.rs](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/nsh-app/src/layouts/desktop/topbar.rs) 与 [mobile/search.rs](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/nsh-app/src/layouts/mobile/search.rs) 补齐动态清除按钮与 `key_label` 平台自适应徽标。
  6. **全套 macOS / iPadOS 快捷键 + 海报右键/长按菜单**：补齐 `⌘,`、`⌘F`、`⌘O`、`⌘R`、`⌘1–5`、`M`、`[`/`]`、`N`/`P`、`⌘⇧F`；[components/media_art.rs](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/nsh-app/src/components/media_art.rs) 实现轻量级右键/长按快捷菜单。
  7. **桌面拖放悬停高亮**：[desktop/mod.rs](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/nsh-app/src/layouts/desktop/mod.rs) 接入 `on_file_drag_enter` / `on_file_drag_leave` 显示清晰投放提示蒙层。
  8. **直播 `★ 收藏` 分组 + 换台连接胶囊**：[desktop/live.rs](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/nsh-app/src/layouts/desktop/live.rs) 与 [mobile/live.rs](file:///Volumes/HarmonySSD/DevWorkspace/Projects/Home/Developer/TVBOX/apps/nsh-app/src/layouts/mobile/live.rs) 支持 SQLite 持久化的收藏频道分组、实心/空心双形态星标与瞬态换台胶囊。
  9. **物理阻尼动效 + `reduce_motion()` + 桌面 Tooltip + 移动端 44pt+ `hit_slop`**：统一采用 `cubic-bezier(0.22, 1, 0.36, 1)`，全局尊重系统减弱动态效果；补齐桌面纯图标按钮悬浮 Tooltip 与移动端小圆钮隐形扩大触控热区。
  10. **Apple Writing / Alerts / VoiceOver + TV 5 列安全边距**：精简破坏性弹窗按钮为动词（`清空` / `删除` / `移出`），接入 `announce_for_accessibility`；TV 首页 48px 安全边距下卡宽调整为 `218×260`（`1178px <= 1184px`）恢复完美满排 5 列，且海报去除左上角年份黑块。
- **附加修复**：修复窄窗（`< 760px`）Desktop 侧栏抽屉遮罩拦截点击的问题与矮窗侧栏顶部滚动保护。

---

## 3. 已完成的自动化与实机验证证据

- `cargo fmt --all -- --check` — PASS
- `cargo clippy --workspace --all-targets -- -D warnings` — PASS（0 warnings）
- `cargo test --workspace` — PASS（含 `core-player::proxy::tests::remux_endpoint_streams_valid_fmp4_when_ffmpeg_available` 真实合成 AC3 MKV 转封装 fMP4 单测）
- `nsh check apps/nsh-app` — PASS
- `./tests/e2e/run_desktop_trace.sh` — **21/21 PASS**（含新增 iPad 1024×768 顶部 Tab + 外接键盘 + 渐进式披露测试，以及 Apple HIG 10 项进阶测试）
- SPEC 分层红线检查：`apps/nsh-app/Cargo.toml` 零 `reqwest` / `serde_json`
- 原生 macOS 渲染截屏验收：全部 13 张受影响截图经高分辨率人工逐像素检查通过
- Android 校验：JVM 单测 PASS、`apksigner --min-sdk-version 21/19` PASS、`llvm-readelf` API-19 动态符号 0 缺失、Merged Manifest `ZERO_PROVIDERS_API19_SAFE`

---

## 4. 留给 GPT 额度恢复后的只读复核清单（Read-Only Audit Checklist）

请 GPT 在**不修改仓库文件的前提下**，重点逐项复查以下 7 个高风险面并给出 `APPROVE` 或 `CHANGES_REQUESTED` 结论：

1. **安全与代理边界（`crates/core-player/src/proxy.rs`）**：
   - 核查 `/remux/{token}/stream.mp4` 端点是否严格受限于已注册 token（防 SSRF / 任意 URL 注入 / FFmpeg 命令参数注入）、FFmpeg 子进程超时与客户端断开时的进程回收是否干净（无僵尸进程泄漏）。
2. **Android 4.4（API 19）通用单包兼容性（`apps/android-app`）**：
   - 核查 `DragonflyApp`、`TvBootActivity`、`ModernAppInit` 与 merged `AndroidManifest.xml`，确认在 API 19 Dalvik 环境下冷启动与运行过程中不会触发任何 API 21+ 类的提前 verify/load 错误或 AndroidX Startup 崩溃。
3. **NSH 分层红线与 TV 性能红线**：
   - 核查 `apps/nsh-app/Cargo.toml` 与 `apps/nsh-app/src/` 无直接网络请求/JSON 解析泄漏；核查 `apps/nsh-app/src/layouts/tv/` 保持严格 `0 blur / 0 shadow` 与 48px 安全边距下 5 列无折行/无焦点环裁剪。
4. **状态竞态与生命周期（`apps/nsh-app/src/state/mod.rs`）**：
   - 核查 `bind_system_media_session()` 的 `effect` 在切换路由/退出播放/迷你窗/画中画时是否准确清理或更新 Now Playing 状态；核查 `live_switching_banner` 与 `live_favorite_channels` 的持久化及并发切换安全性。
5. **浅色 / 深色 / 跟随系统一致性**：
   - 核查全站所有视图是否均通过 `is_store_dark(store)` 响应 `"system"` 模式动态昼夜切换，不存在遗漏硬编码颜色或浅色对比度不达标元素。
6. **模态与快捷键优先级（`desktop/mod.rs` & `mobile/mod.rs`）**：
   - 核查输入框编辑态（`When::NotEditing` vs `When::Always`）下 `M` / `[` / `]` / `N` / `P` / `F` / `Space` 不会劫持正常打字；核查 `Esc` 层级栈顺序（右键菜单 → 确认弹窗 → 仓库弹窗 → 侧栏抽屉 → 站点选择器 → Inspector → 全屏 → 小窗 → 返回）。
7. **6 包发布产物完整性核验**：
   - 核查 `v26.12.24` Release 中的 6 个安装包文件名、架构、签名、Info.plist（iOS ATS 与 `UIDeviceFamily = [1, 2]`、`LSApplicationQueriesSchemes`）及 SHA-256 校验值。

---

## 5. `v26.12.24` 正式产物实测校验清单（SHA-256）

| 产物文件名 | 大小（字节） | 关键验证证据 | SHA-256 |
| --- | ---: | --- | --- |
| `Dragonfly-Setup-v26.12.24-windows-x64.exe` | 12,688,517 | PE32 GUI NSIS LZMA 安装包，多分辨率 `.ico` + 卸载注册表 | `90fb34d0f96d009fdec7b35fca253753d239eae3bcc8eb6b1d9bb70484894b39` |
| `Dragonfly-Portable-v26.12.24-windows-x64.zip` | 16,515,438 | `unzip -t` OK，含 `Dragonfly/Dragonfly.exe` + `nsh/` | `212884d4eb845e332779c0b13286d2b5f2fb6a629259b4b1c1491b5b76515610` |
| `Dragonfly-v26.12.24-macos-arm64.dmg` | 17,313,698 | `hdiutil verify` VALID，`codesign --verify --deep --strict` OK，ATS=true | `f93c265f0e59f7235d1cda81db58316b7e78a3a87de88f0904d6c7afd9b83a7b` |
| `Dragonfly-v26.12.24-ios-universal.ipa` | 18,686,564 | `SideSign`+`CodeSignKit`+`libarchive` 实测通过，`bplist00`，零 `csize>usize`，`UIDeviceFamily=[1,2]`，ATS=true | `b4bf53eca1eb16076cbc2fa884d686cce959849f2e23374ef9c27d908c4f4abe` |
| `Dragonfly-Mobile-v26.12.24-android.apk` | 29,308,519 | `apksigner --min-sdk-version 21` OK，双 ABI + Media3 1.8.0 + NextLib FFmpeg | `6ecd65d701cf194f03d12df60e3c668d96ee65ad18c2acf28e615f7b6914e698` |
| `Dragonfly-TV-v26.12.24-android-universal.apk` | 29,538,702 | `apksigner --min-sdk-version 19` OK，`<provider>=0`，API-19 Bionic 0 缺失 | `c1574b9578fc5a8c0253c34587d5266f61803c4ae7c6f91f433aad6c5b3185b4` |
