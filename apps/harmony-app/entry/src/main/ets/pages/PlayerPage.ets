import media from '@ohos.multimedia.media';
import router from '@ohos.router';
import { OmniBoxBridge, PlaySource } from '../bridge/OmniBoxBridge';
import { NocturneColors, NocturneRadius, NocturneSpacing } from '../theme/NocturneTokens';

interface PlayerRouteParams {
  siteKey: string;
  vodId: string;
  title: string;
  playFlag: string;
  episodeIndex: number;
  episodeName: string;
  streamUrl: string;
  headersJson?: string;
  playSourcesJson?: string;
}

const SAVE_THROTTLE_MS = 5000;

@Entry
@Component
struct PlayerPage {
  private xComponentController: XComponentController = new XComponentController();
  private avPlayer: media.AVPlayer | null = null;
  private surfaceId: string = '';
  private lastSavedAt: number = 0;
  private streamHeaders: Record<string, string> = {};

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
  @State playSources: PlaySource[] = [];

  aboutToAppear(): void {
    const params = router.getParams() as PlayerRouteParams | undefined;
    if (params) {
      this.siteKey = params.siteKey;
      this.vodId = params.vodId;
      this.title = params.title;
      this.playFlag = params.playFlag;
      this.episodeIndex = params.episodeIndex;
      this.episodeName = params.episodeName;
      this.streamUrl = params.streamUrl;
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
    }
  }

  aboutToDisappear(): void {
    this.persistProgress(true);
    this.releasePlayer();
  }

  private async initAvPlayer(): Promise<void> {
    if (!this.streamUrl || !this.surfaceId) {
      return;
    }
    await this.releasePlayer();
    const player = await media.createAVPlayer();
    this.avPlayer = player;

    player.on('stateChange', async (state: media.AVPlayerState) => {
      if (state === 'initialized') {
        player.surfaceId = this.surfaceId;
        await player.prepare();
      } else if (state === 'prepared') {
        this.durationMs = player.duration;
        if (this.positionMs > 0) {
          player.seek(this.positionMs);
        }
        await player.play();
        this.isPlaying = true;
      } else if (state === 'paused') {
        this.isPlaying = false;
        this.persistProgress(true);
      } else if (state === 'completed') {
        this.isPlaying = false;
        this.persistProgress(true);
      }
    });

    player.on('timeUpdate', (timeMs: number) => {
      this.positionMs = timeMs;
      this.persistProgress(false);
    });

    if (Object.keys(this.streamHeaders).length > 0) {
      const mediaSource = media.createMediaSourceWithUrl(this.streamUrl, this.streamHeaders);
      await player.setMediaSource(mediaSource);
    } else {
      player.url = this.streamUrl;
    }
  }

  private async persistProgress(force: boolean): Promise<void> {
    const now = Date.now();
    if (!force && now - this.lastSavedAt < SAVE_THROTTLE_MS) {
      return;
    }
    this.lastSavedAt = now;
    if (!this.siteKey || !this.vodId) {
      return;
    }
    try {
      await OmniBoxBridge.saveHistory({
        id: `${this.siteKey}::${this.vodId}`,
        site_key: this.siteKey,
        vod_id: this.vodId,
        title: this.title,
        poster: null,
        play_flag: this.playFlag,
        episode_index: this.episodeIndex,
        episode_name: this.episodeName,
        position_ms: Math.max(0, Math.floor(this.positionMs)),
        duration_ms: Math.max(0, Math.floor(this.durationMs)),
        intro_skip_ms: 0,
        outro_skip_ms: 0,
        updated_at: Math.floor(now / 1000),
      });
    } catch {
      // Logged inside Rust RollingLogStore
    }
  }

  private async togglePlay(): Promise<void> {
    if (!this.avPlayer) {
      return;
    }
    if (this.isPlaying) {
      await this.avPlayer.pause();
    } else {
      await this.avPlayer.play();
      this.isPlaying = true;
    }
  }

  private async switchSource(targetFlag: string): Promise<void> {
    const source = this.playSources.find((s) => s.flag === targetFlag);
    const episode = source?.episodes[this.episodeIndex] ?? source?.episodes[0];
    if (!source || !episode) {
      return;
    }
    const resumePos = this.positionMs;
    const resolved = await OmniBoxBridge.resolvePlay(this.siteKey, targetFlag, episode.url);
    this.playFlag = targetFlag;
    this.episodeName = episode.name;
    this.streamUrl = resolved.url;
    this.streamHeaders = resolved.headers ?? {};
    this.positionMs = resumePos;
    await this.initAvPlayer();
  }

  private async releasePlayer(): Promise<void> {
    if (this.avPlayer) {
      try {
        await this.avPlayer.release();
      } catch {
        // Ignore release race
      }
      this.avPlayer = null;
    }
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

      // Floating Liquid Glass HUD Controls
      Column({ space: NocturneSpacing.sm }) {
        Row() {
          Button('← 返回')
            .fontSize(12)
            .backgroundColor(NocturneColors.dockGlass)
            .fontColor(NocturneColors.foreground)
            .borderRadius(NocturneRadius.control)
            .onClick(() => { router.back(); })
          Text(`${this.title} · ${this.playFlag} · ${this.episodeName}`)
            .fontSize(13)
            .fontColor(NocturneColors.foreground)
            .layoutWeight(1)
            .margin({ left: 10 })
        }
        .width('100%')

        Row({ space: NocturneSpacing.sm }) {
          Button(this.isPlaying ? '暂停' : '播放')
            .backgroundColor(NocturneColors.primary)
            .fontColor(NocturneColors.primaryForeground)
            .borderRadius(NocturneRadius.control)
            .onClick(() => { this.togglePlay(); })
          Text(`${Math.floor(this.positionMs / 1000)}s / ${Math.floor(this.durationMs / 1000)}s`)
            .fontSize(12)
            .fontColor(NocturneColors.accentForeground)
          Blank()
          ForEach(this.playSources, (src: PlaySource) => {
            Button(src.flag)
              .fontSize(11)
              .backgroundColor(src.flag === this.playFlag ? NocturneColors.primary : NocturneColors.secondary)
              .fontColor(src.flag === this.playFlag ? NocturneColors.primaryForeground : NocturneColors.foreground)
              .borderRadius(NocturneRadius.pill)
              .onClick(() => { this.switchSource(src.flag); })
          })
        }
        .width('100%')
      }
      .width('94%')
      .margin({ bottom: 16 })
      .padding(NocturneSpacing.md)
      .backgroundColor(NocturneColors.dockGlass)
      .backdropBlur(20)
      .border({ width: 1, color: NocturneColors.rimBorder })
      .borderRadius(NocturneRadius.card)
    }
    .width('100%')
    .height('100%')
    .backgroundColor('#000000')
  }
}
