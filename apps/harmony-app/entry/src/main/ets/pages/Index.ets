import { bundleManager, common, Want } from '@kit.AbilityKit';
import router from '@ohos.router';
import {
  OmniBoxBridge,
  RepoConfig,
  SiteConfig,
  UpdateCheckResult,
  UpdateDownloadRoute,
  UpdatePreferences,
  VodDetail,
  VodSummary,
  WatchHistory,
} from '../bridge/OmniBoxBridge';
import { NocturneColors, NocturneRadius, NocturneSpacing } from '../theme/NocturneTokens';

type MobileTab = 'discover' | 'search' | 'live' | 'mine';

interface UpdateRouteOption {
  route: UpdateDownloadRoute;
  title: string;
  fallbackHint: string;
}

const FALLBACK_VERSION_NAME: string = '26.12.25';
const FALLBACK_VERSION_CODE: number = 2612253;
const HARMONY_UPDATE_PLATFORM: string = 'harmony_os';
const AUTO_CHECK_INTERVAL_SEC: number = 6 * 60 * 60;

const UPDATE_ROUTE_OPTIONS: UpdateRouteOption[] = [
  {
    route: 'gh_proxy_com',
    title: 'gh-proxy.com 加速（默认）',
    fallbackHint: '失败/超时/断流/校验不通过时自动回退 ghproxy.net → GitHub',
  },
  {
    route: 'gh_proxy_net',
    title: 'ghproxy.net 加速',
    fallbackHint: '失败/超时/断流/校验不通过时自动回退 gh-proxy.com → GitHub',
  },
  {
    route: 'github_direct',
    title: 'GitHub 官方直连',
    fallbackHint: '仅直连 GitHub，不走任何第三方镜像',
  },
];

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
  @State currentVersionName: string = FALLBACK_VERSION_NAME;
  @State currentVersionCode: number = FALLBACK_VERSION_CODE;
  @State updatePrefs: UpdatePreferences = {
    download_route: 'gh_proxy_com',
    auto_check: true,
    skipped_version: null,
    last_checked_at: null,
  };
  @State updateResult: UpdateCheckResult | null = null;
  @State updateChecking: boolean = false;
  @State updateError: string = '';

  private disposed: boolean = false;
  private updateCheckSeq: number = 0;
  private updatePrefsSeq: number = 0;
  private updatePrefsSaveChain: Promise<void> = Promise.resolve();
  private lastPersistedUpdatePrefs: UpdatePreferences | null = null;

  async aboutToAppear(): Promise<void> {
    this.disposed = false;
    this.loadBundleVersion();
    await this.refreshHistory();
    if (this.disposed) {
      return;
    }
    await this.loadUpdatePreferencesAndAutoCheck();
  }

  aboutToDisappear(): void {
    this.disposed = true;
    this.updateCheckSeq += 1;
    this.updatePrefsSeq += 1;
  }

  private loadBundleVersion(): void {
    try {
      const info: bundleManager.BundleInfo = bundleManager.getBundleInfoForSelfSync(
        bundleManager.BundleFlag.GET_BUNDLE_INFO_DEFAULT
      );
      if (info.versionName && info.versionName.trim().length > 0) {
        this.currentVersionName = info.versionName.trim();
      }
      if (typeof info.versionCode === 'number' && info.versionCode > 0) {
        this.currentVersionCode = info.versionCode;
      }
    } catch {
      this.currentVersionName = FALLBACK_VERSION_NAME;
      this.currentVersionCode = FALLBACK_VERSION_CODE;
    }
  }

  private shouldRunAutoCheck(autoCheck: boolean, lastCheckedSec: number, nowSec: number): boolean {
    if (!autoCheck) {
      return false;
    }
    if (lastCheckedSec <= 0) {
      return true;
    }
    return nowSec < lastCheckedSec || (nowSec - lastCheckedSec) >= AUTO_CHECK_INTERVAL_SEC;
  }

  private async loadUpdatePreferencesAndAutoCheck(): Promise<void> {
    const loadSeq = this.updatePrefsSeq;
    try {
      const prefs = await OmniBoxBridge.updateGetPrefs();
      if (this.disposed || loadSeq !== this.updatePrefsSeq) {
        return;
      }
      this.lastPersistedUpdatePrefs = prefs;
      this.updatePrefs = prefs;
      const nowSec = Math.floor(Date.now() / 1000);
      const lastChecked = prefs.last_checked_at ?? 0;
      if (this.shouldRunAutoCheck(prefs.auto_check, lastChecked, nowSec)) {
        this.checkForUpdate(true);
      }
    } catch {
      // Core may not be initialized in previewer
    }
  }

  private routeShortLabel(route: UpdateDownloadRoute): string {
    if (route === 'gh_proxy_com') {
      return 'gh-proxy.com';
    }
    if (route === 'gh_proxy_net') {
      return 'ghproxy.net';
    }
    return 'GitHub 官方直连';
  }

  private routeOptionTitle(route: UpdateDownloadRoute): string {
    for (let i = 0; i < UPDATE_ROUTE_OPTIONS.length; i++) {
      if (UPDATE_ROUTE_OPTIONS[i].route === route) {
        return UPDATE_ROUTE_OPTIONS[i].title;
      }
    }
    return 'gh-proxy.com 加速（默认）';
  }

  private formatCheckedAt(epochSec: number): string {
    const dt = new Date(epochSec * 1000);
    const pad = (val: number): string => (val < 10 ? `0${val}` : `${val}`);
    return `${dt.getFullYear()}-${pad(dt.getMonth() + 1)}-${pad(dt.getDate())} ${pad(dt.getHours())}:${pad(dt.getMinutes())}`;
  }

  private enqueueUpdatePrefsSave(
    nextPrefs: UpdatePreferences,
    prevPrefs: UpdatePreferences,
    seq: number,
    onSuccess?: () => void,
    errorPrefix: string = '保存更新设置失败'
  ): Promise<void> {
    const run = async (): Promise<void> => {
      try {
        const saved = await OmniBoxBridge.updateSetPrefs(nextPrefs);
        this.lastPersistedUpdatePrefs = saved;
        if (this.disposed || seq !== this.updatePrefsSeq) {
          return;
        }
        this.updatePrefs = saved;
        if (onSuccess !== undefined) {
          onSuccess();
        }
      } catch (err) {
        if (this.disposed || seq !== this.updatePrefsSeq) {
          return;
        }
        this.updatePrefs = this.lastPersistedUpdatePrefs ?? prevPrefs;
        this.statusMessage = `${errorPrefix}: ${String(err)}`;
      }
    };
    const chained = this.updatePrefsSaveChain.then(run, run);
    this.updatePrefsSaveChain = chained;
    return chained;
  }

  private async selectDownloadRoute(route: UpdateDownloadRoute): Promise<void> {
    if (this.disposed || this.updatePrefs.download_route === route) {
      return;
    }
    // H05: Invalidate any in-flight check AND stale release result/actions on route change.
    this.updateCheckSeq += 1;
    this.updateChecking = false;
    this.updateResult = null;
    this.updateError = '';

    const prevPrefs: UpdatePreferences = this.updatePrefs;
    const nextPrefs: UpdatePreferences = {
      download_route: route,
      auto_check: prevPrefs.auto_check,
      skipped_version: prevPrefs.skipped_version,
      last_checked_at: prevPrefs.last_checked_at,
    };
    const seq = ++this.updatePrefsSeq;
    this.updatePrefs = nextPrefs;
    await this.enqueueUpdatePrefsSave(
      nextPrefs,
      prevPrefs,
      seq,
      () => {
        this.statusMessage = `已切换下载线路：${this.routeOptionTitle(route)}`;
      },
      '保存下载线路失败'
    );
  }

  private async toggleAutoCheck(enabled: boolean): Promise<void> {
    if (this.disposed || this.updatePrefs.auto_check === enabled) {
      return;
    }
    const prevPrefs: UpdatePreferences = this.updatePrefs;
    const nextPrefs: UpdatePreferences = {
      download_route: prevPrefs.download_route,
      auto_check: enabled,
      skipped_version: prevPrefs.skipped_version,
      last_checked_at: prevPrefs.last_checked_at,
    };
    const seq = ++this.updatePrefsSeq;
    this.updatePrefs = nextPrefs;
    await this.enqueueUpdatePrefsSave(
      nextPrefs,
      prevPrefs,
      seq,
      undefined,
      '保存自动检查设置失败'
    );
  }

  private async checkForUpdate(silent: boolean): Promise<void> {
    if (this.disposed || this.updateChecking) {
      return;
    }
    const seq = ++this.updateCheckSeq;
    const requestedRoute: UpdateDownloadRoute = this.updatePrefs.download_route;
    this.updateChecking = true;
    if (!silent) {
      // H05: Mutually exclusive checking/failed/result states — clear prior result before rechecking
      this.updateResult = null;
      this.updateError = '';
      this.statusMessage = '正在检查新版本...';
    }
    try {
      const res = await OmniBoxBridge.updateCheck(
        this.currentVersionName,
        this.currentVersionCode,
        HARMONY_UPDATE_PLATFORM,
        requestedRoute
      );
      if (this.disposed || seq !== this.updateCheckSeq || this.updatePrefs.download_route !== requestedRoute) {
        return;
      }
      this.updateResult = res;
      this.updateError = '';
      const prevPrefs: UpdatePreferences = this.updatePrefs;
      const updatedPrefs: UpdatePreferences = {
        download_route: prevPrefs.download_route,
        auto_check: prevPrefs.auto_check,
        skipped_version: prevPrefs.skipped_version,
        last_checked_at: res.checked_at,
      };
      const prefSeq = ++this.updatePrefsSeq;
      this.updatePrefs = updatedPrefs;
      // H04: Persist cooldown timestamp strictly AFTER UI accepts the check on the active route!
      void this.enqueueUpdatePrefsSave(
        updatedPrefs,
        prevPrefs,
        prefSeq,
        undefined,
        '保存更新检查时间失败'
      );

      if (!silent) {
        if (res.has_update) {
          this.statusMessage = res.is_skipped
            ? `发现已跳过版本 ${res.latest_tag}`
            : `发现新版本 ${res.latest_tag}（经由 ${this.routeShortLabel(res.resolved_route)}）`;
        } else {
          this.statusMessage = `当前已是最新版本 v${res.current_version}`;
        }
      } else if (res.has_update && !res.is_skipped) {
        this.statusMessage = `发现新版本 ${res.latest_tag}，可前往「我的」查看`;
      }
    } catch (err) {
      if (this.disposed || seq !== this.updateCheckSeq) {
        return;
      }
      if (!silent) {
        this.updateResult = null;
        this.updateError = String(err);
        this.statusMessage = `检查更新失败: ${String(err)}`;
      }
    } finally {
      if (!this.disposed && seq === this.updateCheckSeq) {
        this.updateChecking = false;
      }
    }
  }

  private resolveReleaseOpenUrl(result: UpdateCheckResult): string {
    const activeRoute: UpdateDownloadRoute = this.updatePrefs.download_route;
    if (activeRoute === 'github_direct') {
      if (
        result.selected_route === 'github_direct' &&
        result.routed_download_url !== null &&
        result.routed_download_url.length > 0
      ) {
        return result.routed_download_url;
      }
      return result.html_url;
    }
    if (
      result.selected_route === activeRoute &&
      result.routed_download_url !== null &&
      result.routed_download_url.length > 0
    ) {
      return result.routed_download_url;
    }
    return result.html_url;
  }

  private async openReleaseInBrowser(): Promise<void> {
    const result = this.updateResult;
    if (result === null) {
      return;
    }
    const targetUrl = this.resolveReleaseOpenUrl(result).trim();
    if (!targetUrl.startsWith('https://')) {
      this.statusMessage = '发布页链接无效';
      return;
    }
    try {
      const context = getContext(this) as common.UIAbilityContext;
      const want: Want = {
        action: 'ohos.want.action.viewData',
        entities: ['entity.system.browsable'],
        uri: targetUrl,
      };
      await context.startAbility(want);
    } catch (err) {
      if (!this.disposed) {
        this.statusMessage = `打开系统浏览器失败: ${String(err)}`;
      }
    }
  }

  private async updateSkippedVersion(skippedTag: string | null): Promise<void> {
    if (this.disposed) {
      return;
    }
    const prevPrefs: UpdatePreferences = this.updatePrefs;
    const nextPrefs: UpdatePreferences = {
      download_route: prevPrefs.download_route,
      auto_check: prevPrefs.auto_check,
      skipped_version: skippedTag,
      last_checked_at: prevPrefs.last_checked_at,
    };
    const seq = ++this.updatePrefsSeq;
    this.updatePrefs = nextPrefs;
    await this.enqueueUpdatePrefsSave(
      nextPrefs,
      prevPrefs,
      seq,
      () => {
        const currentRes = this.updateResult;
        if (currentRes !== null) {
          const nextRes: UpdateCheckResult = {
            current_version: currentRes.current_version,
            latest_version: currentRes.latest_version,
            latest_tag: currentRes.latest_tag,
            has_update: currentRes.has_update,
            is_skipped: skippedTag !== null && skippedTag.length > 0,
            release_notes: currentRes.release_notes,
            published_at: currentRes.published_at,
            html_url: currentRes.html_url,
            asset: currentRes.asset,
            routed_download_url: currentRes.routed_download_url,
            can_direct_download: currentRes.can_direct_download,
            selected_route: currentRes.selected_route,
            resolved_route: currentRes.resolved_route,
            checked_at: currentRes.checked_at,
          };
          this.updateResult = nextRes;
        }
        this.statusMessage = skippedTag !== null ? `已跳过版本 ${skippedTag}` : '已取消跳过此版本';
      },
      '更新跳过状态失败'
    );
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

        // App Update Card (Nocturne Cinema)
        this.AppUpdateCard()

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
  AppUpdateCard() {
    Column({ space: NocturneSpacing.md }) {
      // Header: title + current version badge + status pill
      Row({ space: NocturneSpacing.sm }) {
        Text('应用更新')
          .fontSize(16)
          .fontWeight(FontWeight.Medium)
          .fontColor(NocturneColors.foreground)
        Text(`v${this.currentVersionName}`)
          .fontSize(11)
          .fontColor(NocturneColors.mutedForeground)
          .backgroundColor(NocturneColors.muted)
          .border({ width: 1, color: NocturneColors.border })
          .borderRadius(NocturneRadius.badge)
          .padding({ left: 8, right: 8, top: 3, bottom: 3 })
        Blank()
        if (this.updateChecking) {
          Text('检查中...')
            .fontSize(11)
            .fontWeight(FontWeight.Medium)
            .fontColor(NocturneColors.accentForeground)
            .backgroundColor(NocturneColors.accent)
            .border({ width: 1, color: NocturneColors.primary })
            .borderRadius(NocturneRadius.pill)
            .padding({ left: 10, right: 10, top: 4, bottom: 4 })
        } else if (this.updateResult !== null && this.updateResult.has_update) {
          Text(`发现新版本 v${this.updateResult?.latest_version ?? ''}`)
            .fontSize(11)
            .fontWeight(FontWeight.Medium)
            .fontColor(NocturneColors.accentForeground)
            .backgroundColor(NocturneColors.accent)
            .border({ width: 1, color: NocturneColors.primary })
            .borderRadius(NocturneRadius.pill)
            .padding({ left: 10, right: 10, top: 4, bottom: 4 })
        } else if (this.updateResult !== null) {
          Text('已是最新')
            .fontSize(11)
            .fontWeight(FontWeight.Medium)
            .fontColor(NocturneColors.foreground)
            .backgroundColor(NocturneColors.signalSuccess)
            .borderRadius(NocturneRadius.pill)
            .padding({ left: 10, right: 10, top: 4, bottom: 4 })
        } else {
          Text('待检查')
            .fontSize(11)
            .fontColor(NocturneColors.mutedForeground)
            .backgroundColor(NocturneColors.secondary)
            .borderRadius(NocturneRadius.pill)
            .padding({ left: 10, right: 10, top: 4, bottom: 4 })
        }
      }
      .width('100%')
      .alignItems(VerticalAlign.Center)

      Text(`当前版本：v${this.currentVersionName} (Build ${this.currentVersionCode})`)
        .fontSize(11)
        .fontColor(NocturneColors.mutedForeground)
        .width('100%')

      // Download Route Selector: 3 parallel selectable options
      Column({ space: NocturneSpacing.sm }) {
        Text('安装包下载线路')
          .fontSize(13)
          .fontWeight(FontWeight.Medium)
          .fontColor(NocturneColors.foreground)
          .width('100%')

        ForEach(
          UPDATE_ROUTE_OPTIONS,
          (option: UpdateRouteOption) => {
            this.UpdateRouteOptionRow(option)
          },
          (option: UpdateRouteOption) => option.route
        )
      }
      .width('100%')

      // Auto-check toggle
      Row({ space: NocturneSpacing.md }) {
        Column({ space: 2 }) {
          Text('启动时自动检查更新')
            .fontSize(14)
            .fontWeight(FontWeight.Medium)
            .fontColor(NocturneColors.foreground)
          Text('每 6 小时静默检查一次新版本')
            .fontSize(11)
            .fontColor(NocturneColors.mutedForeground)
        }
        .alignItems(HorizontalAlign.Start)
        .layoutWeight(1)

        Toggle({ type: ToggleType.Switch, isOn: this.updatePrefs.auto_check })
          .selectedColor(NocturneColors.primary)
          .switchPointColor(NocturneColors.foreground)
          .onChange((isOn: boolean) => {
            if (isOn !== this.updatePrefs.auto_check) {
              this.toggleAutoCheck(isOn);
            }
          })
      }
      .width('100%')
      .padding({ left: NocturneSpacing.md, right: NocturneSpacing.md, top: NocturneSpacing.sm, bottom: NocturneSpacing.sm })
      .backgroundColor(NocturneColors.muted)
      .border({ width: 1, color: NocturneColors.border })
      .borderRadius(NocturneRadius.control)
      .alignItems(VerticalAlign.Center)

      // Check Update button
      Button(this.updateChecking ? '正在检查更新...' : '检查更新')
        .width('100%')
        .enabled(!this.updateChecking)
        .backgroundColor(this.updateChecking ? NocturneColors.secondary : NocturneColors.primary)
        .fontColor(this.updateChecking ? NocturneColors.mutedForeground : NocturneColors.primaryForeground)
        .borderRadius(NocturneRadius.control)
        .onClick(() => {
          this.checkForUpdate(false);
        })

      if (this.updateError.length > 0) {
        Text(this.updateError)
          .fontSize(12)
          .fontColor(NocturneColors.signalLive)
          .width('100%')
      }

      if (this.updatePrefs.last_checked_at !== null) {
        Row({ space: NocturneSpacing.sm }) {
          Text(`上次检查：${this.formatCheckedAt(this.updatePrefs.last_checked_at ?? 0)}`)
            .fontSize(11)
            .fontColor(NocturneColors.mutedForeground)
          Blank()
          if (this.updateResult !== null) {
            Text(`当前生效：${this.routeShortLabel(this.updateResult?.resolved_route ?? this.updatePrefs.download_route)}`)
              .fontSize(11)
              .fontColor(NocturneColors.mutedForeground)
          }
        }
        .width('100%')
      }

      // Release details panel when a newer release is found
      if (this.updateResult !== null && this.updateResult.has_update) {
        Column({ space: NocturneSpacing.sm }) {
          Row({ space: NocturneSpacing.sm }) {
            Text(`v${this.updateResult?.current_version ?? this.currentVersionName} → ${this.updateResult?.latest_tag ?? ''}`)
              .fontSize(14)
              .fontWeight(FontWeight.Bold)
              .fontColor(NocturneColors.accentForeground)
            Blank()
            if (this.updateResult?.is_skipped ?? false) {
              Text('已跳过')
                .fontSize(11)
                .fontColor(NocturneColors.mutedForeground)
                .backgroundColor(NocturneColors.secondary)
                .borderRadius(NocturneRadius.badge)
                .padding({ left: 8, right: 8, top: 2, bottom: 2 })
            }
          }
          .width('100%')

          if ((this.updateResult?.published_at ?? '').length > 0) {
            Text(`发布时间：${this.updateResult?.published_at ?? ''}`)
              .fontSize(11)
              .fontColor(NocturneColors.mutedForeground)
              .width('100%')
          }

          Text('鸿蒙 Next 不支持应用内侧载安装包，点击下方按钮将拉起系统浏览器前往发布页获取更新。')
            .fontSize(11)
            .fontColor(NocturneColors.mutedForeground)
            .width('100%')

          Text(
            (this.updateResult?.release_notes ?? '').trim().length > 0
              ? (this.updateResult?.release_notes ?? '')
              : '暂无更新说明'
          )
            .fontSize(12)
            .fontColor(NocturneColors.foreground)
            .width('100%')
            .padding(NocturneSpacing.md)
            .backgroundColor(NocturneColors.surfaceElevated)
            .border({ width: 1, color: NocturneColors.border })
            .borderRadius(NocturneRadius.badge)

          Row({ space: NocturneSpacing.sm }) {
            Button('前往发布页下载')
              .layoutWeight(1)
              .backgroundColor(NocturneColors.primary)
              .fontColor(NocturneColors.primaryForeground)
              .borderRadius(NocturneRadius.control)
              .onClick(() => {
                this.openReleaseInBrowser();
              })

            Button((this.updateResult?.is_skipped ?? false) ? '取消跳过' : '跳过此版本')
              .backgroundColor(NocturneColors.secondary)
              .fontColor(NocturneColors.foreground)
              .border({ width: 1, color: NocturneColors.border })
              .borderRadius(NocturneRadius.control)
              .onClick(() => {
                const res = this.updateResult;
                if (res === null) {
                  return;
                }
                const targetTag = res.latest_tag.length > 0 ? res.latest_tag : res.latest_version;
                this.updateSkippedVersion(res.is_skipped ? null : targetTag);
              })
          }
          .width('100%')
        }
        .width('100%')
        .padding(NocturneSpacing.md)
        .backgroundColor(NocturneColors.muted)
        .border({ width: 1, color: NocturneColors.primary })
        .borderRadius(NocturneRadius.control)
      }
    }
    .width('100%')
    .padding(NocturneSpacing.lg)
    .backgroundColor(NocturneColors.card)
    .border({ width: 1, color: NocturneColors.border })
    .borderRadius(NocturneRadius.card)
  }

  @Builder
  UpdateRouteOptionRow(option: UpdateRouteOption) {
    Row({ space: NocturneSpacing.md }) {
      Stack({ alignContent: Alignment.Center }) {
        Circle()
          .width(18)
          .height(18)
          .fill(Color.Transparent)
          .stroke(
            this.updatePrefs.download_route === option.route
              ? NocturneColors.primary
              : NocturneColors.mutedForeground
          )
          .strokeWidth(1.5)
        if (this.updatePrefs.download_route === option.route) {
          Circle()
            .width(10)
            .height(10)
            .fill(NocturneColors.primary)
        }
      }
      .width(20)
      .height(20)

      Column({ space: 2 }) {
        Text(option.title)
          .fontSize(14)
          .fontWeight(
            this.updatePrefs.download_route === option.route
              ? FontWeight.Medium
              : FontWeight.Normal
          )
          .fontColor(
            this.updatePrefs.download_route === option.route
              ? NocturneColors.accentForeground
              : NocturneColors.foreground
          )
          .width('100%')
        Text(option.fallbackHint)
          .fontSize(11)
          .fontColor(NocturneColors.mutedForeground)
          .width('100%')
      }
      .alignItems(HorizontalAlign.Start)
      .layoutWeight(1)
    }
    .width('100%')
    .padding({ left: NocturneSpacing.md, right: NocturneSpacing.md, top: NocturneSpacing.sm, bottom: NocturneSpacing.sm })
    .backgroundColor(
      this.updatePrefs.download_route === option.route
        ? NocturneColors.accent
        : NocturneColors.muted
    )
    .border({
      width: 1,
      color: this.updatePrefs.download_route === option.route
        ? NocturneColors.primary
        : NocturneColors.border,
    })
    .borderRadius(NocturneRadius.control)
    .alignItems(VerticalAlign.Center)
    .onClick(() => {
      this.selectDownloadRoute(option.route);
    })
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
