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

export interface SubRepoEntry {
  name: string;
  url: string;
}

export interface AppStateSnapshot {
  active_repo: RepoConfig | null;
  repos: RepoConfig[];
  home_site_key: string | null;
}

export interface SyncRepoResponse {
  kind: 'single_repo' | 'multi_repo';
  repo?: RepoConfig;
  repos?: SubRepoEntry[];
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

export interface SubtitleTrack {
  name: string;
  url: string;
  lang?: string | null;
  format?: string | null;
}

export interface PlayableStream {
  subtitles?: SubtitleTrack[];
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

/** HIG-88: Format milliseconds as MM:SS or HH:MM:SS (or --:-- when unknown). */
export function formatDurationMs(ms: number, allowZero: boolean = false): string {
  if (!Number.isFinite(ms) || ms < 0 || (!allowZero && ms === 0)) {
    return '--:--';
  }
  const totalSec = Math.floor(ms / 1000);
  const h = Math.floor(totalSec / 3600);
  const m = Math.floor((totalSec % 3600) / 60);
  const s = totalSec % 60;
  const pad = (v: number): string => (v < 10 ? `0${v}` : `${v}`);
  if (h > 0) {
    return `${h}:${pad(m)}:${pad(s)}`;
  }
  return `${pad(m)}:${pad(s)}`;
}

/** HIG-40: Map raw FFI/network/system errors into concise user-facing guidance. */
export function humanizeHarmonyError(err: Object, fallback: string): string {
  const raw = err instanceof Error ? err.message : String(err ?? '');
  const trimmed = raw.trim();
  if (trimmed.length === 0) {
    return fallback;
  }
  const lower = trimmed.toLowerCase();
  if (lower.includes('timeout') || lower.includes('timed out')) {
    return '网络连接超时，请检查网络或稍后重试';
  }
  if (
    lower.includes('dns') ||
    lower.includes('failed to lookup') ||
    lower.includes('connect') ||
    lower.includes('network') ||
    lower.includes('reset by peer')
  ) {
    return '无法连接服务器，请检查网络或切换配置源';
  }
  if (lower.includes('tls') || lower.includes('ssl') || lower.includes('cert')) {
    return '安全连接建立失败，请检查网络环境或更换源';
  }
  if (lower.includes('403') || lower.includes('forbidden') || lower.includes('401')) {
    return '源站拒绝访问，请尝试切换其他线路或站点';
  }
  if (lower.includes('404') || lower.includes('not found')) {
    return '未找到对应内容，请刷新配置或更换站点';
  }
  if (lower.includes('500') || lower.includes('502') || lower.includes('503') || lower.includes('504')) {
    return '源站服务暂时不可用，请稍后重试';
  }
  if (lower.includes('json') || lower.includes('parse') || lower.includes('syntax') || lower.includes('eof')) {
    return '配置或响应格式解析失败，请确认订阅地址有效';
  }
  if (
    lower.includes('error') ||
    lower.includes('exception') ||
    lower.includes('failed') ||
    lower.includes('errno') ||
    lower.includes('127.0.0.1') ||
    lower.includes('localhost') ||
    lower.includes('http') ||
    lower.includes('://') ||
    lower.includes('ffi') ||
    lower.includes('panic') ||
    trimmed.includes('{') ||
    trimmed.includes('}') ||
    trimmed.length > 64 ||
    !/[\u4e00-\u9fff]/.test(trimmed)
  ) {
    return fallback;
  }
  return trimmed;
}

interface SeasonEpisodePair {
  season: number;
  episode: number;
}

function extractSeasonAndEpisode(name: string): SeasonEpisodePair {
  const cleaned = name
    .trim()
    .toLowerCase()
    .replace(/\b(480|720|1080|2160)[pi]?\b/g, '')
    .replace(/\b[248]k\b/g, '')
    .replace(/\bh\.?26[45]\b/g, '');
  // Explicit S01E02 / S1E2 pattern first so season digits are never mistaken for episode numbers (HIG-37)
  const seMatch = cleaned.match(/\bs\s*0*(\d{1,2})\s*[-_.]?\s*e(?:p)?\s*0*(\d{1,4})\b/);
  if (seMatch) {
    return { season: Number(seMatch[1]), episode: Number(seMatch[2]) };
  }
  let season = -1;
  let rest = cleaned;
  const sMatch = rest.match(/(?:第\s*0*(\d{1,2})\s*季|\bs\s*0*(\d{1,2})\b)/);
  if (sMatch) {
    const rawS = sMatch[1] ?? sMatch[2];
    if (rawS) {
      season = Number(rawS);
    }
    rest = rest.replace(sMatch[0], ' ');
  }
  const eMatch = rest.match(/(?:第\s*0*|e(?:p)?\s*0*|\b0*)(\d{1,4})(?:\s*[集话期]|\b)/);
  if (eMatch) {
    return { season, episode: Number(eMatch[1]) };
  }
  return { season, episode: -1 };
}

/** HIG-37 / HIG-48: Checks whether two episode titles denote the exact same season & episode. */
export function isSameEpisodeName(a: string, b: string): boolean {
  const normA = a.trim().toLowerCase().replace(/\s+/g, '');
  const normB = b.trim().toLowerCase().replace(/\s+/g, '');
  if (normA.length === 0 || normB.length === 0) {
    return false;
  }
  if (normA === normB) {
    return true;
  }
  const seA = extractSeasonAndEpisode(a);
  const seB = extractSeasonAndEpisode(b);
  if (seA.episode > 0 && seB.episode > 0) {
    return seA.episode === seB.episode && (seA.season < 0 || seB.season < 0 || seA.season === seB.season);
  }
  return false;
}

/**
 * HIG-37: Match the equivalent episode across play sources strictly:
 * 1) Unique exact normalized title match (duplicate identical titles return -1 -> manual pick).
 * 2) Unique exact (season, episode) match across the full list BEFORE any unknown-season fallback.
 * 3) Unique unambiguous unknown-season match ONLY when no conflicting known season exists (including S01 vs S02!).
 * 4) Distinct non-numeric titles or empty names NEVER inherit playback time by raw index (return -1).
 */
export function matchEpisodeIndexForSource(
  source: PlaySource,
  currentEpisodeName: string,
  _currentEpisodeIndex: number
): number {
  if (source.episodes.length === 0) {
    return -1;
  }
  const normalize = (s: string): string => s.trim().toLowerCase().replace(/\s+/g, '');
  const targetNorm = normalize(currentEpisodeName);
  if (targetNorm.length === 0) {
    return -1;
  }
  let exactTitleHit = -1;
  let exactTitleCount = 0;
  for (let i = 0; i < source.episodes.length; i++) {
    if (normalize(source.episodes[i].name) === targetNorm) {
      exactTitleHit = i;
      exactTitleCount += 1;
    }
  }
  if (exactTitleCount === 1) {
    return exactTitleHit;
  }
  if (exactTitleCount > 1) {
    return -1;
  }
  const targetSE = extractSeasonAndEpisode(currentEpisodeName);
  if (targetSE.episode > 0) {
    let exactSeasonHit = -1;
    let exactSeasonCount = 0;
    let unknownSeasonHit = -1;
    let unknownSeasonCount = 0;
    // HIG-37: Collect ALL known seasons across the ENTIRE source BEFORE filtering by episode
    // number so S01E02 against [S02E01, 第2集, S02E03] sees the Season 2 conflict!
    const allKnownSeasons: number[] = [];
    for (let i = 0; i < source.episodes.length; i++) {
      const candSE = extractSeasonAndEpisode(source.episodes[i].name);
      if (candSE.season > 0 && !allKnownSeasons.includes(candSE.season)) {
        allKnownSeasons.push(candSE.season);
      }
      if (candSE.episode !== targetSE.episode) {
        continue;
      }
      if (targetSE.season > 0) {
        if (candSE.season === targetSE.season) {
          exactSeasonHit = i;
          exactSeasonCount += 1;
        } else if (candSE.season < 0) {
          unknownSeasonHit = i;
          unknownSeasonCount += 1;
        }
      } else {
        if (candSE.season > 0) {
          exactSeasonHit = i;
          exactSeasonCount += 1;
        } else {
          unknownSeasonHit = i;
          unknownSeasonCount += 1;
        }
      }
    }
    if (targetSE.season > 0) {
      if (exactSeasonCount === 1) {
        return exactSeasonHit;
      }
      if (exactSeasonCount > 1) {
        return -1;
      }
      const anyOtherSeason = allKnownSeasons.some((s: number): boolean => s !== targetSE.season);
      if (!anyOtherSeason && unknownSeasonCount === 1) {
        return unknownSeasonHit;
      }
      return -1;
    }
    if (allKnownSeasons.length > 1) {
      return -1;
    }
    const totalHits = exactSeasonCount + unknownSeasonCount;
    if (totalHits === 1) {
      return exactSeasonCount === 1 ? exactSeasonHit : unknownSeasonHit;
    }
    return -1;
  }
  // Distinct non-numeric titles must NEVER inherit progress via raw index
  return -1;
}

export class OmniBoxBridge {
  static async initApp(dataDir: string): Promise<InitResult> {
    const raw = await omniboxNative.initApp(dataDir);
    return unwrap<InitResult>(raw);
  }

  static async getState(): Promise<AppStateSnapshot> {
    const raw = await omniboxNative.getState();
    return unwrap<AppStateSnapshot>(raw);
  }

  static async setHomeSite(repoId: string, siteKey: string): Promise<boolean> {
    const raw = await omniboxNative.setHomeSite(repoId, siteKey);
    return unwrap<boolean>(raw);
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

  // The N-API worker pool may finish writes out of order. Serialize them across page changes.
  private static historyTail: Promise<boolean> = Promise.resolve(true);

  static saveHistory(item: WatchHistory): Promise<boolean> {
    const write = OmniBoxBridge.historyTail.then((): Promise<boolean> => OmniBoxBridge.writeHistory(item));
    OmniBoxBridge.historyTail = write.catch((): boolean => false);
    return write;
  }

  private static async writeHistory(item: WatchHistory): Promise<boolean> {
    const raw = await omniboxNative.saveHistory(JSON.stringify(item));
    return unwrap<boolean>(raw);
  }

  static async listHistory(limit: number = 50, offset: number = 0): Promise<WatchHistory[]> {
    await OmniBoxBridge.historyTail;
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
