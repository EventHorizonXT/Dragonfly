import { bundleManager, common, Want } from '@kit.AbilityKit';
import router from '@ohos.router';
import { PlayerRouteParams } from '../bridge/PlaybackPolicy';
import {
  Episode,
  OmniBoxBridge,
  PlaySource,
  RepoConfig,
  SiteConfig,
  SubRepoEntry,
  UpdateCheckResult,
  UpdateDownloadRoute,
  UpdatePreferences,
  VodDetail,
  VodSummary,
  WatchHistory,
  formatDurationMs,
  humanizeHarmonyError,
  isSameEpisodeName,
  matchEpisodeIndexForSource,
} from '../bridge/OmniBoxBridge';
import { NocturneColors, NocturneRadius, NocturneSpacing } from '../theme/NocturneTokens';

// HIG-07: Hide unfinished Live tab until native HarmonyOS IPTV playback is wired
type MobileTab = 'discover' | 'search' | 'mine';

interface SearchEvent {
  type?: string;
  items?: VodSummary[];
}

interface UpdateRouteOption {
  route: UpdateDownloadRoute;
  title: string;
  fallbackHint: string;
}

interface DetailResumeContext {
  playFlag: string;
  episodeIndex: number;
  episodeName: string;
  positionMs: number;
  durationMs: number;
}

interface ResumeEpisodeTarget {
  flag: string;
  index: number;
  exactMatch: boolean;
}

const FALLBACK_VERSION_NAME: string = '26.12.31';
const FALLBACK_VERSION_CODE: number = 2612311;
const HARMONY_UPDATE_PLATFORM: string = 'harmony_os';
const AUTO_CHECK_INTERVAL_SEC: number = 6 * 60 * 60;
const TOAST_AUTO_HIDE_MS: number = 2600;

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
  @State pendingSiteKey: string = '';
  @State failedSiteKey: string = '';
  @State posters: VodSummary[] = [];
  @State failedPosterUrls: string[] = [];
  @State gridColumnsTemplate: string = '1fr 1fr';
  @State coreRestoring: boolean = true;
  @State coreStateStatus: 'loading' | 'ready' | 'error' = 'loading';
  @State coreInitError: string = '';
  @State discoverLoading: boolean = false;
  @State discoverError: string = '';

  // HIG-08: Multi-repo sub-repo picker state
  @State pendingSubRepos: SubRepoEntry[] = [];
  @State repoImportLoading: boolean = false;
  @State repoImportError: string = '';
  @State lastFailedRepoUrl: string = '';
  @State lastFailedRepoName: string = '';

  // Search state (HIG-29 / HIG-50)
  @State searchKeyword: string = '';
  @State searchResults: VodSummary[] = [];
  @State searchLoading: boolean = false;
  @State searchDone: boolean = false;
  @State searchError: string = '';
  @State searchSummaryText: string = '';

  // Watch history state (HIG-30 / HIG-31 / HIG-88)
  @State historyItems: WatchHistory[] = [];
  @State historyLoading: boolean = false;
  @State historyError: string = '';
  @State historyLimit: number = 50;
  @State historyHasMore: boolean = false;

  // Detail & resume state (HIG-45 / HIG-48 / HIG-50 / HIG-51)
  @State selectedDetail: VodDetail | null = null;
  @State selectedPlayFlag: string = '';
  @State detailLoading: boolean = false;
  @State detailError: string = '';
  @State detailResumeContext: DetailResumeContext | null = null;
  @State lastDetailSiteKey: string = '';
  @State lastDetailVodId: string = '';

  // WebDAV state
  @State webdavEndpoint: string = '';
  @State webdavUsername: string = '';
  @State webdavPassword: string = '';
  @State webdavRemotePath: string = 'omnibox/sync_snapshot.json';
  @State webdavError: string = '';

  // Update state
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

  // Monotonic async guards (HIG-50) & timers/scrollers (HIG-45 / HIG-49)
  private repoImportSeq: number = 0;
  private siteReqSeq: number = 0;
  private searchReqSeq: number = 0;
  private detailReqSeq: number = 0;
  private playLaunchSeq: number = 0;
  private historyReqSeq: number = 0;
  private toastTimer: number = -1;
  private toastNonce: number = 0;
  private scrollRestoreTimer: number = -1;
  private discoverScroller: Scroller = new Scroller();
  private searchScroller: Scroller = new Scroller();
  private mineScroller: Scroller = new Scroller();
  private detailOriginTab: MobileTab = 'discover';
  private savedScrollOffsetY: number = 0;

  async aboutToAppear(): Promise<void> {
    if (this.disposed) this.repoImportLoading = false;
    this.disposed = false;
    this.loadBundleVersion();
    const initErr = AppStorage.get<string>('coreInitError') ?? '';
    this.coreInitError = initErr;
    await this.restoreCoreState();
    if (this.disposed) {
      return;
    }
    await this.refreshHistory();
    if (this.disposed) {
      return;
    }
    await this.loadUpdatePreferencesAndAutoCheck();
  }

  aboutToDisappear(): void {
    this.disposed = true;
    this.repoImportSeq += 1;
    this.updateCheckSeq += 1;
    this.updatePrefsSeq += 1;
    this.siteReqSeq += 1;
    this.searchReqSeq += 1;
    this.detailReqSeq += 1;
    this.playLaunchSeq += 1;
    this.historyReqSeq += 1;
    if (this.toastTimer !== -1) {
      clearTimeout(this.toastTimer);
      this.toastTimer = -1;
    }
    if (this.scrollRestoreTimer !== -1) {
      clearTimeout(this.scrollRestoreTimer);
      this.scrollRestoreTimer = -1;
    }
  }

  // HIG-45: Intercept system Back to close Detail overlay and restore source tab + scroll offset
  onBackPress(): boolean {
    if (this.selectedDetail !== null) {
      this.closeDetail();
      return true;
    }
    return false;
  }

  private getActiveScroller(): Scroller {
    if (this.activeTab === 'search') {
      return this.searchScroller;
    }
    if (this.activeTab === 'mine') {
      return this.mineScroller;
    }
    return this.discoverScroller;
  }

  private showToast(msg: string): void {
    if (this.disposed) {
      return;
    }
    const nonce = ++this.toastNonce;
    this.statusMessage = msg;
    if (this.toastTimer !== -1) {
      clearTimeout(this.toastTimer);
    }
    this.toastTimer = setTimeout((): void => {
      this.toastTimer = -1;
      if (!this.disposed && nonce === this.toastNonce) {
        this.statusMessage = '';
      }
    }, TOAST_AUTO_HIDE_MS);
  }

  private dismissToast(): void {
    this.toastNonce += 1;
    this.statusMessage = '';
    if (this.toastTimer !== -1) {
      clearTimeout(this.toastTimer);
      this.toastTimer = -1;
    }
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

  // HIG-56: Restore active subscription, site list, and last active home site on startup
  private async restoreCoreState(): Promise<void> {
    this.coreRestoring = true;
    this.coreStateStatus = 'loading';
    this.discoverError = '';
    try {
      const state = await OmniBoxBridge.getState();
      if (this.disposed) {
        return;
      }
      this.coreInitError = '';
      this.coreStateStatus = 'ready';
      this.activeRepo = state.active_repo;
      this.sites = state.active_repo?.sites ?? [];
      if (this.sites.length > 0) {
        const preferred = state.home_site_key && this.sites.some((s: SiteConfig): boolean => s.key === state.home_site_key)
          ? state.home_site_key
          : this.sites[0].key;
        this.coreRestoring = false;
        await this.selectSite(preferred, false);
        return;
      }
      this.activeSiteKey = '';
      this.posters = [];
    } catch (err) {
      if (!this.disposed) {
        this.coreStateStatus = 'error';
        this.discoverError = humanizeHarmonyError(err instanceof Error ? err.message : String(err), '读取本地订阅状态失败，请重试');
      }
    } finally {
      if (!this.disposed) {
        this.coreRestoring = false;
      }
    }
  }

  private async retryCoreInit(): Promise<void> {
    const dataDir = AppStorage.get<string>('coreDataDir') ?? '';
    if (dataDir.length > 0) {
      try {
        await OmniBoxBridge.initApp(dataDir);
        AppStorage.setOrCreate<string>('coreInitError', '');
        this.coreInitError = '';
      } catch (err) {
        this.coreInitError = humanizeHarmonyError(err instanceof Error ? err.message : String(err), '本地核心启动失败，请重试');
        return;
      }
    }
    await this.restoreCoreState();
    await this.refreshHistory();
    await this.loadUpdatePreferencesAndAutoCheck();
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
        const friendly = humanizeHarmonyError(err instanceof Error ? err.message : String(err), errorPrefix);
        this.updateError = friendly;
        this.showToast(friendly);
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
      (): void => {
        this.showToast(`已切换下载线路：${this.routeOptionTitle(route)}`);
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
      this.showToast('正在检查新版本...');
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
      this.enqueueUpdatePrefsSave(
        updatedPrefs,
        prevPrefs,
        prefSeq,
        undefined,
        '保存更新检查时间失败'
      );

      if (!silent) {
        if (res.has_update) {
          this.showToast(
            res.is_skipped
              ? `发现已跳过版本 ${res.latest_tag}`
              : `发现新版本 ${res.latest_tag}（经由 ${this.routeShortLabel(res.resolved_route)}）`
          );
        } else {
          this.showToast(`当前已是最新版本 v${res.current_version}`);
        }
      } else if (res.has_update && !res.is_skipped) {
        this.showToast(`发现新版本 ${res.latest_tag}，可前往「我的」查看`);
      }
    } catch (err) {
      if (this.disposed || seq !== this.updateCheckSeq) {
        return;
      }
      if (!silent) {
        const friendly = humanizeHarmonyError(err instanceof Error ? err.message : String(err), '检查更新失败，请检查网络或切换线路后重试');
        this.updateResult = null;
        this.updateError = friendly;
        this.showToast(friendly);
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
      this.updateError = '发布页链接无效';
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
        this.updateError = humanizeHarmonyError(err instanceof Error ? err.message : String(err), '无法打开系统浏览器，请手动访问发布页');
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
      (): void => {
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
        this.showToast(skippedTag !== null ? `已跳过版本 ${skippedTag}` : '已取消跳过此版本');
      },
      '更新跳过状态失败'
    );
  }

  // HIG-08: Support multi-repo selection with retryable sub-repo import
  private async importRepo(overrideUrl?: string, subRepoName?: string): Promise<void> {
    if (this.disposed || this.repoImportLoading) {
      return;
    }
    const seq = ++this.repoImportSeq;
    const trimmed = (overrideUrl ?? this.repoUrlInput).trim();
    if (!trimmed) {
      this.repoImportError = '请输入有效的订阅链接';
      return;
    }
    this.repoImportLoading = true;
    this.repoImportError = '';
    this.lastFailedRepoUrl = trimmed;
    this.lastFailedRepoName = subRepoName ?? '';
    try {
      const resp = await OmniBoxBridge.syncRepo(trimmed);
      if (this.disposed || seq !== this.repoImportSeq) {
        return;
      }
      if (resp.kind === 'single_repo' && resp.repo) {
        // HIG-50: Switching repositories atomically advances site/search/detail/launch generations
        // AND clears stale activeSiteKey & posters BEFORE loading the new repo's first site!
        this.siteReqSeq += 1;
        this.searchReqSeq += 1;
        this.detailReqSeq += 1;
        this.playLaunchSeq += 1;
        this.activeSiteKey = '';
        this.pendingSiteKey = '';
        this.failedSiteKey = '';
        this.posters = [];
        this.failedPosterUrls = [];
        this.discoverError = '';
        this.discoverLoading = false;
        this.searchResults = [];
        this.searchSummaryText = '';
        this.searchDone = false;
        this.searchLoading = false;
        this.searchError = '';
        this.selectedDetail = null;
        this.detailLoading = false;
        this.detailError = '';
        this.detailResumeContext = null;
        this.pendingSubRepos = [];
        this.repoImportError = '';
        this.coreStateStatus = 'ready';
        this.activeRepo = resp.repo;
        this.sites = resp.repo.sites;
        this.showToast(`已导入「${resp.repo.name}」`);
        if (!this.disposed && seq === this.repoImportSeq && this.sites.length > 0) {
          this.activeTab = 'discover';
          await this.selectSite(this.sites[0].key, true);
        }
      } else if (resp.kind === 'multi_repo') {
        const list = resp.repos ?? [];
        if (list.length === 0) {
          this.pendingSubRepos = [];
          this.repoImportError = '该多仓索引未包含可用子仓库，请检查配置地址';
        } else {
          this.pendingSubRepos = list;
          this.repoImportError = '';
          this.showToast(`已识别 ${list.length} 个子仓，请选择要启用的子仓`);
        }
      } else {
        this.repoImportError = '配置内容未包含可用仓库信息，请检查链接后重试';
      }
    } catch (err) {
      if (!this.disposed && seq === this.repoImportSeq) {
        this.repoImportError = humanizeHarmonyError(
          err instanceof Error ? err.message : String(err),
          subRepoName ? `导入子仓「${subRepoName}」失败，请重试` : '导入订阅失败，请检查链接或网络后重试'
        );
      }
    } finally {
      if (!this.disposed && seq === this.repoImportSeq) {
        this.repoImportLoading = false;
      }
    }
  }

  // HIG-50: Sequence- and repo-ID-isolated site switching — never desync activeSiteKey & posters on failure or repo switch
  private async selectSite(siteKey: string, persistChoice: boolean = true): Promise<void> {
    const seq = ++this.siteReqSeq;
    const expectedRepoId = this.activeRepo?.id ?? '';
    this.pendingSiteKey = siteKey;
    this.failedSiteKey = '';
    this.discoverLoading = true;
    this.discoverError = '';
    try {
      const home = await OmniBoxBridge.getHome(siteKey);
      if (this.disposed || seq !== this.siteReqSeq || (this.activeRepo?.id ?? '') !== expectedRepoId) {
        return;
      }
      this.activeSiteKey = siteKey;
      this.pendingSiteKey = '';
      this.failedSiteKey = '';
      this.posters = home.items;
      this.failedPosterUrls = [];
      this.discoverError = '';
      if (persistChoice && this.activeRepo !== null) {
        OmniBoxBridge.setHomeSite(this.activeRepo.id, siteKey).catch((): void => {});
      }
    } catch (err) {
      if (this.disposed || seq !== this.siteReqSeq || (this.activeRepo?.id ?? '') !== expectedRepoId) {
        return;
      }
      this.pendingSiteKey = '';
      this.failedSiteKey = siteKey;
      const targetName = this.sites.find((s: SiteConfig): boolean => s.key === siteKey)?.name ?? '所选站点';
      this.discoverError = `加载「${targetName}」失败：${humanizeHarmonyError(err instanceof Error ? err.message : String(err), '请稍后重试或切换其他站点')}`;
    } finally {
      if (!this.disposed && seq === this.siteReqSeq && (this.activeRepo?.id ?? '') === expectedRepoId) {
        this.discoverLoading = false;
      }
    }
  }

  // HIG-29 + HIG-50: Monotonic search stream isolation + clean cancel/clear
  private clearSearch(): void {
    this.searchReqSeq += 1;
    this.searchKeyword = '';
    this.searchResults = [];
    this.searchLoading = false;
    this.searchDone = false;
    this.searchError = '';
    this.searchSummaryText = '';
  }

  private async runSearch(): Promise<void> {
    const kw = this.searchKeyword.trim();
    if (!kw) {
      this.searchError = '请输入影片名称或演员关键词';
      return;
    }
    const seq = ++this.searchReqSeq;
    this.searchResults = [];
    this.searchLoading = true;
    this.searchDone = false;
    this.searchError = '';
    this.searchSummaryText = `正在多站点搜索「${kw}」...`;
    try {
      const summary = await OmniBoxBridge.searchStream(kw, 1, (evJson: string): void => {
        if (this.disposed || seq !== this.searchReqSeq) {
          return;
        }
        try {
          const ev = JSON.parse(evJson) as SearchEvent;
          if (ev.items && ev.items.length > 0) {
            this.searchResults = this.searchResults.concat(ev.items);
          }
        } catch {
          // Ignore malformed incremental event frame
        }
      });
      if (this.disposed || seq !== this.searchReqSeq) {
        return;
      }
      this.searchDone = true;
      this.searchSummaryText = `找到 ${summary.total_items} 条结果（已响应 ${summary.succeeded_sites}/${summary.total_sites} 个站点）`;
    } catch (err) {
      if (this.disposed || seq !== this.searchReqSeq) {
        return;
      }
      this.searchDone = true;
      this.searchSummaryText = '';
      this.searchError = humanizeHarmonyError(err instanceof Error ? err.message : String(err), '搜索失败，请检查网络或切换配置后重试');
    } finally {
      if (!this.disposed && seq === this.searchReqSeq) {
        this.searchLoading = false;
      }
    }
  }

  // HIG-45 + HIG-48 + HIG-50: Isolated detail fetch capturing origin scroll + optional resume context
  private async openDetail(siteKey: string, vodId: string, resumeCtx?: DetailResumeContext): Promise<void> {
    if (this.selectedDetail === null) {
      this.detailOriginTab = this.activeTab;
      const offset = this.getActiveScroller().currentOffset();
      this.savedScrollOffsetY = offset ? offset.yOffset : 0;
    }
    const seq = ++this.detailReqSeq;
    this.detailLoading = true;
    this.detailError = '';
    this.lastDetailSiteKey = siteKey;
    this.lastDetailVodId = vodId;
    this.detailResumeContext = resumeCtx ?? null;
    try {
      const detail = await OmniBoxBridge.getDetail(siteKey, vodId);
      if (this.disposed || seq !== this.detailReqSeq) {
        return;
      }
      this.selectedDetail = detail;
      const preferredFlag = resumeCtx?.playFlag ?? '';
      const hasPreferred = preferredFlag.length > 0
        && detail.play_sources.some((s: PlaySource): boolean => s.flag === preferredFlag);
      this.selectedPlayFlag = hasPreferred ? preferredFlag : (detail.play_sources[0]?.flag ?? '');
      this.detailError = '';
    } catch (err) {
      if (this.disposed || seq !== this.detailReqSeq) {
        return;
      }
      this.detailError = humanizeHarmonyError(err instanceof Error ? err.message : String(err), '加载影片详情失败，请重试或换源');
    } finally {
      if (!this.disposed && seq === this.detailReqSeq) {
        this.detailLoading = false;
      }
    }
  }

  private closeDetail(): void {
    this.detailReqSeq += 1;
    // R2-HIG-11: Cancel any in-flight resolvePlay so returning from Detail never jumps late into PlayerPage!
    this.playLaunchSeq += 1;
    this.selectedDetail = null;
    this.detailLoading = false;
    this.detailError = '';
    this.detailResumeContext = null;
    this.activeTab = this.detailOriginTab;
    const targetY = this.savedScrollOffsetY;
    if (this.scrollRestoreTimer !== -1) {
      clearTimeout(this.scrollRestoreTimer);
    }
    this.scrollRestoreTimer = setTimeout((): void => {
      this.scrollRestoreTimer = -1;
      if (!this.disposed && this.selectedDetail === null) {
        this.getActiveScroller().scrollTo({ xOffset: 0, yOffset: targetY });
      }
    }, 30);
  }

  private resolveResumeEpisodeIndex(
    detail: VodDetail,
    ctx: DetailResumeContext
  ): ResumeEpisodeTarget | null {
    const exactSource = detail.play_sources.find((s: PlaySource): boolean => s.flag === ctx.playFlag);
    const fallbackSrc = exactSource ?? detail.play_sources[0];
    if (!fallbackSrc || fallbackSrc.episodes.length === 0) {
      return null;
    }
    // HIG-48: When historical episodeName is empty (no stable episode identity), NEVER blindly trust raw index!
    if (ctx.episodeName.trim().length === 0) {
      return { flag: fallbackSrc.flag, index: 0, exactMatch: false };
    }
    // HIG-48: Run full-list strict unique (season, episode) matching ONLY.
    // NEVER fall back to raw `ctx.episodeIndex` when `matchEpisodeIndexForSource` returns -1
    // (including ambiguous duplicate identical titles like ["第2集", "第2集"] whose URLs may have
    // been reordered) — require manual selection from 00:00 whenever identity is unconfirmed!
    if (exactSource && exactSource.episodes.length > 0) {
      const matchedInSameSource = matchEpisodeIndexForSource(exactSource, ctx.episodeName, -1);
      if (matchedInSameSource >= 0) {
        return { flag: exactSource.flag, index: matchedInSameSource, exactMatch: true };
      }
      return { flag: exactSource.flag, index: 0, exactMatch: false };
    }
    const matched = matchEpisodeIndexForSource(fallbackSrc, ctx.episodeName, -1);
    if (matched >= 0) {
      return { flag: fallbackSrc.flag, index: matched, exactMatch: true };
    }
    return { flag: fallbackSrc.flag, index: 0, exactMatch: false };
  }

  private getResolvedResumeTarget(): ResumeEpisodeTarget | null {
    if (!this.selectedDetail || !this.detailResumeContext) {
      return null;
    }
    return this.resolveResumeEpisodeIndex(this.selectedDetail, this.detailResumeContext);
  }

  private isResumeExactMatch(): boolean {
    const target = this.getResolvedResumeTarget();
    return target !== null && target.exactMatch;
  }

  private isEpisodeResumeHighlighted(idx: number): boolean {
    const target = this.getResolvedResumeTarget();
    return target !== null && target.exactMatch && target.flag === this.selectedPlayFlag && target.index === idx;
  }

  private async latestHistory(site: string, vod: string, seq: number): Promise<WatchHistory | undefined> {
    let offset = 0;
    try {
      while (!this.disposed && seq === this.playLaunchSeq) {
        const rows = await OmniBoxBridge.listHistory(100, offset);
        const hit = rows.find((row: WatchHistory): boolean => row.site_key === site && row.vod_id === vod);
        if (hit || rows.length < 100) return hit;
        offset += rows.length;
      }
    } catch {
      return this.historyItems.find((row: WatchHistory): boolean => row.site_key === site && row.vod_id === vod);
    }
    return undefined;
  }

  private async launchPlayer(episodeIndex: number, resumeMs: number = 0, overrideFlag?: string): Promise<void> {
    const detail = this.selectedDetail;
    if (!detail) {
      return;
    }
    const flagToUse = overrideFlag ?? this.selectedPlayFlag;
    const source = detail.play_sources.find((s: PlaySource): boolean => s.flag === flagToUse)
      ?? detail.play_sources[0];
    const episode = source?.episodes[episodeIndex];
    if (!source || !episode) {
      this.detailError = '该线路下未找到对应剧集';
      return;
    }
    // R2-HIG-11: Bind launch generation & detail token so closing Detail / switching repo / re-clicking cancels stale resolve
    const launchSeq = ++this.playLaunchSeq;
    const ownerDetailSeq = this.detailReqSeq;
    const targetSiteKey = detail.summary.site_key;
    const targetVodId = detail.summary.vod_id;
    this.detailError = '';
    try {
      const stream = await OmniBoxBridge.resolvePlay(targetSiteKey, source.flag, episode.url);
      const history = await this.latestHistory(targetSiteKey, targetVodId, launchSeq);
      if (
        this.disposed ||
        launchSeq !== this.playLaunchSeq ||
        ownerDetailSeq !== this.detailReqSeq ||
        this.selectedDetail === null ||
        this.selectedDetail.summary.site_key !== targetSiteKey ||
        this.selectedDetail.summary.vod_id !== targetVodId
      ) {
        return;
      }
      const params: PlayerRouteParams = {
        siteKey: targetSiteKey,
        vodId: targetVodId,
        title: detail.summary.title,
        playFlag: source.flag,
        episodeIndex: episodeIndex,
        episodeName: episode.name,
        streamUrl: stream.url,
        resumeMs: resumeMs > 0 && history && history.play_flag === source.flag && history.episode_index === episodeIndex
          ? history.position_ms : Math.max(0, Math.floor(resumeMs)),
        introSkipMs: history?.intro_skip_ms ?? 0,
        outroSkipMs: history?.outro_skip_ms ?? 0,
        subtitlesJson: JSON.stringify(stream.subtitles ?? []),
        headersJson: JSON.stringify(stream.headers),
        playSourcesJson: JSON.stringify(detail.play_sources),
      };
      await router.pushUrl({ url: 'pages/PlayerPage', params: params });
    } catch (err) {
      if (!this.disposed && launchSeq === this.playLaunchSeq && ownerDetailSeq === this.detailReqSeq) {
        this.detailError = humanizeHarmonyError(err instanceof Error ? err.message : String(err), '解析播放地址失败，请重试或切换其他线路');
      }
    }
  }

  // HIG-30 + HIG-31: Preserve cached history on error, surface Retry, and support Load More pagination
  private async refreshHistory(limit?: number): Promise<void> {
    const seq = ++this.historyReqSeq;
    const targetLimit = limit ?? this.historyLimit;
    this.historyLoading = true;
    this.historyError = '';
    try {
      const rows = await OmniBoxBridge.listHistory(targetLimit + 1, 0);
      if (this.disposed || seq !== this.historyReqSeq) {
        return;
      }
      this.historyHasMore = rows.length > targetLimit;
      this.historyItems = rows.slice(0, targetLimit);
      this.historyError = '';
    } catch (err) {
      if (this.disposed || seq !== this.historyReqSeq) {
        return;
      }
      this.historyError = humanizeHarmonyError(err instanceof Error ? err.message : String(err), '读取观看历史失败，请点击重试');
    } finally {
      if (!this.disposed && seq === this.historyReqSeq) {
        this.historyLoading = false;
      }
    }
  }

  private async syncWebDav(): Promise<void> {
    if (!this.webdavEndpoint.trim()) {
      this.webdavError = '请先填写 WebDAV 地址';
      return;
    }
    this.webdavError = '';
    try {
      const cfg = JSON.stringify({
        endpoint_url: this.webdavEndpoint.trim(),
        username: this.webdavUsername.trim(),
        password: this.webdavPassword,
        remote_path: this.webdavRemotePath.trim(),
      });
      const report = await OmniBoxBridge.syncWebDav(cfg, 'omnibox-harmony');
      if (this.disposed) {
        return;
      }
      this.showToast(`同步完成：历史 ${report.merged_history} · 收藏 ${report.merged_favorites}`);
      await this.refreshHistory();
    } catch (err) {
      if (!this.disposed) {
        this.webdavError = humanizeHarmonyError(err instanceof Error ? err.message : String(err), 'WebDAV 同步失败，请检查地址与账号凭据');
      }
    }
  }

  private markPosterFailed(url: string): void {
    if (url.length > 0 && !this.failedPosterUrls.includes(url)) {
      this.failedPosterUrls = this.failedPosterUrls.concat([url]);
    }
  }

  private siteDisplayName(siteKey: string): string {
    const found = this.sites.find((s: SiteConfig): boolean => s.key === siteKey);
    return found && found.name.trim().length > 0 ? found.name : '站点来源';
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
        } else {
          this.MineView()
        }
      }
      .width('100%')
      .height('100%')
      .padding({ left: NocturneSpacing.lg, right: NocturneSpacing.lg, top: NocturneSpacing.lg, bottom: this.selectedDetail ? 20 : 88 })
      .backgroundColor(NocturneColors.background)

      // HIG-49: Auto-dismissing transient toast anchored cleanly above FloatingDock (never blocks top Back button)
      if (this.statusMessage.length > 0) {
        Row({ space: NocturneSpacing.sm }) {
          Text(this.statusMessage)
            .fontSize(12)
            .fontColor(NocturneColors.accentForeground)
            .maxLines(2)
            .textOverflow({ overflow: TextOverflow.Ellipsis })
            .layoutWeight(1)
          Button('×')
            .fontSize(12)
            .height(28)
            .width(28)
            .padding(0)
            .backgroundColor(Color.Transparent)
            .fontColor(NocturneColors.mutedForeground)
            .accessibilityText('关闭提示')
            .onClick((): void => { this.dismissToast(); })
        }
        .width('90%')
        .margin({ bottom: this.selectedDetail ? 20 : 78 })
        .padding({ left: 14, right: 8, top: 8, bottom: 8 })
        .backgroundColor(NocturneColors.dockGlass)
        .border({ width: 1, color: NocturneColors.rimBorder })
        .borderRadius(NocturneRadius.card)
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
  DiscoverView(): void {
    Scroll(this.discoverScroller) {
      Column({ space: NocturneSpacing.lg }) {
        Row() {
          Text('发现')
            .fontSize(26)
            .fontWeight(FontWeight.Bold)
            .fontColor(NocturneColors.foreground)
          Blank()
          Button(this.activeRepo ? this.activeRepo.name : '未配置订阅')
            .fontSize(12)
            .height(36)
            .backgroundColor(NocturneColors.secondary)
            .fontColor(NocturneColors.primary)
            .borderRadius(NocturneRadius.pill)
            .accessibilityText(this.activeRepo ? `当前订阅 ${this.activeRepo.name}，点击前往管理` : '未配置订阅，点击前往导入')
            .onClick((): void => { this.activeTab = 'mine'; })
        }
        .width('100%')

        if (this.sites.length > 0) {
          Scroll() {
            Row({ space: NocturneSpacing.sm }) {
              ForEach(
                this.sites,
                (site: SiteConfig): void => {
                  Button(site.key === this.pendingSiteKey ? `${site.name}…` : site.name)
                    .fontSize(12)
                    .height(38)
                    .backgroundColor(site.key === this.activeSiteKey ? NocturneColors.primary : NocturneColors.secondary)
                    .fontColor(site.key === this.activeSiteKey ? NocturneColors.primaryForeground : NocturneColors.foreground)
                    .borderRadius(NocturneRadius.pill)
                    .accessibilityText(`${site.name}${site.key === this.activeSiteKey ? '，已选中' : ''}`)
                    .onClick((): void => { this.selectSite(site.key, true); })
                },
                (site: SiteConfig): string => site.key
              )
            }
          }
          .scrollable(ScrollDirection.Horizontal)
          .scrollBar(BarState.Off)
          .width('100%')
        }

        // Inline detail-loading error when launched from Discover
        if (this.detailError.length > 0 && this.selectedDetail === null) {
          this.InlineErrorBanner(
            this.detailError,
            (): void => { this.openDetail(this.lastDetailSiteKey, this.lastDetailVodId, this.detailResumeContext ?? undefined); },
            (): void => { this.detailError = ''; }
          )
        }

        // HIG-56: Distinct core init error / loading / unconfigured / site error / empty states
        if (this.coreInitError.length > 0) {
          this.InlineErrorBanner(
            this.coreInitError,
            (): void => { this.retryCoreInit(); },
            (): void => { this.coreInitError = ''; }
          )
        }

        if (this.discoverError.length > 0) {
          this.InlineErrorBanner(
            this.discoverError,
            (): void => {
              const targetKey = this.failedSiteKey || this.activeSiteKey;
              if (targetKey.length > 0) {
                this.selectSite(targetKey, true);
              } else {
                this.restoreCoreState();
              }
            },
            (): void => { this.discoverError = ''; }
          )
        }

        if (this.coreRestoring || (this.discoverLoading && this.posters.length === 0)) {
          Column({ space: NocturneSpacing.sm }) {
            Text(this.coreRestoring ? '正在恢复订阅配置...' : '正在加载站点片单...')
              .fontSize(15)
              .fontWeight(FontWeight.Medium)
              .fontColor(NocturneColors.foreground)
            Text('请稍候，正在拉取最新推荐片单。')
              .fontSize(12)
              .fontColor(NocturneColors.mutedForeground)
          }
          .width('100%')
          .padding(NocturneSpacing.xxl)
          .backgroundColor(NocturneColors.card)
          .border({ width: 1, color: NocturneColors.border })
          .borderRadius(NocturneRadius.card)
        } else if (this.coreStateStatus === 'error' || this.coreInitError.length > 0) {
          // HIG-56: Mutually exclusive error recovery state — never mislead users to re-import on read failure!
          Column({ space: NocturneSpacing.md }) {
            Text('本地状态恢复失败')
              .fontSize(16)
              .fontWeight(FontWeight.Medium)
              .fontColor(NocturneColors.foreground)
            Text('未能读取已保存的订阅配置，请点击重试恢复；不会丢失原有数据。')
              .fontSize(12)
              .fontColor(NocturneColors.mutedForeground)
            Button('重试恢复')
              .backgroundColor(NocturneColors.primary)
              .fontColor(NocturneColors.primaryForeground)
              .borderRadius(NocturneRadius.control)
              .onClick((): void => { this.retryCoreInit(); })
          }
          .width('100%')
          .padding(NocturneSpacing.xxl)
          .backgroundColor(NocturneColors.card)
          .border({ width: 1, color: NocturneColors.border })
          .borderRadius(NocturneRadius.card)
        } else if (this.coreStateStatus === 'ready' && this.activeRepo === null) {
          Column({ space: NocturneSpacing.md }) {
            Text('欢迎使用 Dragonfly（蜻蜓）鸿蒙端')
              .fontSize(20)
              .fontWeight(FontWeight.Bold)
              .fontColor(NocturneColors.foreground)
            Text('尚未配置订阅仓库。前往「我的」导入 TVBox / CatVod 订阅源后即可浏览海报与点播。')
              .fontSize(13)
              .fontColor(NocturneColors.mutedForeground)
            Button('前往导入订阅')
              .backgroundColor(NocturneColors.primary)
              .fontColor(NocturneColors.primaryForeground)
              .borderRadius(NocturneRadius.control)
              .onClick((): void => { this.activeTab = 'mine'; })
          }
          .width('100%')
          .padding(NocturneSpacing.xxl)
          .backgroundColor(NocturneColors.card)
          .border({ width: 1, color: NocturneColors.border })
          .borderRadius(NocturneRadius.card)
        } else if (this.posters.length === 0 && this.discoverError.length === 0) {
          Column({ space: NocturneSpacing.md }) {
            Text(this.sites.length === 0 ? '当前订阅未包含可用点播站点' : '当前站点暂无推荐片单')
              .fontSize(16)
              .fontWeight(FontWeight.Medium)
              .fontColor(NocturneColors.foreground)
            Text(this.sites.length === 0 ? '可在「我的」中重新导入或切换其他订阅仓库。' : '请尝试切换上方其他站点或点击刷新重试。')
              .fontSize(12)
              .fontColor(NocturneColors.mutedForeground)
            if (this.activeSiteKey.length > 0) {
              Button('刷新片单')
                .backgroundColor(NocturneColors.secondary)
                .fontColor(NocturneColors.foreground)
                .borderRadius(NocturneRadius.control)
                .onClick((): void => { this.selectSite(this.activeSiteKey, false); })
            }
          }
          .width('100%')
          .padding(NocturneSpacing.xxl)
          .backgroundColor(NocturneColors.card)
          .border({ width: 1, color: NocturneColors.border })
          .borderRadius(NocturneRadius.card)
        } else if (this.posters.length > 0) {
          // HIG-85: Responsive 2/3/4 columns + real poster Image with graceful fallback + 2:3 ratio
          Grid() {
            ForEach(
              this.posters,
              (vod: VodSummary): void => {
                GridItem() {
                  Column({ space: NocturneSpacing.xs }) {
                    Stack() {
                      Text(vod.title.length > 0 ? vod.title.substring(0, 1) : '影')
                        .fontSize(28)
                        .fontWeight(FontWeight.Bold)
                        .fontColor(NocturneColors.accentForeground)
                      if (
                        vod.poster &&
                        vod.poster.trim().length > 0 &&
                        !this.failedPosterUrls.includes(vod.poster)
                      ) {
                        Image(vod.poster)
                          .width('100%')
                          .height('100%')
                          .objectFit(ImageFit.Cover)
                          .borderRadius(NocturneRadius.control)
                          .onError((): void => { this.markPosterFailed(vod.poster); })
                      }
                    }
                    .width('100%')
                    .aspectRatio(0.667)
                    .backgroundColor(NocturneColors.surfaceElevated)
                    .borderRadius(NocturneRadius.control)
                    .clip(true)

                    Text(vod.title)
                      .fontSize(14)
                      .fontWeight(FontWeight.Medium)
                      .fontColor(NocturneColors.foreground)
                      .maxLines(1)
                      .textOverflow({ overflow: TextOverflow.Ellipsis })
                    Text(vod.remarks)
                      .fontSize(11)
                      .fontColor(NocturneColors.mutedForeground)
                      .maxLines(1)
                      .textOverflow({ overflow: TextOverflow.Ellipsis })
                  }
                  .padding(NocturneSpacing.sm)
                  .backgroundColor(NocturneColors.card)
                  .border({ width: 1, color: NocturneColors.border })
                  .borderRadius(NocturneRadius.card)
                  .accessibilityText(`${vod.title}，${vod.remarks}`)
                  .onClick((): void => { this.openDetail(vod.site_key, vod.vod_id); })
                }
              },
              (vod: VodSummary): string => `${vod.site_key}::${vod.vod_id}`
            )
          }
          .columnsTemplate(this.gridColumnsTemplate)
          .columnsGap(NocturneSpacing.md)
          .rowsGap(NocturneSpacing.md)
          .onAreaChange((_oldVal: Area, newVal: Area): void => {
            const w = Number(newVal.width);
            if (Number.isFinite(w) && w > 0) {
              const cols = w >= 840 ? 4 : (w >= 540 ? 3 : 2);
              const tpl = Array<string>(cols).fill('1fr').join(' ');
              if (this.gridColumnsTemplate !== tpl) {
                this.gridColumnsTemplate = tpl;
              }
            }
          })
        }
      }
      .width('100%')
    }
  }

  @Builder
  SearchView(): void {
    Column({ space: NocturneSpacing.md }) {
      Text('聚合搜索')
        .fontSize(26)
        .fontWeight(FontWeight.Bold)
        .fontColor(NocturneColors.foreground)
        .width('100%')

      Row({ space: NocturneSpacing.sm }) {
        TextInput({ placeholder: '输入片名或演员...', text: this.searchKeyword })
          .layoutWeight(1)
          .height(44)
          .backgroundColor(NocturneColors.muted)
          .fontColor(NocturneColors.foreground)
          .borderRadius(NocturneRadius.control)
          .onChange((val: string): void => { this.searchKeyword = val; })
        if (this.searchKeyword.length > 0 || this.searchResults.length > 0) {
          Button('清除')
            .height(44)
            .backgroundColor(NocturneColors.secondary)
            .fontColor(NocturneColors.foreground)
            .borderRadius(NocturneRadius.control)
            .onClick((): void => { this.clearSearch(); })
        }
        Button(this.searchLoading ? '搜索中' : '搜索')
          .height(44)
          .enabled(!this.searchLoading)
          .backgroundColor(NocturneColors.primary)
          .fontColor(NocturneColors.primaryForeground)
          .borderRadius(NocturneRadius.control)
          .onClick((): void => { this.runSearch(); })
      }
      .width('100%')

      if (this.searchSummaryText.length > 0) {
        Text(this.searchSummaryText)
          .fontSize(12)
          .fontColor(NocturneColors.mutedForeground)
          .width('100%')
      }

      if (this.searchError.length > 0) {
        this.InlineErrorBanner(
          this.searchError,
          (): void => { this.runSearch(); },
          (): void => { this.searchError = ''; }
        )
      }

      if (this.detailError.length > 0 && this.selectedDetail === null) {
        this.InlineErrorBanner(
          this.detailError,
          (): void => { this.openDetail(this.lastDetailSiteKey, this.lastDetailVodId); },
          (): void => { this.detailError = ''; }
        )
      }

      if (this.searchDone && !this.searchLoading && this.searchError.length === 0 && this.searchResults.length === 0) {
        Column({ space: NocturneSpacing.sm }) {
          Text('未找到相关影片')
            .fontSize(15)
            .fontWeight(FontWeight.Medium)
            .fontColor(NocturneColors.foreground)
          Text('可尝试更换关键词或检查已配置的站点来源。')
            .fontSize(12)
            .fontColor(NocturneColors.mutedForeground)
        }
        .width('100%')
        .padding(NocturneSpacing.xl)
        .backgroundColor(NocturneColors.card)
        .border({ width: 1, color: NocturneColors.border })
        .borderRadius(NocturneRadius.card)
      }

      List({ space: NocturneSpacing.sm, scroller: this.searchScroller }) {
        ForEach(
          this.searchResults,
          (vod: VodSummary): void => {
            ListItem() {
              Row({ space: NocturneSpacing.md }) {
                Text(this.siteDisplayName(vod.site_key))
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
                    .maxLines(1)
                    .textOverflow({ overflow: TextOverflow.Ellipsis })
                  Text(vod.remarks)
                    .fontSize(12)
                    .fontColor(NocturneColors.mutedForeground)
                    .maxLines(1)
                    .textOverflow({ overflow: TextOverflow.Ellipsis })
                }
                .alignItems(HorizontalAlign.Start)
                .layoutWeight(1)
              }
              .width('100%')
              .padding(NocturneSpacing.md)
              .backgroundColor(NocturneColors.card)
              .border({ width: 1, color: NocturneColors.border })
              .borderRadius(NocturneRadius.card)
              .onClick((): void => { this.openDetail(vod.site_key, vod.vod_id); })
            }
          },
          (vod: VodSummary, idx: number): string => `${vod.site_key}::${vod.vod_id}::${idx}`
        )
      }
      .layoutWeight(1)
    }
    .width('100%')
    .height('100%')
  }

  @Builder
  MineView(): void {
    Scroll(this.mineScroller) {
      Column({ space: NocturneSpacing.lg }) {
        Text('我的')
          .fontSize(26)
          .fontWeight(FontWeight.Bold)
          .fontColor(NocturneColors.foreground)
          .width('100%')

        // Repo Import Card + HIG-08 Multi-Repo Sub-Repo Picker
        Column({ space: NocturneSpacing.sm }) {
          Text('订阅仓库配置')
            .fontSize(16)
            .fontWeight(FontWeight.Medium)
            .fontColor(NocturneColors.foreground)
          if (this.activeRepo !== null) {
            Text(`当前生效：${this.activeRepo.name}（${this.sites.length} 个站点）`)
              .fontSize(12)
              .fontColor(NocturneColors.accentForeground)
              .width('100%')
          }
          TextInput({ placeholder: 'https://example.com/tvbox/config.json', text: this.repoUrlInput })
            .height(44)
            .backgroundColor(NocturneColors.muted)
            .fontColor(NocturneColors.foreground)
            .borderRadius(NocturneRadius.badge)
            .onChange((val: string): void => { this.repoUrlInput = val; })
          Button(this.repoImportLoading ? '正在导入订阅...' : '导入订阅')
            .width('100%')
            .height(44)
            .enabled(!this.repoImportLoading)
            .backgroundColor(this.repoImportLoading ? NocturneColors.secondary : NocturneColors.primary)
            .fontColor(this.repoImportLoading ? NocturneColors.mutedForeground : NocturneColors.primaryForeground)
            .borderRadius(NocturneRadius.control)
            .onClick((): void => { this.importRepo(); })

          if (this.repoImportError.length > 0) {
            this.InlineErrorBanner(
              this.repoImportError,
              (): void => {
                if (this.lastFailedRepoUrl.length > 0) {
                  this.importRepo(this.lastFailedRepoUrl, this.lastFailedRepoName || undefined);
                } else {
                  this.importRepo();
                }
              },
              (): void => { this.repoImportError = ''; },
              this.repoImportLoading
            )
          }

          // HIG-08: Interactive multi-repo sub-repository picker
          if (this.pendingSubRepos.length > 0) {
            Column({ space: NocturneSpacing.sm }) {
              Row() {
                Text(`检测到多仓订阅（${this.pendingSubRepos.length} 个子仓），请选择启用`)
                  .fontSize(13)
                  .fontWeight(FontWeight.Medium)
                  .fontColor(NocturneColors.accentForeground)
                  .layoutWeight(1)
                Button('收起')
                  .fontSize(11)
                  .height(32)
                  .backgroundColor(NocturneColors.secondary)
                  .fontColor(NocturneColors.foreground)
                  .borderRadius(NocturneRadius.badge)
                  .onClick((): void => { this.pendingSubRepos = []; })
              }
              .width('100%')

              ForEach(
                this.pendingSubRepos,
                (sub: SubRepoEntry): void => {
                  Row({ space: NocturneSpacing.sm }) {
                    Column({ space: 2 }) {
                      Text(sub.name || '未命名子仓')
                        .fontSize(14)
                        .fontWeight(FontWeight.Medium)
                        .fontColor(NocturneColors.foreground)
                        .maxLines(1)
                        .textOverflow({ overflow: TextOverflow.Ellipsis })
                      Text(sub.url)
                        .fontSize(11)
                        .fontColor(NocturneColors.mutedForeground)
                        .maxLines(1)
                        .textOverflow({ overflow: TextOverflow.Ellipsis })
                    }
                    .alignItems(HorizontalAlign.Start)
                    .layoutWeight(1)
                    Button('导入')
                      .fontSize(12)
                      .height(36)
                      .enabled(!this.repoImportLoading)
                      .backgroundColor(NocturneColors.primary)
                      .fontColor(NocturneColors.primaryForeground)
                      .borderRadius(NocturneRadius.control)
                      .onClick((): void => { this.importRepo(sub.url, sub.name); })
                  }
                  .width('100%')
                  .padding(NocturneSpacing.sm)
                  .backgroundColor(NocturneColors.muted)
                  .border({ width: 1, color: NocturneColors.border })
                  .borderRadius(NocturneRadius.control)
                },
                (sub: SubRepoEntry): string => `${sub.name}::${sub.url}`
              )
            }
            .width('100%')
            .padding(NocturneSpacing.md)
            .backgroundColor(NocturneColors.surfaceElevated)
            .border({ width: 1, color: NocturneColors.primary })
            .borderRadius(NocturneRadius.control)
          }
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
            .height(44)
            .backgroundColor(NocturneColors.muted)
            .fontColor(NocturneColors.foreground)
            .borderRadius(NocturneRadius.badge)
            .onChange((val: string): void => { this.webdavEndpoint = val; })
          TextInput({ placeholder: '用户名', text: this.webdavUsername })
            .height(44)
            .backgroundColor(NocturneColors.muted)
            .fontColor(NocturneColors.foreground)
            .borderRadius(NocturneRadius.badge)
            .onChange((val: string): void => { this.webdavUsername = val; })
          TextInput({ placeholder: '密码 / 应用令牌', text: this.webdavPassword })
            .type(InputType.Password)
            .height(44)
            .backgroundColor(NocturneColors.muted)
            .fontColor(NocturneColors.foreground)
            .borderRadius(NocturneRadius.badge)
            .onChange((val: string): void => { this.webdavPassword = val; })
          Button('立即同步')
            .width('100%')
            .height(44)
            .backgroundColor(NocturneColors.primary)
            .fontColor(NocturneColors.primaryForeground)
            .borderRadius(NocturneRadius.control)
            .onClick((): void => { this.syncWebDav(); })
          if (this.webdavError.length > 0) {
            this.InlineErrorBanner(
              this.webdavError,
              (): void => { this.syncWebDav(); },
              (): void => { this.webdavError = ''; }
            )
          }
        }
        .width('100%')
        .padding(NocturneSpacing.lg)
        .backgroundColor(NocturneColors.card)
        .border({ width: 1, color: NocturneColors.border })
        .borderRadius(NocturneRadius.card)

        // App Update Card (Nocturne Cinema)
        this.AppUpdateCard()

        // Watch History Card (HIG-30 + HIG-31 + HIG-48 + HIG-88)
        if (this.detailError.length > 0 && this.selectedDetail === null) {
          this.InlineErrorBanner(
            this.detailError,
            (): void => { this.openDetail(this.lastDetailSiteKey, this.lastDetailVodId, this.detailResumeContext ?? undefined); },
            (): void => { this.detailError = ''; }
          )
        }

        Column({ space: NocturneSpacing.sm }) {
          Row() {
            Text('观看历史')
              .fontSize(16)
              .fontWeight(FontWeight.Medium)
              .fontColor(NocturneColors.foreground)
            Blank()
            if (this.historyLoading) {
              Text('加载中...')
                .fontSize(11)
                .fontColor(NocturneColors.mutedForeground)
            }
          }
          .width('100%')

          if (this.historyError.length > 0) {
            this.InlineErrorBanner(
              this.historyError,
              (): void => { this.refreshHistory(); },
              (): void => { this.historyError = ''; }
            )
          }

          if (this.historyItems.length === 0 && !this.historyLoading && this.historyError.length === 0) {
            Text('暂无观看历史')
              .fontSize(13)
              .fontColor(NocturneColors.mutedForeground)
              .width('100%')
          }

          ForEach(
            this.historyItems,
            (item: WatchHistory): void => {
              Row() {
                Column({ space: 2 }) {
                  Text(item.title)
                    .fontSize(14)
                    .fontColor(NocturneColors.foreground)
                    .maxLines(1)
                    .textOverflow({ overflow: TextOverflow.Ellipsis })
                  Text(`${item.play_flag} · ${item.episode_name}`)
                    .fontSize(11)
                    .fontColor(NocturneColors.mutedForeground)
                    .maxLines(1)
                    .textOverflow({ overflow: TextOverflow.Ellipsis })
                }
                .alignItems(HorizontalAlign.Start)
                .layoutWeight(1)
                Text(formatDurationMs(item.position_ms, true))
                  .fontSize(12)
                  .fontColor(NocturneColors.primary)
              }
              .width('100%')
              .padding(NocturneSpacing.sm)
              .backgroundColor(NocturneColors.muted)
              .borderRadius(NocturneRadius.badge)
              .onClick((): void => {
                // HIG-48: Preserve play_flag, episode_index, and position_ms when resuming from history
                this.openDetail(item.site_key, item.vod_id, {
                  playFlag: item.play_flag,
                  episodeIndex: item.episode_index,
                  episodeName: item.episode_name,
                  positionMs: item.position_ms,
                  durationMs: item.duration_ms,
                });
              })
            },
            (item: WatchHistory): string => `${item.id}::${item.updated_at}`
          )

          if (this.historyHasMore) {
            Button(`加载更多历史（当前 ${this.historyItems.length} 条）`)
              .width('100%')
              .height(40)
              .enabled(!this.historyLoading)
              .backgroundColor(NocturneColors.secondary)
              .fontColor(NocturneColors.foreground)
              .borderRadius(NocturneRadius.control)
              .onClick((): void => {
                this.historyLimit += 50;
                this.refreshHistory(this.historyLimit);
              })
          }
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
  InlineErrorBanner(message: string, onRetry: () => void, onDismiss: () => void,
    retryDisabled: boolean = false): void {
    Row({ space: NocturneSpacing.sm }) {
      Text(message)
        .fontSize(12)
        .fontColor(NocturneColors.signalLive)
        .layoutWeight(1)
      Button('重试')
        .enabled(!retryDisabled)
        .fontSize(11)
        .height(34)
        .backgroundColor(NocturneColors.secondary)
        .fontColor(NocturneColors.foreground)
        .borderRadius(NocturneRadius.badge)
        .onClick(onRetry)
      Button('关闭')
        .fontSize(11)
        .height(34)
        .backgroundColor(Color.Transparent)
        .fontColor(NocturneColors.mutedForeground)
        .borderRadius(NocturneRadius.badge)
        .onClick(onDismiss)
    }
    .width('100%')
    .padding(NocturneSpacing.sm)
    .backgroundColor(NocturneColors.muted)
    .border({ width: 1, color: NocturneColors.signalLive })
    .borderRadius(NocturneRadius.control)
    .alignItems(VerticalAlign.Center)
  }

  @Builder
  AppUpdateCard(): void {
    Column({ space: NocturneSpacing.md }) {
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
            .fontColor(NocturneColors.primaryForeground)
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

      Column({ space: NocturneSpacing.sm }) {
        Text('安装包下载线路')
          .fontSize(13)
          .fontWeight(FontWeight.Medium)
          .fontColor(NocturneColors.foreground)
          .width('100%')

        ForEach(
          UPDATE_ROUTE_OPTIONS,
          (option: UpdateRouteOption): void => {
            this.UpdateRouteOptionRow(option)
          },
          (option: UpdateRouteOption): string => option.route
        )
      }
      .width('100%')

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
          .accessibilityText('启动时自动检查更新')
          .onChange((isOn: boolean): void => {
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

      Button(this.updateChecking ? '正在检查更新...' : '检查更新')
        .width('100%')
        .height(44)
        .enabled(!this.updateChecking)
        .backgroundColor(this.updateChecking ? NocturneColors.secondary : NocturneColors.primary)
        .fontColor(this.updateChecking ? NocturneColors.mutedForeground : NocturneColors.primaryForeground)
        .borderRadius(NocturneRadius.control)
        .onClick((): void => {
          this.checkForUpdate(false);
        })

      if (this.updateError.length > 0) {
        this.InlineErrorBanner(
          this.updateError,
          (): void => { this.checkForUpdate(false); },
          (): void => { this.updateError = ''; }
        )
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
              .height(44)
              .backgroundColor(NocturneColors.primary)
              .fontColor(NocturneColors.primaryForeground)
              .borderRadius(NocturneRadius.control)
              .onClick((): void => {
                this.openReleaseInBrowser();
              })

            Button((this.updateResult?.is_skipped ?? false) ? '取消跳过' : '跳过此版本')
              .height(44)
              .backgroundColor(NocturneColors.secondary)
              .fontColor(NocturneColors.foreground)
              .border({ width: 1, color: NocturneColors.border })
              .borderRadius(NocturneRadius.control)
              .onClick((): void => {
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
  UpdateRouteOptionRow(option: UpdateRouteOption): void {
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
    .accessibilityGroup(true)
    .accessibilityText(`${option.title}，${this.updatePrefs.download_route === option.route ? '已选中' : '未选中'}`)
    .onClick((): void => {
      this.selectDownloadRoute(option.route);
    })
  }

  @Builder
  DetailSheet(): void {
    Scroll() {
      Column({ space: NocturneSpacing.lg }) {
        Row() {
          Button('← 返回')
            .height(44)
            .backgroundColor(NocturneColors.secondary)
            .fontColor(NocturneColors.foreground)
            .borderRadius(NocturneRadius.control)
            .accessibilityText('返回上一页')
            .onClick((): void => { this.closeDetail(); })
          Blank()
        }
        .width('100%')

        if (this.detailError.length > 0) {
          this.InlineErrorBanner(
            this.detailError,
            (): void => { this.openDetail(this.lastDetailSiteKey, this.lastDetailVodId, this.detailResumeContext ?? undefined); },
            (): void => { this.detailError = ''; }
          )
        }

        if (this.selectedDetail) {
          Column({ space: NocturneSpacing.sm }) {
            Text(this.selectedDetail.summary.title)
              .fontSize(24)
              .fontWeight(FontWeight.Bold)
              .fontColor(NocturneColors.foreground)
            Text(this.selectedDetail.content ?? '暂无剧情简介')
              .fontSize(13)
              .fontColor(NocturneColors.mutedForeground)
          }
          .width('100%')
          .padding(NocturneSpacing.lg)
          .backgroundColor(NocturneColors.card)
          .border({ width: 1, color: NocturneColors.border })
          .borderRadius(NocturneRadius.card)

          // HIG-48: Explicit Continue Playing (only at saved position when episode matches) + Restart from Beginning
          if (this.detailResumeContext !== null) {
            Row({ space: NocturneSpacing.sm }) {
              Button(
                this.isResumeExactMatch()
                  ? `继续播放 ${this.detailResumeContext.episodeName || '上次集数'}（${formatDurationMs(this.detailResumeContext.positionMs, true)}）`
                  : '原剧集未匹配 · 从第 1 集播放'
              )
                .layoutWeight(1)
                .height(44)
                .backgroundColor(NocturneColors.primary)
                .fontColor(NocturneColors.primaryForeground)
                .borderRadius(NocturneRadius.control)
                .onClick((): void => {
                  const detail = this.selectedDetail;
                  const ctx = this.detailResumeContext;
                  if (detail && ctx) {
                    const target = this.resolveResumeEpisodeIndex(detail, ctx);
                    if (target) {
                      this.selectedPlayFlag = target.flag;
                      this.launchPlayer(target.index, target.exactMatch ? ctx.positionMs : 0, target.flag);
                    }
                  }
                })
              if (this.isResumeExactMatch()) {
                Button('从头播放')
                  .height(44)
                  .backgroundColor(NocturneColors.secondary)
                  .fontColor(NocturneColors.foreground)
                  .borderRadius(NocturneRadius.control)
                  .onClick((): void => {
                    const detail = this.selectedDetail;
                    const ctx = this.detailResumeContext;
                    if (detail && ctx) {
                      const target = this.resolveResumeEpisodeIndex(detail, ctx);
                      if (target) {
                        this.selectedPlayFlag = target.flag;
                        this.launchPlayer(target.index, 0, target.flag);
                      }
                    }
                  })
              }
            }
            .width('100%')
          }

          // HIG-51: Horizontal scrollable play source selector
          Scroll() {
            Row({ space: NocturneSpacing.sm }) {
              ForEach(
                this.selectedDetail.play_sources,
                (src: PlaySource): void => {
                  Button(src.flag)
                    .fontSize(12)
                    .height(38)
                    .backgroundColor(src.flag === this.selectedPlayFlag ? NocturneColors.primary : NocturneColors.secondary)
                    .fontColor(src.flag === this.selectedPlayFlag ? NocturneColors.primaryForeground : NocturneColors.foreground)
                    .borderRadius(NocturneRadius.pill)
                    .accessibilityText(`线路 ${src.flag}${src.flag === this.selectedPlayFlag ? '，已选中' : ''}`)
                    .onClick((): void => { this.selectedPlayFlag = src.flag; })
                },
                (src: PlaySource): string => src.flag
              )
            }
          }
          .scrollable(ScrollDirection.Horizontal)
          .scrollBar(BarState.Off)
          .width('100%')

          Flex({ wrap: FlexWrap.Wrap }) {
            ForEach(
              (this.selectedDetail.play_sources.find((s: PlaySource): boolean => s.flag === this.selectedPlayFlag)
                ?? this.selectedDetail.play_sources[0])?.episodes ?? [],
              (ep: Episode, idx: number): void => {
                Button(ep.name)
                  .fontSize(13)
                  .height(40)
                  .margin(4)
                  .backgroundColor(
                    this.isEpisodeResumeHighlighted(idx)
                      ? NocturneColors.accent
                      : NocturneColors.secondary
                  )
                  .fontColor(
                    this.isEpisodeResumeHighlighted(idx)
                      ? NocturneColors.accentForeground
                      : NocturneColors.foreground
                  )
                  .borderRadius(NocturneRadius.control)
                  .onClick((): void => {
                    const resumeHere =
                      this.detailResumeContext !== null && this.isEpisodeResumeHighlighted(idx)
                        ? this.detailResumeContext.positionMs
                        : 0;
                    this.launchPlayer(idx, resumeHere);
                  })
              },
              (ep: Episode, idx: number): string => `${this.selectedPlayFlag}::${idx}::${ep.name}`
            )
          }
        }
      }
      .width('100%')
    }
  }

  @Builder
  FloatingDock(): void {
    Row() {
      this.DockTab('discover', '发现')
      this.DockTab('search', '搜索')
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
  DockTab(tab: MobileTab, label: string): void {
    Button(label)
      .layoutWeight(1)
      .height(44)
      .fontSize(13)
      .fontWeight(FontWeight.Medium)
      .backgroundColor(this.activeTab === tab ? NocturneColors.accent : Color.Transparent)
      .fontColor(this.activeTab === tab ? NocturneColors.accentForeground : NocturneColors.mutedForeground)
      .borderRadius(NocturneRadius.pill)
      .accessibilityText(`${label}标签${this.activeTab === tab ? '，已选中' : ''}`)
      .onClick((): void => {
        // HIG-50: Leaving source tab cancels any pending detail fetch or player launch
        if (this.activeTab !== tab) {
          this.detailReqSeq += 1;
          this.playLaunchSeq += 1;
          this.detailLoading = false;
        }
        this.activeTab = tab;
        if (tab === 'mine') {
          this.refreshHistory();
        }
      })
  }
}
