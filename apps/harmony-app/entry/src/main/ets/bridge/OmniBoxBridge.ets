/**
 * Strict thin N-API wrapper around libomnibox_napi.so (`crates/core-ffi`).
 * ZERO business logic, ZERO HTTP calls, and ZERO TVBox JSON parsing in ArkTS.
 */
import omniboxNative from 'libomnibox_napi.so';

export interface FfiEnvelope<T> {
  ok: boolean;
  data?: T;
  error?: string;
}

export interface InitResult {
  data_dir: string;
  player_backend: string;
  active_repo_name?: string;
  site_count: number;
}

export interface SiteConfig {
  key: string;
  name: string;
  site_type: string;
  searchable: boolean;
}

export interface RepoConfig {
  id: string;
  name: string;
  url: string;
  sites: SiteConfig[];
}

export interface SyncRepoResponse {
  kind: 'single_repo' | 'multi_repo';
  repo?: RepoConfig;
  repos?: Array<{ name: string; url: string }>;
}

export interface Category {
  type_id: string;
  type_name: string;
}

export interface VodSummary {
  site_key: string;
  vod_id: string;
  title: string;
  poster: string;
  remarks: string;
  year?: string;
}

export interface HomeResponse {
  categories: Category[];
  items: VodSummary[];
}

export interface Episode {
  name: string;
  url: string;
}

export interface PlaySource {
  flag: string;
  episodes: Episode[];
}

export interface VodDetail {
  summary: VodSummary;
  director?: string;
  actors?: string;
  area?: string;
  content?: string;
  play_sources: PlaySource[];
}

export interface PlayableStream {
  url: string;
  headers: Record<string, string>;
  is_live: boolean;
}

export interface WatchHistory {
  id: string;
  site_key: string;
  vod_id: string;
  title: string;
  poster?: string | null;
  play_flag: string;
  episode_index: number;
  episode_name: string;
  position_ms: number;
  duration_ms: number;
  intro_skip_ms: number;
  outro_skip_ms: number;
  updated_at: number;
}

export interface SearchSummary {
  total_sites: number;
  succeeded_sites: number;
  timed_out_sites: number;
  failed_sites: number;
  total_items: number;
}

export interface SyncReport {
  merged_repos: number;
  merged_history: number;
  merged_favorites: number;
  merged_site_rules: number;
}

export type UpdateDownloadRoute = 'gh_proxy_com' | 'gh_proxy_net' | 'github_direct';

export type UpdateDownloadState =
  | 'queued'
  | 'downloading'
  | 'verifying'
  | 'switching_route'
  | 'completed'
  | 'failed'
  | 'cancelled';

export interface UpdatePreferences {
  download_route: UpdateDownloadRoute;
  auto_check: boolean;
  skipped_version: string | null;
  last_checked_at: number | null;
}

export interface UpdateAsset {
  name: string;
  download_url: string;
  size: number;
  sha256: string | null;
}

export interface UpdateCheckResult {
  current_version: string;
  latest_version: string;
  latest_tag: string;
  has_update: boolean;
  is_skipped: boolean;
  release_notes: string;
  published_at: string | null;
  html_url: string;
  asset: UpdateAsset | null;
  routed_download_url: string | null;
  can_direct_download: boolean;
  selected_route: UpdateDownloadRoute;
  resolved_route: UpdateDownloadRoute;
  checked_at: number;
}

export interface UpdateRouteAttempt {
  route: UpdateDownloadRoute;
  succeeded: boolean;
  failure_kind: string | null;
  message: string;
  elapsed_ms: number;
}

export interface UpdateDownloadProgress {
  task_id: number;
  state: UpdateDownloadState;
  selected_route: UpdateDownloadRoute;
  active_route: UpdateDownloadRoute;
  asset_name: string;
  downloaded_bytes: number;
  total_bytes: number;
  speed_bytes_per_sec: number;
  saved_path: string | null;
  verified_sha256: string | null;
  cache_hit: boolean;
  status_message: string;
  error: string | null;
  attempts: UpdateRouteAttempt[];
}

function unwrap<T>(rawJson: string): T {
  const parsed = JSON.parse(rawJson) as FfiEnvelope<T>;
  if (!parsed.ok || parsed.data === undefined) {
    throw new Error(parsed.error ?? 'Unknown OmniBox FFI error');
  }
  return parsed.data;
}

export class OmniBoxBridge {
  static async initApp(dataDir: string): Promise<InitResult> {
    const raw = await omniboxNative.initApp(dataDir);
    return unwrap<InitResult>(raw);
  }

  static async syncRepo(url: string): Promise<SyncRepoResponse> {
    const raw = await omniboxNative.syncRepo(url);
    return unwrap<SyncRepoResponse>(raw);
  }

  static async getHome(siteKey: string): Promise<HomeResponse> {
    const raw = await omniboxNative.getHome(siteKey);
    return unwrap<HomeResponse>(raw);
  }

  static async searchStream(
    keyword: string,
    page: number,
    onEvent: (eventJson: string) => void
  ): Promise<SearchSummary> {
    const raw = await omniboxNative.searchStream(keyword, page, onEvent);
    return unwrap<SearchSummary>(raw);
  }

  static async getDetail(siteKey: string, vodId: string): Promise<VodDetail> {
    const raw = await omniboxNative.getDetail(siteKey, vodId);
    return unwrap<VodDetail>(raw);
  }

  static async resolvePlay(siteKey: string, flag: string, url: string): Promise<PlayableStream> {
    const raw = await omniboxNative.resolvePlay(siteKey, flag, url);
    return unwrap<PlayableStream>(raw);
  }

  static async saveHistory(item: WatchHistory): Promise<boolean> {
    const raw = await omniboxNative.saveHistory(JSON.stringify(item));
    return unwrap<boolean>(raw);
  }

  static async listHistory(limit: number = 50, offset: number = 0): Promise<WatchHistory[]> {
    const raw = await omniboxNative.listHistory(limit, offset);
    return unwrap<WatchHistory[]>(raw);
  }

  static async syncWebDav(configJson: string, deviceId: string = 'omnibox-harmony'): Promise<SyncReport> {
    const raw = await omniboxNative.syncWebDav(configJson, deviceId);
    return unwrap<SyncReport>(raw);
  }

  static async updateGetPrefs(): Promise<UpdatePreferences> {
    const raw = await omniboxNative.updateGetPrefs();
    return unwrap<UpdatePreferences>(raw);
  }

  static async updateSetPrefs(prefs: UpdatePreferences): Promise<UpdatePreferences> {
    const raw = await omniboxNative.updateSetPrefs(JSON.stringify(prefs));
    return unwrap<UpdatePreferences>(raw);
  }

  static async updateCheck(
    currentVersion: string,
    buildCode: number,
    platform: string,
    routeOverride?: UpdateDownloadRoute
  ): Promise<UpdateCheckResult> {
    const safeBuildCode = Number.isFinite(buildCode) && buildCode > 0 ? Math.floor(buildCode) : 0;
    const raw = await omniboxNative.updateCheck(
      currentVersion,
      safeBuildCode,
      platform,
      routeOverride ?? ''
    );
    return unwrap<UpdateCheckResult>(raw);
  }

  static async updateStartDownload(
    asset: UpdateAsset,
    destDir: string,
    routeOverride?: UpdateDownloadRoute
  ): Promise<UpdateDownloadProgress> {
    const raw = await omniboxNative.updateStartDownload(
      JSON.stringify(asset),
      destDir,
      routeOverride ?? ''
    );
    return unwrap<UpdateDownloadProgress>(raw);
  }

  static async updatePollDownload(taskId: number): Promise<UpdateDownloadProgress> {
    const safeTaskId = Number.isFinite(taskId) && taskId > 0 ? Math.floor(taskId) : 0;
    const raw = await omniboxNative.updatePollDownload(safeTaskId);
    return unwrap<UpdateDownloadProgress>(raw);
  }

  static async updateCancelDownload(taskId: number): Promise<UpdateDownloadProgress> {
    const safeTaskId = Number.isFinite(taskId) && taskId > 0 ? Math.floor(taskId) : 0;
    const raw = await omniboxNative.updateCancelDownload(safeTaskId);
    return unwrap<UpdateDownloadProgress>(raw);
  }
}
