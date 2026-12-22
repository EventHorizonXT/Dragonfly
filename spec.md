# 项目开发书：OmniBox（六端原生全平台影视客户端）

## 1. 项目定位与架构总览

构建一款高性能、无广告、跨六端（iOS / Android & Android TV / macOS / Windows / Linux / HarmonyOS）的原生影视与直播客户端，兼容主流 TVBox / CatVod 订阅配置。

- **技术栈**：
  - **核心层**：Rust Workspace（业务逻辑、网络、解析、JS 引擎、数据库、状态机 100% 共享）。
  - **五端 UI**：**NSH (Native Shell)** 驱动 iOS / Android(含 TV) / macOS / Windows / Linux 原生视图。
  - **鸿蒙 UI**：HarmonyOS Next (ArkTS / ArkUI) 薄壳，通过 NAPI 绑定同一套 Rust 核心（`core-ffi`）。
- **数据源策略**：
  - 全平台主力支持：`CMS XML/JSON (type 0/1)`、`CatVod / drpy JS 源 (type 3, QuickJS 执行)`、`网盘/WebDAV`、`IPTV (M3U/TXT + EPG)`。
  - 传统 `spider.jar`（Android DEX）仅作为 Android 端可选扩展，不阻塞其余五端。
- **三态 UI 原则**：共享同一套状态机，按设备形态严格拆分三套布局（`tv` / `mobile` / `desktop`），并在设置中允许手动覆盖。

---

## 2. 仓库目录结构（Monorepo）

```text
omnibox/
├── Cargo.toml                  # Rust Workspace 根配置
├── rust-toolchain.toml         # 锁定稳定版工具链与交叉编译 target
├── crates/
│   ├── core-model/             # 全局共享数据结构、错误码、DTO（无重依赖）
│   ├── core-config/            # 订阅拉取、图片隐写剥离、非标准 JSON 清洗、多仓管理
│   ├── core-spider/            # CMS(XML/JSON) + QuickJS(drpy/CatVod) + 网盘/WebDAV + 聚合搜索
│   ├── core-live/              # M3U/TXT 解析、EPG 节目单、并发测活与测速
│   ├── core-storage/           # SQLite (rusqlite/sqlx) + WebDAV 跨端同步
│   ├── core-player/            # PlayerBackend Trait、播放状态机、进度记忆与换源续播
│   └── core-ffi/               # HarmonyOS NAPI / C-ABI 导出层
├── apps/
│   ├── nsh-app/                # NSH 主工程（iOS / Android / Android TV / macOS / Windows / Linux）
│   │   └── src/
│   │       ├── state/          # 全局响应式 Store（订阅 core-* 异步事件流）
│   │       ├── router/         # 统一路由表
│   │       ├── layouts/
│   │       │   ├── tv/         # 影视仓/蜂蜜风格：D-Pad 焦点引擎、海报墙、直播抽屉
│   │       │   ├── mobile/     # Infuse/VidHub 风格：底部 4 Tab、手势播放、画中画/投屏
│   │       │   └── desktop/    # 侧边栏 + 顶部搜索 + 键鼠快捷键 + 拖放播放
│   │       └── components/     # 跨布局复用组件（海报卡、选集胶囊、播放控制浮层）
│   └── harmony-app/            # HarmonyOS Next ArkTS 薄壳工程
└── tests/
    ├── fixtures/               # Mock 订阅 JSON、图片隐写样本、drpy JS 样本、M3U 样本
    └── e2e/                    # nsh test 无头 UI 追踪与回归脚本
```

---

## 3. 核心数据模型 (`crates/core-model`)

所有跨 crate 与跨端交互必须使用以下强类型结构（实现 `Serialize, Deserialize, Clone, Debug`）：

```rust
/// 统一错误模型（严禁在核心层 panic）
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("Network error: {0}")]
    Network(String),
    #[error("Config parse error: {0}")]
    ConfigParse(String),
    #[error("Spider execution error [{site_key}]: {message}")]
    Spider { site_key: String, message: String },
    #[error("Player error: {0}")]
    Player(String),
    #[error("Storage error: {0}")]
    Storage(String),
}

/// 订阅仓定义
pub struct RepoConfig {
    pub id: String,
    pub name: String,
    pub url: String,
    pub spider_jar: Option<String>,
    pub sites: Vec<SiteConfig>,
    pub lives: Vec<LiveSourceConfig>,
    pub parses: Vec<ParseConfig>,
    pub updated_at: i64,
}

/// 单个点播站点
pub struct SiteConfig {
    pub key: String,
    pub name: String,
    pub site_type: SiteType,     // Xml(0) | Json(1) | Js(3) | WebDav(4) | NetDisk(5)
    pub api: String,
    pub ext: Option<serde_json::Value>,
    pub searchable: bool,
    pub quick_search: bool,
    pub filterable: bool,
    pub weight: i32,             // 排序权重（支持用户置顶/清洗降权）
}

/// 影片简要信息（海报墙卡片）
pub struct VodSummary {
    pub site_key: String,
    pub vod_id: String,
    pub title: String,
    pub poster: String,
    pub remarks: String,         // 如 "更新至12集" / "4K HDR"
    pub year: Option<String>,
}

/// 影片详情与播放列表
pub struct VodDetail {
    pub summary: VodSummary,
    pub director: Option<String>,
    pub actors: Option<String>,
    pub area: Option<String>,
    pub content: Option<String>,
    pub play_sources: Vec<PlaySource>, // 多线路（如 夸克4K、蓝光直连）
}

pub struct PlaySource {
    pub flag: String,            // 线路名
    pub episodes: Vec<Episode>,
}

pub struct Episode {
    pub name: String,            // 如 "第01集"
    pub url: String,             // 原始播放标识，需经 resolve_play_url 解析
}

/// 最终可播放的媒体流
pub struct PlayableStream {
    pub url: String,
    pub headers: std::collections::HashMap<String, String>,
    pub subtitles: Vec<SubtitleTrack>,
    pub is_live: bool,
}
```

---

## 4. 数据库 Schema (`crates/core-storage`, SQLite)

启用 `WAL` 模式与外键约束，所有表结构如下：

```sql
-- 1. 仓库配置表（支持多仓切换）
CREATE TABLE IF NOT EXISTS repos (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    url TEXT NOT NULL,
    raw_json TEXT,
    is_active INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);

-- 2. 观看历史与续播进度表
CREATE TABLE IF NOT EXISTS watch_history (
    id TEXT PRIMARY KEY,              -- "{site_key}::{vod_id}"
    site_key TEXT NOT NULL,
    vod_id TEXT NOT NULL,
    title TEXT NOT NULL,
    poster TEXT,
    play_flag TEXT NOT NULL,          -- 上次播放线路
    episode_index INTEGER NOT NULL,   -- 上次播放集数索引
    episode_name TEXT NOT NULL,
    position_ms INTEGER NOT NULL DEFAULT 0,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    intro_skip_ms INTEGER NOT NULL DEFAULT 0,
    outro_skip_ms INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_history_updated ON watch_history(updated_at DESC);

-- 3. 收藏表
CREATE TABLE IF NOT EXISTS favorites (
    id TEXT PRIMARY KEY,              -- "{site_key}::{vod_id}"
    site_key TEXT NOT NULL,
    vod_id TEXT NOT NULL,
    title TEXT NOT NULL,
    poster TEXT,
    remarks TEXT,
    created_at INTEGER NOT NULL
);

-- 4. 站点屏蔽/置顶规则表
CREATE TABLE IF NOT EXISTS site_rules (
    site_key TEXT PRIMARY KEY,
    is_hidden INTEGER NOT NULL DEFAULT 0,
    custom_weight INTEGER NOT NULL DEFAULT 0
);

-- 5. 全局键值对配置（WebDAV 凭证、UI 模式覆盖、播放器偏好等，敏感字段加密存储）
CREATE TABLE IF NOT EXISTS kv_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
```

- **WebDAV 同步**：将 `repos`（仅 URL 元数据）、`watch_history`、`favorites`、`site_rules` 导出为带时间戳的 JSON 快照上传至用户配置的 WebDAV 路径；合并策略采用 **Last-Write-Wins (按 `updated_at`)**。

---

## 5. 核心模块技术细则

### 5.1 配置解析与容错 (`core-config`)
1. **图片隐写剥离**：若响应头为 `image/*` 或内容包含 `**` 分隔符，截取最后一个 `**` 之后的子串并做 Base64 解码。
2. **非标准 JSON 容错**：在反序列化前使用 `json5` 或状态机预处理：剥离 `//` 单行注释、`/* */` 多行注释、尾随逗号。
3. **多仓聚合**：识别顶层 `urls` 数组，支持一键拉取并切换子仓。
4. **内置清洗**：支持按关键字正则过滤垃圾站点（默认过滤明显博彩/测试关键词，可在设置开关）。

### 5.2 爬虫与 QuickJS 运行时 (`core-spider`)
定义统一 Trait：

```rust
#[async_trait::async_trait]
pub trait SpiderEngine: Send + Sync {
    async fn home(&self) -> Result<(Vec<Category>, Vec<VodSummary>), AppError>;
    async fn category(&self, tid: &str, page: u32, filters: &HashMap<String, String>) -> Result<Vec<VodSummary>, AppError>;
    async fn detail(&self, vod_id: &str) -> Result<VodDetail, AppError>;
    async fn search(&self, keyword: &str, page: u32) -> Result<Vec<VodSummary>, AppError>;
    async fn resolve_play_url(&self, flag: &str, url: &str) -> Result<PlayableStream, AppError>;
}
```

- **CMS 引擎**：完整兼容苹果 CMS v10 JSON (`ac=list/detail/videolist`) 与 XML 格式。
- **QuickJS 沙箱 (`rquickjs`)**：
  - 每个站点在独立 Context 中运行，设置内存上限（默认 32MB）与单次执行超时（默认 8 秒）。
  - 必须向 JS 全局注入以下桥接 API 以兼容主流 CatVod / `drpy` 源：
    - `req(url, options)`：桥接 Rust `reqwest`（支持自定义 Header、POST body、Cookie、重定向控制）。
    - `local.get(id, key)` / `local.set(id, key, val)`：桥接站点级持久化存储。
    - `jsp` / HTML 选择器桥接（基于 Rust `scraper` 实现 CSS Selector 提取）。
    - 基础加解密工具（Base64 / MD5 / AES-CBC / URL 编解码）。
- **聚合搜索调度器**：接收关键词，并发向所有 `searchable == true` 的站点发起请求，使用 `tokio::sync::mpsc` 流式推送结果到 UI，单站点 5 秒超时自动熔断，不阻塞整体展示。

### 5.3 直播引擎 (`core-live`)
- 支持标准 `#EXTM3U`（解析 `tvg-id`、`tvg-name`、`tvg-logo`、`group-title`）与 TVBox 常见 `分组,#genre#` TXT 格式。
- 支持 EPG XMLTV / JSON 接口解析，缓存当日节目单。
- **并发测速**：提供 `probe_channels(urls, concurrency=16, timeout=3s)`，通过 HTTP HEAD/Range 首包耗时排序并标记不可用源。

### 5.4 跨平台播放器抽象 (`core-player`)
```rust
pub trait PlayerBackend: Send + Sync {
    fn load(&mut self, stream: &PlayableStream, start_pos_ms: u64) -> Result<(), AppError>;
    fn play(&mut self) -> Result<(), AppError>;
    fn pause(&mut self) -> Result<(), AppError>;
    fn seek(&mut self, pos_ms: u64) -> Result<(), AppError>;
    fn set_rate(&mut self, rate: f32) -> Result<(), AppError>;
    fn set_audio_track(&mut self, track_id: i32) -> Result<(), AppError>;
    fn set_subtitle_track(&mut self, track_id: i32) -> Result<(), AppError>;
    fn state(&self) -> PlayerState; // Idle | Buffering | Playing | Paused | Ended | Error(String)
}
```
- **各端绑定**：
  - Windows / Linux / macOS：`libmpv`（优先硬解 `hwdec=auto-safe`，支持外挂 ASS/SRT）。
  - iOS：`AVPlayer`（HLS/MP4 常规流）+ `libmpv` 回退（MKV/FLV/非标编码）。
  - Android / Android TV：`Media3 (ExoPlayer)`。
  - HarmonyOS：`AVPlayer` 绑定 ArkUI `XComponent`。
- **通用体验**：每 5 秒节流写入播放进度到 SQLite；支持片头/片尾跳过；同片换源时自动带入当前 `position_ms` 续播；断流自动指数退避重连（最多 3 次）。

### 5.5 鸿蒙 FFI 边界 (`crates/core-ffi`)
- 使用 `napi-rs`（针对 `aarch64-unknown-linux-ohos`）导出异步接口：`init_app(data_dir)`、`sync_repo(url)`、`get_home(site_key)`、`search_stream(keyword, callback)`、`get_detail(site_key, vod_id)`、`resolve_play(site_key, flag, url)`、`save_history(json)`。
- 鸿蒙端 ArkTS 只写 UI 页面与 `AVPlayer` 绑定，零业务逻辑。

---

## 6. 三端 UI/UX 交互规范

| 维度 | TV 端 (`layouts/tv`) | 移动端 (`layouts/mobile`) | 桌面端 (`layouts/desktop`) |
| :--- | :--- | :--- | :--- |
| **导航结构** | 顶部精简栏（换仓/换源/搜索/历史/收藏/设置）+ 分类横排 + 海报网格 | 底部 4 Tab（发现 / 聚合搜索 / 直播 / 我的） | 左侧可折叠导航栏 + 顶部全局搜索与源切换 + 自适应海报网格 |
| **核心交互** | **D-Pad 焦点引擎**：焦点放大 1.06x + 高亮边框 + 焦点位置记忆；按「菜单键」呼出换源/设置 | 触控滑动；播放页竖屏选集 + 横屏全屏手势（左亮/右音/左右进度/长按 2x） | 键鼠操作；全局快捷键（`Space`、`←/→`、`↑/↓`、`F`、`Esc`）；支持拖放本地视频/M3U |
| **直播体验** | 全屏直入；「确认键」呼出左侧两级抽屉（分组→频道+EPG）；「上下键」切台；支持数字键 | 竖屏上方播放 + 下方分组频道列表；横屏全屏右侧抽屉切台 | 主播放区 + 右侧可折叠频道与 EPG 侧边栏 |

---

## 7. 分阶段执行与验收标准（Milestones & DoD）

> **执行纪律**：严禁跨阶段开发。每个 Phase 必须满足全部 DoD 并汇报测试结果后，才可进入下一阶段。

### Phase 1：Rust 核心底座（纯逻辑闭环）
- **任务**：初始化 Workspace，实现 `core-model`、`core-config`、`core-spider`（先完成 CMS XML/JSON + 聚合搜索）、`core-live`、`core-storage`。
- **DoD（验收标准）**：
  1. `cargo test --workspace` 全部通过。
  2. `tests/fixtures/` 包含图片隐写 JSON、带注释 JSON、CMS 响应、M3U/TXT 样本，且单元测试覆盖率覆盖核心解析与聚合搜索超时熔断逻辑。
  3. SQLite 读写历史、收藏、多仓切换测试通过。

### Phase 2：NSH 桌面端 MVP（macOS / Windows / Linux）
- **任务**：初始化 `apps/nsh-app`，搭建 `layouts/desktop`，接入 `libmpv` 实现点播与直播播放、快捷键、进度记忆与仓库配置弹窗。
- **DoD**：
  1. 桌面端可正常编译启动，导入测试订阅后完整跑通「选源 → 浏览海报 → 聚合搜索 → 进详情选集 → 播放并记忆进度 → 直播切台」。
  2. `nsh test --trace` 核心路径无崩溃、无主线程阻塞。

### Phase 3：QuickJS 爬虫引擎与 WebDAV 同步
- **任务**：在 `core-spider` 集成 `rquickjs` 及桥接 API；在 `core-storage` 实现 WebDAV 增量合并同步。
- **DoD**：
  1. 至少跑通 2 个真实/Mock 的 CatVod / `drpy` JS 源的首页、分类、搜索与播放解析。
  2. JS 死循环或异常能在超时后安全终止且不崩溃主进程。
  3. WebDAV 上传/拉取/冲突合并（Last-Write-Wins）单元测试通过。

### Phase 4：移动端与 TV 端原生适配（iOS / Android / Android TV）
- **任务**：实现 `layouts/mobile` 与 `layouts/tv`，完成设备形态自动检测与手动切换；接入 iOS `AVPlayer`/mpv 与 Android `Media3`。
- **DoD**：
  1. TV 端全程仅用方向键 + 确认/返回/菜单键即可操作所有页面，无焦点丢失或死循环。
  2. 移动端手势调节、横竖屏切换、画中画工作正常。

### Phase 5：鸿蒙端（HarmonyOS）薄壳集成
- **任务**：完善 `crates/core-ffi` 并配置 `ohos` 交叉编译脚本；搭建 `apps/harmony-app` 复用移动端交互并接入鸿蒙 `AVPlayer`。
- **DoD**：
  1. 成功编译 `aarch64-unknown-linux-ohos` 动态库。
  2. 鸿蒙端完成订阅导入、点播播放与历史记录同步闭环。

---

## 8. Agent 开发红线
1. **严格分层**：UI 层禁止直接发起 HTTP 请求或解析 JSON，所有逻辑必须在 `crates/core-*`。
2. **异步不阻塞**：网络、JS 沙箱、数据库写盘、直播测活全部在 `tokio` 异步任务中运行，严禁阻塞 UI 主线程。
3. **安全与隐私**：网盘 Token / WebDAV 密码严禁明文写入日志或 Git 仓库。
4. **可观测性**：所有网络/爬虫/播放错误必须写入本地滚动日志文件，并在设置页提供“查看/导出日志”入口。