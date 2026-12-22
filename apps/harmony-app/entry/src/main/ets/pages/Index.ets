import router from '@ohos.router';
import {
  OmniBoxBridge,
  RepoConfig,
  SiteConfig,
  VodDetail,
  VodSummary,
  WatchHistory,
} from '../bridge/OmniBoxBridge';
import { NocturneColors, NocturneRadius, NocturneSpacing } from '../theme/NocturneTokens';

type MobileTab = 'discover' | 'search' | 'live' | 'mine';

@Entry
@Component
struct Index {
  @State activeTab: MobileTab = 'discover';
  @State statusMessage: string = '';
  @State repoUrlInput: string = '';
  @State activeRepo: RepoConfig | null = null;
  @State sites: SiteConfig[] = [];
  @State activeSiteKey: string = '';
  @State posters: VodSummary[] = [];
  @State searchKeyword: string = '';
  @State searchResults: VodSummary[] = [];
  @State historyItems: WatchHistory[] = [];
  @State selectedDetail: VodDetail | null = null;
  @State selectedPlayFlag: string = '';
  @State webdavEndpoint: string = '';
  @State webdavUsername: string = '';
  @State webdavPassword: string = '';
  @State webdavRemotePath: string = 'omnibox/sync_snapshot.json';

  async aboutToAppear(): Promise<void> {
    await this.refreshHistory();
  }

  private async importRepo(): Promise<void> {
    const trimmed = this.repoUrlInput.trim();
    if (!trimmed) {
      this.statusMessage = '请输入有效的订阅链接';
      return;
    }
    try {
      this.statusMessage = '正在拉取订阅配置...';
      const resp = await OmniBoxBridge.syncRepo(trimmed);
      if (resp.kind === 'single_repo' && resp.repo) {
        this.activeRepo = resp.repo;
        this.sites = resp.repo.sites;
        this.statusMessage = `已导入「${resp.repo.name}」`;
        if (this.sites.length > 0) {
          await this.selectSite(this.sites[0].key);
        }
      } else {
        this.statusMessage = '已识别多仓订阅索引';
      }
    } catch (err) {
      this.statusMessage = `导入失败: ${String(err)}`;
    }
  }

  private async selectSite(siteKey: string): Promise<void> {
    this.activeSiteKey = siteKey;
    try {
      const home = await OmniBoxBridge.getHome(siteKey);
      this.posters = home.items;
    } catch (err) {
      this.statusMessage = `加载站点失败: ${String(err)}`;
    }
  }

  private async runSearch(): Promise<void> {
    const kw = this.searchKeyword.trim();
    if (!kw) {
      return;
    }
    this.searchResults = [];
    this.statusMessage = `正在搜索「${kw}」...`;
    try {
      const summary = await OmniBoxBridge.searchStream(kw, 1, (evJson: string) => {
        try {
          const ev = JSON.parse(evJson) as { type?: string; items?: VodSummary[] };
          if (ev.items && ev.items.length > 0) {
            this.searchResults = [...this.searchResults, ...ev.items];
          }
        } catch {
          // Ignore malformed incremental event frame
        }
      });
      this.statusMessage = `搜索完成：命中 ${summary.total_items} 条（${summary.succeeded_sites}/${summary.total_sites}）`;
    } catch (err) {
      this.statusMessage = `搜索失败: ${String(err)}`;
    }
  }

  private async openDetail(siteKey: string, vodId: string): Promise<void> {
    try {
      const detail = await OmniBoxBridge.getDetail(siteKey, vodId);
      this.selectedDetail = detail;
      this.selectedPlayFlag = detail.play_sources[0]?.flag ?? '';
    } catch (err) {
      this.statusMessage = `加载详情失败: ${String(err)}`;
    }
  }

  private async launchPlayer(episodeIndex: number): Promise<void> {
    const detail = this.selectedDetail;
    if (!detail) {
      return;
    }
    const source = detail.play_sources.find((s) => s.flag === this.selectedPlayFlag)
      ?? detail.play_sources[0];
    const episode = source?.episodes[episodeIndex];
    if (!source || !episode) {
      return;
    }
    try {
      const stream = await OmniBoxBridge.resolvePlay(detail.summary.site_key, source.flag, episode.url);
      await router.pushUrl({
        url: 'pages/PlayerPage',
        params: {
          siteKey: detail.summary.site_key,
          vodId: detail.summary.vod_id,
          title: detail.summary.title,
          playFlag: source.flag,
          episodeIndex,
          episodeName: episode.name,
          streamUrl: stream.url,
          headersJson: JSON.stringify(stream.headers),
          playSourcesJson: JSON.stringify(detail.play_sources),
        },
      });
    } catch (err) {
      this.statusMessage = `解析播放地址失败: ${String(err)}`;
    }
  }

  private async refreshHistory(): Promise<void> {
    try {
      this.historyItems = await OmniBoxBridge.listHistory(50, 0);
    } catch {
      // Core may not be initialized in previewer
    }
  }

  private async syncWebDav(): Promise<void> {
    if (!this.webdavEndpoint.trim()) {
      this.statusMessage = '请先填写 WebDAV 地址';
      return;
    }
    try {
      const cfg = JSON.stringify({
        endpoint_url: this.webdavEndpoint.trim(),
        username: this.webdavUsername.trim(),
        password: this.webdavPassword,
        remote_path: this.webdavRemotePath.trim(),
      });
      const report = await OmniBoxBridge.syncWebDav(cfg, 'omnibox-harmony');
      this.statusMessage = `同步完成：历史 ${report.merged_history} · 收藏 ${report.merged_favorites}`;
      await this.refreshHistory();
    } catch (err) {
      this.statusMessage = `WebDAV 同步失败: ${String(err)}`;
    }
  }

  build() {
    Stack({ alignContent: Alignment.Bottom }) {
      Column() {
        if (this.selectedDetail) {
          this.DetailSheet()
        } else if (this.activeTab === 'discover') {
          this.DiscoverView()
        } else if (this.activeTab === 'search') {
          this.SearchView()
        } else if (this.activeTab === 'live') {
          this.LivePlaceholderView()
        } else {
          this.MineView()
        }
      }
      .width('100%')
      .height('100%')
      .padding({ left: NocturneSpacing.lg, right: NocturneSpacing.lg, top: NocturneSpacing.lg, bottom: 88 })
      .backgroundColor(NocturneColors.background)

      if (this.statusMessage.length > 0) {
        Text(this.statusMessage)
          .fontSize(12)
          .fontColor(NocturneColors.accentForeground)
          .backgroundColor(NocturneColors.dockGlass)
          .border({ width: 1, color: NocturneColors.rimBorder })
          .borderRadius(NocturneRadius.card)
          .padding({ left: 14, right: 14, top: 8, bottom: 8 })
          .position({ x: '10%', y: 12 })
      }

      if (!this.selectedDetail) {
        this.FloatingDock()
      }
    }
    .width('100%')
    .height('100%')
    .backgroundColor(NocturneColors.background)
  }

  @Builder
  DiscoverView() {
    Scroll() {
      Column({ space: NocturneSpacing.lg }) {
        Row() {
          Text('发现')
            .fontSize(26)
            .fontWeight(FontWeight.Bold)
            .fontColor(NocturneColors.foreground)
          Blank()
          Text(this.activeRepo ? this.activeRepo.name : '未配置订阅')
            .fontSize(12)
            .fontColor(NocturneColors.primary)
            .onClick(() => { this.activeTab = 'mine'; })
        }
        .width('100%')

        if (this.sites.length > 0) {
          Scroll() {
            Row({ space: NocturneSpacing.sm }) {
              ForEach(this.sites, (site: SiteConfig) => {
                Button(site.name)
                  .fontSize(12)
                  .backgroundColor(site.key === this.activeSiteKey ? NocturneColors.primary : NocturneColors.secondary)
                  .fontColor(site.key === this.activeSiteKey ? NocturneColors.primaryForeground : NocturneColors.foreground)
                  .borderRadius(NocturneRadius.pill)
                  .onClick(() => { this.selectSite(site.key); })
              })
            }
          }
          .scrollable(ScrollDirection.Horizontal)
        }

        if (this.posters.length === 0) {
          Column({ space: NocturneSpacing.md }) {
            Text('欢迎使用 Dragonfly（蜻蜓）鸿蒙端')
              .fontSize(20)
              .fontWeight(FontWeight.Bold)
              .fontColor(NocturneColors.foreground)
            Text('前往「我的」导入 TVBox / CatVod 订阅源后即可浏览海报与点播。')
              .fontSize(13)
              .fontColor(NocturneColors.mutedForeground)
          }
          .width('100%')
          .padding(NocturneSpacing.xxl)
          .backgroundColor(NocturneColors.card)
          .border({ width: 1, color: NocturneColors.border })
          .borderRadius(NocturneRadius.card)
        } else {
          Grid() {
            ForEach(this.posters, (vod: VodSummary) => {
              GridItem() {
                Column({ space: NocturneSpacing.xs }) {
                  Stack() {
                    Text(vod.title.substring(0, 1))
                      .fontSize(32)
                      .fontWeight(FontWeight.Bold)
                      .fontColor(NocturneColors.accentForeground)
                  }
                  .width('100%')
                  .height(176)
                  .backgroundColor(NocturneColors.surfaceElevated)
                  .borderRadius(NocturneRadius.control)

                  Text(vod.title)
                    .fontSize(14)
                    .fontWeight(FontWeight.Medium)
                    .fontColor(NocturneColors.foreground)
                    .maxLines(1)
                  Text(vod.remarks)
                    .fontSize(11)
                    .fontColor(NocturneColors.mutedForeground)
                    .maxLines(1)
                }
                .padding(NocturneSpacing.sm)
                .backgroundColor(NocturneColors.card)
                .border({ width: 1, color: NocturneColors.border })
                .borderRadius(NocturneRadius.card)
                .onClick(() => { this.openDetail(vod.site_key, vod.vod_id); })
              }
            })
          }
          .columnsTemplate('1fr 1fr')
          .columnsGap(NocturneSpacing.md)
          .rowsGap(NocturneSpacing.md)
        }
      }
      .width('100%')
    }
  }

  @Builder
  SearchView() {
    Column({ space: NocturneSpacing.md }) {
      Text('聚合搜索')
        .fontSize(26)
        .fontWeight(FontWeight.Bold)
        .fontColor(NocturneColors.foreground)
        .width('100%')

      Row({ space: NocturneSpacing.sm }) {
        TextInput({ placeholder: '输入片名...', text: this.searchKeyword })
          .layoutWeight(1)
          .backgroundColor(NocturneColors.muted)
          .fontColor(NocturneColors.foreground)
          .borderRadius(NocturneRadius.control)
          .onChange((val: string) => { this.searchKeyword = val; })
        Button('搜索')
          .backgroundColor(NocturneColors.primary)
          .fontColor(NocturneColors.primaryForeground)
          .borderRadius(NocturneRadius.control)
          .onClick(() => { this.runSearch(); })
      }
      .width('100%')

      List({ space: NocturneSpacing.sm }) {
        ForEach(this.searchResults, (vod: VodSummary) => {
          ListItem() {
            Row({ space: NocturneSpacing.md }) {
              Text(vod.site_key)
                .fontSize(11)
                .fontColor(NocturneColors.primaryForeground)
                .backgroundColor(NocturneColors.primary)
                .borderRadius(NocturneRadius.badge)
                .padding({ left: 8, right: 8, top: 3, bottom: 3 })
              Column({ space: 2 }) {
                Text(vod.title)
                  .fontSize(15)
                  .fontWeight(FontWeight.Medium)
                  .fontColor(NocturneColors.foreground)
                Text(vod.remarks)
                  .fontSize(12)
                  .fontColor(NocturneColors.mutedForeground)
              }
              .layoutWeight(1)
            }
            .width('100%')
            .padding(NocturneSpacing.md)
            .backgroundColor(NocturneColors.card)
            .border({ width: 1, color: NocturneColors.border })
            .borderRadius(NocturneRadius.card)
            .onClick(() => { this.openDetail(vod.site_key, vod.vod_id); })
          }
        })
      }
      .layoutWeight(1)
    }
    .width('100%')
    .height('100%')
  }

  @Builder
  LivePlaceholderView() {
    Column({ space: NocturneSpacing.md }) {
      Text('电视直播')
        .fontSize(26)
        .fontWeight(FontWeight.Bold)
        .fontColor(NocturneColors.foreground)
        .width('100%')
      Column({ space: NocturneSpacing.sm }) {
        Text('直播引擎由 Rust core-live 驱动')
          .fontSize(16)
          .fontWeight(FontWeight.Medium)
          .fontColor(NocturneColors.foreground)
        Text('导入含 IPTV M3U/TXT 的订阅源后，点击频道即可通过 AVPlayer XComponent 播放。')
          .fontSize(13)
          .fontColor(NocturneColors.mutedForeground)
      }
      .width('100%')
      .padding(NocturneSpacing.xl)
      .backgroundColor(NocturneColors.card)
      .border({ width: 1, color: NocturneColors.border })
      .borderRadius(NocturneRadius.card)
    }
    .width('100%')
    .height('100%')
  }

  @Builder
  MineView() {
    Scroll() {
      Column({ space: NocturneSpacing.lg }) {
        Text('我的')
          .fontSize(26)
          .fontWeight(FontWeight.Bold)
          .fontColor(NocturneColors.foreground)
          .width('100%')

        // Repo Import Card
        Column({ space: NocturneSpacing.sm }) {
          Text('订阅仓库配置')
            .fontSize(16)
            .fontWeight(FontWeight.Medium)
            .fontColor(NocturneColors.foreground)
          TextInput({ placeholder: 'https://example.com/tvbox/config.json', text: this.repoUrlInput })
            .backgroundColor(NocturneColors.muted)
            .fontColor(NocturneColors.foreground)
            .borderRadius(NocturneRadius.badge)
            .onChange((val: string) => { this.repoUrlInput = val; })
          Button('导入订阅')
            .width('100%')
            .backgroundColor(NocturneColors.primary)
            .fontColor(NocturneColors.primaryForeground)
            .borderRadius(NocturneRadius.control)
            .onClick(() => { this.importRepo(); })
        }
        .width('100%')
        .padding(NocturneSpacing.lg)
        .backgroundColor(NocturneColors.card)
        .border({ width: 1, color: NocturneColors.border })
        .borderRadius(NocturneRadius.card)

        // WebDAV Sync Card
        Column({ space: NocturneSpacing.sm }) {
          Text('WebDAV 跨端同步（加密存储）')
            .fontSize(16)
            .fontWeight(FontWeight.Medium)
            .fontColor(NocturneColors.foreground)
          TextInput({ placeholder: 'https://dav.example.com/dav', text: this.webdavEndpoint })
            .backgroundColor(NocturneColors.muted)
            .fontColor(NocturneColors.foreground)
            .borderRadius(NocturneRadius.badge)
            .onChange((val: string) => { this.webdavEndpoint = val; })
          TextInput({ placeholder: '用户名', text: this.webdavUsername })
            .backgroundColor(NocturneColors.muted)
            .fontColor(NocturneColors.foreground)
            .borderRadius(NocturneRadius.badge)
            .onChange((val: string) => { this.webdavUsername = val; })
          TextInput({ placeholder: '密码 / 应用令牌', text: this.webdavPassword })
            .type(InputType.Password)
            .backgroundColor(NocturneColors.muted)
            .fontColor(NocturneColors.foreground)
            .borderRadius(NocturneRadius.badge)
            .onChange((val: string) => { this.webdavPassword = val; })
          Button('立即同步')
            .width('100%')
            .backgroundColor(NocturneColors.primary)
            .fontColor(NocturneColors.primaryForeground)
            .borderRadius(NocturneRadius.control)
            .onClick(() => { this.syncWebDav(); })
        }
        .width('100%')
        .padding(NocturneSpacing.lg)
        .backgroundColor(NocturneColors.card)
        .border({ width: 1, color: NocturneColors.border })
        .borderRadius(NocturneRadius.card)

        // Watch History Card
        Column({ space: NocturneSpacing.sm }) {
          Text('观看历史')
            .fontSize(16)
            .fontWeight(FontWeight.Medium)
            .fontColor(NocturneColors.foreground)
          ForEach(this.historyItems, (item: WatchHistory) => {
            Row() {
              Column({ space: 2 }) {
                Text(item.title)
                  .fontSize(14)
                  .fontColor(NocturneColors.foreground)
                Text(`${item.play_flag} · ${item.episode_name}`)
                  .fontSize(11)
                  .fontColor(NocturneColors.mutedForeground)
              }
              .layoutWeight(1)
              Text(`${Math.floor(item.position_ms / 1000)}s`)
                .fontSize(12)
                .fontColor(NocturneColors.primary)
            }
            .width('100%')
            .padding(NocturneSpacing.sm)
            .backgroundColor(NocturneColors.muted)
            .borderRadius(NocturneRadius.badge)
            .onClick(() => { this.openDetail(item.site_key, item.vod_id); })
          })
        }
        .width('100%')
        .padding(NocturneSpacing.lg)
        .backgroundColor(NocturneColors.card)
        .border({ width: 1, color: NocturneColors.border })
        .borderRadius(NocturneRadius.card)
      }
      .width('100%')
    }
  }

  @Builder
  DetailSheet() {
    Scroll() {
      Column({ space: NocturneSpacing.lg }) {
        Row() {
          Button('← 返回')
            .backgroundColor(NocturneColors.secondary)
            .fontColor(NocturneColors.foreground)
            .borderRadius(NocturneRadius.control)
            .onClick(() => { this.selectedDetail = null; })
          Blank()
        }
        .width('100%')

        if (this.selectedDetail) {
          Column({ space: NocturneSpacing.sm }) {
            Text(this.selectedDetail.summary.title)
              .fontSize(24)
              .fontWeight(FontWeight.Bold)
              .fontColor(NocturneColors.foreground)
            Text(this.selectedDetail.content ?? '')
              .fontSize(13)
              .fontColor(NocturneColors.mutedForeground)
          }
          .width('100%')
          .padding(NocturneSpacing.lg)
          .backgroundColor(NocturneColors.card)
          .border({ width: 1, color: NocturneColors.border })
          .borderRadius(NocturneRadius.card)

          Row({ space: NocturneSpacing.sm }) {
            ForEach(this.selectedDetail.play_sources, (src) => {
              Button(src.flag)
                .fontSize(12)
                .backgroundColor(src.flag === this.selectedPlayFlag ? NocturneColors.primary : NocturneColors.secondary)
                .fontColor(src.flag === this.selectedPlayFlag ? NocturneColors.primaryForeground : NocturneColors.foreground)
                .borderRadius(NocturneRadius.pill)
                .onClick(() => { this.selectedPlayFlag = src.flag; })
            })
          }

          Flex({ wrap: FlexWrap.Wrap }) {
            ForEach(
              (this.selectedDetail.play_sources.find((s) => s.flag === this.selectedPlayFlag)
                ?? this.selectedDetail.play_sources[0])?.episodes ?? [],
              (ep, idx: number) => {
                Button(ep.name)
                  .fontSize(13)
                  .margin(4)
                  .backgroundColor(NocturneColors.secondary)
                  .fontColor(NocturneColors.foreground)
                  .borderRadius(NocturneRadius.control)
                  .onClick(() => { this.launchPlayer(idx); })
              }
            )
          }
        }
      }
      .width('100%')
    }
  }

  @Builder
  FloatingDock() {
    Row() {
      this.DockTab('discover', '发现')
      this.DockTab('search', '搜索')
      this.DockTab('live', '直播')
      this.DockTab('mine', '我的')
    }
    .width('92%')
    .height(56)
    .margin({ bottom: 12 })
    .padding({ left: 6, right: 6 })
    .justifyContent(FlexAlign.SpaceBetween)
    .alignItems(VerticalAlign.Center)
    .backgroundColor(NocturneColors.dockGlass)
    .backdropBlur(20)
    .border({ width: 1, color: NocturneColors.rimBorder })
    .borderRadius(NocturneRadius.dock)
  }

  @Builder
  DockTab(tab: MobileTab, label: string) {
    Button(label)
      .layoutWeight(1)
      .height(44)
      .fontSize(13)
      .fontWeight(FontWeight.Medium)
      .backgroundColor(this.activeTab === tab ? NocturneColors.accent : Color.Transparent)
      .fontColor(this.activeTab === tab ? NocturneColors.accentForeground : NocturneColors.mutedForeground)
      .borderRadius(NocturneRadius.pill)
      .onClick(() => {
        this.activeTab = tab;
        if (tab === 'mine') {
          this.refreshHistory();
        }
      })
  }
}
