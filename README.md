<p align="center">
  <img src="docs/logo.png" width="128" height="128" alt="Dragonfly（蜻蜓）App Icon" />
</p>

<h1 align="center">Dragonfly · 蜻蜓</h1>

<p align="center">一款高性能、无广告、跨六端（<strong>macOS / Windows / Linux / iOS / Android & Android TV / HarmonyOS Next</strong>）的原生影视与 IPTV 直播客户端，兼容主流 TVBox / CatVod 订阅配置。</p>

## 核心架构

- **100% 共享 Rust 核心层**（`crates/core-*`）：
  - `core-model`：跨端强类型 DTO 与无 panic 统一错误模型 `AppError`
  - `core-config`：TVBox / CatVod 订阅拉取、图片隐写剥离（`**` + Base64）、非标准 JSON 清洗、多仓聚合与垃圾源过滤
  - `core-spider`：苹果 CMS v10 XML/JSON + `quickjs-jit` 独立沙箱（CatVod / `drpy` 规则源，32MB 内存上限与 8s 超时熔断）+ WebDAV / 网盘爬虫 + 并发流式聚合搜索（5s 单站超时熔断）
  - `core-live`：`#EXTM3U` & TVBox `分组,#genre#` TXT 解析、XMLTV / JSON EPG 节目单缓存、并发测活测速排序
  - `core-storage`：SQLite WAL 模式 + 外键约束 + ChaCha20-Poly1305 敏感凭据加密存储 + 脱敏滚动日志 + WebDAV 双向 Last-Write-Wins 跨端同步
  - `core-player`：跨平台 `PlayerBackend` 抽象 + 动态 `libmpv` 硬解封装（`hwdec=auto-safe`、外挂 ASS/SRT、5s 节流进度记忆、片头片尾跳过、同片换源无缝续播、指数退避重连）
  - `core-ffi`：C-ABI / HarmonyOS N-API 异步导出层
- **统一设计语言 · 三套平台形态**（`apps/nsh-app` + `apps/harmony-app`）：
  - **Nocturne Cinema（影院暗室）** 统一色彩与同心圆角体系
  - **Desktop**：Atelier Liquid Glass 液态玻璃工作台、可折叠侧栏、全局快捷键、拖放播放
  - **TV**：扁平简约高对比大屏影院（严格零模糊/零投影确保盒子满帧流畅）、完整 D-Pad 焦点引擎与行级焦点记忆、直播全屏双列左抽屉与数字键直达换台
  - **Mobile / HarmonyOS Next**：Infuse / VidHub 风格悬浮 4-Tab 液态玻璃底栏、竖屏选集 + 横屏手势播放（亮度/音量/进度/长按 2x）与直播右侧切台抽屉

## 发布节奏与版本规范

Dragonfly 采用严格日历版本制，详见 [RELEASING.md](./RELEASING.md)：

- **每日最多发布一个常规版本**：`vYY.MM.DD`（例如 `v26.12.22`）。
- **应急安全修复例外**：同一天如发生高危/应急安全修复，采用 `vYY.MM.DD_fix1`、`vYY.MM.DD_fix2` 递增编号。
- **其余改动顺延**：当日版本发布后的所有常规提交保留在 `main` 分支，等待下一个发布日统一发版。

## 下载安装

前往 [GitHub Releases](https://github.com/EventHorizonXT/Dragonfly/releases) 下载对应平台安装包及 `SHA256SUMS.txt`：

- **macOS (Apple Silicon)**：`Dragonfly-v26.12.22-macos-arm64.dmg`（可选安装 `brew install mpv` 自动启用硬解）
- **iOS (arm64)**：`Dragonfly-v26.12.22-ios-arm64-unsigned.ipa`（需自签或使用 AltStore / SideStore / TrollStore）
- **Android 手机版 (Android 8.0+, 64 位)**：`Dragonfly-Mobile-v26.12.22-android-arm64.apk`（独立包名 `dev.dragonfly.app`，液态玻璃触控布局）
- **Android TV 现代版 (Android 8.0+, 64 位 / 32 位)**：`Dragonfly-TV-v26.12.22-android8plus-arm64.apk` / `Dragonfly-TV-v26.12.22-android8plus-armv7.apk`（独立包名 `dev.dragonfly.tv`，强制大屏横屏与零模糊 D-Pad 焦点引擎）
- **Android TV 老盒子兼容专版 (Android 4.4+, 32 位)**：`Dragonfly-TV-v26.12.22-android4.4-armv7.apk`（`minSdk 19`、`armeabi-v7a`、原生轻量 TV 薄壳 + Rust `core-ffi` 内置现代 TLS，兼容 Android 4.4–7.x 老款 32 位电视盒子，工程位于 `apps/android-tv-legacy/`）
- **Windows (x86_64)**：`Dragonfly-v26.12.22-windows-x64.exe` / `portable.zip` / `.msix`
- **HarmonyOS Next**：源码位于 `apps/harmony-app/`，配合 `OHOS_NDK_HOME` 运行 `apps/harmony-app/scripts/build_ohos_core.sh` 后在 DevEco Studio 中构建 `.hap`

## 本地开发与验证

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
./tests/e2e/run_desktop_trace.sh
```
