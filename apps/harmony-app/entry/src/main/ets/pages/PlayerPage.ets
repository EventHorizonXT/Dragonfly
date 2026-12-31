import http from '@ohos.net.http';
import media from '@ohos.multimedia.media';
import audio from '@ohos.multimedia.audio';
import common from '@ohos.app.ability.common';
import router from '@ohos.router';
import { BusinessError } from '@ohos.base';
import {
  Episode, OmniBoxBridge, PlaySource, PlayableStream, SubtitleTrack, formatDurationMs,
  humanizeHarmonyError, matchEpisodeIndexForSource
} from '../bridge/OmniBoxBridge';
import {
  PlayerRouteParams, PlaybackIntent, PlaybackJournal, PlaybackSnapshot, EpisodePolicy, TapSequence,
  doubleTapSeconds, validMarkers, validSubtitleUrl, parseSubtitle, subtitleAt, SubtitleCue
} from '../bridge/PlaybackPolicy';
import { PlaybackSystem, SystemControls } from '../bridge/PlaybackSystem';
import { NocturneColors } from '../theme/NocturneTokens';

interface TrackRow {
  index: number;
  name: string;
}

const RATES: number[] = [0.5, 0.75, 1, 1.25, 1.5, 2];

@Entry
@Component
struct PlayerPage {
  private xComponentController: XComponentController = new XComponentController();
  private avPlayer: media.AVPlayer | null = null;
  private system: PlaybackSystem | null = null;
  private surfaceId: string = '';
  private lastSavedAt: number = 0;
  private lastPublishedAt: number = 0;
  private streamHeaders: Record<string, string> = {};
  private disposed: boolean = false;
  private journal: PlaybackJournal = new PlaybackJournal();
  private intent: PlaybackIntent = new PlaybackIntent();
  private episode: EpisodePolicy = new EpisodePolicy();
  private pendingResumeMs: number = 0;
  private manualRewind: boolean = false;
  private hudHideTimer: number = -1;
  private noticeHideTimer: number = -1;
  private prepareTimer: number = -1;
  private prepareDone: ((success: boolean) => void) | null = null;
  private tapTimer: number = -1;
  private taps: TapSequence = new TapSequence();
  private touchX: number = 0;
  private touchY: number = 0;
  private panOriginMs: number = 0;
  private seekPending: boolean = false;
  private seekTimer: number = -1;
  private stageWidth: number = 0;
  private pageShown: boolean = true;
  private fallbackCues: SubtitleCue[] = [];
  private subtitleRequest: http.HttpRequest | null = null;
  @State selectedUrl: string = '';
  private subtitleSeq: number = 0;
  private subtitleEnd: number = 0;
  private attached: Map<string, number> = new Map<string, number>();
  private trackQueue: Promise<void> = Promise.resolve();

  @StorageLink('backgroundPlayback') private backgroundPlayback: boolean = false;
  @StorageLink('appForeground') @Watch('visibilityChanged') private appForeground: boolean = true;
  @State siteKey: string = '';
  @State vodId: string = '';
  @State title: string = '';
  @State playFlag: string = '';
  @State episodeIndex: number = 0;
  @State episodeName: string = '';
  @State streamUrl: string = '';
  @State positionMs: number = 0;
  @State durationMs: number = 0;
  @State isPlaying: boolean = false;
  @State isPrepared: boolean = false;
  @State isBuffering: boolean = false;
  @State isSwitching: boolean = false;
  @State completed: boolean = false;
  @State failedNext: boolean = false;
  @State playerError: string = '';
  @State playerNotice: string = '';
  @State hudVisible: boolean = true;
  @State isSeeking: boolean = false;
  @State seekPreviewMs: number = 0;
  @State playSources: PlaySource[] = [];
  @State panel: string = '';
  @State pendingSwitchSourceFlag: string = '';
  @State introMs: number = 0;
  @State outroMs: number = 0;
  @State nativePip: boolean = false;
  @State isScreenLocked: boolean = false;
  @State landscape: boolean = false;
  @State speed: number = 1;
  @State boosting: boolean = false;
  @State audioRows: TrackRow[] = [];
  @State subtitleRows: TrackRow[] = [];
  @State external: SubtitleTrack[] = [];
  @State selectedAudio: number = -1;
  @State selectedSubtitle: number = -1;
  @State subtitleText: string = '';
  @State subtitleInput: string = '';

  aboutToAppear(): void {
    this.disposed = false;
    const params = router.getParams() as PlayerRouteParams;
    if (params) {
      this.siteKey = params.siteKey;
      this.vodId = params.vodId;
      this.title = params.title;
      this.playFlag = params.playFlag;
      this.episodeIndex = params.episodeIndex;
      this.episodeName = params.episodeName;
      this.streamUrl = params.streamUrl;
      this.pendingResumeMs = Math.max(0, params.resumeMs ?? 0);
      this.positionMs = this.pendingResumeMs;
      this.introMs = Math.max(0, params.introSkipMs ?? 0);
      this.outroMs = Math.max(0, params.outroSkipMs ?? 0);
      try {
        this.streamHeaders = JSON.parse(params.headersJson ?? '{}') as Record<string, string>;
        this.playSources = JSON.parse(params.playSourcesJson ?? '[]') as PlaySource[];
        this.external = JSON.parse(params.subtitlesJson ?? '[]') as SubtitleTrack[];
      } catch {
        this.showNotice('部分线路与字幕信息不可用');
      }
    }
    const controls: SystemControls = {
      play: (): void => { this.playExplicit(); },
      pause: (): void => { this.pauseExplicit(); },
      seek: (target: number): void => { this.seekToMs(target); },
      step: (delta: number): void => { this.stepEpisode(delta); },
      skip: (delta: number): void => { this.seekByMs(delta); },
      notice: (msg: string): void => { this.showNotice(msg); },
      pip: (active: boolean, restored: boolean): void => {
        this.nativePip = active;
        this.cancelGestures();
        this.panel = '';
        this.hudVisible = !active;
        if (!active && !restored && !this.intent.visible) this.pauseExplicit();
        this.visibilityChanged();
        this.scheduleHudAutoHide();
      }
    };
    try {
      this.system = new PlaybackSystem(getContext(this) as common.UIAbilityContext, controls);
      this.system.connect();
    } catch { this.showNotice('设备不支持系统媒体控制'); }
  }

  onPageHide(): void {
    this.pageShown = false;
    this.visibilityChanged();
  }

  onPageShow(): void {
    this.pageShown = true;
    this.visibilityChanged();
  }

  private visibilityChanged(): void {
    if (this.disposed) return;
    const visible = this.pageShown && this.appForeground;
    const resume = this.intent.setVisible(visible, this.backgroundPlayback || this.nativePip);
    if (!visible) {
      this.cancelGestures();
      this.persistProgress(true);
      if (this.intent.pausedByLifecycle) this.pauseOutput();
    } else if (resume && this.canPlay()) {
      this.playOutput();
    }
    this.publish();
  }

  aboutToDisappear(): void {
    this.persistProgress(true);
    this.disposed = true;
    this.journal.generation++;
    this.cancelGestures();
    this.finishPrepare(false);
    clearTimeout(this.hudHideTimer);
    clearTimeout(this.noticeHideTimer);
    this.system?.close();
    this.system = null;
    this.releasePlayer();
  }

  onBackPress(): boolean {
    if (this.panel.length > 0) {
      this.openPanel('');
      return true;
    }
    if (this.isScreenLocked) {
      this.hudVisible = true;
      return true;
    }
    return false;
  }

  private showNotice(msg: string): void {
    if (this.disposed) return;
    this.playerNotice = msg;
    clearTimeout(this.noticeHideTimer);
    this.noticeHideTimer = setTimeout((): void => { this.playerNotice = ''; }, 2800);
  }

  private scheduleHudAutoHide(): void {
    clearTimeout(this.hudHideTimer);
    if (!this.hudVisible || !this.isPlaying || this.panel || this.isSeeking || this.isSwitching) return;
    this.hudHideTimer = setTimeout((): void => {
      if (!this.disposed && this.isPlaying && !this.panel && !this.isSeeking && !this.isSwitching) {
        this.hudVisible = false;
      }
    }, 4500);
  }

  private openPanel(panel: string): void {
    this.cancelGestures();
    this.panel = panel;
    this.hudVisible = true;
    this.scheduleHudAutoHide();
  }

  private publish(): void {
    if (this.disposed || !this.system) return;
    const snapshot = this.journal.committed;
    const flag = snapshot ? snapshot.playFlag : this.playFlag;
    const idx = snapshot ? snapshot.episodeIndex : this.episodeIndex;
    this.system.background(this.backgroundPlayback && this.isPlaying && !this.completed && !this.playerError);
    this.system.update(this.siteKey + ':' + this.vodId + ':' + flag + ':' + idx,
      this.title, snapshot ? snapshot.episodeName : this.episodeName,
      snapshot ? snapshot.durationMs : this.durationMs, snapshot ? snapshot.positionMs : this.positionMs,
      this.boosting ? 2 : this.speed, this.isPlaying, this.completed, this.playerError.length > 0, this.isBuffering);
    this.lastPublishedAt = Date.now();
  }

  private current(player: media.AVPlayer, gen: number): boolean {
    return !this.disposed && gen === this.journal.generation && this.avPlayer === player;
  }

  private canPlay(): boolean {
    return !this.disposed && this.intent.mayPlay(this.isPrepared, this.completed || !!this.playerError,
      this.backgroundPlayback || this.nativePip);
  }

  private finishPrepare(success: boolean): void {
    clearTimeout(this.prepareTimer);
    const resolve = this.prepareDone;
    this.prepareDone = null;
    if (resolve) resolve(success);
  }

  private fail(gen: number, message: string): void {
    if (gen !== this.journal.generation || this.disposed) return;
    this.journal.generation++;
    this.finishPrepare(false);
    this.playerError = message;
    this.isScreenLocked = false;
    this.panel = '';
    this.isPlaying = false;
    this.isPrepared = false;
    this.isBuffering = false;
    this.hudVisible = true;
    this.cancelGestures();
    this.system?.stopPip(true);
    this.publish();
    this.releasePlayer();
  }

  private async releasePlayer(): Promise<void> {
    this.subtitleSeq++;
    this.cancelSubtitleRequest();
    this.subtitleText = '';
    this.subtitleEnd = 0;
    this.selectedSubtitle = -1;
    this.selectedAudio = -1;
    this.audioRows = [];
    this.subtitleRows = [];
    this.attached.clear();
    this.trackQueue = Promise.resolve();
    clearTimeout(this.seekTimer);
    this.seekPending = false;
    const player = this.avPlayer;
    this.avPlayer = null;
    if (player) {
      try { await player.release(); } catch {}
    }
  }

  private async initAvPlayer(): Promise<boolean> {
    if (this.disposed) return false;
    this.finishPrepare(false);
    this.cancelGestures();
    const gen = ++this.journal.generation;
    this.isPrepared = false;
    this.isPlaying = false;
    this.isBuffering = true;
    this.completed = false;
    this.failedNext = false;
    this.playerError = '';
    this.hudVisible = true;
    this.publish();
    await this.releasePlayer();
    if (this.disposed || gen !== this.journal.generation) return false;
    return new Promise<boolean>((resolve: (value: boolean) => void): void => {
      this.prepareDone = resolve;
      this.prepareTimer = setTimeout((): void => {
        this.fail(gen, '视频加载超时，请重试或切换线路');
      }, 15000);
      this.createPlayer(gen);
    });
  }

  private async createPlayer(gen: number): Promise<void> {
    try {
      if (!this.streamUrl || !this.surfaceId) throw new Error('视频地址或画面不可用');
      const player = await media.createAVPlayer();
      if (this.disposed || gen !== this.journal.generation) {
        await player.release();
        return;
      }
      this.avPlayer = player;
      player.on('stateChange', (state: media.AVPlayerState): void => {
        this.stateChanged(player, gen, state);
      });
      player.on('error', (err: BusinessError): void => {
        this.fail(gen, humanizeHarmonyError(err, '视频解码或网络出错，请重试或切换线路'));
      });
      player.on('bufferingUpdate', (kind: media.BufferingInfoType, value: number): void => {
        if (!this.current(player, gen) || this.completed) return;
        if (kind === media.BufferingInfoType.BUFFERING_START) this.isBuffering = true;
        if (kind === media.BufferingInfoType.BUFFERING_END) this.isBuffering = false;
        this.publish();
      });
      player.on('timeUpdate', (time: number): void => {
        if (this.current(player, gen)) this.progress(time);
      });
      player.on('seekDone', (time: number): void => {
        if (!this.current(player, gen) || this.completed) return;
        clearTimeout(this.seekTimer);
        this.seekPending = false;
        this.positionMs = Math.max(0, time);
        if (this.isPrepared) this.applyIntro();
        if (this.fallbackCues.length > 0) this.subtitleText = subtitleAt(this.fallbackCues, this.positionMs);
        this.record();
        this.publish();
      });
      player.on('durationUpdate', (duration: number): void => {
        if (this.current(player, gen) && duration > 0 && !this.completed) {
          this.durationMs = duration;
          if (this.isPrepared) {
            this.applyIntro();
            this.record();
            this.publish();
          }
        }
      });
      this.listenAudio(player, gen);
      if (Object.keys(this.streamHeaders).length > 0) {
        const src = media.createMediaSourceWithUrl(this.streamUrl, this.streamHeaders);
        if (!src) throw new Error('无法设置视频源');
        await player.setMediaSource(src);
      } else {
        player.url = this.streamUrl;
      }
    } catch (err) {
      this.fail(gen, humanizeHarmonyError(err instanceof Error ? err.message : String(err), '播放器初始化失败，请点击重试'));
    }
  }

  private async stateChanged(player: media.AVPlayer, gen: number, state: media.AVPlayerState): Promise<void> {
    if (!this.current(player, gen) || this.completed) return;
    try {
      if (state === 'initialized') {
        player.surfaceId = this.surfaceId;
        await player.prepare();
      } else if (state === 'prepared') {
        this.durationMs = Math.max(this.durationMs, player.duration, 0);
        const start = this.pendingResumeMs;
        this.pendingResumeMs = 0;
        this.positionMs = !this.manualRewind && this.durationMs > 0 && start + 3000 >= this.durationMs ? 0 : start;
        this.manualRewind = false;
        this.applyVolume();
        this.applyIntro(true);
        this.setRate();
        if (this.intent.mayPlay(true, false, this.backgroundPlayback || this.nativePip)) {
          await player.play();
          if (!this.current(player, gen) || this.completed) return;
        }
        this.isPrepared = true;
        this.isBuffering = false;
        this.isPlaying = player.state === 'playing' && this.canPlay();
        if (!this.canPlay() && player.state === 'playing') this.pauseOutput();
        this.record();
        this.finishPrepare(true);
        this.publish();
        this.scheduleHudAutoHide();
        this.refreshTracks(player, gen);
      } else if (state === 'playing') {
        if (!this.intent.mayPlay(true, false, this.backgroundPlayback || this.nativePip)) {
          this.pauseOutput();
          return;
        }
        this.isPlaying = true;
        this.isBuffering = false;
        this.scheduleHudAutoHide();
        this.publish();
      } else if (state === 'paused') {
        this.isPlaying = false;
        this.endBoost();
        this.isBuffering = false;
        this.hudVisible = !this.nativePip;
        this.record();
        this.persistProgress(true);
        this.publish();
      } else if (state === 'completed') {
        this.complete(true);
      } else if (state === 'error') {
        this.fail(gen, '播放中断，请重试或切换线路');
      }
    } catch (err) {
      this.fail(gen, humanizeHarmonyError(err instanceof Error ? err.message : String(err), '视频准备或播放失败，请切换线路'));
    }
  }

  private listenAudio(player: media.AVPlayer, gen: number): void {
    try {
      player.on('audioInterrupt', (event: audio.InterruptEvent): void => {
        if (!this.current(player, gen)) return;
        const hint = event.hintType;
        if (hint === audio.InterruptHint.INTERRUPT_HINT_DUCK) {
          this.intent.audioDucked = true;
          this.applyVolume();
        } else if (hint === audio.InterruptHint.INTERRUPT_HINT_UNDUCK) {
          this.intent.audioDucked = false;
          this.applyVolume();
        } else if (hint === audio.InterruptHint.INTERRUPT_HINT_RESUME) {
          const resume = this.intent.resumeAudio();
          this.applyVolume();
          if (resume && this.canPlay()) this.playOutput();
        } else if (hint === audio.InterruptHint.INTERRUPT_HINT_PAUSE ||
          hint === audio.InterruptHint.INTERRUPT_HINT_STOP) {
          this.intent.interruptedByAudio = !this.intent.userPaused;
          this.pauseOutput();
        }
      });
    } catch { this.showNotice('设备暂不支持音频焦点通知'); }
    try {
      player.on('audioOutputDeviceChangeWithInfo', (info: audio.AudioStreamDeviceChangeInfo): void => {
        if (this.current(player, gen) &&
          info.changeReason === audio.AudioStreamDeviceChangeReason.REASON_OLD_DEVICE_UNAVAILABLE) {
          this.pauseExplicit();
          this.showNotice('音频设备断开，已暂停');
        }
      });
    } catch {}
  }

  private applyVolume(): void {
    try { this.avPlayer?.setVolume(this.intent.volume()); } catch {}
  }

  private setRate(): void {
    const player = this.avPlayer;
    if (!player || this.completed) return;
    const rate = this.boosting ? 2 : this.speed;
    try {
      let target = media.PlaybackSpeed.SPEED_FORWARD_1_00_X;
      if (rate === 0.5) target = media.PlaybackSpeed.SPEED_FORWARD_0_50_X;
      if (rate === 0.75) target = media.PlaybackSpeed.SPEED_FORWARD_0_75_X;
      if (rate === 1.25) target = media.PlaybackSpeed.SPEED_FORWARD_1_25_X;
      if (rate === 1.5) target = media.PlaybackSpeed.SPEED_FORWARD_1_50_X;
      if (rate === 2) target = media.PlaybackSpeed.SPEED_FORWARD_2_00_X;
      player.setSpeed(target);
      this.publish();
    } catch {
      this.boosting = false;
      this.showNotice('此设备或片源不支持该倍速');
    }
  }

  private async playOutput(): Promise<void> {
    const player = this.avPlayer;
    const gen = this.journal.generation;
    if (!player || !this.canPlay()) return;
    try {
      if (player.state !== 'playing') await player.play();
      if (this.current(player, gen) && !this.canPlay()) this.pauseOutput();
    } catch {
      if (this.current(player, gen)) this.showNotice('继续播放失败，请重试');
    }
  }

  private async pauseOutput(): Promise<void> {
    this.endBoost();
    const player = this.avPlayer;
    const gen = this.journal.generation;
    if (!player || this.completed) return;
    try {
      if (player.state === 'playing') {
        await player.pause();
        if (this.current(player, gen) && this.canPlay()) this.playOutput();
      }
    } catch {
      if (this.current(player, gen) && !this.canPlay()) this.fail(gen, '暂停失败，已停止播放');
    }
  }

  private pauseExplicit(): void {
    this.intent.pause();
    this.pauseOutput();
  }

  private playExplicit(): void {
    this.intent.play();
    this.intent.setVisible(this.pageShown && this.appForeground, this.backgroundPlayback || this.nativePip);
    if (this.completed && !this.isSwitching) {
      this.restart(0, true);
    } else if (this.playerError && !this.isSwitching) {
      this.restart(this.positionMs, false);
    } else {
      this.playOutput();
    }
  }

  private togglePlay(): void {
    if (this.isPlaying) this.pauseExplicit();
    else this.playExplicit();
  }

  private async restart(position: number, replay: boolean): Promise<void> {
    if (this.isSwitching || this.disposed) return;
    if (replay) this.episode = new EpisodePolicy();
    this.positionMs = position;
    this.pendingResumeMs = position;
    this.isSwitching = true;
    const success = await this.initAvPlayer();
    if (this.disposed) return;
    this.isSwitching = false;
    if (success) this.persistProgress(true);
    this.scheduleHudAutoHide();
  }

  private applyIntro(preparing: boolean = false): void {
    if (this.seekPending) return;
    const target = this.episode.start(this.positionMs, this.durationMs, this.introMs, this.outroMs);
    if ((preparing && target > 0) || target !== this.positionMs) this.seekPlayer(target);
  }

  private seekPlayer(position: number): boolean {
    const player = this.avPlayer;
    if (!player || this.seekPending) return false;
    try {
      this.seekPending = true;
      const gen = this.journal.generation;
      this.seekTimer = setTimeout((): void => {
        if (!this.current(player, gen) || !this.seekPending) return;
        this.seekPending = false;
        this.showNotice('定位超时，已恢复跟随播放进度');
      }, 5000);
      player.seek(position, media.SeekMode.SEEK_CLOSEST);
      this.positionMs = position;
      this.subtitleText = '';
      this.subtitleEnd = 0;
      return true;
    } catch {
      clearTimeout(this.seekTimer);
      this.seekPending = false;
      this.showNotice('此片源暂不支持定位');
      return false;
    }
  }

  private seekToMs(value: number): void {
    if (this.isSwitching || this.durationMs <= 0 || this.playerError || this.disposed) return;
    const position = Math.max(0, Math.min(this.durationMs - 1, Math.floor(value)));
    if (this.completed) {
      this.intent.pause();
      this.episode.rewind();
      this.manualRewind = true;
      this.restart(position, false);
      return;
    }
    if (!this.isPrepared || !this.seekPlayer(position)) return;
    this.record();
    this.persistProgress(true);
    this.publish();
    this.showNotice('已跳至 ' + formatDurationMs(position, true));
    this.scheduleHudAutoHide();
  }

  private seekByMs(delta: number): void {
    if (!this.completed) this.seekToMs(this.positionMs + delta);
  }

  private record(): void {
    this.journal.record(this.journal.generation, this.isPrepared, {
      playFlag: this.playFlag, episodeIndex: this.episodeIndex, episodeName: this.episodeName,
      streamUrl: this.streamUrl, streamHeaders: this.streamHeaders,
      positionMs: Math.max(0, Math.floor(this.positionMs)), durationMs: Math.max(0, Math.floor(this.durationMs))
    });
  }

  private async persistProgress(force: boolean): Promise<void> {
    const snap = this.journal.committed;
    const now = Date.now();
    if (!snap || !this.siteKey || !this.vodId || (!force && now - this.lastSavedAt < 5000)) return;
    if (snap.durationMs <= 0 && snap.positionMs <= 0) return;
    this.lastSavedAt = now;
    try {
      await OmniBoxBridge.saveHistory({
        id: this.siteKey + '::' + this.vodId, site_key: this.siteKey, vod_id: this.vodId,
        title: this.title, poster: null, play_flag: snap.playFlag, episode_index: snap.episodeIndex,
        episode_name: snap.episodeName, position_ms: snap.positionMs, duration_ms: snap.durationMs,
        intro_skip_ms: this.introMs, outro_skip_ms: this.outroMs, updated_at: Math.floor(now / 1000)
      });
    } catch {
      if (force) this.showNotice('本次观看进度未能保存');
    }
  }

  private progress(time: number): void {
    if (!this.isPrepared || this.completed || this.isSeeking || this.seekPending || !Number.isFinite(time)) return;
    this.positionMs = Math.max(0, time);
    if (this.fallbackCues.length > 0) this.subtitleText = subtitleAt(this.fallbackCues, this.positionMs);
    else if (this.subtitleEnd > 0 && time >= this.subtitleEnd) this.subtitleText = '';
    this.record();
    this.persistProgress(false);
    if (Date.now() - this.lastPublishedAt >= 5000) this.publish();
    if (this.isPlaying && !this.isSwitching) this.complete(false);
  }

  private complete(natural: boolean): void {
    if (!this.isPrepared || !this.episode.finish(natural, this.positionMs, this.durationMs,
      this.introMs, this.outroMs)) return;
    this.completed = true;
    this.cancelGestures();
    this.isPlaying = false;
    this.isBuffering = false;
    this.isScreenLocked = false;
    this.hudVisible = true;
    if (this.durationMs > 0) this.positionMs = this.durationMs;
    this.record();
    this.persistProgress(true);
    this.publish();
    this.journal.generation++;
    this.releasePlayer();
    this.isPrepared = false;
    this.openPanel('');
    const source = this.source(this.playFlag);
    if (this.isSwitching) return;
    if (source && source.episodes[this.episodeIndex + 1]) {
      this.commitSourceSwitch(source, this.episodeIndex + 1, false);
    } else {
      this.system?.stopPip(true);
      this.showNotice('已播完 · 可重播本集');
    }
  }

  private editMarkers(intro: number, outro: number): void {
    if (this.isSwitching || !this.journal.committed) return;
    if ((intro > 0 || outro > 0) && !validMarkers(this.durationMs, intro, outro)) {
      this.showNotice('时长不足或片头与片尾重叠');
      return;
    }
    this.introMs = Math.max(0, Math.floor(intro));
    this.outroMs = Math.max(0, Math.floor(outro));
    this.episode.introSkipApplied = true;
    this.episode.outroSkipApplied = true;
    this.persistProgress(true);
    this.showNotice('已保存，本剧下集或重播时生效');
  }

  private source(flag: string): PlaySource | undefined {
    return this.playSources.find((s: PlaySource): boolean => s.flag === flag);
  }

  private episodes(): Episode[] {
    const source = this.source(this.pendingSwitchSourceFlag);
    return source ? source.episodes : [];
  }

  private stepEpisode(delta: number): void {
    const source = this.source(this.playFlag);
    if (source && source.episodes[this.episodeIndex + delta]) {
      this.commitSourceSwitch(source, this.episodeIndex + delta, false);
    } else {
      this.showNotice('已到首集或末集');
    }
  }

  private switchSource(source: PlaySource): void {
    if (source.flag === this.playFlag || this.isSwitching) return;
    const idx = matchEpisodeIndexForSource(source, this.episodeName, this.episodeIndex);
    if (idx < 0) {
      this.pendingSwitchSourceFlag = source.flag;
      this.openPanel('选集');
      this.showNotice('未找到同一集，请手动选择');
      return;
    }
    this.commitSourceSwitch(source, idx, true);
  }

  private async commitSourceSwitch(source: PlaySource, index: number, sameEpisode: boolean): Promise<void> {
    const target = source.episodes[index];
    if (!target || this.disposed || this.isSwitching) return;
    this.isSwitching = true;
    const nextFromEnd = this.completed && this.playFlag === source.flag && index === this.episodeIndex + 1;
    this.failedNext = false;
    this.openPanel('');
    // Resolve while the old output still owns the page. Nothing from the candidate is saved yet.
    let stream: PlayableStream;
    try {
      stream = await OmniBoxBridge.resolvePlay(this.siteKey, source.flag, target.url);
      if (!stream.url) throw new Error('无效播放地址');
    } catch {
      if (this.disposed) return;
      this.isSwitching = false;
      this.failedNext = nextFromEnd;
      if (this.completed) this.system?.stopPip(true);
      this.showNotice(this.completed ? '下一集解析失败，可重播本集或重新选集' : '解析失败，已保留原线路');
      this.scheduleHudAutoHide();
      return;
    }
    if (this.disposed) return;
    this.manualRewind = false;
    const previous = this.journal.committed;
    const oldTracks = this.external;
    const oldEpisode = this.episode;
    const wasCompleted = this.completed;
    this.persistProgress(true);
    this.episode = new EpisodePolicy();
    if (sameEpisode && !wasCompleted && previous) {
      this.episode.introSkipApplied = oldEpisode.introSkipApplied;
      this.episode.outroSkipApplied = oldEpisode.outroSkipApplied;
      this.manualRewind = true;
    }
    this.playFlag = source.flag;
    this.episodeIndex = index;
    this.episodeName = target.name;
    this.streamUrl = stream.url;
    this.streamHeaders = stream.headers ?? {};
    this.external = stream.subtitles ?? [];
    this.pendingResumeMs = sameEpisode && !wasCompleted && previous ? previous.positionMs : 0;
    this.positionMs = this.pendingResumeMs;
    this.durationMs = 0;
    const started = await this.initAvPlayer();
    if (this.disposed) return;
    if (started) {
      this.persistProgress(true);
      this.showNotice('正在播放 ' + source.flag + ' · ' + target.name);
    } else if (previous) {
      this.restoreSnapshot(previous);
      this.episode = oldEpisode;
      this.external = oldTracks;
      if (wasCompleted) {
        this.completed = true;
        this.failedNext = nextFromEnd;
        this.playerError = '';
        this.showNotice('下一集加载失败，请重播本集或切换线路');
      } else {
        this.pendingResumeMs = previous.positionMs;
        this.manualRewind = true;
        if (await this.initAvPlayer()) this.showNotice('换源失败，已恢复原线路');
      }
    }
    if (this.disposed) return;
    this.isSwitching = false;
    this.publish();
    this.scheduleHudAutoHide();
  }

  private restoreSnapshot(snap: PlaybackSnapshot): void {
    this.playFlag = snap.playFlag;
    this.episodeIndex = snap.episodeIndex;
    this.episodeName = snap.episodeName;
    this.streamUrl = snap.streamUrl;
    this.streamHeaders = snap.streamHeaders;
    this.positionMs = snap.positionMs;
    this.durationMs = snap.durationMs;
  }

  private async refreshTracks(player: media.AVPlayer, gen: number): Promise<void> {
    try {
      const tracks = await player.getTrackDescription();
      if (!this.current(player, gen)) return;
      const audioRows: TrackRow[] = [];
      const subs: TrackRow[] = [];
      for (let i = 0; i < tracks.length; i++) {
        const desc = tracks[i];
        const type = Number(desc[media.MediaDescriptionKey.MD_KEY_TRACK_TYPE]);
        const index = Number(desc[media.MediaDescriptionKey.MD_KEY_TRACK_INDEX]);
        if (!Number.isInteger(index) || index < 0) continue;
        const language = String(desc[media.MediaDescriptionKey.MD_KEY_LANGUAGE] ?? '未标注');
        const row: TrackRow = { index: index, name: language + ' · #' + (index + 1) };
        if (type === media.MediaType.MEDIA_TYPE_AUD) audioRows.push(row);
        if (type === media.MediaType.MEDIA_TYPE_SUBTITLE) subs.push(row);
      }
      this.audioRows = audioRows;
      this.subtitleRows = subs;
      const selected = await player.getSelectedTracks();
      if (!this.current(player, gen)) return;
      const active = audioRows.find((item: TrackRow): boolean => selected.includes(item.index));
      if (active) this.selectedAudio = active.index;
    } catch {}
  }

  private chooseAudio(index: number): void {
    const player = this.avPlayer;
    const gen = this.journal.generation;
    if (!player || !this.isPrepared || this.isSwitching) return;
    this.trackQueue = this.trackQueue.then(async (): Promise<void> => {
      if (!this.current(player, gen)) return;
      try {
        await player.selectTrack(index);
        if (this.current(player, gen)) {
          this.selectedAudio = index;
          this.showNotice('已切换音轨');
        }
      } catch {
        if (this.current(player, gen)) this.showNotice('无法切换此音轨');
      }
    });
  }

  private importSubtitle(): void {
    const url = this.subtitleInput.trim();
    if (!validSubtitleUrl(url)) {
      this.showNotice('请输入有效的 HTTP 或 HTTPS 字幕链接');
      return;
    }
    if (!this.isPrepared || this.isSwitching) {
      this.showNotice('请等待影片准备完成');
      return;
    }
    if (!this.external.some((s: SubtitleTrack): boolean => s.url === url)) {
      const path = url.split('?')[0].split('#')[0];
      const item: SubtitleTrack = { name: path.substring(path.lastIndexOf('/') + 1) || '手动字幕', url: url };
      this.external.push(item);
    }
    this.subtitleInput = '';
    this.chooseSubtitle(-1, url);
  }

  private chooseSubtitle(index: number, url: string = ''): void {
    if (url && !validSubtitleUrl(url)) {
      this.showNotice('仅支持 HTTP 或 HTTPS 字幕链接');
      return;
    }
    const player = this.avPlayer;
    const gen = this.journal.generation;
    if (!player || !this.isPrepared || this.isSwitching) {
      this.showNotice('请等待影片准备完成');
      return;
    }
    const selection = ++this.subtitleSeq;
    this.cancelSubtitleRequest();
    this.subtitleText = '';
    this.subtitleEnd = 0;
    this.trackQueue = this.trackQueue.then((): Promise<void> =>
      this.setSubtitle(player, gen, selection, index, url));
  }

  private async setSubtitle(player: media.AVPlayer, gen: number, selection: number,
    index: number, url: string): Promise<void> {
    if (!this.current(player, gen) || selection !== this.subtitleSeq) return;
    try { player.off('subtitleUpdate'); } catch {}
    try {
      if (this.selectedSubtitle >= 0) {
        await player.deselectTrack(this.selectedSubtitle);
        if (!this.current(player, gen)) return;
        this.selectedSubtitle = -1;
      }
      if (selection !== this.subtitleSeq) return;
      let target = index;
      if (url) {
        const known = this.attached.get(url);
        if (known === undefined) {
          const before = this.subtitleRows.map((row: TrackRow): number => row.index);
          await player.addSubtitleFromUrl(url);
          if (!this.current(player, gen)) return;
          await this.refreshTracks(player, gen);
          if (!this.current(player, gen)) return;
          const added = this.subtitleRows.find((row: TrackRow): boolean => !before.includes(row.index));
          if (!added) throw new Error('未发现新增字幕轨');
          target = added.index;
          this.attached.set(url, target);
        } else {
          target = known;
        }
      }
      if (selection !== this.subtitleSeq) return;
      if (target < 0) {
        this.showNotice('已关闭字幕');
        return;
      }
      player.on('subtitleUpdate', (info: media.SubtitleInfo): void => {
        if (!this.current(player, gen) || selection !== this.subtitleSeq || this.completed) return;
        this.subtitleText = info.text ?? '';
        this.subtitleEnd = info.duration && info.duration > 0 ?
          (info.startTime ?? this.positionMs) + info.duration : 0;
      });
      await player.selectTrack(target);
      if (!this.current(player, gen)) return;
      this.selectedSubtitle = target;
      if (selection === this.subtitleSeq) {
        this.selectedUrl = url;
        this.showNotice('字幕已启用');
      }
    } catch {
      if (this.current(player, gen) && selection === this.subtitleSeq) {
        this.subtitleText = '';
        try { player.off('subtitleUpdate'); } catch {}
        if (url) this.loadTextSubtitle(player, gen, selection, url);
        else this.showNotice('无法切换字幕，请确认字幕格式或设备支持');
      }
    }
  }

  private cancelSubtitleRequest(): void {
    const request = this.subtitleRequest;
    this.subtitleRequest = null;
    if (request) {
      try { request.destroy(); } catch {}
    }
    this.fallbackCues = [];
    this.selectedUrl = '';
  }

  private async loadTextSubtitle(player: media.AVPlayer, gen: number, seq: number, url: string): Promise<void> {
    try {
      const request = http.createHttp();
      this.subtitleRequest = request;
      const response = await request.request(url, {
        method: http.RequestMethod.GET,
        expectDataType: http.HttpDataType.STRING,
        maxLimit: 2097152,
        connectTimeout: 8000,
        readTimeout: 12000
      });
      if (!this.current(player, gen) || seq !== this.subtitleSeq) return;
      if (response.responseCode !== 200 || typeof response.result !== 'string' ||
        response.result.length > 2097152) throw new Error('无法下载字幕');
      const cues = parseSubtitle(response.result);
      if (!cues.length) throw new Error('无法识别字幕');
      this.fallbackCues = cues;
      this.selectedUrl = url;
      this.subtitleText = subtitleAt(cues, this.positionMs);
      this.showNotice('已启用外挂字幕');
    } catch {
      if (seq === this.subtitleSeq && this.current(player, gen)) {
        this.showNotice('无法载入字幕，请确认链接和 SRT / VTT 格式');
      }
    } finally {
      if (seq === this.subtitleSeq && this.subtitleRequest) {
        try { this.subtitleRequest.destroy(); } catch {}
        this.subtitleRequest = null;
      }
    }
  }

  private cancelTap(): void {
    clearTimeout(this.tapTimer);
    this.taps.cancel();
  }

  private cancelGestures(): void {
    this.cancelTap();
    this.endBoost();
    this.isSeeking = false;
  }

  private touch(event: TouchEvent): void {
    if (this.nativePip || this.panel || this.disposed) return;
    if (event.type === TouchType.Cancel || event.touches.length > 1) {
      this.cancelGestures();
      return;
    }
    if (event.type === TouchType.Down && event.touches.length === 1) {
      clearTimeout(this.tapTimer);
      this.touchX = event.touches[0].x;
      this.touchY = event.touches[0].y;
      this.taps.down(Date.now());
    } else if (event.type === TouchType.Move && event.touches.length === 1) {
      if (Math.abs(event.touches[0].x - this.touchX) > 8 || Math.abs(event.touches[0].y - this.touchY) > 8) {
        this.cancelTap();
      }
    } else if (event.type === TouchType.Up) {
      this.endBoost();
      const action = this.taps.up(Date.now());
      if (action === 2 && !this.isScreenLocked && !this.isSwitching) {
        const seconds = doubleTapSeconds(this.touchX, this.stageWidth);
        if (seconds === 0) this.togglePlay();
        else this.seekByMs(seconds * 1000);
      } else if (action === 1) {
        const version = this.taps.version;
        this.tapTimer = setTimeout((): void => {
          if (this.taps.consumeSingle(version) && !this.disposed && !this.isSeeking && !this.boosting && !this.panel) {
            this.hudVisible = !this.hudVisible;
            this.scheduleHudAutoHide();
          }
        }, 260);
      }
    }
  }

  private beginPan(): void {
    this.cancelTap();
    if (this.isScreenLocked || this.nativePip || this.panel || this.isSwitching || this.boosting ||
      !this.isPrepared || this.durationMs <= 0 || this.completed || this.playerError) return;
    this.isSeeking = true;
    this.panOriginMs = this.positionMs;
    this.seekPreviewMs = this.positionMs;
  }

  private updatePan(offset: number): void {
    if (!this.isSeeking || this.stageWidth <= 0) return;
    const delta = Math.floor(offset / this.stageWidth * Math.min(this.durationMs, 180000));
    this.seekPreviewMs = Math.max(0, Math.min(this.durationMs - 1, this.panOriginMs + delta));
  }

  private endPan(commit: boolean): void {
    if (!this.isSeeking) return;
    this.isSeeking = false;
    if (commit && !this.completed && !this.isScreenLocked) this.seekToMs(this.seekPreviewMs);
    this.scheduleHudAutoHide();
  }

  private beginBoost(): void {
    this.cancelTap();
    if (this.isScreenLocked || this.isSeeking || this.isSwitching || this.panel || this.nativePip ||
      !this.isPrepared || !this.isPlaying || this.completed || this.boosting) return;
    this.boosting = true;
    this.setRate();
  }

  private endBoost(): void {
    if (!this.boosting) return;
    this.boosting = false;
    this.setRate();
  }

  @Builder
  private chip(label: string, active: boolean, action: () => void): void {
    Button(label)
      .fontSize(14)
      .height(44)
      .padding({ left: 15, right: 15 })
      .borderRadius(12)
      .backgroundColor(active ? NocturneColors.primary : NocturneColors.surfaceElevated)
      .fontColor(active ? NocturneColors.primaryForeground : NocturneColors.foreground)
      .accessibilityText(label)
      .onClick(action)
  }

  @Builder
  private capsule(message: string): void {
    Text(message)
      .fontColor(NocturneColors.foreground)
      .fontSize(14)
      .backgroundColor('#E010141E')
      .padding({ top: 10, bottom: 10, left: 18, right: 18 })
      .borderRadius(20)
      .constraintSize({ maxWidth: '90%' })
      .hitTestBehavior(HitTestMode.None)
  }

  @Builder
  private hud(): void {
    Column() {
      Row({ space: 8 }) {
        this.chip('返回', false, (): void => { router.back(); })
        Text(this.title + ' · ' + this.episodeName)
          .fontColor(Color.White).fontSize(15).maxLines(1).layoutWeight(1)
          .textOverflow({ overflow: TextOverflow.Ellipsis })
        this.chip('画中画', false, (): void => {
          if (this.isPrepared && this.system && !this.isSwitching) this.system.startPip(this.xComponentController);
          else this.showNotice('暂时无法进入画中画');
        })
        this.chip(this.landscape ? '竖屏' : '横屏', false, (): void => {
          this.system?.orientation(!this.landscape);
          this.scheduleHudAutoHide();
        })
      }
      .width('100%').padding(10).backgroundColor('#A0080A0F')
      Blank().hitTestBehavior(HitTestMode.None)
      Column({ space: 6 }) {
        Row({ space: 10 }) {
          Text(formatDurationMs(this.isSeeking ? this.seekPreviewMs : this.positionMs, true))
            .fontSize(12).fontColor(NocturneColors.accentForeground)
          Slider({ value: this.isSeeking ? this.seekPreviewMs : this.positionMs, min: 0,
            max: Math.max(1, this.durationMs), style: SliderStyle.OutSet })
            .layoutWeight(1)
            .enabled((this.completed || this.isPrepared) && this.durationMs > 0 && !this.isSwitching)
            .selectedColor(NocturneColors.primary)
            .onChange((value: number, mode: SliderChangeMode): void => {
              this.seekPreviewMs = value;
              this.isSeeking = mode === SliderChangeMode.Begin || mode === SliderChangeMode.Moving;
              if (!this.isSeeking) this.seekToMs(value);
            })
          Text(formatDurationMs(this.durationMs)).fontSize(12).fontColor(NocturneColors.foreground)
        }.width('100%')
        Scroll() {
          Row({ space: 8 }) {
            this.chip(this.completed ? '重播本集' : this.playerError ? '重试播放' :
              this.isPlaying ? '暂停' : '播放', true, (): void => { this.togglePlay(); })
            this.chip('选集', false, (): void => {
              this.pendingSwitchSourceFlag = this.playFlag;
              this.openPanel('选集');
            })
            this.chip('线路 · ' + this.playFlag, false, (): void => { this.openPanel('线路'); })
            this.chip('字幕', false, (): void => { this.openPanel('字幕'); })
            this.chip('音轨', false, (): void => { this.openPanel('音轨'); })
            this.chip('倍速 ' + this.speed + '×', false, (): void => { this.openPanel('倍速'); })
            this.chip('片头片尾', false, (): void => { this.openPanel('片头片尾'); })
            this.chip(this.backgroundPlayback ? '后台播放 · 开' : '后台播放 · 关', this.backgroundPlayback, (): void => {
              this.backgroundPlayback = !this.backgroundPlayback;
              this.visibilityChanged();
              this.scheduleHudAutoHide();
            })
            this.chip('后退 10 秒', false, (): void => { this.seekByMs(-10000); })
            this.chip('前进 30 秒', false, (): void => { this.seekByMs(30000); })
            this.chip('从头播放', false, (): void => {
              if (this.completed) this.playExplicit();
              else this.seekToMs(0);
            })
          }
        }.scrollable(ScrollDirection.Horizontal).width('100%').scrollBar(BarState.Off)
      }
      .padding(12).width('96%').margin({ bottom: 12 }).backgroundColor(NocturneColors.dockGlass)
      .border({ width: 1, color: NocturneColors.rimBorder }).borderRadius(18)
    }
    .width('100%').height('100%').hitTestBehavior(HitTestMode.Transparent)
  }

  @Builder
  private markerPanel(): void {
    Text('整部剧 · 片头 ' + formatDurationMs(this.introMs, true) + ' · 片尾 ' +
      formatDurationMs(this.outroMs, true)).fontColor(NocturneColors.accentForeground)
    Row({ space: 6 }) {
      this.chip('设为片头', false, (): void => { this.editMarkers(this.positionMs, this.outroMs); })
      this.chip('−15s', false, (): void => { this.editMarkers(Math.max(0, this.introMs - 15000), this.outroMs); })
      this.chip('+15s', false, (): void => { this.editMarkers(this.introMs + 15000, this.outroMs); })
    }
    Row({ space: 6 }) {
      this.chip('设为片尾', false, (): void => {
        this.editMarkers(this.introMs, Math.max(0, this.durationMs - this.positionMs));
      })
      this.chip('−15s', false, (): void => { this.editMarkers(this.introMs, Math.max(0, this.outroMs - 15000)); })
      this.chip('+15s', false, (): void => { this.editMarkers(this.introMs, this.outroMs + 15000); })
    }
    this.chip('清除片头与片尾', false, (): void => { this.editMarkers(0, 0); })
  }

  @Builder
  private subtitlePanel(): void {
    this.chip('关闭字幕', this.selectedSubtitle < 0 && !this.selectedUrl, (): void => { this.chooseSubtitle(-1); })
    Row({ space: 6 }) {
      TextInput({ text: this.subtitleInput, placeholder: 'SRT / VTT 字幕链接' })
        .layoutWeight(1).fontSize(14).height(44)
        .onChange((value: string): void => { this.subtitleInput = value; })
      this.chip('导入', true, (): void => { this.importSubtitle(); })
    }.width('100%')
    if (this.subtitleRows.length === 0) {
      Text('暂无内嵌字幕，可导入外部链接').fontColor(NocturneColors.mutedForeground).fontSize(13)
    }
    ForEach(this.subtitleRows, (row: TrackRow): void => {
      this.chip('字幕轨 · ' + row.name, row.index === this.selectedSubtitle,
        (): void => { this.chooseSubtitle(row.index); })
    }, (row: TrackRow): string => String(row.index))
    ForEach(this.external, (track: SubtitleTrack): void => {
      this.chip('外挂 · ' + (track.name || track.lang || '外部字幕'),
        this.selectedUrl === track.url,
        (): void => { this.chooseSubtitle(-1, track.url); })
    }, (track: SubtitleTrack, idx: number): string => String(idx) + track.url)
  }

  @Builder
  private drawer(): void {
    Stack({ alignContent: Alignment.End }) {
      Column().width('100%').height('100%').backgroundColor('#80000000')
        .onClick((): void => { this.openPanel(''); })
      Column({ space: 12 }) {
        Row() {
          Text(this.panel).fontSize(18).fontWeight(FontWeight.Bold).fontColor(Color.White).layoutWeight(1)
          this.chip('完成', false, (): void => { this.openPanel(''); })
        }.width('100%')
        Scroll() {
          Column({ space: 10 }) {
            if (this.panel === '选集') {
              Text(this.pendingSwitchSourceFlag).fontColor(NocturneColors.accentForeground)
              Flex({ wrap: FlexWrap.Wrap }) {
                ForEach(this.episodes(), (ep: Episode, idx: number): void => {
                  Button(ep.name).height(44).fontSize(14).margin(4)
                    .backgroundColor(idx === this.episodeIndex && this.playFlag === this.pendingSwitchSourceFlag ?
                      NocturneColors.primary : NocturneColors.surfaceElevated)
                    .onClick((): void => {
                      const source = this.source(this.pendingSwitchSourceFlag);
                      if (source) this.commitSourceSwitch(source, idx, false);
                    })
                }, (ep: Episode, idx: number): string => String(idx) + ep.name)
              }
            } else if (this.panel === '线路') {
              ForEach(this.playSources, (source: PlaySource): void => {
                this.chip(source.flag, source.flag === this.playFlag, (): void => { this.switchSource(source); })
              }, (source: PlaySource): string => source.flag)
            } else if (this.panel === '倍速') {
              ForEach(RATES, (rate: number): void => {
                this.chip(String(rate) + '×', this.speed === rate, (): void => {
                  this.speed = rate;
                  this.setRate();
                  this.openPanel('');
                })
              }, (rate: number): string => String(rate))
            } else if (this.panel === '片头片尾') {
              this.markerPanel()
            } else if (this.panel === '字幕') {
              this.subtitlePanel()
            } else if (this.panel === '音轨') {
              if (this.audioRows.length === 0) {
                Text('此片源暂无可切换音轨').fontColor(NocturneColors.mutedForeground)
              }
              ForEach(this.audioRows, (row: TrackRow): void => {
                this.chip(row.name, row.index === this.selectedAudio, (): void => { this.chooseAudio(row.index); })
              }, (row: TrackRow): string => String(row.index))
            }
          }.width('100%').alignItems(HorizontalAlign.Start)
        }.layoutWeight(1).width('100%')
      }
      .width('96%').constraintSize({ maxWidth: 380 }).height('100%')
      .padding(18).backgroundColor('#F410141E')
    }.width('100%').height('100%')
  }

  build() {
    Stack({ alignContent: Alignment.Center }) {
      XComponent({
        id: 'omnibox_avplayer_surface',
        type: XComponentType.SURFACE,
        controller: this.xComponentController
      })
        .onLoad((): void => {
          this.surfaceId = this.xComponentController.getXComponentSurfaceId();
          if (!this.avPlayer && !this.completed && !this.playerError && !this.isSwitching) this.initAvPlayer();
        })
        .width('100%').height('100%')
        .onAreaChange((oldArea: Area, area: Area): void => {
          this.stageWidth = Number(area.width);
          this.landscape = this.stageWidth > Number(area.height);
        })
      if (!this.nativePip) {
        Column().width('100%').height('100%')
          .onTouch((event: TouchEvent): void => { this.touch(event); })
          .gesture(GestureGroup(GestureMode.Exclusive,
            LongPressGesture({ repeat: false, duration: 450 })
              .onAction((): void => { this.beginBoost(); })
              .onActionEnd((): void => { this.endBoost(); })
              .onActionCancel((): void => { this.endBoost(); }),
            PanGesture({ direction: PanDirection.Horizontal, distance: 10 })
              .onActionStart((): void => { this.beginPan(); })
              .onActionUpdate((event: GestureEvent): void => { this.updatePan(event.offsetX); })
              .onActionEnd((): void => { this.endPan(true); })
              .onActionCancel((): void => { this.endPan(false); })
          ))
        if (this.subtitleText.length > 0) {
          Column() {
            Blank()
            Text(this.subtitleText).fontSize(21).fontColor(Color.White).textAlign(TextAlign.Center)
              .fontWeight(FontWeight.Medium).backgroundColor('#B0000000').borderRadius(8).padding(6)
              .margin({ bottom: this.hudVisible && !this.isScreenLocked ? 136 : 26 })
          }.height('100%').width('92%').hitTestBehavior(HitTestMode.None)
        }
        if (this.hudVisible && !this.isScreenLocked && !this.panel) {
          this.hud()
        }
        if (this.hudVisible && !this.panel) {
          Row() {
            this.chip(this.isScreenLocked ? '解锁' : '锁屏', this.isScreenLocked, (): void => {
              this.cancelGestures();
              this.isScreenLocked = !this.isScreenLocked;
              this.hudVisible = !this.isScreenLocked;
              this.scheduleHudAutoHide();
            })
          }.width('100%').padding({ left: 12 }).hitTestBehavior(HitTestMode.Transparent)
        }
        if (this.playerError && !this.isScreenLocked) {
          Column({ space: 8 }) {
            Text(this.playerError).fontSize(14).fontColor(Color.White).maxLines(2)
            Row({ space: 8 }) {
              this.chip('重试播放', true, (): void => { this.playExplicit(); })
              this.chip('切换线路', false, (): void => { this.openPanel('线路'); })
              this.chip('返回详情', false, (): void => { router.back(); })
            }
          }.width('92%').backgroundColor(NocturneColors.dockGlass).padding(12).borderRadius(16)
        } else if (this.completed && this.failedNext && !this.isSeeking && !this.isScreenLocked) {
          Column({ space: 8 }) {
            Text('下一集播放失败').fontColor(Color.White)
            Row({ space: 6 }) {
              this.chip('重播本集', true, (): void => { this.playExplicit(); })
              this.chip('重试下一集', false, (): void => { this.stepEpisode(1); })
              this.chip('切换线路', false, (): void => { this.openPanel('线路'); })
            }
          }.backgroundColor(NocturneColors.dockGlass).padding(10).borderRadius(16)
        } else if (this.isSeeking) {
          this.capsule(formatDurationMs(this.seekPreviewMs, true) + ' / ' + formatDurationMs(this.durationMs))
        } else if (this.boosting) {
          this.capsule('2.0× 倍速播放中')
        } else if (this.isBuffering || this.isSwitching) {
          this.capsule(this.isSwitching ? '正在切换…' : '正在缓冲…')
        }
        if (this.panel) {
          this.drawer()
        }
        if (this.playerNotice) {
          Column() {
            this.capsule(this.playerNotice)
            Blank()
          }.height('100%').padding({ top: 68 }).hitTestBehavior(HitTestMode.None)
        }
      }
    }.width('100%').height('100%').backgroundColor(Color.Black)
  }
}
