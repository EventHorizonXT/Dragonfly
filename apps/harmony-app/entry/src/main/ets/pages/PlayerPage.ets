import media from '@ohos.multimedia.media';
import router from '@ohos.router';
import {
  Episode,
  OmniBoxBridge,
  PlaySource,
  formatDurationMs,
  humanizeHarmonyError,
  matchEpisodeIndexForSource,
} from '../bridge/OmniBoxBridge';
import { NocturneColors, NocturneRadius, NocturneSpacing } from '../theme/NocturneTokens';

interface PlayerRouteParams {
  siteKey: string;
  vodId: string;
  title: string;
  playFlag: string;
  episodeIndex: number;
  episodeName: string;
  streamUrl: string;
  resumeMs?: number;
  headersJson?: string;
  playSourcesJson?: string;
}

interface CommittedPlaybackSnapshot {
  playFlag: string;
  episodeIndex: number;
  episodeName: string;
  streamUrl: string;
  streamHeaders: Record<string, string>;
  positionMs: number;
  durationMs: number;
}

const SAVE_THROTTLE_MS = 5000;
const HUD_AUTO_HIDE_MS = 4500;
const NOTICE_AUTO_HIDE_MS = 3000;
const PREPARE_TIMEOUT_MS = 15000;

@Entry
@Component
struct PlayerPage {
  private xComponentController: XComponentController = new XComponentController();
  private avPlayer: media.AVPlayer | null = null;
  private surfaceId: string = '';
  private lastSavedAt: number = 0;
  private streamHeaders: Record<string, string> = {};
  private disposed: boolean = false;
  private playerGen: number = 0;
  private pendingResumeMs: number = 0;
  private hudHideTimer: number = -1;
  private noticeHideTimer: number = -1;
  // HIG-47: Separate confirmed playback snapshot from preparing candidate so leaving mid-switch
  // NEVER persists unconfirmed candidate line/episode/position to Watch History!
  private committedSnapshot: CommittedPlaybackSnapshot | null = null;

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
  @State playerError: string = '';
  @State playerNotice: string = '';
  @State hudVisible: boolean = true;
  @State isSeeking: boolean = false;
  @State seekPreviewMs: number = 0;
  @State playSources: PlaySource[] = [];
  @State showEpisodePicker: boolean = false;
  @State pendingSwitchSourceFlag: string = '';

  aboutToAppear(): void {
    this.disposed = false;
    const params = router.getParams() as PlayerRouteParams | undefined;
    if (params) {
      this.siteKey = params.siteKey;
      this.vodId = params.vodId;
      this.title = params.title;
      this.playFlag = params.playFlag;
      this.episodeIndex = params.episodeIndex;
      this.episodeName = params.episodeName;
      this.streamUrl = params.streamUrl;
      this.pendingResumeMs = (typeof params.resumeMs === 'number' && params.resumeMs > 0)
        ? Math.floor(params.resumeMs)
        : 0;
      this.positionMs = this.pendingResumeMs;
      if (params.headersJson) {
        try {
          this.streamHeaders = JSON.parse(params.headersJson) as Record<string, string>;
        } catch {
          this.streamHeaders = {};
        }
      }
      if (params.playSourcesJson) {
        try {
          this.playSources = JSON.parse(params.playSourcesJson) as PlaySource[];
        } catch {
          this.playSources = [];
        }
      }
      this.committedSnapshot = {
        playFlag: this.playFlag,
        episodeIndex: this.episodeIndex,
        episodeName: this.episodeName,
        streamUrl: this.streamUrl,
        streamHeaders: this.streamHeaders,
        positionMs: this.positionMs,
        durationMs: 0,
      };
    }
  }

  aboutToDisappear(): void {
    this.disposed = true;
    this.playerGen += 1;
    this.clearTimers();
    this.persistProgress(true);
    this.releasePlayer();
  }

  onBackPress(): boolean {
    if (this.showEpisodePicker) {
      this.showEpisodePicker = false;
      this.pendingSwitchSourceFlag = '';
      this.scheduleHudAutoHide();
      return true;
    }
    return false;
  }

  private clearTimers(): void {
    if (this.hudHideTimer !== -1) {
      clearTimeout(this.hudHideTimer);
      this.hudHideTimer = -1;
    }
    if (this.noticeHideTimer !== -1) {
      clearTimeout(this.noticeHideTimer);
      this.noticeHideTimer = -1;
    }
  }

  private showNotice(msg: string): void {
    this.playerNotice = msg;
    if (this.noticeHideTimer !== -1) {
      clearTimeout(this.noticeHideTimer);
    }
    this.noticeHideTimer = setTimeout(() => {
      this.noticeHideTimer = -1;
      if (!this.disposed) {
        this.playerNotice = '';
      }
    }, NOTICE_AUTO_HIDE_MS);
  }

  private scheduleHudAutoHide(): void {
    if (this.hudHideTimer !== -1) {
      clearTimeout(this.hudHideTimer);
      this.hudHideTimer = -1;
    }
    if (!this.hudVisible || !this.isPlaying || this.isSeeking || this.showEpisodePicker || this.playerError.length > 0) {
      return;
    }
    this.hudHideTimer = setTimeout(() => {
      this.hudHideTimer = -1;
      if (!this.disposed && this.isPlaying && !this.isSeeking && !this.showEpisodePicker && this.playerError.length === 0) {
        this.hudVisible = false;
      }
    }, HUD_AUTO_HIDE_MS);
  }

  private toggleHud(): void {
    if (this.showEpisodePicker) {
      return;
    }
    this.hudVisible = !this.hudVisible;
    if (this.hudVisible) {
      this.scheduleHudAutoHide();
    } else if (this.hudHideTimer !== -1) {
      clearTimeout(this.hudHideTimer);
      this.hudHideTimer = -1;
    }
  }

  // HIG-47: Resolves true ONLY after AVPlayer actually prepares & starts playing; false on error/timeout/abort
  private async initAvPlayer(): Promise<boolean> {
    if (!this.streamUrl || !this.surfaceId || this.disposed) {
      return false;
    }
    const gen = ++this.playerGen;
    this.isPrepared = false;
    this.isPlaying = false;
    this.isBuffering = true;
    this.playerError = '';
    this.hudVisible = true;
    await this.releasePlayer();
    if (this.disposed || gen !== this.playerGen) {
      return false;
    }

    return new Promise<boolean>(async (resolve) => {
      let settled = false;
      let prepTimer: number = -1;
      const finish = (ok: boolean): void => {
        if (prepTimer !== -1) {
          clearTimeout(prepTimer);
          prepTimer = -1;
        }
        if (!settled) {
          settled = true;
          resolve(ok);
        }
      };

      // HIG-47 + R4-HIG-04: Bounded preparation timeout immediately invalidates `playerGen`
      // and releases the timed-out AVPlayer so a late `prepared` event can NEVER clear the
      // error state or start playback behind the user's back!
      prepTimer = setTimeout(() => {
        if (!settled && !this.disposed && gen === this.playerGen) {
          this.playerGen += 1;
          this.isBuffering = false;
          this.isPrepared = false;
          this.isPlaying = false;
          this.playerError = '视频加载超时，请点击重试或切换线路';
          this.hudVisible = true;
          void this.releasePlayer();
        }
        finish(false);
      }, PREPARE_TIMEOUT_MS);

      try {
        const player = await media.createAVPlayer();
        if (this.disposed || gen !== this.playerGen) {
          try { await player.release(); } catch {}
          finish(false);
          return;
        }
        this.avPlayer = player;

        player.on('stateChange', async (state: media.AVPlayerState) => {
          if (this.disposed || gen !== this.playerGen) {
            try { await player.release(); } catch {}
            finish(false);
            return;
          }
          try {
            if (state === 'initialized') {
              player.surfaceId = this.surfaceId;
              await player.prepare();
              if (this.disposed || gen !== this.playerGen) {
                try { await player.release(); } catch {}
                finish(false);
                return;
              }
            } else if (state === 'prepared') {
              if (this.disposed || gen !== this.playerGen) {
                try { await player.release(); } catch {}
                finish(false);
                return;
              }
              this.durationMs = Math.max(0, player.duration);
              const resumeTarget = this.pendingResumeMs;
              this.pendingResumeMs = 0;
              if (resumeTarget > 0 && (this.durationMs <= 0 || resumeTarget < this.durationMs - 3000)) {
                player.seek(resumeTarget);
                this.positionMs = resumeTarget;
              }
              await player.play();
              // R4-HIG-04: Re-verify ownership AFTER `await player.play()` in case timeout or switch fired mid-play!
              if (this.disposed || gen !== this.playerGen) {
                try { await player.pause(); } catch {}
                try { await player.release(); } catch {}
                finish(false);
                return;
              }
              this.isPrepared = true;
              this.isBuffering = false;
              this.playerError = '';
              this.isPlaying = true;
              this.updateCommittedSnapshot();
              this.scheduleHudAutoHide();
              finish(true);
            } else if (state === 'playing') {
              if (this.disposed || gen !== this.playerGen) {
                try { await player.pause(); } catch {}
                try { await player.release(); } catch {}
                finish(false);
                return;
              }
              this.isPlaying = true;
              this.isBuffering = false;
              this.updateCommittedSnapshot();
              this.scheduleHudAutoHide();
              finish(true);
            } else if (state === 'paused') {
              this.isPlaying = false;
              this.isBuffering = false;
              this.hudVisible = true;
              this.updateCommittedSnapshot();
              this.persistProgress(true);
            } else if (state === 'completed') {
              this.isPlaying = false;
              this.isBuffering = false;
              this.hudVisible = true;
              this.updateCommittedSnapshot();
              this.persistProgress(true);
            } else if (state === 'error' || state === 'released') {
              this.isPlaying = false;
              this.isPrepared = false;
              this.isBuffering = false;
              if (state === 'error' && this.playerError.length === 0) {
                this.playerError = '播放中断，请点击重试或切换其他线路';
              }
              if (state === 'error') {
                this.hudVisible = true;
              }
              finish(false);
            }
          } catch (cbErr) {
            // HIG-47: Catch ALL throws inside stateChange (surfaceId/seek/prepare/play) so finish(false) always runs!
            if (!this.disposed && gen === this.playerGen) {
              this.isPlaying = false;
              this.isPrepared = false;
              this.isBuffering = false;
              this.playerError = humanizeHarmonyError(cbErr, '视频准备或播放失败，请重试或切换线路');
              this.hudVisible = true;
            }
            finish(false);
          }
        });

        // HIG-47: Handle AVPlayer playback errors explicitly with Retry & source-switch guidance
        player.on('error', (err) => {
          if (this.disposed || gen !== this.playerGen) {
            finish(false);
            return;
          }
          this.isPlaying = false;
          this.isPrepared = false;
          this.isBuffering = false;
          this.playerError = humanizeHarmonyError(err, '视频解码或网络出错，请点击重试或切换线路');
          this.hudVisible = true;
          finish(false);
        });

        player.on('bufferingUpdate', (infoType: media.BufferingInfoType, _value: number) => {
          if (this.disposed || gen !== this.playerGen) {
            return;
          }
          if (infoType === media.BufferingInfoType.BUFFERING_START) {
            this.isBuffering = true;
          } else if (infoType === media.BufferingInfoType.BUFFERING_END) {
            this.isBuffering = false;
          }
        });

        player.on('timeUpdate', (timeMs: number) => {
          if (this.disposed || gen !== this.playerGen) {
            return;
          }
          if (!this.isSeeking) {
            this.positionMs = Math.max(0, timeMs);
            if (!this.isSwitching && this.isPrepared) {
              this.updateCommittedSnapshot();
            }
          }
          this.persistProgress(false);
        });

        if (Object.keys(this.streamHeaders).length > 0) {
          const mediaSource = media.createMediaSourceWithUrl(this.streamUrl, this.streamHeaders);
          await player.setMediaSource(mediaSource);
        } else {
          player.url = this.streamUrl;
        }
      } catch (err) {
        if (!this.disposed && gen === this.playerGen) {
          this.isBuffering = false;
          this.isPrepared = false;
          this.isPlaying = false;
          this.playerError = humanizeHarmonyError(err, '播放器初始化失败，请点击重试');
          this.hudVisible = true;
        }
        finish(false);
      }
    });
  }

  private updateCommittedSnapshot(): void {
    this.committedSnapshot = {
      playFlag: this.playFlag,
      episodeIndex: this.episodeIndex,
      episodeName: this.episodeName,
      streamUrl: this.streamUrl,
      streamHeaders: this.streamHeaders,
      positionMs: Math.max(0, Math.floor(this.positionMs)),
      durationMs: Math.max(0, Math.floor(this.durationMs)),
    };
  }

  private async persistProgress(force: boolean): Promise<void> {
    const now = Date.now();
    if (!force && now - this.lastSavedAt < SAVE_THROTTLE_MS) {
      return;
    }
    if (!this.siteKey || !this.vodId) {
      return;
    }
    // HIG-47: During an uncommitted source/episode switch, ALWAYS persist the last confirmed snapshot
    // (never the preparing candidate's temporary playFlag/episodeIndex/positionMs!).
    const snap = this.isSwitching ? this.committedSnapshot : null;
    const saveFlag = snap ? snap.playFlag : this.playFlag;
    const saveEpIdx = snap ? snap.episodeIndex : this.episodeIndex;
    const saveEpName = snap ? snap.episodeName : this.episodeName;
    const savePosMs = snap ? snap.positionMs : Math.max(0, Math.floor(this.positionMs));
    const saveDurMs = snap ? snap.durationMs : Math.max(0, Math.floor(this.durationMs));
    if (!saveFlag && !saveEpName) {
      return;
    }
    this.lastSavedAt = now;
    try {
      await OmniBoxBridge.saveHistory({
        id: `${this.siteKey}::${this.vodId}`,
        site_key: this.siteKey,
        vod_id: this.vodId,
        title: this.title,
        poster: null,
        play_flag: saveFlag,
        episode_index: saveEpIdx,
        episode_name: saveEpName,
        position_ms: savePosMs,
        duration_ms: saveDurMs,
        intro_skip_ms: 0,
        outro_skip_ms: 0,
        updated_at: Math.floor(now / 1000),
      });
    } catch {
      // Logged inside Rust RollingLogStore
    }
  }

  private async togglePlay(): Promise<void> {
    if (!this.avPlayer || !this.isPrepared || this.isSwitching || this.playerError.length > 0) {
      return;
    }
    try {
      if (this.isPlaying) {
        await this.avPlayer.pause();
        this.isPlaying = false;
      } else {
        await this.avPlayer.play();
        this.isPlaying = true;
        this.scheduleHudAutoHide();
      }
    } catch (err) {
      this.showNotice(humanizeHarmonyError(err, '播放控制失败，请稍后重试'));
    }
  }

  /** R2-HIG-06: Returns actual clamped seek position on success, or null if skipped/failed. */
  private seekToMs(targetMs: number): number | null {
    if (!this.avPlayer || !this.isPrepared || this.isSwitching) {
      return null;
    }
    const maxPos = this.durationMs > 0 ? Math.max(0, this.durationMs - 1000) : Math.max(0, targetMs);
    const clamped = Math.max(0, Math.min(maxPos, Math.floor(targetMs)));
    try {
      this.avPlayer.seek(clamped);
      this.positionMs = clamped;
      // HIG-47: Refresh committed snapshot immediately on confirmed seek so an immediate
      // source switch + exit/rollback never reverts or persists the pre-seek timestamp!
      this.updateCommittedSnapshot();
      this.persistProgress(true);
      this.scheduleHudAutoHide();
      return clamped;
    } catch (err) {
      this.showNotice(humanizeHarmonyError(err, '跳转进度失败'));
      return null;
    }
  }

  private seekByMs(deltaMs: number): void {
    if (!this.isPrepared || this.isSwitching) {
      return;
    }
    const actual = this.seekToMs(this.positionMs + deltaMs);
    if (actual !== null) {
      this.showNotice(`${deltaMs >= 0 ? '快进至 ' : '快退至 '}${formatDurationMs(actual, true)}`);
    }
  }

  private async switchSource(targetFlag: string): Promise<void> {
    if (this.isSwitching || targetFlag === this.playFlag) {
      return;
    }
    const source = this.playSources.find((s) => s.flag === targetFlag);
    if (!source || source.episodes.length === 0) {
      this.showNotice('该线路暂无可用剧集');
      return;
    }
    // HIG-37: Match current episode by title/number; never silently jump to episode 0 with old progress
    const matchedIdx = matchEpisodeIndexForSource(source, this.episodeName, this.episodeIndex);
    if (matchedIdx < 0) {
      this.pendingSwitchSourceFlag = targetFlag;
      this.showEpisodePicker = true;
      this.hudVisible = true;
      this.showNotice(`线路「${targetFlag}」未找到对应集数，请手动选择剧集`);
      return;
    }
    await this.commitSourceSwitch(source, matchedIdx, this.positionMs);
  }

  private async commitSourceSwitch(source: PlaySource, targetIdx: number, targetResumeMs: number): Promise<void> {
    const episode = source.episodes[targetIdx];
    if (!episode) {
      return;
    }
    // HIG-47: Refresh committed snapshot right before switching if current stream is prepared & live
    if (!this.isSwitching && this.isPrepared && this.streamUrl.length > 0) {
      this.updateCommittedSnapshot();
    }
    // Snapshot prior confirmed stream so failure or mid-switch exit preserves committed playback (HIG-47)
    const prevFlag = this.committedSnapshot?.playFlag ?? this.playFlag;
    const prevEpIdx = this.committedSnapshot?.episodeIndex ?? this.episodeIndex;
    const prevEpName = this.committedSnapshot?.episodeName ?? this.episodeName;
    const prevUrl = this.committedSnapshot?.streamUrl ?? this.streamUrl;
    const prevHeaders = this.committedSnapshot?.streamHeaders ?? this.streamHeaders;
    const prevPos = this.committedSnapshot?.positionMs ?? this.positionMs;
    const prevDur = this.committedSnapshot?.durationMs ?? this.durationMs;

    this.isSwitching = true;
    this.showEpisodePicker = false;
    this.pendingSwitchSourceFlag = '';
    this.hudVisible = true;
    try {
      const resolved = await OmniBoxBridge.resolvePlay(this.siteKey, source.flag, episode.url);
      if (this.disposed) {
        return;
      }
      this.playFlag = source.flag;
      this.episodeIndex = targetIdx;
      this.episodeName = episode.name;
      this.streamUrl = resolved.url;
      this.streamHeaders = resolved.headers ?? {};
      this.pendingResumeMs = Math.max(0, Math.floor(targetResumeMs));
      this.positionMs = this.pendingResumeMs;
      // HIG-47: Wait for target stream to actually prepare & play BEFORE updating committed snapshot/history or announcing success!
      const started = await this.initAvPlayer();
      if (this.disposed) {
        return;
      }
      if (!started) {
        throw new Error('target_stream_failed');
      }
      this.isSwitching = false;
      this.updateCommittedSnapshot();
      this.persistProgress(true);
      this.showNotice(`已切换至「${source.flag} · ${episode.name}」`);
    } catch (err) {
      if (!this.disposed) {
        this.playFlag = prevFlag;
        this.episodeIndex = prevEpIdx;
        this.episodeName = prevEpName;
        this.streamUrl = prevUrl;
        this.streamHeaders = prevHeaders;
        this.pendingResumeMs = prevPos;
        this.positionMs = prevPos;
        this.durationMs = prevDur;
        this.playerError = '';
        const restored = (this.surfaceId.length > 0 && this.streamUrl.length > 0)
          ? await this.initAvPlayer()
          : false;
        const suffix = restored ? '已恢复原线路播放' : '原线路恢复失败，请点击重试';
        this.showNotice(`换源失败，${suffix}`);
      }
    } finally {
      if (!this.disposed) {
        this.isSwitching = false;
      }
    }
  }

  private async releasePlayer(): Promise<void> {
    if (this.avPlayer) {
      const target = this.avPlayer;
      this.avPlayer = null;
      try {
        await target.release();
      } catch {
        // Ignore release race
      }
    }
  }

  private getPendingSourceEpisodes(): Episode[] {
    const src = this.playSources.find((s) => s.flag === this.pendingSwitchSourceFlag);
    return src ? src.episodes : [];
  }

  build() {
    Stack({ alignContent: Alignment.Bottom }) {
      XComponent({
        id: 'omnibox_avplayer_surface',
        type: 'surface',
        controller: this.xComponentController,
      })
        .onLoad(() => {
          this.surfaceId = this.xComponentController.getXComponentSurfaceId();
          this.initAvPlayer();
        })
        .width('100%')
        .height('100%')
        .backgroundColor('#000000')
        .onClick(() => {
          this.toggleHud();
        })

      // Buffering / switching status pill
      if ((this.isBuffering || this.isSwitching) && this.playerError.length === 0) {
        Text(this.isSwitching ? '正在切换线路...' : '正在缓冲...')
          .fontSize(13)
          .fontColor(NocturneColors.foreground)
          .backgroundColor(NocturneColors.dockGlass)
          .border({ width: 1, color: NocturneColors.rimBorder })
          .borderRadius(NocturneRadius.pill)
          .padding({ left: 16, right: 16, top: 8, bottom: 8 })
          .align(Alignment.Center)
          .margin({ bottom: 200 })
      }

      // Transient player notice pill
      if (this.playerNotice.length > 0) {
        Text(this.playerNotice)
          .fontSize(12)
          .fontColor(NocturneColors.accentForeground)
          .backgroundColor(NocturneColors.dockGlass)
          .border({ width: 1, color: NocturneColors.rimBorder })
          .borderRadius(NocturneRadius.card)
          .padding({ left: 14, right: 14, top: 8, bottom: 8 })
          .margin({ bottom: this.hudVisible ? 196 : 36 })
      }

      // HIG-47: Actionable error overlay with Retry
      if (this.playerError.length > 0) {
        Column({ space: NocturneSpacing.md }) {
          Text('播放遇到问题')
            .fontSize(17)
            .fontWeight(FontWeight.Bold)
            .fontColor(NocturneColors.foreground)
          Text(this.playerError)
            .fontSize(13)
            .fontColor(NocturneColors.mutedForeground)
            .textAlign(TextAlign.Center)
          Row({ space: NocturneSpacing.sm }) {
            Button('重试播放')
              .backgroundColor(NocturneColors.primary)
              .fontColor(NocturneColors.primaryForeground)
              .borderRadius(NocturneRadius.control)
              .onClick(() => {
                this.pendingResumeMs = this.positionMs;
                this.initAvPlayer();
              })
            Button('返回详情')
              .backgroundColor(NocturneColors.secondary)
              .fontColor(NocturneColors.foreground)
              .borderRadius(NocturneRadius.control)
              .onClick(() => { router.back(); })
          }
        }
        .width('86%')
        .padding(NocturneSpacing.xl)
        .margin({ bottom: 180 })
        .backgroundColor(NocturneColors.dockGlass)
        .border({ width: 1, color: NocturneColors.signalLive })
        .borderRadius(NocturneRadius.card)
      }

      // HIG-37: Manual episode picker when switching to a source without the current episode
      if (this.showEpisodePicker && this.pendingSwitchSourceFlag.length > 0) {
        Column({ space: NocturneSpacing.sm }) {
          Row() {
            Text(`选择「${this.pendingSwitchSourceFlag}」的剧集（从头播放）`)
              .fontSize(14)
              .fontWeight(FontWeight.Medium)
              .fontColor(NocturneColors.foreground)
              .layoutWeight(1)
            Button('取消')
              .fontSize(12)
              .backgroundColor(NocturneColors.secondary)
              .fontColor(NocturneColors.foreground)
              .borderRadius(NocturneRadius.control)
              .onClick(() => {
                this.showEpisodePicker = false;
                this.pendingSwitchSourceFlag = '';
                this.scheduleHudAutoHide();
              })
          }
          .width('100%')

          Scroll() {
            Flex({ wrap: FlexWrap.Wrap }) {
              ForEach(
                this.getPendingSourceEpisodes(),
                (ep: Episode, idx: number) => {
                  Button(ep.name)
                    .fontSize(12)
                    .margin(4)
                    .backgroundColor(NocturneColors.secondary)
                    .fontColor(NocturneColors.foreground)
                    .borderRadius(NocturneRadius.control)
                    .onClick(() => {
                      const targetSrc = this.playSources.find((s) => s.flag === this.pendingSwitchSourceFlag);
                      if (targetSrc) {
                        this.commitSourceSwitch(targetSrc, idx, 0);
                      }
                    })
                },
                (ep: Episode, idx: number) => `${this.pendingSwitchSourceFlag}_${idx}_${ep.name}`
              )
            }
          }
          .constraintSize({ maxHeight: 180 })
        }
        .width('92%')
        .margin({ bottom: 180 })
        .padding(NocturneSpacing.md)
        .backgroundColor(NocturneColors.dockGlass)
        .border({ width: 1, color: NocturneColors.primary })
        .borderRadius(NocturneRadius.card)
      }

      // HIG-46 + HIG-48 + HIG-51 + HIG-88: Auto-hiding Floating Liquid Glass HUD Controls
      if (this.hudVisible) {
        Column({ space: NocturneSpacing.sm }) {
          Row() {
            Button('← 返回')
              .fontSize(12)
              .height(40)
              .backgroundColor(NocturneColors.secondary)
              .fontColor(NocturneColors.foreground)
              .borderRadius(NocturneRadius.control)
              .accessibilityText('返回详情页')
              .onClick(() => { router.back(); })
            Text(`${this.title} · ${this.playFlag} · ${this.episodeName}`)
              .fontSize(13)
              .fontColor(NocturneColors.foreground)
              .maxLines(1)
              .textOverflow({ overflow: TextOverflow.Ellipsis })
              .layoutWeight(1)
              .margin({ left: 10 })
          }
          .width('100%')

          // HIG-46 + HIG-88: Interactive seek slider + MM:SS / HH:MM:SS timestamps
          Row({ space: NocturneSpacing.sm }) {
            Text(formatDurationMs(this.isSeeking ? this.seekPreviewMs : this.positionMs, true))
              .fontSize(11)
              .fontColor(NocturneColors.accentForeground)
            Slider({
              value: this.isSeeking ? this.seekPreviewMs : this.positionMs,
              min: 0,
              max: this.durationMs > 0 ? this.durationMs : 1,
              style: SliderStyle.OutSet,
            })
              .layoutWeight(1)
              .enabled(this.isPrepared && this.durationMs > 0 && !this.isSwitching)
              .selectedColor(NocturneColors.primary)
              .trackColor(NocturneColors.border)
              .blockColor(NocturneColors.foreground)
              .onChange((val: number, mode: SliderChangeMode) => {
                if (mode === SliderChangeMode.Begin || mode === SliderChangeMode.Moving) {
                  this.isSeeking = true;
                  this.seekPreviewMs = val;
                } else {
                  this.isSeeking = false;
                  this.seekToMs(val);
                }
              })
            Text(formatDurationMs(this.durationMs, false))
              .fontSize(11)
              .fontColor(NocturneColors.mutedForeground)
          }
          .width('100%')
          .alignItems(VerticalAlign.Center)

          // Primary playback controls row (separated from play sources per HIG-51)
          Row({ space: NocturneSpacing.sm }) {
            Button(this.isPlaying ? '暂停' : '播放')
              .height(40)
              .enabled(this.isPrepared && !this.isSwitching && this.playerError.length === 0)
              .backgroundColor(
                this.isPrepared && !this.isSwitching ? NocturneColors.primary : NocturneColors.secondary
              )
              .fontColor(
                this.isPrepared && !this.isSwitching ? NocturneColors.primaryForeground : NocturneColors.mutedForeground
              )
              .borderRadius(NocturneRadius.control)
              .accessibilityText(this.isPlaying ? '暂停播放' : '继续播放')
              .onClick(() => { this.togglePlay(); })
            Button('-10s')
              .fontSize(12)
              .height(40)
              .enabled(this.isPrepared && !this.isSwitching)
              .backgroundColor(NocturneColors.secondary)
              .fontColor(NocturneColors.foreground)
              .borderRadius(NocturneRadius.control)
              .accessibilityText('快退 10 秒')
              .onClick(() => { this.seekByMs(-10000); })
            Button('+30s')
              .fontSize(12)
              .height(40)
              .enabled(this.isPrepared && !this.isSwitching)
              .backgroundColor(NocturneColors.secondary)
              .fontColor(NocturneColors.foreground)
              .borderRadius(NocturneRadius.control)
              .accessibilityText('快进 30 秒')
              .onClick(() => { this.seekByMs(30000); })
            Blank()
            if (this.positionMs > 5000) {
              Button('从头播放')
                .fontSize(12)
                .height(40)
                .enabled(this.isPrepared && !this.isSwitching)
                .backgroundColor(NocturneColors.secondary)
                .fontColor(NocturneColors.foreground)
                .borderRadius(NocturneRadius.control)
                .onClick(() => {
                  const actual = this.seekToMs(0);
                  if (actual !== null) {
                    this.showNotice('已从头开始播放');
                  }
                })
            }
          }
          .width('100%')
          .alignItems(VerticalAlign.Center)

          // HIG-51: Dedicated horizontal scrollable play sources row
          if (this.playSources.length > 1) {
            Scroll() {
              Row({ space: NocturneSpacing.sm }) {
                ForEach(
                  this.playSources,
                  (src: PlaySource) => {
                    Button(src.flag)
                      .fontSize(11)
                      .height(36)
                      .enabled(!this.isSwitching)
                      .backgroundColor(src.flag === this.playFlag ? NocturneColors.primary : NocturneColors.secondary)
                      .fontColor(src.flag === this.playFlag ? NocturneColors.primaryForeground : NocturneColors.foreground)
                      .borderRadius(NocturneRadius.pill)
                      .accessibilityText(`${src.flag}${src.flag === this.playFlag ? '，当前线路' : ''}`)
                      .onClick(() => { this.switchSource(src.flag); })
                  },
                  (src: PlaySource) => src.flag
                )
              }
            }
            .scrollable(ScrollDirection.Horizontal)
            .scrollBar(BarState.Off)
            .width('100%')
          }
        }
        .width('94%')
        .margin({ bottom: 16 })
        .padding(NocturneSpacing.md)
        .backgroundColor(NocturneColors.dockGlass)
        .backdropBlur(20)
        .border({ width: 1, color: NocturneColors.rimBorder })
        .borderRadius(NocturneRadius.card)
      }
    }
    .width('100%')
    .height('100%')
    .backgroundColor('#000000')
  }
}
