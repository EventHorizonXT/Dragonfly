# Dragonfly（蜻蜓）桌面与移动端 UI/UX 规格

**交付对象**　NSH 界面、播放与平台集成、交互验收工程师

**基线**　仓库 `32a083f`，`apps/nsh-app`，`nsh-core` / `nsh-base` 0.10.1

**目标画布**　Atelier Liquid Glass · macOS / Windows 1280×820 起，Pocket Liquid Glass · iOS / Android 390×844 与 844×390

用户打开蜻蜓，首先要看清在什么站、有哪些片、上次看到哪里。进入播放后，画面占据主位，控制只在需要时出现。两端沿用 TV 已经验证的内容顺序、站点与线路语义、选集规则。桌面用常驻导航和键鼠，手机用底部导航、单手操作和全屏手势。

本文件是后续实施与 Stage 3 验收合同。**冻结 `src/layouts/tv/**` 全部文件、TV 视觉、焦点、按键、时序与测试流程。** 文中路径除另注外相对 `apps/nsh-app/`。下文的“新增”均为实现要求。平台尚未连接的功能有明确的禁用态与发布验收条件。

[共享组件与状态](#shared)　·　[桌面](#desktop)　·　[手机](#mobile)　·　[E2E 兼容表](#e2e)　·　[截图清单](#capture)

<a id="shared"></a>

## 1. 共享视觉、组件与行为

### 1.1 代码边界与实施顺序

| 边界 | 可以直接使用 | 需补齐的工作 |
|---|---|---|
| 壳与路由 | `src/layouts/mod.rs` 的 `root_shell`、`design/platform.rs` 的 `resolve_form_factor`、`router/mod.rs` 的八个路由 | 维持手动覆盖 → `DRAGONFLY_DEFAULT_FORM_FACTOR` → `try_os()` 顺序。iOS / Android 自动选 Mobile，桌面系统选 Desktop。宽度只改变排版。切壳时卸载本壳的快捷键、浮层和定时器 |
| 图形 | `components/icons.rs`、`layouts/tv/poster.rs` 的公开纯函数 | 只在桌面和移动端组合新组件。禁止移动、重命名 TV 文件，禁止复制整份 SVG，禁止引入 `TvFocus`、遥控焦点环或 TV 壳 |
| 数据 | `state/mod.rs` 的 `AppStore`、`core-model` 强类型、`core-*` 异步工作流 | 局部焦点、抽屉、排序、计时器归当前壳。确有缺口时增设仅两端调用的动作，保留原 TV 调用行为，给跨端状态变更做回归 |
| 运行时 | `view`、`text`、`image`、`svg`、`scroll`、`dialog`、`dynamic`、`when`、`signal`、`effect`，以及 `nsh_base` 的 `button`、`input`、`theme` | 用 `on_layout` 取容器宽度，按行计算列宽，`scroll().horizontal()` 承载横轨。条件渲染限于变化的子树，保留输入、滚动、播放节点身份 |
| 平台与业务 | `spec.md` 第 5、6、8 节，`crates/core-player/src/controller.rs` | 视图只提交意图、渲染模型。禁止 UI 手写 HTTP、解析 JSON、阻塞数据库或测速，**禁止在 `apps/nsh-app/Cargo.toml` 加 `reqwest` 或 `serde_json`**。网络、脚本、存储、测活由核心和 Tokio 完成。网络、爬虫、播放错误写脱敏滚动日志，密码与令牌不得进入日志、截图或 Git |

**实施顺序**　先固定 §4 选择器基线和三处文字迁移，再做共享图形、文本、反馈和尺寸计算。随后按各壳的发现 → 搜索 → 详情 → 播放 → 直播 → 资料库与设置接通。媒体和系统能力按 §1.6 单独真机验收。每次改共享入口都完整跑五条流程，逐次检查 TV 路径差异为空。

### 1.2 材质、色彩与排版

单位为 NSH 逻辑点 `px(f32)`，所有尺寸均含边框。标注的净内距从外边缘算起，1 点边框占用内距时相应扣除。宽度公式保留浮点，按累计边界对齐像素，末列吸收舍入差。字号、行高为默认文字比例下的值。

| 材质所有者 | `GlassKind` · 档位 | 模糊半径 · 浅/深基准 alpha | `reduce_transparency` 实色 |
|---|---|---|---|
| 命令栏、手机搜索栏 | `Chrome` · Regular | 16 · .74/.72 | `theme().card` |
| 桌面左栏、两端右抽屉 | `Sidebar` · Regular | 20 · .80/.78 | `theme().sidebar` |
| 覆于剧照的浮动内容板 | `Panel` · Regular | 16 · .76/.68 | `theme().card` |
| 视频控制、手机 Dock | `Hud` · Regular | 22 · .78/.66 | `surface_elevated()` |
| 仓库、站点、扫码面板 | `Modal` · Regular | 28 · .90/.84 | `theme().popover` |
| 唯一状态提示 | `Toast` · Clear | 22 · .88/.82 | `surface_elevated()` |
| 画面上单个信息角标 | `Badge` · Clear | 10 · .72/.62 | `theme().card` |

- 使用 `GlassConfig::from_store(store)` 与 `apply_liquid_glass(el, kind, cfg)`。沿用 `design/surface.rs` 的玻璃高光、阴影与饱和度（浅 1.75，深 1.55）。基准 alpha 乘 `0.25 + 0.75 × intensity`，浅色限 .10–.96，深色限 .08–.96。沿用一个 `glass_intensity`，预设 0.5 / 1.0 / 1.4，有效域 0–1.5。主题或透明度变更时调用方重算配置。动态更新材质不得重建播放器或丢失输入焦点。
- macOS 左栏在调用上述构造器后，调用 `apply_native_sidebar_backdrop(el, cfg.reduce_transparency)`，使用 Sidebar、WithinWindow、FollowsWindowActiveState。Windows 走 NSH backdrop 与同一组 tint。支持原生玻璃的宿主由 NSH 处理材质，其他宿主用内建滤镜，滤镜不可用时选实色。仅 Dock 可在透明模式追加 `GlassEffect::Regular.interactive()`。无需 CSS、浏览器折射贴图、逐帧抓取视频或自制色散。
- 根底色 `theme().background`，普通页面最多一层 `cinema_backdrop_layer()`，播放区用纯黑。海报、列表行、表单、分段控件、纯色上的设置组用实色或透明底。角标在滚动网格用实色，单张大图上才用 Badge。同一位置只放一层实时模糊，玻璃内按钮用实底或 Ghost。
- 减弱透明度时从干净基底重新构造，跳过所有玻璃效果。若复用已有样式，显式设置 `glass_effect(GlassEffect::None)`、`backdrop_filter_none()`、`shadow_none()`，macOS 额外设置 `macos_backdrop(None)`。保留 1 点 `border` 或 `sidebar_border`。关闭背景光晕，不保留 `ButtonVariant::Glass` 的半透明填充、交互玻璃或自定义模糊。图上文字改放实色底条，视频保持原样。对话框可用实色页面遮挡背景。开关前后尺寸、焦点、滚动位置不变，保存上次浓度。

| `theme.json` 语义 | 浅色画廊 | 深色影院（默认） | 用途 |
|---|---|---|---|
| background / foreground | `#F5F3EF` / `#141418` | `#09090B` / `#F2F2F5` | 页面与标题 |
| card / surface-elevated | `#FFFFFF` / `#FAF9F6` | `#121216` / `#1E1F26` | 内容与抬高层 |
| muted / muted-foreground | `#ECE9E2` / `#5F606C` | `#15161C` / `#9A9BAA` | 次级背景与说明 |
| primary / primary-foreground | `#B87D14` / `#FFFFFF` | `#E5A93C` / `#0D0B07` | 琥珀强调、进度、主操作 |
| accent / accent-foreground | `#F6EBD5` / `#7C5107` | `#252017` / `#F4C76B` | 选中行、次级操作 |
| sidebar / sidebar-border | `#EFECE5` / `#DFD9CE` | `#0E0F13` / `#1F212A` | 导航与分隔 |
| border / ring | `#DFD9CE` / `#B87D14` | `#242630` / `#E5A93C` | 边框与焦点 |
| live / success / warning / info | `#DC2626` / `#15803D` / `#B45309` / `#1D4ED8` | `#E5484D` / `#30A46C` / `#F5A623` / `#3E8EDE` | `signal_*()` 的信号色，配文字或图形 |

正文对比度目标 ≥4.5∶1，大字、图形和焦点 ≥3∶1。浅色小字主按钮局部使用 `accent_foreground` 深琥珀实底配白字，避免白字直接压在浅琥珀上。深色主按钮用原主题配对。弱对比的信号色只作点、图标、线条，文字回到前景色。剧照上保持白字和左/下黑色渐变，文字落点黑色遮罩至少 68%，复杂画面用实色底。浅色 HUD 的字与图标也要跟随浅色材质。无需改全局主题文件。

| 层级 | Desktop 字号/行高 | Mobile 字号/行高 | 字重 |
|---|---|---|---|
| 主视觉片名 | 36/44 | 28/36 | Bold |
| 页面标题 | 28/36 | 26/32 | Bold |
| 分区标题 | 20/28 | 18/24 | Semibold |
| 正文、简介 | 15/24 | 16/24 | Regular |
| 海报名、按钮 | 14/20 | 14/20，主按钮 16/22 | Semibold |
| 元数据、辅助 | 13/20 | 13/18 | Medium |
| 角标、Dock 标签 | 12/16 | 12/16 | Medium |

使用宿主系统字体与中文回退，`text_size(px(...))`、`line_height`、`FontWeight`、`tabular_nums()`。时间、集号、延迟预留最大位数。跟随 `font_scale()`，测试 1.0 / 1.3 / 1.6。放大时先增高与换行，再减少列数，次要工具转入“更多”，时间和数值不得截半。

**节奏**　`Spacing::{XS,SM,MD,LG,XL,XXL}` 为 4/8/12/16/20/24。分区间距桌面 24、手机 20。`Radius::{MODAL,DOCK,CARD,CONTROL,BADGE,PILL}` 为 24/20/16/12/8/999。非胶囊使用 `BorderCurve::Continuous`，嵌套同心边按 `inner_radius(R,p) = max(4,R−p)`。外框半径 24、内距 16 时，输入框半径为 8。分段轨道半径 12、内距 4 时，选块半径为 8。胶囊和圆按钮取短边一半的视觉半径。

**动效**　复用 `design::Motion`。按下与悬停 140 ms `EASE_OUT_STRONG`，选中指示 180 ms `EASE_IN_OUT`，Toast 进入 180 ms `EASE_OUT`、退出 140 ms `EASE_IN`，抽屉和模态进入 260 ms、退出 180 ms，整页 Sheet 进入 360 ms。移动距离 8–16 点，按交互方向平移与淡入，跟手阶段无缓动。切栏只重排一次，内容交叉淡化。`reduce_motion()` 下取消位移、缩放、闪动，最多 140 ms 淡化。动画可中断，退出起点立即停用命中。

### 1.3 图标、影视图像与文字

**图标合同**　沿用 `brand_logo(size)` 的 `asset!("icon.png")` 三维蜻蜓，保留自带的 0.23×尺寸圆角与裁切。禁止字母 D、单字导航、星号、三角字符、文字双尖括号充当图标。电影片名本身或合法集号为单字符时正常显示。

| 用途 | 现有 31 个 `TvIcon`，由 `tv_icon(icon, size, "#RRGGBB")` 渲染 |
|---|---|
| 导航与资源 | `Vod`、`Live`、`Search`、`History`、`Favorite`、`FavoriteFilled`、`PushQr`、`Settings`、`Folder`、`Sparkles` |
| 传输与声音 | `Play`、`Pause`、`Rewind`、`FastForward`、`SkipPrev`、`SkipNext`、`Maximize`、`Volume` |
| 导航动作 | `Back`、`ChevronLeft`、`ChevronRight`、`Menu`、`Backspace` |
| 状态与设置 | `Refresh`、`SwitchSource`、`SortOrder`、`Trash`、`Wifi`、`Check`、`Sliders`、`Clock` |

实现时在 `components/icons.rs` 新增独立 `AppIcon` 适配层，已有图标通过 `AppIcon::Shared(TvIcon)` 委托原函数。新增路径采用 24×24 viewBox、2 点圆端圆角描边、2 点视觉边距、同色填充，无外部字体。静态 SVG 颜色不能自动跟随主题，按 `appearance_mode`、选中、禁用状态仅重绘图标。桌面导航 20、工具 18、播放器 24，手机 Dock 24、工具 20–24、主播放 28。SVG 是装饰，命中与语义在外层按钮。

| 新图标 | 指定用途与轮廓 |
|---|---|
| `Person`、`SidebarCollapse`、`SidebarExpand`、`ChevronDown`、`Close`、`More` | 人像、左右分栏带向内/外箭头、下拉、交叉线、三圆点 |
| `ExitFullscreen`、`MiniPlayer`、`PictureInPicture`、`Cast`、`Pin` | 四角内收、小窗、画中画嵌套矩形、屏幕与投射波、图钉 |
| `Brightness`、`VolumeMuted`、`Speed`、`Playlist`、`Plus`、`Minus` | 日光、静音扬声器、表盘、剧集清单、增减 |
| `Grid2`、`Grid3`、`Info`、`Alert`、`Export`、`Copy` | 列密度、提示、告警、日志导出、复制地址 |

**共享媒体组件**　新增 `components/media_art.rs`，只引用 `crate::layouts::tv::poster::cinema_poster_art_svg(title, width_u32, height_u32)`。函数已公开，按宽高选择竖图或宽图。不要调用私有 `has_fetchable_cover` 或 `cinema_widescreen_svg`。将旧 `poster_card.rs` 的 176×210、手机 172×196、详情与收藏的首字块统一替换。

1. 输入为完整片名、可选封面、用途（2∶3 竖图 / 16∶9 横图）、实测宽高、半径。先固定 `relative().overflow_hidden()` 帧，图层均 `absolute().inset_0()` 并显式给宽高。用原片名生成 `svg(ImageSrc::svg_markup(...))` 底图，保证《三体》金色轨道、《流浪地球2》蓝色地平线、《沙丘2》沙丘双月。
2. 竖图检查去空白后的 HTTP(S) 地址，跳过空值、`img.example.com`、`example.com` 占位域和非图地址。上层 `image(url).object_fit(ResizeMode::Cover)`，`on_load` 后 140 ms 淡入，`on_error` 保留矢量图，切条目作废旧回调。当前 `VodSummary` 只有 `poster`，16∶9 默认用专用宽图。只有确认有宽幅素材才覆盖它。宽幅主视觉裁切 16∶9 底图，视频播放使用等比完整显示。
3. 海报圆角桌面 16、手机 12，角标距边 8，左上年份或搜索站名、右下备注，同一角只放一个。卡宽不足 144 时角标只留备注，站名移到标题下方的独立 18 点行。标题间隔 8，固定两行 40，超出 `number_of_lines(2)`。详情可读全名。网格行按同一高度预留。骨架与最终帧共用尺寸函数，不再硬编码 `skeleton_poster_grid` 的旧尺寸。
4. 胶囊内容用 `flex_row().items_center()`，纵向父容器设 `items_start()` 或子项 `self_start()`，短标签 `flex_shrink_0()`，文字区 `min_w(px(0.0))` 加最大宽。背景只画在内容容器上，命中区域可外扩。角标水平内距 8，图文间距 4，按钮水平内距 16，图文间距 8。禁止给“精选推荐”“立即播放”、站名或线路角标使用 `w_full()`、`flex_1()` 或父级默认拉伸。长标签上限为可用宽度，先去协议副标，再单行省略，完整名可在选择器/详情读到。

**内容规范化**　下列为新增展示助手，数据源保留原值。

| 输入 | 展示规则 |
|---|---|
| `friendly_site(sites, key)` | 通过 `SiteConfig.key` 精确匹配并取清理后的 `name`。演示映射 `cms_json_hd` → 极速蓝光资源，`cms_xml_classic` → 经典XML影视，`catvod_js_demo` → QuickJS演示源。`local_file` → 本地文件。空名、名同内部键、未知 snake_case 名用“站点 1”等稳定序号。失效历史用“原站点已移除”，提供换仓或同名搜索。连错误提示与辅助标签也禁止回显键名 |
| `SiteType` | `Json` → CMS JSON，`Xml` → CMS XML，`Js` → QuickJS，`WebDav` → WebDAV，`NetDisk` → 网盘，`Unknown(_)` → 扩展源。未支持项标记“暂不支持”并禁用 |
| `plain_synopsis(content)` | 对所有简介、摘要与展开全文执行同一处理。按字符扫描，跳过标签、注释及 script/style 内容，尊重引号内 `>`，段落与 br 转换换行，解码常用 HTML 实体与有效数字实体，合并重复空白并 trim。转义标签同样清掉，保留普通 `2 < 3`。只交给 `text`，不加载网页。无值显示“暂无剧情简介” |
| 详情与播放行 | `summary.year`、`area`、`summary.remarks` 去空后以“ · ”连接。导演、主演各自独立，缺值整行省略。站点、播放线路 `PlaySource.flag` 和直播 URL 序号分别展示。内部键形态的线路名退回“线路 n”。时间经 `format_duration_ms`，截断长地址前先去用户信息、令牌和查询，`middle_truncate` 只用于安全摘要 |

### 1.4 导航、内容与播放状态合同

**导航和异步**　一级导航 `navigate_root`，详情 `open_detail(site_key, vod_id)`，成功播放后 `play_episode` 内部 `navigate(Route::Player)`，返回 `go_back`。进入详情前保存来源路由、站点、分类、已提交查询、首个可见条目与偏移。返回按条目 key 恢复并 `ElementRef::reveal`，不重复提交搜索。嵌套“详情 A → 换源搜片 → 详情 B”返回 A 时，核对 `Route::Detail` 的双键与唯一的 `current_detail`，必要时按双键重新加载。切壳保留 `AppStore` 和当前路由，清理本壳浮层，不强制重置电视路由。

- 站点、分类、搜索、详情、播放、导入和测速分别持有请求序号。切换仓库作废旧仓请求，新查询作废上一轮流。写入前校验序号与资源键，过期结果不可改列表、焦点、提示或路由。播放器命令还需在取得控制器锁后核对会话，避免旧任务覆盖实际播放。
- 当前若干动作在 `rx.await` 前就设 `loading=false`，全局 `loading` 无法区分并行操作。新增两端的操作状态 `Idle / Pending / Ready / Empty / Failed`，由真实回执收尾。首屏超过 180 ms 才显等大骨架，刷新保留原尺寸与阅读位置。失败时就地提供“重试”，跨站切换不得把旧片墙挂到新站名下。导入、收藏、换线提交期间锁定相应操作，按钮尺寸不变。
- Tab 切换、返回与布局覆盖不得造成双重播放。显式退出普通播放时暂停并保存，回到来源页。进入小窗或已确认的系统画中画才允许后台延续。离开直播停止当前直播输出，回来恢复最后确认的频道与线路。当前 `load_live_source(..., false)` 也会预选并加载首台，新增两端只预取频道与 EPG 的路径，进入直播再启动。VOD 后进直播必须确认 `player_is_live` 和当前流一致，不能只替换标题。

**站点、搜索与续看**

1. 使用过滤后的 `sites`，站点选择调用 `select_site`，清空分类并刷新。刷新调用 `refresh_active_site`，分类 `select_category(Some(type_id))`，推荐 `select_category(None)`。本地选择器按站名过滤，显示协议、当前勾选和“管理订阅”。无站点引导导入。成功换仓清掉旧站、旧详情、旧结果和失效直播选择，保留历史收藏。
2. 搜索输入草稿与已提交词分离。去除首尾空白，空词不请求，按钮和回车只提交一次。`run_aggregate_search` 会写 `search_query`、更新 `tv_search_history` 并进入 Search。按现有 `searchable` 和引擎能力流式追加，单站 5 秒超时。以 `(site_key,vod_id)` 去重，保留同名异站，后到结果不重排已读卡。状态含已返回条数、完成/失败站数，部分失败仍可打开结果。
3. 热门推荐用现有四个种子“三体、流浪地球2、沙丘2、繁花”，仅作为建议。当前 `tv_search_history` 初值含种子，不能把它们说成用户操作。两端维护本次会话实际提交词的最近列表，去重置顶、最多 12 个，清空只清该列表，热门区去掉与最近重复项，空分区隐藏。保持 TV 的初始化与历史逻辑不变。
4. `history_items` 非空时单列横轨“继续观看”，最近在前，最多 10 个，“全部”进历史。海报下沿 4 点进度条，`duration_ms > 0` 时比例为 `clamp(max(position_ms,0)/duration_ms,0,1)`，用浮点计算。未知时长保留位置时间并隐藏填充。显示片名、集名与时间。主体进详情，独立 Play 按钮直接续播，两个命中区互斥。
5. 快速播放需新增一次性意图，带仓库、双键、请求序号与期望集。先 `open_detail`，该详情就绪且意图仍有效才消费一次，调用 `play_episode(flag, real_index, episode)`。返回、改站或失败即作废。历史已失效时停在详情提示重选。`local_file` 走本地文件路径与权限检查，不能当作站点请求。不可用时提供重新选择。仅“查看详情”可只打开详情。

**详情选集算法**　两端复用 `layouts::tv::focus` 公开的 `episode_range_count`、`visible_detail_episodes`、`episode_at_active_source` 及 `AppStore::toggle_episode_reverse`。这些助手读取 `selected_play_flag`、`tv_episode_reverse`、`tv_episode_range_idx`，不创建 TV 焦点对象。共享数据状态只随明确的选集操作变化，展示层不要驱动 TV OSD、菜单、抽屉或焦点。

| 事件 | 选择、显示与动作 |
|---|---|
| 打开详情 | 历史线路仍存在则选它，否则取首条可播线路。校验历史集有效性。正序，起始分段 `real_index / 20` 整除。主按钮有匹配记录显示“继续播放”，使用有效集与 `detail_resume_hint`。无记录默认第 1 集。无可播集时禁用主操作，显示“暂无可播放剧集”和“换源搜片” |
| 显示分段 | `N = source.episodes.len()`。0–20 集不显示分段，超过 20 集显示 `ceil(N/20)` 个。第 `r` 段从 0 计，`a = 20r`，`b = min(a+20,N)`。正序标签 `a+1` 到 `b`，倒序标签 `N−a` 到 `N−b+1`，用 ASCII 短横连接。先验证 `r` 范围再切片 |
| 切换排序 | 先对带原索引的完整列表反转，再取 `[a,b)`，回到展示第 0 段，保持正在播放的原集和历史。24 集正序 `1-20`、`21-24`，倒序 `24-5`、`4-1`。40 集是 `1-20`、`21-40`，41 集追加 `41-41`。演示《三体》的“全30集”仅为备注，两条线路各 24 项 |
| 点范围、点集、上下集 | 范围仅改展示，不启动播放。点集按返回的 `(real_index,Episode)` 调用播放，控件 ID 用零基原索引。倒序首项为 `23`。`step_vod_episode(±1)` 按实际剧序，首尾禁用，无循环。返回时将当前集所在段滚入可见范围，倒序段号 `(N−1−real_index)/20` |
| 详情点播放线路 | 更新 `selected_play_flag`，重算可用集，回第 0 段，保留排序，不请求播放。保持同集的前提是新线路存在对应集，否则提示重选，不能将旧进度套到无关集。新线路为空仍允许切回 |
| 点“换源搜片” | `run_aggregate_search(detail.summary.title)`，搜索全站同名影片，保留回退栈。不同站点的详情与历史按各自双键读取 |
| 播放中点另一线路 | 锁定当前标题、真实集、进度、速率、暂停状态。优先同集名，集名格式不同时用明确的同集号或已确认可对应的原索引。无法确定时请用户选集，不自动跳首集。解析成功后调用 `PlayerController::switch_source` 传目标真实索引与集名，提交新 flag、字幕行、进度与历史。失败保留原播放或回载旧流，原地提示重试 |

最后一行需要新增两端专用换线动作。现有 `switch_player_source` 取 `episodes.first()` 并写索引 0，只覆盖首集场景。演示第 21 集要能从“第21集”切到“HD21”并保留 00:30。详情主按钮也不得继续硬编码首集。播放前确保 `selected_play_flag` 与实际传参一致。

**直播与节目单**　分组浏览调用 `select_live_group`，只更换浏览列表。选频道 `select_live_channel` 后提交对应组、频道、线路 0、EPG 与空测速列表。切台 `step_live_channel(±1)` 在播放组内环绕，浏览了别组尚未选台时先恢复播放组。以分组和频道标识识别当前台，不能仅比同名字符串。无 URL 的行禁用。

- “线路 1/2”意味着 `tv_live_line_index + 1` 除以 `channel.urls.len()`。目标下标 `i` 调 `step_live_line(i as isize − current as isize)`，方向切换按 ±1 循环。相同线路不重载，单线显示“线路 1/1”并隐藏切换，无流显示“无可用线路”。成功才换勾选，失败恢复并提供重试。以频道和请求序号隔离晚到回执。
- `live_epg_current` / `live_epg_next` 两行显示本地时间与标题，当前进度由 `(now−start_ts)/(end_ts−start_ts)` 钳位，非法区间隐藏。无数据为“暂无节目单”，缺下一档为“暂无预告”。禁止固定 42% 进度。现有缓存查询使用演示日期与时间，演示保持 2026-12-21 19:15 +08、新闻联播 → 天气预报、50%。两端生产数据需按实际日期、时区和当前时间查询，节目边界、回前台与跨日刷新。
- `probe_active_live_channel` 经 `core-live` 并发 16、超时 3 秒。显示“检测中”与完成结果，可达按首包耗时升序，不可达置后。按 `ProbeResult.url` 匹配原 URL 列表并消费对应下标，重复 URL 逐个匹配。禁止把排序名次当线路号。显示 `<150 ms` 成功色、`150–600 ms` 提醒色、`>600 ms` 慢速色，未返回数值标“未知”，不可用明确写出。点击可达结果才切换。无自动换线，切台丢弃旧结果。

### 1.5 反馈、避让与可访问性

| 触发 | 表现 | 生命周期 |
|---|---|---|
| 仓库导入完成、日志已导出、收藏变化 | 单个 `status-banner`，前置 Check / Info、14/20 文字、Close 按钮 `btn-dismiss-toast` | 3.6 秒，长消息 5 秒。后到消息原位替换，同文合并，手动关闭调 `dismiss_status_banner()` |
| 输入无效、导入失败、同步失败 | 表单下预留至少 20 高的帮助或错误行，允许换行。恢复操作留在原处 | 更正或重试前保持，模态内不再弹全局提示 |
| 站点部分超时、测速、播放缓冲、换线、手势 | 搜索状态行、测速列表或 HUD 各自反馈。手势数值松手后 1 秒收起，换线结果 3 秒 | 同一结果只显示一次，屏蔽相同 `status_banner` 的重复视觉提示 |
| 清空历史或删除不可恢复记录 | 确认框带范围、取消与明确的破坏性操作，初焦点为取消 | 成功后刷新，失败时保留数据并允许重试。当前若干删除动作忽略数据库错误，两端需检查回执 |

每个壳仅挂一个 Toast 宿主，取代桌面顶部 `floating_toast` 和手机固定 80 的 `floating_toast_bottom`。用 `effect` 加 `set_timeout(Duration, ...)`，局部递增序号拦截过期回调。悬停、键盘焦点进入提示或屏幕阅读器交互时暂停，离开继续剩余时间。宿主 `PointerEvents::BoxNone`，装饰 `None`，只有关闭按钮接收按压。正文最多两行，详细错误在来源处。主动播报用 `accessibility_live_region` 的 `nsh_core::LiveRegion::Polite` 模式，不抢焦点。

浮层顺序为内容 → 导航 → HUD → 非模态抽屉 → Toast → 模态。相对层可用 0/20/30/40/60/80，原生 `dialog` 按宿主层处理。抽屉打开时把提示移到剩余画布，避开传输条、Dock、软键盘和主按钮。无足够空间则等待或在面板内提供状态，禁止叠放。模态期间只显示本模态反馈，关闭后再显示有效完成消息。菜单离锚点 8，距可用边界 16，依次翻转、平移、限高滚动。锚点滚出时关闭，窗口变化时重算。模态有显式关闭、返回/取消、焦点约束与关闭后焦点恢复。

原生 `view()` 用 `label`，`nsh_base::button()` 用 `accessibility_label`，同时设置对应的 `role` 和 `accessibility_state`，选中、禁用、展开状态可读。装饰图不重复朗读。键盘焦点 2 点 ring、偏移 2，复杂图上加对比底圈，留 4 点裁切空间。图标按钮提供完整操作名，截断文本提供详情或提示。手机交互目标最小 44×44，Android 取 48×48，命中区不得互相覆盖。滑动、拖动、长按均有等效按钮。长列表滚动保留锚点，更新子项不得重建整棵视图。

### 1.6 NSH 能力与发布边界

| 功能 | 0.10.1 与当前仓库 | 交付条件和降级 |
|---|---|---|
| 视频舞台 | 当前 Desktop/Mobile 舞台主要为 `view`，控制器是 `DesktopPlayerBackend`。NSH 提供 `video(url)`、`controls(false)`、`paused`、`muted`、`volume`（0–1）、`rate`、`on_load`、`on_progress`、`on_buffer`、`on_end`、`on_error` 与 `ElementRef::seek`（秒） | 单会话仅一个解码与声音来源。桌面接既有 libmpv 的实际视频输出，手机接 `spec.md` 的 iOS AVPlayer / libmpv 回退与 Android Media3。只有宿主支持该流、请求头和控制器适配时才用 NSH Video。禁止再开一个 Video 同播。未接通时展示带重试的无法播放状态，等待首帧或无头演示用宽图，不能拿背景图验收实播 |
| 时间与状态 | `player_position_ms` 等现为动作驱动。`PlayerController::on_progress_tick` 具备 5 秒存储节流。演示缺时长时用 2,700,000 ms | 真实回调约 250 ms 刷新时间，秒转毫秒一次，时钟只刷新相关节点。暂停、跳转、换线、退场刷新历史。真实未知时长显示 `--:--` 并禁用拖动。断流用核心恢复策略至多 3 次，显示重连次数与最后重试入口 |
| 全屏、小窗、置顶 | `player_fullscreen`、`player_mini_mode`、`player_always_on_top` 是信号 | 全屏至少占满应用内容，隐藏壳。小窗为应用内悬浮播放。系统级全屏、置顶需宿主确认，未接入禁用系统动作，避免状态假成功 |
| 横屏、亮度、PiP、Cast | `mobile_landscape` 只决定布局。`adjust_mobile_brightness` 为模拟值，`toggle_pip` 与 `trigger_cast` 只更新状态 | 方向以真实容器重排。亮度可在视频上加不响应触摸的黑色调光层，仅称“画面亮度”，不改系统亮度。系统 PiP、路由发现和投屏需平台回调。无头演示保留现有状态断言，生产无能力时说明原因，不报告成功、不无限搜索 |
| 滑动与手势 | `TouchClaim::on_start()`、`claim_touches`、`on_responder_grant`、`on_responder_move`、`on_responder_release`、`on_responder_terminate`、`ResponderEvent.gesture` 可构造手势。`nsh_base` Slider 有 `Change` / `ChangeEnd` | 只在独立视频命中层处理，拖动预览和最终提交分开。输入、列表与系统返回边缘优先，失焦或中断执行清理 |

设计依据与校验示例为 Kubai [004 同心圆角](https://vibedesign.tips/004-continuous-corners/)、[010 玻璃](https://vibedesign.tips/010-liquid-glass/)、[011 缓动](https://vibedesign.tips/011-easing-curves/)、[016 提示](https://vibedesign.tips/016-toast-or-notification/)、[020 选择控件](https://vibedesign.tips/020-choice-controls/)、[026 避让](https://vibedesign.tips/026-overlay-avoidance/)、[028 布局稳定](https://vibedesign.tips/028-layout-shift/)、[029 溢出](https://vibedesign.tips/029-text-overflow/)。具体数值以上述 NSH 与项目 token 为准。

<a id="desktop"></a>

## 2. Desktop · Atelier Liquid Glass

对应 `src/layouts/desktop/*.rs`。保留原生窗口标题栏、系统按钮与可拖动区。以下坐标从**内容区**左上角开始，不在应用内重复绘制窗口按钮。

### 2.1 壳、左栏、命令栏与反馈

| 区域 | 1280×820 展开态 | 规则 |
|---|---|---|
| `mod.rs` 根 | `desktop-root`，左栏 x=0–220，右区宽 1060 | `relative().flex_row().overflow_hidden()`。命令栏固定，路由各有一个主滚动容器，右侧检查器独立滚动 |
| `sidebar.rs` | 展开 220，折叠 68，净内距 12，右分隔 1 | Sidebar，展开可用 196，折叠净宽 44。小于 1100 自动收栏，恢复时尊重用户选择。宽度不足 760 时用临时左抽屉，命令栏保留 Menu 与返回 |
| `topbar.rs` | x=244，y=16，宽 1012，高 56，圆角 20 | Chrome，净内距 8，单行控件高 40、gap 8。固定占高 88，页面从 y=88 起。内容与命令栏同左右线 |
| 路由内容 | 展开净宽 C=1012，折叠 C=1164，高 732 | `C=min(1536,W−sidebar−48)`，居中，两侧至少 24，底留 24。小于 760 时改边距 16，抽屉不扣宽。小尺寸手动切 Desktop 时仍可打开设置切回 |
| Toast | 右、下各 24，宽度按内容，高 48 起、最多两行 | `max_w=min(400,可用宽−32)`，圆角 16，水平内距 12，20 图标与 32 关闭键。右抽屉开时以主列右边为界，小窗或底部 HUD 可见时锚到其上 16。绝不覆盖搜索栏 |

**左栏**　顶行高 48，`brand_logo(32)` + “Dragonfly · 蜻蜓”。折叠按钮移到命令栏首位，由 `btn-toggle-sidebar` 控制，展开时显示 SidebarCollapse 并标“收起侧栏”，反之显示 SidebarExpand 并标“展开侧栏”。折叠态顶部只居中显示 logo，切换键仍在命令栏。下隔 24 为发现、聚合搜索、电视直播，隔 16 为观看历史、我的收藏，底部为设置与仓库。行高 44，gap 4，圆角 12，20 图标加 12 间距。选中行用 `sidebar_accent` 和 3×16 指示条，折叠保留图标、焦点和名称。底部仓库展示当前仓名和“管理订阅”，折叠时仅 Folder。历史、收藏入口刷新资料，设置入口刷新日志。

**单行命令栏**　从左到右为切栏 40、返回 40（可返回时）、站点选择器 160–200、弹性搜索框 280–480、搜索 40、弹性空白、打开文件 40、仓库 40。搜索框含 Search、输入和 `⌘K` / `Ctrl K` 提示，Enter 与搜索键共用提交函数。站点按钮显示友好名、协议与 ChevronDown，向下打开 336 宽、最多 400 高的站点列表，行高 48，超过 8 站提供本地过滤。无站点时按钮改“配置站点”并打开仓库。换站成功返回发现，播放中先完成退场。窄屏依次移除提示键、收起协议、文件与仓库移入 More，保留输入和搜索。宽度不足 480 时搜索键进入独立搜索行，其他页仅保留搜索入口。

- 发现页另有一条**直接可点**的常用站点横轨，保留 `site-chip-{key}`。弹出列表使用 `desktop-site-option-{key}`，避免同屏重复 ID。
- `pick_paths(OpenDialog::files())` 和 `on_file_drop` 共用 `open_local_file`。支持 mp4、mkv、mov、flv、ts、webm、m3u、m3u8、txt。按现有分流 m3u/txt 作为直播列表，m3u8 走媒体入口。只取第一个支持的文件，兼容平台路径与转义空格。取消无提示，错误可重选。拖入显示内缩 12 的虚线目标，离开立即收起。弹窗期间不接受背景投放。

### 2.2 发现 `discover.rs`

**无仓**　内容区中央一组最大宽 560 的欢迎内容，顶部留 96，`brand_logo(72)`、“欢迎使用 Dragonfly（蜻蜓）桌面端”、一句“导入订阅，或先浏览演示片库。”，两个 40 高的按钮“输入订阅链接”“载入测试订阅”。欢迎区只有一个主操作。导入中保留外框，成功直接展示站点，失败就地重试。仅有直播源时展示“进入电视直播”和换仓入口。

**有仓，自上而下**

| 顺序 | 规格 | 行为 |
|---|---|---|
| 站点横轨 | 高 40，gap 8，按钮高 36，名称 + 12/16 协议，末端 Refresh | 演示三站全部直接可见，当前站有勾选。长列表横向滚动，首尾仅在可继续滚时显示 Chevron |
| 主视觉 | 间隔 16，C×248，圆角 20。专用 16∶9 宽图靠右，左侧渐变承托文字，内距 24，文字列不超过 48% | 首条推荐，眉题“今日放映”、片名最多两行、年份与备注、Play“立即播放”和“查看详情”。无自动轮播，空分类不显示旧图 |
| 继续观看 | 有记录才加，间隔 24，标题 28，gap 12，卡 224×126 加 44 高说明，横向间距 16 | 按 §1.4，最左卡续播沿用 `btn-hero-resume`。主视觉不被历史替代 |
| 分类 | 间隔 20，高 40，项间 16，底部选中线 2 | 全部推荐、各分类，横向滚动。切分类保持轨道位置，将结果区定位到第一行 |
| 海报墙 | 间隔 12，水平 16，行间 20 | `n=clamp(floor((C+16)/176),2,8)`，`w=(C−16(n−1))/n`，高 `1.5w`。展开 5 列 189.6×284.4，折叠 6 列约 180.7×271。标题单独在图下 |

无历史时首排图片从 y=464 开始，片名在 820 内可见。演示《三体》卡可直接点。焦点或 Hover 只改变边缘、显示角落 Play，卡面进入详情，Play 独立命中并走一次性意图。远程失败不遮挡底图。空分类给“返回推荐”，站点不可达给“重试 / 切换站点”。

### 2.3 聚合搜索 `search.rs`

`⌘K` 或 `Ctrl+K` 进入 Search，使用同一个 `input-global-search`，挂载后 `ElementRef::focus()`，再次触发只聚焦。内容区首行为“聚合搜索”或含已提交词的标题和固定宽度的条数，下一行 `search-status-label`，从空态开始一直存在。空查询显示最近搜索和热门推荐，每区标题 20/28、下隔 12、chip 高 32、gap 8，可换行。清空只影响最近。点词立即提交。

查询中状态行显示已返回数，首批前用一排同尺寸骨架。结果采用发现同列宽，卡上显示中文站名、备注，标题下可补年份。≥2 站返回时在状态下增加“全部 / 站名”本地筛选横轨。筛选不重新请求，结果数显示可见条数。新查询清上轮筛选。零命中保留词与建议，可编辑重搜。所有站失败显示重试和管理订阅。回退恢复查询、筛选和滚动锚点。

### 2.4 影片详情 `detail.rs`

1. 首屏 `C×320` 起，R20。16∶9 宽图裁切铺底，左侧渐变，边距 24。左 176×264 竖海报，中间 24，右列 764 宽（1280 展开态）。主视觉文字密集时增高，禁止绝对定位把按钮压到简介上。海报可点播，提供与主操作相同的可访问名称。
2. 右列依次为友好站名、片名、`2023 · 中国大陆 · 全30集`、独立“导演：杨磊”“主演：…”、纯文本简介两行、可选续播行与操作。主演默认一行，简介可展开和收回。长内容进入正常流。标题 28/36，默认单行，最多两行后保留展开入口。操作从左到右为 Play、Favorite/FavoriteFilled“收藏/已收藏”、SwitchSource“换源搜片”、SortOrder“正序/倒序”，高 40，gap 12。复用命令栏的返回位，显示 Back，挂 `btn-detail-back`。
3. 下隔 20，“播放线路”与线路横轨同排高 44，按钮内显示原始可读 flag 与真实集数。下隔 12，“选集”与分段标签高 36。选中用下划线和前景色，切分段不重排上半屏。
4. 下隔 12，集网格 `n=clamp(floor((C+12)/120),2,10)`，gap 12，展开 8 列、每格 116×44，圆角 12，长集名可增高至两行。当前集用 Play 与琥珀描边，悬停浅底。每次只挂载当前段，编号和回调见 §1.4。短片仅有单项仍提供可达的真实剧集按钮。
5. 加载时同高海报、标题、来源与集骨架。错误替换加载区并保留返回。窄到 C<720 时海报缩至 112×168，说明和操作移到图下，操作行允许换行。

### 2.5 点播播放器 `player.rs` 与 `components/player_overlay.rs`

**标准窗口**　保留壳，顶部 48 高行含返回详情、片名、线路与集名、窗口状态“标准窗口”以及检查器入口。下隔 12，舞台宽 C、高 `min(C×9/16,可用剩余高)`，1280 展开约 1012×569，R16，黑底等比显示。舞台内禁止永久显示流地址、硬解参数、大号播放字符与快捷键说明。检查器在右侧，宽 320、左隔 16、占剩余高度，内容为线路、选集、播放参数和脱敏诊断。主舞台净宽不足 600 时检查器覆盖右侧并暂停背景交互。切栏、开关检查器、全屏都保持会话。

**HUD**　底部居中，边距 16，宽 `min(920,stageW−32)`，R20，净内距 12。进度轨道 4 点、可拖动高度 24，填充按实际时间，拖动只更新预览，释放一次提交。下方 20 高时间与短反馈行，完整显示 `player-progress-label` 及 `player-notice-label`。第三行 40 高，播放键 40、其他键 36、gap 8，依次为上一集、退 10 秒、播放/暂停、进 30 秒、下一集，随后音量/静音、倍速、选集、更多、全屏。最后一行高 32 放快捷线路，两个演示源直接可点。单线或本地文件不显示换线，后者也不显示剧集。HUD 窄于 720 时音量细调与速率进入 More，保留主传输与换线。

- 载入、鼠标移动、点击空白、键盘操作均唤醒。播放中连续 4 秒无操作收起。暂停、缓冲错误、拖动、悬停控制区、焦点在控制内、检查器或菜单展开时保持。隐藏后不拦截输入，首次移动恢复。定时器用本壳序号取消。普通点击空白切换可见性，暂停时可手动收起，操作可再次唤醒。
- 音量 0–100，10 点步进，静音独立。倍速 1.0×、1.5×、2.0×。更多中提供 MiniPlayer、Pin、PictureInPicture、Cast 及可用的画面亮度。音量和亮度用带数值的滑块。PiP 与 Cast 按 §3.4 的同一能力状态处理。首次缓冲显示宽图和进度指示，失败保留“重试 / 切换线路 / 返回”。
- `F` 或 Maximize 令舞台占满内容区，隐藏左右栏与命令栏，R0，HUD 顶部显示短状态“全屏”和退出键。退出恢复宽度、选择与焦点。小窗模式退出全屏，保留原会话，在来源内容右下 24 放置 320×180、R16 小窗，有虚拟按键可暂停、恢复和关闭，避免与 Toast 相交。小窗与系统 PiP 互斥，关闭保存并结束，恢复不新建播放栈。

### 2.6 电视直播 `live.rs`

| 部位 | 几何与内容 |
|---|---|
| 主列 | 右栏默认开，宽 `C−16−336=660`。顶部高 48 为 Live、独立标题“直播：CCTV-1 综合”、收栏和全屏入口。下隔 12，16∶9 舞台 660×371.25，R16，底部 HUD 有暂停、音量、全屏。下隔 12 为线路状态、上一频道、下一频道与“线路测速” |
| 频道与 EPG 右栏 | 336 宽，R20，净内距 16，Sidebar。首行“频道与节目单”与收起，分组横轨 40，频道滚动行 48，显示序号、台名、线路数与选中图标。底部独立区显示当前和下一节目、4 点进度、线路选择和 Wifi 测速入口。占高紧张时下部随栏滚动，保留至少 3 行频道可见 |
| 测速结果 | 主列工具下方可滚动展示“并发测速结果（按首包耗时升序）”，每行 40，含真实线路号、延迟、使用动作。主列的 `btn-probe-channel` 唯一，栏内快捷入口另命名 |
| 收起与全屏 | 收起后舞台占 C，主列保留 EPG 摘要和“线路 1/2”。右栏开时仅在栏内显示完整节目单。若 C<912 或进入全屏，改用右侧覆盖抽屉，打开时隐藏会被遮住的 HUD，关闭恢复。无台时提供订阅和拖入 M3U/TXT |

选组、选台、备用线和测速按 §1.4。优先保证 `live-channel-1`、`btn-live-prev` 与 `btn-probe-channel` 在 1280 直接可用。频道变更后揭示选中行。焦点在节目单时方向键只移动列表，Enter 确认。

### 2.7 历史与收藏 `library.rs`

顶部标题和数量，右侧有清空历史。历史按最近更新时间排列，行高 108，首列 144×81 宽图与进度，间距 16，中间片名、站点、线路、集名和 `00:30 / 45:00`，右侧续播与删除。点主体进详情。收藏用发现网格，FavoriteFilled“移出收藏”独立于卡面，键盘也可达。清空范围为全部历史，确认时说明。空态使用 History / Favorite、“还没有观看记录”或“还没有收藏影片”以及“去发现片库”。当前 `refresh_library` 每类只取最近 50 条，不能以列表长度声称总数。需要更多时新增存储分页，按 50 条追加并去重。

### 2.8 设置 `settings.rs`

C≥960 时两列，gap 20，左宽 `(C−20)/2`，右同宽。小于 960 单列。标题高 36，下隔 16，组内边距 16、行高至少 52、R16，1 点分隔。左列“界面形态与外观”再“播放器与订阅状态”，右列 WebDAV 再运行日志。1280 首屏可直接看到切换控件、密码、同步和导出。设置项不靠大段说明填空。

- 形态为自动检测 / 桌面端 / TV 大屏 / 移动端。外观为深色影院 / 浅色画廊。玻璃浓度为清透 / 标准 / 浓郁。用 `segmented_control`，分别调用 `set_layout_override`、`set_appearance_mode`、`set_glass_intensity`。浓度小于 .75 选清透，大于 1.2 选浓郁。`toggle_switch` “减弱透明度”调用 `set_reduce_transparency`，生效时浓度项显示已保存值并禁用。四项均即时保存，不额外提供保存按钮。
- 播放器显示真实后端、当前仓名、站点和直播源计数。提供管理订阅和 PushQr“局域网推送”。“WebDAV 跨端同步（加密存储）”四字段为地址、远端路径、用户名、密码/应用令牌。密码 `masked(true)`，默认路径 `omnibox/sync_snapshot.json`，只在“立即同步”时调用 `sync_webdav_now`。空地址给字段错误，成功后刷新资料，失败保留输入，忙时禁连点。
- “运行日志（本地滚动日志，自动脱敏凭据）”显示最近记录，限定预览高 144，完整查看可滚动。刷新调 `refresh_logs`，导出 `export_logs`，反馈含“已导出”和安全文件名。禁止展示原始凭据及完整播放 URL。

### 2.9 仓库模态 `repo_modal.rs` 与局域网推送

桌面 `dialog().on_cancel(...)` 居中，宽 `min(560,W−32)`，最大高 `min(640,H−32)`，Modal，R24，净内距 16。标题“订阅仓库配置”与 Close 高 40。内容为地址输入 44、帮助或错误行、载入测试订阅、扫码、子仓与已保存仓库。列表行 48，名称优先、地址仅显示安全摘要，当前有 Check。固定底部“取消 / 导入订阅”，仅中段滚动。打开焦点到输入，Esc 关闭一次，回到发起按钮。

**两端同一导入状态机**　`repo_input_url` → 非空校验 → `import_repo_url(url,None)`。演示 `load_demo_subscription`。多仓 `multi_repo_entries` 在原面板中列出，选择 `select_sub_repo` 后继续。已存仓库调 `switch_saved_repo`。成功关闭并回发现，失败保持面板，重试保留草稿。提交中允许关闭，现有 `spawn_app` 不因关窗中断，后台完成以单条提示告知，用户已换页时不强制跳转。用户需选子仓时保留入口。

**可选扫码接收**　桌面设置/仓库和手机我的/仓库用同一流程，切换同一面板的内容，避免双层模态。说明“仅在可信局域网开启。同一网络中的设备可发送订阅、搜索词或直播地址。”主动开启后调用已有 `ensure_lan_push_server()`，读取 `tv_lan_push_url`，不打开 TV 模态。使用 `qr_code_view(url,208.0)`，手机 184，保留白底与安静区，旁列真实 URL 和 Copy。端口依次尝试 9978–9988，再由系统分配。禁止预绘假码。未就绪显示等大占位，5 秒仍未获得地址给“重试 / 手动输入”，回环地址提示“未连接可用局域网”。

现有 `state/lan_push.rs` 是接收端，另一设备用浏览器发送。`ImportRepo` 走导入，`Search` 走聚合搜索，`LoadLive` 加载直播。接收后关闭两端本地扫码视图，多仓留在选择界面。若复用现有命令循环，需加仅当前壳消费的收件事件以关闭相应面板并过滤含 URL 的原始提示。现有页面带 TV 文案，服务监听全部接口、无停服接口、关窗后仍运行。必须明示“关闭面板后仍可接收，退出应用后停止”，不承诺配对或加密。两端生产启用前提供本端接收确认、可停止的独立会话和中性发送页，未具备时仅开放演示入口。保持原 TV 服务与流程不变。

### 2.10 键鼠与焦点

| 触发 | 作用与边界 |
|---|---|
| `mod+k` | macOS ⌘K、Windows Ctrl+K。窗口级 `When::Always`，有模态先由模态处理。搜索框已有焦点时不清词 |
| Space | 播放/暂停，限 VOD 或直播。已聚焦的普通按钮仍按按钮语义 |
| ← / → | VOD ±10 秒，直播舞台切上一/下一线路。屏上退 10 秒、进 30 秒按钮独立，禁止把 → 标作 +30 |
| ↑ / ↓ | VOD 音量 ±10，直播上一台/下一台。列表、滑块与菜单焦点优先 |
| F / Esc | F 切全屏。Esc 逐级关闭当前模态、菜单或覆盖抽屉，再退出全屏/小窗，最后 `go_back`。常驻 HUD 和停靠栏不吃 Esc。焦点在 Toast 时仅关闭提示 |
| Tab / Shift+Tab / Enter | 壳 → 命令栏 → 页面 → 右栏，支持逆序。组内方向键移项、Enter 激活。关闭浮层后聚焦原锚点，路由变化把焦点送到新标题或搜索框 |

复用 `on_key_with`、`KeyScope::Window`、`When::NotEditing`、`OverFocused::Never`，避免输入法组合文字时截获方向键、空格或 F。播放器初始焦点给舞台。悬停 140 ms 提亮边缘，按下透明度 .82 后复位，不改变布局。约 400 ms 后只给纯图标和被截断文字显示提示，键盘聚焦即时显示。仅指针设备启用悬停。

<a id="mobile"></a>

## 3. Mobile · Pocket Liquid Glass

对应 `src/layouts/mobile/*.rs`。一个主滚动方向、一个浮动导航层。竖屏优先触达播放、选集和换台，横屏把中央画面留给视频。

### 3.1 安全区、浮动 Dock 与返回

- `element::window()` 和最外层 `on_layout` 取得实际 W、H。`safe_area()` 的上右下左记为 T、R、B、L，键盘遮挡 `K=keyboard_height()`，下方避让 `D=max(B,K)`。按实际可用区扣除一次，宿主若已避让键盘或安全区，只扣未处理部分。背景、视频可延伸到边缘，文字、按钮、拖动区避开 `reserved_regions()`。竖屏净宽 `U=W−L−R−32`，默认 U=358。无安全区的无头环境取 0。
- 390×844 参考取 T=47、B=34、L=R=0。普通页头高 56，y=47–103，两侧 16。Dock 外宽 `min(W−L−R−48,440)`，高 64，居中，底距 `B+12`，R32。此例 x=24、y=734、宽 342，下边 y=798。四周净内距 8，四个等宽 81.5×48 的目标，选中底块 R24。无安全区时 y=768。字号放大后，Dock 高改为 `max(64,16+24+4+实际标签行高)`，所有避让同步更新。
- Dock 通过 `GlassKind::Hud` 应用交互玻璃。单项为 24 SVG、4 间距、12/16 标签，选中用 accent 底和 accent-foreground，未选用前景次色。发现 Vod → `Discover`，搜索 Search → `Search`，直播 Live → `Live`，我的 Person → `Settings`，`History` 与 `Favorites` 同样高亮“我的”。没有字符图标或额外说明行。
- Dock 仅在一级页、竖屏直播和我的资料列表显示。详情、播放器、全屏直播、模态、键盘可见时隐藏并移除命中。普通页尾留 `B+12+dockH+16`，示例为 126。无 Dock 时留 `D+16`。允许内容滚动经过玻璃下方，最后一项必须能完整滚到上方。切主 Tab 清理横屏和抽屉，保留每页滚动锚点，重按当前 Tab 返回该页顶部。
- Toast 水平居中，最大宽 `min(U,400)`，高度至少 52，Close 命中宽 48。底边距 `max(D,可见 Dock 底边距+dockH,可见底部 HUD 底边距+HUD 高)+16`，缺席项计零。参考 Dock 可见时底边 y=718。空间不足改当前面板反馈。播放器内手势提示不走全局 Toast。
- Android 注册 `on_back_press`，依次由输入法、模态、抽屉、全屏、播放页、详情页消费一次，根页交还系统。iOS 顶部返回可点，若承载于原生导航栈则用宿主侧滑返回，避免重复 pop。两端留出左右至少 20 点的系统手势起始区，底部指示条不接手势。

### 3.2 发现与搜索 `discover.rs`、`search.rs`

**发现页**

| 区块 | 尺寸与顺序 | 交互 |
|---|---|---|
| 页头 | `brand_logo(32)`、8 间距、“发现”，右侧友好站名与 ChevronDown（最大 156），Folder 仓库按钮 48 | 站名打开单选 Sheet，行高 52，名称、协议和 Check，超过 8 项提供搜索。选站调 `select_site`，关闭并回顶。无仓时合并为“配置源” |
| 空态 | 页头下 64，居中 `brand_logo(64)`，标题“欢迎使用 Dragonfly（蜻蜓）移动端”，一句说明，两个内容宽、48 高操作 | “输入订阅链接”“载入测试订阅”，窄时改纵排。缺仓可去我的管理，空分类可返回全部 |
| 主视觉轮播 | 页头下 8，`scroll().horizontal().paging(true)` 每页 W，宽图高 `W×9/16`，390 时约 219.4。无外框，边缘铺满。左右文案安全内距 16。图下页码指示占 16 | 最多取当前推荐前 5 项，手动切换，无定时翻页。图内左下“精选推荐”、片名最多两行、年份与备注、48 高 Play“立即播放”。单项不显示分页点。点图进详情，点播放走 §1.4。只给当前可见页分配 `mobile-hero-play` |
| 继续观看 | 有历史才显示。标题 24、“全部”，下隔 8，横向卡宽 160×90，标题和集数时间 40，gap 12，首尾内缩 16 | 右侧留下一张局部预览，续播按钮落在卡右下，进度条 4。无历史不留空壳 |
| 分类与密度 | 分类滚动高 48，选中线 2，右侧固定 48 的 Grid2/Grid3 | “全部”及站点分类，选中项自动揭示。切换列数按首个可见条目定位，类别变化取消过期轮播页 |
| 片墙 | 横 gap 12，纵 gap 16。2 列 `(358−12)/2=173`，图 173×259.5。3 列 `(358−24)/3≈111.33`，图高 167 | 默认 2 列，U≥336 且文字比例≤1.3 可选 3 列。U<280 用 1 列。标签不超过卡宽，三列模式站名独占标题下方一行。横向宽屏或平板使每列至少 112、至多 6 列，保留用户密度偏好 |

轮播上 12 号眉题单行，CTA 的宽度为图标、间距、完整文字与两侧 16 之和。放大字体或小屏时先把元数据与按钮移到图片下方的实色区域。无推荐时不渲染轮播，不能让切分类后空内容把页面顶端挤满。

**搜索页**　页头“聚合搜索”，下隔 8，净宽 U 的 Chrome 搜索栏 R20，高 56，净内距 4，输入占余宽，右侧可见清空与“搜索”48 高。提交后输入失焦收键盘，未提交保留草稿。状态行高至少 20，空态为“最近搜索”与“热门推荐”两组，词条视觉高 32，独立 48 高命中行，横 gap 8，换行。过滤与结果逻辑同 §2.3，手机默认两列，站名 Badge 按内容收口。无结果可改词、点建议或切仓。结果返回恢复词、筛选和原卡位置，禁止自动弹键盘遮住列表。

### 3.3 详情 `detail.rs`

详情隐藏 Dock，全页滚动。宽图从 y=0 铺到 `T+W×9/16`，参考 y≈266，底部渐变。Back 与 Favorite/FavoriteFilled 各 48，距安全区左右 12，顶 T+4，关闭使用 Back。底部左侧放 88×132 竖海报，距左 16、距图底 12。其右隔 12，余宽 258 放站名、两行片名和年份/地区/备注。过宽或大字时移到图下，保证标题完整可展开。

- 图下 12 为 48 高的 Play“立即播放/继续播放”和 SwitchSource“换源搜片”，gap 8，均按内容收口。收藏在图上右侧，正序/倒序在选集标题右侧。上次观看一行仅在有记录时出现。导演、主演与三行纯文本简介进入纵向流，展开后可收回。没有任何额外玻璃大卡包住整页。
- “播放线路”标题 24，下方横轨 48，选中项显示真实集数。选集标题与 SortOrder 48，同一行，超过 20 项才有 48 高分段横轨。正序首段固定包含 `mobile-episode-0`。集网格 gap 8，默认 4 列 `(358−24)/4=83.5`，每格高 48、R12。U<328、字体放大或长集名改 3/2 列，允许两行并展示完整集名。
- 在 390×844、默认字体、三行简介、无续播提示下，首个集按钮目标位于 y≤740，能直接点击。首次加载不要主动跳到选集遮掉片名。返回详情保留线路、排序、选中段及当前集。底部留 `B+16`。

### 3.4 竖屏与横屏点播 `player.rs`

**竖屏**　`mobile-player-portrait`，黑底阶段位于 T 以下，高 `W×9/16`，参考 390×219.4。视频内左上 Back，右上 PictureInPicture 和 Cast，右下 Maximize，安全内缩 8，目标各 48。控制间至少 4，极窄时把片名放到下方。首帧控制可见。播放中 4 秒无操作淡出，轻触空白唤回。底部内容正常滚动，顺序为 48 高片名/集信息、48 高进度和时间、56 高上一集/退 10 秒/播放/进 30 秒/下一集、48 高倍速与音量、快捷线路、选集和分段。首排五键 48 加间距 8 共 272，居中。竖屏也可长按视频临时 2×，下方始终可用按钮调节。弹出选集不建立新路由。

**横屏**　`mobile-player-landscape` 舞台占满实际 W×H，视频 `Contain`，上、下控制均在安全区。示例 844×390 取 L=R=47、T=0、B=21。水平内缩 12，HUD x=59、宽 726。上栏 y=12、高 56，含退出、片名与集、PiP、Cast。底栏距 B+12，高 104，y=253–357，第一行时间与进度，第二行上下集、退进、播放、线路、倍速、选集。亮度与音量各有 ± 调整按钮，中部 2.0× 快捷按钮，置于 HUD 展开时上下栏之间的单排辅助控制，R20，按钮 48，分组文字与图标，预留视频中心。所有控制遵循播放中 4 秒隐藏，暂停、拖动与选单期间停表。收起后保留整面视频命中层，不在画面常驻手势教程。

- 请求横屏设置 `mobile_landscape`，结合宿主方向与实际窗口布局。NSH 的 `supported_orientations([Orientation::Landscape])` 只在相应 Screen / Modal 宿主使用，普通 `view` 无强制旋转能力。Android 当前 `screenOrientation=sensor`。真实方向变化、分屏或锁定方向均重排控制，不销毁会话。退出恢复之前方向、位置和速率。
- **窄宽全屏**　现有 iOS 无头测试仍是 390×844。宽度 <600 时渲染同一横屏模式 ID 的沉浸布局，按实际宽度重排。顶栏左右各 12，辅助栏分成三列，亮度、音量各为数值上排和两枚 48 宽增减键下排，中间一枚 2×。底栏两排加 More，次要项移入菜单。可用高度不足 320 时辅助行并入底栏可滑动次行。禁止假设横屏一定有 844 点宽。现有三枚手势替代键首开直接可达。
- 独立手势命中层位于视频之上、按钮之下，排除系统边缘与所有 HUD，按 §1.6 的 responder 事件取首次 `location` 和 `gesture.delta`。按下记录原值与会话号，位移达 12 点且主轴为另一轴的 1.25 倍才锁定，之后不换轴。松手只提交一个动作。多指、取消、离页或系统抢占都释放临时速率、取消待提交的 seek 和延迟回调。

| 手势 | 计算与反馈 | 等效入口 |
|---|---|---|
| 轻触空白 | 未锁轴且未触发长按，切换 HUD。滑动和长按后不再触发轻触 | 显示/隐藏控制的可访问动作 |
| 横向滑动 | `target=clamp(startMs+round(dx/stageW×120000),0,durationMs)`。居中显示目标时间与变化秒数，释放调用一次 `seek_relative(target−最新位置)`。直播与无时长禁用 | 进度 Slider、退 10 秒、进 30 秒 |
| 左半上下滑 | `clamp(startBrightness−round(dy/stageH×100),0,100)`。初值 80，局部黑层 alpha 为 `1−brightness/100`，层只覆盖画面。退出不影响系统 | Brightness ±10，显示“亮度 90%” |
| 右半上下滑 | 同式替换为音量，初值 100。预览只改本地目标，最多每 80 ms 合并一次向控制器提交相对上次目标的差值，末次提交校准 | Volume ±10，显示“音量 90%” |
| 按住 450 ms | 未移动时记录原速并暂时 2.0×，显示“2.0× 倍速”。松开或中断恢复按前值，含 1.5×。现有 `set_mobile_2x(false)` 固定 1×，需通过 `set_playback_rate(saved)` 恢复实际值 | 点击 2× 键持续切换，再点恢复。按钮模式与临时长按独立，离页清理临时标志 |

**PiP 与投屏**　竖横屏按钮共用同一会话状态。PiP 仅在可播放且宿主支持时启用，点击进入请求态，确认后显示“已开启画中画模式”，主舞台呈现返回入口，恢复时保持原集、时间与暂停态。拒绝则回原画面并说明。Cast 依次为发现设备、设备列表、连接、已连接、断开，列表含取消和重试。发现 10 秒无结果显示“未找到设备，请检查同一局域网”，拒绝权限时不循环请求。连接成功前保持本地播放，成功后单路出声，断开后按接收端确认的位置恢复。投屏与系统画中画互斥，切换需先结束原输出。无头演示用既有 `toggle_pip/trigger_cast` 回执，不弹出会挡住横屏键的假设备列表。真机未接入时明确显示“此设备暂不支持”，不生成虚构设备。

### 3.5 直播 `live.rs`

**竖屏**　T 下 390×219.4 的等比舞台，顶行 Live + `mobile-live-channel-name`，右侧横屏按钮。下方留 12，内距 16，当前/下一节目各 22 高、4 点进度，下隔 8 放“线路 1/2”选择与“测速”48 高行。分组横轨高 48，频道行高 56，序号占 36，台名占余宽，右侧线路数或 Check。频道列表独立滚动到底，预留 Dock。可用高度不足 600 时舞台以下共用一个滚动容器。选组不打断原台，点台后刷新 EPG、重置线路和测速，禁止把当前台节目复制到其他频道行。

**横屏**　与 VOD 共用全屏容器。顶栏左侧退出，右侧 Menu“频道”，底部是台名、当前节目、下一节目和可点的线路状态。画面点击切换控制。打开 `mobile_live_drawer_open` 时从右滑入 Sidebar，隐藏底部重复信息和中央水印。抽屉可见内容宽 `min(344,W−L−R−48)`，右边另加 R 补底，净内距 16，顶部 T、底部 B 各留 8。844×390 时标题行 48、分组横轨 48、频道与“节目单与线路”切换行 48，其余区域滚动。窄全屏 390 时内容宽 342，保留左侧退出遮罩。

默认“频道”页含当前台、组和可滚动频道行。点台成功关抽屉，失败保留重试。“节目单与线路”显示当前/下一、原序号线路、测速结果和可达线路切换，切线不关抽屉。Close、遮罩、向右滑出超过宽度 1/3 或 Android 返回只关抽屉，焦点回触发键。退出横屏清除抽屉态，竖屏保持组、频道、线路和播放。空源用 Live 图标、导入订阅和扫码入口。直播无 VOD 进度拖动与倍速。

### 3.6 我的 `mine.rs` 与仓库 `repo_modal.rs`

**我的**　`Route::Settings` 首屏，内距 16，标题行 56 为 `brand_logo(32)`、“我的”、Folder“仓库配置”。平面分组横向占 U、R16、内距 12，组间 20。避免连续多层玻璃框和五条历史加五条收藏挤走设置。

1. 观看历史标题与“全部”同排，紧接一行 76 高最近记录，96×54 横图带进度，右侧片名与集/时间。第一项直接提供 `mobile-history-1002` 对应动态 ID。收藏显示最多三张 68×102 竖图和“全部”。空时各用一行图标与“还没有观看记录 / 还没有收藏影片”。点击全部进入 `Route::History` 或 `Favorites`，在 mine 内按路由切换为相应完整列表，保留 Dock 选中，返回我的。单条删除、清空确认和分页同 §2.7。
2. “界面形态与外观”直接放在摘要下。形态为自动 / 桌面 / TV / 移动，外观深色 / 浅色，玻璃清透 / 标准 / 浓郁，单个减弱透明度开关。正常宽度每组标题在上，分段轨道净内距 4、按钮高 48，窄屏大字改两行等宽选项。形态切换位于首屏，`btn-layout-desktop` 直接可用。共用桌面设置存储值与 ID。
3. 下方以 52 高入口进入订阅与局域网推送、WebDAV 跨端同步、播放信息、运行日志。WebDAV 与日志按 §2.8 的字段、掩码、校验、刷新和导出操作，在本页切换子面板，不重复创建设置状态。长按复制只提供已脱敏文本。
4. 仓库使用底部 Sheet（`nsh_base` Sheet 或 `dialog` 内底部对齐容器），Modal，顶部 R24。宽为可用宽度，横屏上限 560。期望高 `min(560,H−T−D−16)`，下沿对齐可用区底，底色补齐安全区。页头 56、固定操作区 64，中段滚动。键盘出现时不足 300 高改为紧凑全高可滚动表单，确保地址、错误、关闭、提交均可达。支持关闭、返回与取消下滑，提交后不因误触重复导入。地址、多仓、已保存仓库、扫码和关闭焦点按 §2.9。

<a id="e2e"></a>

## 4. E2E 兼容合同与 Stage 3 验收

基于 [App.test.tsx](../apps/nsh-app/App.test.tsx) 的五组用例，共 112 次 ID 引用（92 个不同的 `id:` 选择器）和 53 次文字断言（42 种文本）。下表省略 `id:` 前缀，**每个 ID 原样保留**，动作 ID 放在真实可命中元素，标题与面板 ID 放在实际可见节点。只调整 §4.1 三条旧文字选择器。此文档不改测试，后续改图标时同步更新这三行。禁止用透明文字、隐藏副本、屏外按钮或重复 ID 兼容测试。

### 4.1 唯一计划迁移的现有断言

| 基线行 | 当前断言 | 后续等价断言 | 实际界面 |
|---|---|---|---|
| 44 | `await app.waitFor("★ 已收藏")` | `await app.waitFor("text:已收藏")` | `btn-toggle-favorite` 中的 FavoriteFilled SVG 与独立可见 `已收藏`，后续收藏列表仍须存在 |
| 93 | `await app.waitFor("»")` | `await app.waitFor("label:展开侧栏")` | 点击 `btn-toggle-sidebar` 后折叠为 68，切换为 SidebarExpand，按钮 `accessibility_label("展开侧栏")` |
| 95 | `await app.waitFor("«")` | `await app.waitFor("label:收起侧栏")` | 再点同一按钮恢复 220，切换为 SidebarCollapse，按钮 `accessibility_label("收起侧栏")` |

`nsh-testing` 0.10.1 支持 `id:`、`label:`、`text:`。裸字符串可以匹配 ID、标签或文字。下文 `waitFor` 文案保留为完整可见单节点，`texts()` 断言必须由真实文本提供，不能靠辅助标签代替。只有特别注明的包含与负断言采用子串或排除判定。

### 4.2 Desktop 原测试逐步保留表

D1–D3 均为 `open(".", { width:1280, height:820, platform:"macos" })`。在每个新会话的相应状态执行以下顺序。

| 用例 / 行 | 原 ID 与操作 | 原文案与结果 |
|---|---|---|
| D1 13–21 | `btn-open-repo-modal` → `btn-load-demo-repo` | 先见 `欢迎使用 Dragonfly（蜻蜓）桌面端`，开窗见 `订阅仓库配置`。导入等 `流浪地球2`，`texts()` 含独立 `三体`，**不含** `澳门新葡京影院` |
| D1 24–30 | `site-chip-cms_xml_classic` → `site-chip-catvod_js_demo` | XML 等 `星际穿越`，`texts()` 含 `漫长的季节`。QuickJS 等 `流浪地球2`，`texts()` 含 `三体` |
| D1 33–40 | `site-chip-cms_json_hd` → `input-global-search` 输入 `三体` → `btn-global-search` → 等并点 `search-card-cms_json_hd-1002` | 切回等 `流浪地球2`。三个站点按钮均直接可点，不要求先展开选择器 |
| D1 41–45 | 等 `detail-title` → `btn-toggle-favorite` → `episode-btn-0` | `texts()` 含 `导演：杨磊`。原 `★ 已收藏` 按 §4.1 迁移 |
| D1 48–51 | 等 `player-video-stage` → `btn-player-seek-forward` | `进度 00:00 / 45:00 · 状态 Playing` → `进度 00:30 / 45:00 · 状态 Playing` |
| D1 52–55 | `player-switch-source-极速M3U8` → `btn-player-toggle` | `已切换至「极速M3U8」并续播 00:30` → `进度 00:30 / 45:00 · 状态 Paused` |
| D1 58–64 | `nav-history` → 等 `history-item-1002` → `nav-favorites` → 等 `favorite-item-1002` | 历史页 `texts().join(" ")` 分别包含 `极速M3U8` 和 `00:30`，收藏中有该片 |
| D1 67–73 | `nav-live` → `live-channel-1` → `btn-live-prev` | `直播：CCTV-1 综合`、`正在播出：新闻联播` → `直播：CCTV-5 体育` → `直播：CCTV-1 综合` |
| D1 74–81 | `btn-probe-channel` → `nav-settings` → `btn-export-logs` | 等 `并发测速结果（按首包耗时升序）`、`运行日志（本地滚动日志，自动脱敏凭据）`，再等某一文本包含 `已导出` |
| D2 92–95 | `btn-toggle-sidebar` 连续两次 | 原 `»`、`«` 顺序对应 §4.1 的两个 label |
| D2 98–103 | `btn-empty-load-demo` → `vod-card-1002` → 等并点 `episode-btn-0` | 导入等 `三体`，播放等 `进度 00:00 / 45:00 · 状态 Playing` |
| D2 106–109 | `ArrowRight` → `Space` | `进度 00:10 / 45:00 · 状态 Playing` → `进度 00:10 / 45:00 · 状态 Paused` |
| D2 110–115 | `f` → `Escape` → `Escape` → 等 `detail-title` | `全屏` → `标准窗口` → 返回详情，不能多消耗一次 Esc |
| D3 126–133 | `btn-empty-load-demo` → 等 `status-banner` → `btn-dismiss-toast` → `Meta+k` → 等 `search-status-label` | 导入等 `三体`，成功提示仍在且可关闭，跳转搜索时状态行已挂载 |
| D3 136–144 | `nav-settings` → `btn-appearance-light` → `btn-appearance-dark` → `btn-glass-light` → `btn-glass-rich` → `btn-glass-standard` → `toggle-reduce-transparency` 两次 | `界面形态与外观`。浅、深、0.5、1.4、1.0、实色、恢复透明依次可用 |
| D3 145–148 | 等 `input-webdav-password` → 空地址点 `btn-webdav-sync` | `WebDAV 跨端同步（加密存储）` → `请先填写 WebDAV 服务器地址` |

播放进度文字由 `player-progress-label` 在 HUD 展开时完整呈现，保留原空格、点号和 Playing / Paused 状态词，换线反馈用 `player-notice-label`。无头用例开始时不推进虚构进度。自动隐藏以最近一次输入重新计时，演示导入完成提示应从成功且内容可交互时计时。

### 4.3 TV 只读回归表

T1 为 macOS 1280×720。保持现有测试与 TV 代码完整。仅验证桌面进入 TV、TV 返回桌面以及共享数据没有回归。

| 基线行 | 原 ID、动作与等待 | 原文本或导航结果 |
|---|---|---|
| 159–167 | `nav-settings` → `btn-layout-tv` → `tv-root` → Esc → `tv-home-toolbar` → `tv-btn-load-demo` | `流浪地球2`、`沙丘2` |
| 171–185 | ↑ → 右 → 左 → ↓ → ↓ → ↓ → 右 → Enter，等 `tv-detail-title`、`tv-detail-preview`、`tv-detail-ranges` | 右切 `星际穿越`，左切回 `流浪地球2`，进入《三体》 |
| 188–199 | Enter → `tv-player-stage` → 右 → ↓ → `tv-player-osd` → Esc → `tv-player-stage` → Esc → `tv-detail-title` → Esc → `tv-home-toolbar` | 隐藏 OSD 时右键得到 `00:30 / 45:00`，逐级退出 |
| 202–211 | `tv-tile-search` → `tv-search-root` → `tv-search-alnum-grid` → Enter → `tv-kb-backspace` → `tv-search-hot-0` → `tv-search-card-cms_json_hd-1002` → Esc → `tv-home-toolbar` | Enter 后等 `A`，热词搜到首站《三体》 |
| 214–217 | `tv-tile-push` → `tv-push-modal` → Esc | 关闭前有某一文本包含 `http://` |
| 220–233 | `tv-tile-live` → `tv-live-stage` → Enter → `tv-live-drawer` → 左、右、右、Esc → 右 → 数字 2 | `线路 2/2` → `频道直达: 2` → `CCTV-5 体育`，保留半角冒号 |
| 236–239 | `m` → `tv-menu-overlay` → `tv-menu-layout-desktop` → `desktop-root` | 回到桌面壳，原 TV 快捷键卸载 |

### 4.4 Mobile 原测试逐步保留表

M1 为 iOS 390×844，测试没有显式交换宽高，须覆盖 §3.4 窄宽全屏。真实横屏另测。

| 基线行 | 原 ID、动作与等待 | 原文案与结果 |
|---|---|---|
| 250–258 | `mobile-root`、`mobile-tab-discover`、`mobile-tab-search`、`mobile-tab-live`、`mobile-tab-mine` → `mobile-btn-load-demo` | 自动选 Mobile，四项同时可见。导入等 `三体` |
| 261–266 | `mobile-tab-search` → `mobile-input-search` 输入 `三体` → `mobile-btn-search` → 等并点 `mobile-search-card-cms_json_hd-1002` → `mobile-detail-title` | 进入首站详情，返回操作可达 |
| 269–276 | `mobile-episode-0` → `mobile-player-portrait` → `mobile-btn-pip` → `mobile-btn-cast` → `mobile-btn-landscape` → `mobile-player-landscape` | 按序等 `已开启画中画模式`、`正在搜索局域网投屏设备...`，末尾三个 ASCII 点。仅验证演示回执 |
| 277–282 | `mobile-gesture-bright-up` → `mobile-gesture-vol-down` → `mobile-gesture-2x` | `亮度 90%` → `音量 90%` → `2.0× 倍速`，三个都是实际可按控件 |
| 283–287 | `mobile-btn-exit-landscape` → `mobile-player-portrait` → `mobile-player-back` → `mobile-detail-title` → `mobile-detail-back` | 依次退全屏、回详情、回搜索，Dock 恢复 |
| 290–296 | `mobile-tab-live` → `mobile-live-channel-name` → `mobile-live-landscape` → `mobile-btn-live-drawer` → `mobile-live-drawer` → `mobile-close-live-drawer` → `mobile-live-exit-ls` | 右抽屉打开与关闭，恢复竖屏直播 |
| 299–302 | `mobile-tab-mine` → `mobile-history-1002` → `btn-layout-desktop` → `desktop-root` | 记录与形态选择均在我的首屏，覆盖后可见桌面根 |

### 4.5 其他既有挂点和新增断言

动态 ID 继续使用原始键与真实零基索引，界面另取展示名。历史与收藏当前使用 `vod_id` 后缀，若跨站重复，首项保留原 ID，后续同号项加 `-{site_key}`，内部始终用双键。`{flag}` 采用原播放标识。二级菜单内挂点随打开出现。

| 组件 | 额外保留的已有 ID |
|---|---|
| 桌面导航、发现 | `nav-discover`、`nav-search`、`btn-open-local-file`、`btn-topbar-repo`、`btn-empty-open-repo`、`btn-hero-play`、`btn-hero-resume`、`cat-tab-all`、`cat-tab-{type_id}`、`vod-card-{vod_id}` |
| 桌面详情与播放器 | `btn-detail-back`、`btn-play-primary`、`detail-resume-hint`、`source-tab-{flag}`、`episode-btn-{i}`、`btn-player-back`、`player-title`、`player-subtitle`、`player-progress-label`、`player-notice-label`、`btn-player-seek-back`、`btn-player-vol-down`、`btn-player-vol-up`、`btn-player-mute`、`btn-player-rate-1x`、`btn-player-rate-15x`、`btn-player-rate-2x`、`btn-player-fullscreen`、`btn-player-ontop`、`btn-player-mini`、`player-switch-source-{flag}`。`player-backend-badge` 和 `player-stream-url` 移到检查器，仅显示安全摘要 |
| 桌面直播与资料 | `live-active-channel`、`live-epg-current`、`live-epg-next`、`live-group-{i}`、`live-channel-{i}`、`btn-live-next`、`btn-toggle-live-sidebar`、`btn-clear-history`、`btn-history-go-discover`、`btn-favorites-go-discover`、`btn-settings-open-repo` |
| 两端仓库和设置 | `input-repo-url`、`btn-close-repo-modal`、`btn-import-repo`、`btn-load-demo-repo`、`sub-repo-{i}`、`repo-switch-{repo_id}`（手机补齐）、`btn-layout-auto`、`btn-layout-mobile`、`btn-layout-tv`、`btn-layout-desktop`、`input-webdav-endpoint`、`input-webdav-path`、`input-webdav-username`、`input-webdav-password`、`btn-webdav-sync`、`webdav-sync-status`、`btn-refresh-logs`、`btn-export-logs`，外观与透明度同 D3 |
| 手机浏览 | `mobile-btn-repo`、`mobile-btn-open-repo`、`mobile-site-{key}`（移到站点选择列表）、`mobile-hero-resume`、`mobile-hero-play`、`mobile-cat-all`、`mobile-cat-{type_id}`、`mobile-vod-{vod_id}`、`mobile-detail-fav`、`mobile-btn-play-primary`、`mobile-source-{flag}`、`mobile-episode-{i}` |
| 手机播放器 | `mobile-portrait-toggle`、`mobile-portrait-back10`、`mobile-portrait-fwd30`、`mobile-portrait-2x`、`mobile-player-src-{flag}`、`mobile-player-ep-{i}`、`mobile-ls-pip`、`mobile-ls-cast`、`mobile-brightness-label`、`mobile-volume-label`、`mobile-speed-label`、`mobile-gesture-bright-down`、`mobile-gesture-vol-up`、`mobile-ls-seek-back`、`mobile-ls-toggle`、`mobile-ls-seek-fwd` |
| 手机直播与我的 | `mobile-live-probe`、`mobile-live-group-{i}`、`mobile-live-ch-{i}`、`mobile-drawer-ch-{i}`、`mobile-mine-open-repo`、`mobile-history-{vod_id}`、`mobile-fav-{vod_id}` |

**新增真实操作和状态断言**　下表 `{p}` 分别展开为 `desktop`、`mobile`，每项两端各验证一次。动态变量不含花括号。单个屏幕只有一份逻辑目标。

| 挂点 | 场景与通过条件 |
|---|---|
| `{p}-site-picker`、`desktop-site-option-{key}`、`mobile-site-{key}` | 三个站名和协议准确，换站与加载失败时检查 `app.texts()` 与辅助名称均无内部键。快速站点切换最后一次生效 |
| `{p}-continue-row`、`{p}-continue-{site_key}-{vod_id}` | 新会话空轨不存在。播放《三体》第 21 集到 00:30 后可见，点击续播恢复真实第 21 集与 00:30，首次进度比例 30/2700 |
| `{p}-search-hot-0`、`{p}-search-recent-0`、`{p}-search-clear-recent` | 同词连续搜索只保留一次，清空后热门仍可搜。模拟慢站、超时、零命中、前一查询后到和同名异站 |
| `{p}-detail-synopsis`、`{p}-detail-change-source`、`{p}-detail-sort`、`{p}-detail-range-{r}` | 《三体》简介含“2007年”，不含 `<p>`、`</p>`。1-20 → 21-24 → 点真实索引 20。倒序首项为索引 23，切段后仍可选索引 0。另验 0/1/20/40/41 集与失效历史。换源搜片提交完整片名 |
| `{p}-player-hud`、`{p}-player-prev`、`{p}-player-next`、`{p}-player-stage-hit` | 首尾禁用、跨段、非首集换线保留时间与暂停态、同集缺失、断流失败。用手动时钟验证 4 秒后 HUD 消失，操作重置，暂停不消失。长按 2× 从 1.5× 开始，取消恢复 1.5× |
| `{p}-live-line-{i}`、`{p}-live-line-status`、`{p}-live-epg-next`、`{p}-probe-result-{i}` | 线路 1/2 → 线路 2/2 → 切 CCTV-5 为 1/1。下一节目“天气预报”。测速排序与原序号相反仍切对流，慢回执不串台。桌面下一节目继续用 `live-epg-next`，将 `desktop-live-epg-next` 作为该行容器 |
| `{p}-push-open`、`{p}-push-qr`、`{p}-push-url`、`{p}-push-close` | 可选功能开启时用同网另一设备扫描并验证接收地址一致，分别验证订阅、多仓、搜索、直播及无网络手输回退。发布构建验证停用后不能继续接收 |
| `status-banner`、`btn-dismiss-toast`、`mobile-dock`、`mobile-grid-density` | 3.6 秒自动消失、手动消失、快替换后旧定时器无效，提示不覆盖搜索或按钮。Dock 只有四个图标和完整标签，切换 2/3 列锚点不跳，底行仍可点 |

执行 `nsh test apps/nsh-app --trace`，或从仓库根执行 `bash tests/e2e/run_desktop_trace.sh`。时序用独立用例的 `open(...,{clock:{}})` 与 `app.clock!.runFor(...)` 验证 NSH 定时器，网络与数据库等待真实回执。手势用 `app.drag` 和真机操作交叉验证。截图在相关状态稳定后采集，不靠延长所有等待掩盖竞态。保留全部五条主流程及新场景记录。

<a id="capture"></a>

### 4.6 Stage 3 截图清单

以下为后续取证清单。每个编号的 a/b/c 等为**独立截图**，命名 `<编号>-<系统>-<逻辑尺寸>-<主题>-<透明模式>.png`。记录系统、缩放、实际安全区、构建版本、数据源和操作步骤。用全新会话和内置演示仓固定数据，另备可用真实封面、可播媒体、坏地址、多仓、长标题和慢站夹具。隐藏真实凭据和私人路径，扫码仅保留受控测试地址。无头 `app.screenshot(...)` 可做几何回归，原生玻璃、视频首帧、PiP 与投屏另交设备实拍或系统截屏。

**桌面**　macOS、Windows 各采一套 1280×820，默认深色 / 标准 1.0。特殊尺寸单列。

| 编号 | 到达方式与画面 | 重点检查 |
|---|---|---|
| D01 a/b/c | 首启、仓库输入校验、多仓与已保存仓列表 | 三维 logo、主次按钮、短高弹窗滚动、关闭后焦点 |
| D02 a/b/c | 演示导入成功提示可见、消失后首页、折叠侧栏首页 | 顶栏无遮挡，底部提示与内容零位移，5 列变 6 列，无双尖括号 |
| D03 a/b/c | 打开站点选择、切 XML、切 QuickJS | 站名与协议、当前标识、右缘避让、海报真实封面与失败兜底 |
| D04 a/b | 播放至 00:30 返回发现，切换分类 | 继续观看、时间和进度、主视觉与分类首行相对顺序 |
| D05 a/b/c | ⌘K 或 Ctrl+K 空态、“三体”聚合结果、部分站点超时 | 最近与热门、同名异站、焦点可见、失败不淹没可用卡 |
| D06 a/b/c | 《三体》首段、收藏后 21-24、倒序 24-5 | 竖图与背景、导演演员、无 HTML、四动作、实际集号 |
| D07 a/b/c/d | 标准窗口 HUD、切到极速M3U8 暂停 00:30、F 全屏静置 4 秒、小窗 | 干净视频、换线反馈、暂停态、全屏无壳、小窗避让 |
| D08 a/b/c/d | CCTV-1 右栏开、线路 2/2 与测速、CCTV-5 单线无 EPG、右栏收起 | 节目时间、下一档、测速真实序号、无重叠或伪进度 |
| D09 a/b/c | 历史、收藏、清空历史确认 | 同片续播、移除入口、取消默认焦点 |
| D10 a/b/c/d | 设置浅色 0.5、深色 1.4、减弱透明度、WebDAV 空地址与导出反馈 | 无残留模糊、控件值、密码掩码、状态可见 |
| D11 a/b | 允许接收后的二维码、无网络回退 | 白底可扫描、实际端口、手动输入入口 |
| D12 a/b/c | 1440×900 浅色发现、1920×1080 深色详情、1024×720 直播覆盖抽屉 | 计算列数、最大内容宽、收栏、锚点、长标题无溢出 |

**移动**　iOS、Android 各采 390×844 竖屏与 844×390 真横屏。另保留 390×844 沉浸布局测试帧。实际硬件比例不同须记录差异，用模拟器补齐基准尺寸。

| 编号 | 到达方式与画面 | 重点检查 |
|---|---|---|
| M01 a/b/c | 首启、仓库 Sheet 键盘开启、多仓列表 | 四项 Dock、底部手势区、提交和取消可触达 |
| M02 a/b/c/d | 演示首页两列、三列、站点选择、续播横轨 | 主视觉满幅，精选推荐与立即播放贴合内容，末行能滚出 Dock |
| M03 a/b/c | 搜索最近与热门、三体结果、零命中 | 键盘开合、站名、无首字占位和拉伸标签 |
| M04 a/b/c | 三体首屏、展开简介和 21-24、倒序 | 竖海报、元数据、选集、收藏与换源可达 |
| M05 a/b/c | 竖屏播放、线路与分段、390×844 窄宽沉浸模式 | Dock 隐藏、PiP/Cast/横屏键可达，三枚手势辅助按钮不挤压 |
| M06 a/b/c/d/e | 844×390 横屏 HUD 展开、静置、亮度 90%、音量 90%、2.0× | 真实方向与安全区，控制可唤回，屏幕中央无常驻占位 |
| M07 a/b/c | 真机 PiP、投屏发现与连接、能力不可用 | 系统窗口或真实接收端、单路声音、失败解释与返回 |
| M08 a/b/c | 竖屏 CCTV-1、线路 2/2 与测速、切组及单线台 | 当前和下一节目、时延、频道选态、Dock 避让 |
| M09 a/b/c | 横屏直播、右侧频道抽屉、节目单与线路页 | 收起水印与 HUD、可关闭、选台后保持全屏 |
| M10 a/b/c/d | 我的首屏、全部历史、全部收藏、WebDAV 与日志子面板 | 形态切换直接可见，摘要压缩，长内容可滚动，敏感数据脱敏 |
| M11 a/b/c | 浅色首页、减弱透明度下 Dock 和 Sheet、扫码接收 | 对比度、实色边界、无玻璃残留、扫码可用 |
| M12 a/b | 320×568 大字详情、430×932 长站名首页 | 降列、主操作完整、无手势冲突 |

**放行清单**

- [ ] D1、D2、D3、T1、M1 与新增用例全部通过。仓库根执行 `git diff 32a083f -- apps/nsh-app/src/layouts/tv` 无差异，另查未跟踪 TV 文件。对照原 1280×720 TV 首页、详情、隐藏/展开 OSD、直播抽屉基准，排除时钟和动态地址后无视觉差异。
- [ ] 两端分别在深/浅、标准/实色交叉条件复拍首页、搜索、详情、播放器 HUD、直播抽屉与仓库。检查切换前后相同内容的固定锚点漂移 ≤1 逻辑点。实色无模糊、阴影、原生半透明背景或半透明控件残留。
- [ ] 快速导航和慢网络下无旧结果覆盖、串台、重复播放、泄露原始站点键、HTML 或凭据。无拉伸角标、字符图标、空白海报和遮挡输入的 Toast。160% 文字、纯键盘、VoiceOver / TalkBack、减少动态效果均能完成导入、搜索、续播和返回。
- [ ] 桌面实播与移动真机分别验证至少一个可播视频和双线路直播。确认输出画面、音频、时间增长、退场落盘、重启续播、非首集换线、旋转中断和恢复。仅状态冒烟通过时标明待接入能力。系统 PiP、Cast、置顶和可选扫码按实际支持逐项记录，未完成真机验收的能力不得标为已交付。
