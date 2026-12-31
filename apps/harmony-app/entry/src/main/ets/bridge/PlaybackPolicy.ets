// No platform imports. The same decisions run in the ArkUI host and in the Node regression suite.
export function doubleTapSeconds(x: number, width: number): number {
  if (width <= 0 || !Number.isFinite(x)) return 0;
  return x < width * 0.3 ? -10 : (x > width * 0.7 ? 10 : 0);
}

export class TapSequence {
  version: number = 0;
  private previous: number = -1;
  private downAt: number = -1;
  private second: boolean = false;

  down(now: number): void {
    this.version++;
    this.downAt = now;
    this.second = this.previous >= 0 && now - this.previous <= 260;
    if (!this.second) this.previous = -1;
  }

  cancel(): void {
    this.version++;
    this.previous = -1;
    this.downAt = -1;
    this.second = false;
  }

  // 0 = consumed by another gesture, 1 = schedule single, 2 = double.
  up(now: number): number {
    if (this.downAt < 0 || now - this.downAt > 260) {
      this.cancel();
      return 0;
    }
    this.downAt = -1;
    if (this.second) {
      const quick = now - this.previous <= 260;
      this.cancel();
      return quick ? 2 : 0;
    }
    this.previous = now;
    return 1;
  }

  consumeSingle(version: number): boolean {
    if (version !== this.version || this.previous < 0 || this.downAt >= 0) return false;
    this.cancel();
    return true;
  }
}

export function validSubtitleUrl(raw: string): boolean {
  const value = raw.trim();
  if (value.length > 8192 || /[\s\u0000-\u001f\\]/.test(value)) return false;
  const match = value.match(/^https?:\/\/(\[[0-9a-f:]+\]|[a-z0-9-]+(?:\.[a-z0-9-]+)*)(?::(\d{1,5}))?(?:[/?#].*)?$/i);
  return match !== null && (!match[2] || (Number(match[2]) > 0 && Number(match[2]) <= 65535));
}

export function validMarkers(duration: number, intro: number, outro: number): boolean {
  return Number.isFinite(duration) && duration > 0 && intro >= 0 && outro >= 0 && intro < duration - outro;
}

export class EpisodePolicy {
  introSkipApplied: boolean = false;
  outroSkipApplied: boolean = false;
  completed: boolean = false;

  start(position: number, duration: number, intro: number, outro: number): number {
    if (this.introSkipApplied || duration <= 0) return position;
    this.introSkipApplied = true;
    return validMarkers(duration, intro, outro) ? Math.max(position, intro) : position;
  }

  finish(natural: boolean, position: number, duration: number, intro: number, outro: number): boolean {
    if (this.completed) return false;
    if (!natural && (this.outroSkipApplied || outro <= 0 || !validMarkers(duration, intro, outro)
      || position < duration - outro)) return false;
    this.outroSkipApplied = true;
    this.completed = true;
    return true;
  }

  rewind(): void {
    this.completed = false;
    this.introSkipApplied = true;
    this.outroSkipApplied = true;
  }
}

export class PlaybackIntent {
  userPaused: boolean = false;
  pausedByLifecycle: boolean = false;
  interruptedByAudio: boolean = false;
  audioDucked: boolean = false;
  visible: boolean = true;

  setVisible(visible: boolean, allowBackground: boolean): boolean {
    this.visible = visible;
    const resume = this.pausedByLifecycle && visible && !this.userPaused && !this.interruptedByAudio;
    this.pausedByLifecycle = !visible && !allowBackground && !this.userPaused;
    return resume;
  }

  pause(): void {
    this.userPaused = true;
    this.interruptedByAudio = false;
    this.pausedByLifecycle = false;
  }

  play(): void {
    this.userPaused = false;
    this.interruptedByAudio = false;
  }

  mayPlay(prepared: boolean, terminal: boolean, background: boolean): boolean {
    return prepared && !terminal && !this.userPaused && !this.interruptedByAudio &&
      !this.pausedByLifecycle && (this.visible || background);
  }

  volume(): number {
    return this.audioDucked ? 0.25 : 1.0;
  }

  resumeAudio(): boolean {
    this.audioDucked = false;
    const resume = this.interruptedByAudio && !this.userPaused;
    this.interruptedByAudio = false;
    return resume;
  }
}

export interface PlayerRouteParams {
  siteKey: string;
  vodId: string;
  title: string;
  playFlag: string;
  episodeIndex: number;
  episodeName: string;
  streamUrl: string;
  resumeMs?: number;
  introSkipMs?: number;
  outroSkipMs?: number;
  subtitlesJson?: string;
  headersJson?: string;
  playSourcesJson?: string;
}

export interface PlaybackSnapshot {
  playFlag: string;
  episodeIndex: number;
  episodeName: string;
  streamUrl: string;
  streamHeaders: Record<string, string>;
  positionMs: number;
  durationMs: number;
}

export class PlaybackJournal {
  committed: PlaybackSnapshot | null = null;
  generation: number = 0;

  record(generation: number, prepared: boolean, value: PlaybackSnapshot): boolean {
    if (!prepared || generation !== this.generation || !value.streamUrl) return false;
    this.committed = value;
    return true;
  }
}

export interface SubtitleCue {
  fromMs: number;
  toMs: number;
  maxEndMs: number;
  text: string;
}

function subtitleTime(value: string): number {
  const match = value.match(/^(?:(\d{1,3}):)?([0-5]?\d):([0-5]\d)[.,](\d{1,3})$/);
  if (!match) return -1;
  return ((Number(match[1] ?? '0') * 60 + Number(match[2])) * 60 + Number(match[3])) * 1000 +
    Number((match[4] + '00').substring(0, 3));
}

// Some AVPlayer versions accept external subtitles only during source configuration.
export function parseSubtitle(raw: string): SubtitleCue[] {
  const cues: SubtitleCue[] = [];
  const lines = raw.replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n').split('\n');
  for (let i = 0; i < lines.length && cues.length < 30000; i++) {
    const range = lines[i].trim().split(/\s*-->\s*/);
    if (range.length !== 2) continue;
    const fromMs = subtitleTime(range[0]);
    const toMs = subtitleTime(range[1].split(/\s+/)[0]);
    if (fromMs < 0 || toMs <= fromMs) continue;
    const text: string[] = [];
    while (i + 1 < lines.length && lines[i + 1].trim().length > 0) {
      i++;
      text.push(lines[i].replace(/<[^<>]{1,128}>/g, '').replace(/&amp;/g, '&').trim());
    }
    if (text.length > 0) {
      cues.push({ fromMs: fromMs, toMs: toMs, text: text.join('\n'), maxEndMs: toMs });
    }
  }
  cues.sort((a: SubtitleCue, b: SubtitleCue): number => a.fromMs - b.fromMs);
  for (let i = 1; i < cues.length; i++) {
    cues[i].maxEndMs = Math.max(cues[i].toMs, cues[i - 1].maxEndMs);
  }
  return cues;
}

export function subtitleAt(cues: SubtitleCue[], position: number): string {
  let low = 0;
  let high = cues.length;
  while (low < high) {
    const mid = Math.floor((low + high) / 2);
    if (cues[mid].fromMs <= position) low = mid + 1;
    else high = mid;
  }
  for (let i = low - 1; i >= 0 && cues[i].maxEndMs > position; i--) {
    if (position < cues[i].toMs) return cues[i].text;
  }
  return '';
}
