import common from '@ohos.app.ability.common';
import wantAgent from '@ohos.app.ability.wantAgent';
import backgroundTaskManager from '@ohos.resourceschedule.backgroundTaskManager';
import avSession from '@ohos.multimedia.avsession';
import pipWindow from '@ohos.PiPWindow';
import window from '@ohos.window';

export interface SystemControls {
  play: () => void;
  pause: () => void;
  step: (delta: number) => void;
  skip: (delta: number) => void;
  seek: (target: number) => void;
  notice: (message: string) => void;
  pip: (active: boolean, restored: boolean) => void;
}

// These resources belong to the page, not the current episode. A late create must also be torn down.
export class PlaybackSystem {
  private context: common.UIAbilityContext;
  private controls: SystemControls;
  private closed: boolean = false;
  private session: avSession.AVSession | null = null;
  private metadata: avSession.AVMetadata | null = null;
  private status: avSession.AVPlaybackState | null = null;
  private publishing: boolean = false;
  private pendingMetadata: boolean = false;
  private pendingStatus: boolean = false;
  private playing: boolean = false;
  private pip: pipWindow.PiPController | null = null;
  private openingPip: boolean = false;
  private pipSeq: number = 0;
  private wanted: boolean = false;
  private running: boolean = false;
  private static tasks: Promise<void> = Promise.resolve();
  private static rotations: Promise<void> = Promise.resolve();
  private rotated: boolean = false;

  constructor(context: common.UIAbilityContext, controls: SystemControls) {
    this.context = context;
    this.controls = controls;
  }

  async connect(): Promise<void> {
    try {
      const session = await avSession.createAVSession(this.context, 'Dragonfly', 'video');
      if (this.closed) {
        await session.destroy();
        return;
      }
      this.session = session;
      session.on('play', (): void => { if (!this.closed) this.controls.play(); });
      session.on('pause', (): void => { if (!this.closed) this.controls.pause(); });
      session.on('stop', (): void => { if (!this.closed) this.controls.pause(); });
      session.on('fastForward', (): void => { if (!this.closed) this.controls.skip(10000); });
      session.on('rewind', (): void => { if (!this.closed) this.controls.skip(-10000); });
      session.on('seek', (time: number): void => { if (!this.closed) this.controls.seek(time); });
      session.on('playNext', (): void => { if (!this.closed) this.controls.step(1); });
      session.on('playPrevious', (): void => { if (!this.closed) this.controls.step(-1); });
      await session.activate();
      if (!this.closed) await this.publish(true);
    } catch {
      if (!this.closed) this.controls.notice('系统媒体控制暂不可用，仍可使用播放面板');
    }
  }

  update(id: string, title: string, episode: string, duration: number, position: number,
    speed: number, playing: boolean, completed: boolean, error: boolean, buffering: boolean): void {
    if (this.closed) return;
    const changed = this.metadata === null || this.metadata.assetId !== id || this.metadata.duration !== duration;
    this.metadata = { assetId: id, title: title, artist: episode, duration: duration };
    this.playing = playing;
    this.updatePip();
    try {
      const state = error ? avSession.PlaybackState.PLAYBACK_STATE_ERROR :
        completed ? avSession.PlaybackState.PLAYBACK_STATE_COMPLETED :
        buffering ? avSession.PlaybackState.PLAYBACK_STATE_BUFFERING :
        playing ? avSession.PlaybackState.PLAYBACK_STATE_PLAY : avSession.PlaybackState.PLAYBACK_STATE_PAUSE;
      this.status = { state: state, speed: speed, position: { elapsedTime: position, updateTime: Date.now() } };
      this.publish(changed);
    } catch {}
  }

  private async publish(changed: boolean): Promise<void> {
    const session = this.session;
    if (!session || this.closed) return;
    this.pendingMetadata = this.pendingMetadata || changed;
    this.pendingStatus = true;
    if (this.publishing) return;
    this.publishing = true;
    while (!this.closed && this.pendingStatus) {
      this.pendingStatus = false;
      if (this.pendingMetadata && this.metadata) {
        this.pendingMetadata = false;
        try { await session.setAVMetadata(this.metadata); } catch {}
      }
      if (!this.closed && !this.pendingMetadata && this.status) {
        try { await session.setAVPlaybackState(this.status); } catch {}
      }
    }
    this.publishing = false;
  }

  // start/stop operate on the whole ability. Serialize even across rapid page re-entry.
  background(enabled: boolean): void {
    if (this.wanted === enabled) return;
    this.wanted = enabled;
    PlaybackSystem.tasks = PlaybackSystem.tasks.then((): Promise<void> => this.syncTask());
  }

  private async syncTask(): Promise<void> {
    try {
      if (this.wanted && !this.closed && !this.running) {
        const info: wantAgent.WantAgentInfo = {
          wants: [{ bundleName: this.context.abilityInfo.bundleName, abilityName: this.context.abilityInfo.name }],
          operationType: wantAgent.OperationType.START_ABILITY,
          requestCode: 1,
          wantAgentFlags: [wantAgent.WantAgentFlags.UPDATE_PRESENT_FLAG]
        };
        const agent = await wantAgent.getWantAgent(info);
        if (!this.wanted || this.closed) return;
        await backgroundTaskManager.startBackgroundRunning(this.context,
          backgroundTaskManager.BackgroundMode.AUDIO_PLAYBACK, agent);
        this.running = true;
      }
      if (this.running && (!this.wanted || this.closed)) {
        await backgroundTaskManager.stopBackgroundRunning(this.context);
        this.running = false;
      }
    } catch {
      if (!this.closed) this.controls.notice('系统未能更新后台任务，锁屏播放可能中断');
    }
  }

  private updatePip(): void {
    try {
      if (this.pip) this.pip.updatePiPControlStatus(pipWindow.PiPControlType.VIDEO_PLAY_PAUSE,
        this.playing ? pipWindow.PiPControlStatus.PLAY : pipWindow.PiPControlStatus.PAUSE);
    } catch {}
  }

  async startPip(surface: XComponentController): Promise<void> {
    if (this.closed || this.openingPip || this.pip) return;
    const seq = ++this.pipSeq;
    try {
      if (!pipWindow.isPiPEnabled()) {
        this.controls.notice('此设备不支持画中画或未开启画中画权限');
        return;
      }
      this.openingPip = true;
      this.controls.pip(true, false);
      const config: pipWindow.PiPConfiguration = {
        context: this.context,
        componentController: surface,
        templateType: pipWindow.PiPTemplateType.VIDEO_PLAY,
        controlGroups: [pipWindow.VideoPlayControlGroup.VIDEO_PREVIOUS_NEXT,
          pipWindow.VideoPlayControlGroup.FAST_FORWARD_BACKWARD]
      };
      const controller = await pipWindow.create(config);
      if (seq !== this.pipSeq || this.closed) return;
      this.openingPip = false;
      this.pip = controller;
      let restoring = false;
      controller.on('stateChange', (state: pipWindow.PiPState): void => {
        if (seq !== this.pipSeq || this.closed) return;
        if (state === pipWindow.PiPState.STARTED || state === pipWindow.PiPState.ABOUT_TO_START) {
          this.controls.pip(true, false);
          this.updatePip();
        } else if (state === pipWindow.PiPState.ABOUT_TO_RESTORE) {
          restoring = true;
        } else if (state === pipWindow.PiPState.ABOUT_TO_STOP) {
          // Continue until STOPPED to avoid pausing during an expansion.
          this.updatePip();
        } else if (state === pipWindow.PiPState.STOPPED || state === pipWindow.PiPState.ERROR) {
          if (state === pipWindow.PiPState.ERROR) this.controls.notice('画中画已中断');
          this.stopPip(restoring, state === pipWindow.PiPState.STOPPED);
        }
      });
      controller.on('controlPanelActionEvent', (event: pipWindow.PiPActionEventType, status?: number): void => {
        if (seq !== this.pipSeq || this.closed) return;
        if (event === 'playbackStateChanged') {
          if (status === 1 || (status === undefined && !this.playing)) this.controls.play();
          else this.controls.pause();
        } else if (event === 'fastForward') this.controls.skip(10000);
        else if (event === 'fastBackward') this.controls.skip(-10000);
        else if (event === 'nextVideo') this.controls.step(1);
        else if (event === 'previousVideo') this.controls.step(-1);
      });
      await controller.startPiP();
      if (this.closed || seq !== this.pipSeq) {
        try { await controller.stopPiP(); } catch {}
      }
    } catch {
      if (!this.closed && seq === this.pipSeq) {
        this.stopPip(true);
        this.controls.notice('画中画不可用，请检查设备支持和权限');
      }
    }
  }

  async stopPip(restored: boolean = false, stopped: boolean = false): Promise<void> {
    if (!this.pip && !this.openingPip) return;
    this.pipSeq++;
    this.openingPip = false;
    const pip = this.pip;
    this.pip = null;
    if (!this.closed) this.controls.pip(false, restored);
    if (!pip) return;
    try { pip.off('stateChange'); } catch {}
    try { pip.off('controlPanelActionEvent'); } catch {}
    if (!stopped) {
      try { await pip.stopPiP(); } catch {}
    }
  }

  orientation(landscape: boolean): void {
    this.rotated = true;
    PlaybackSystem.rotations = PlaybackSystem.rotations.then((): Promise<void> => this.applyOrientation(landscape));
  }

  private async applyOrientation(landscape?: boolean): Promise<void> {
    try {
      const win = await window.getLastWindow(this.context);
      const direction = landscape === undefined ? window.Orientation.UNSPECIFIED :
        (landscape ? window.Orientation.LANDSCAPE : window.Orientation.PORTRAIT);
      await win.setPreferredOrientation(direction);
      if (direction === window.Orientation.LANDSCAPE) await win.setWindowSystemBarEnable([]);
      else await win.setWindowSystemBarEnable(['status', 'navigation']);
    } catch {
      if (!this.closed) this.controls.notice('系统暂不支持切换方向');
    }
  }

  async close(): Promise<void> {
    this.closed = true;
    this.background(false);
    if (this.running) PlaybackSystem.tasks = PlaybackSystem.tasks.then((): Promise<void> => this.syncTask());
    if (this.rotated) {
      PlaybackSystem.rotations = PlaybackSystem.rotations.then((): Promise<void> => this.applyOrientation());
    }
    this.stopPip();
    const session = this.session;
    this.session = null;
    if (session) {
      try { await session.deactivate(); } catch {}
      try { await session.destroy(); } catch {}
    }
  }
}
