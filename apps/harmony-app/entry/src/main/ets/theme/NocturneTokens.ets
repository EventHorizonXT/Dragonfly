/**
 * Nocturne Cinema shared design tokens for HarmonyOS Next ArkUI thin shell.
 * Aligned 1:1 with apps/nsh-app/theme.json (dark palette) and apps/nsh-app/src/design/tokens.rs (HIG-87).
 */
export class NocturneColors {
  static readonly background: string = '#080A0F';
  static readonly foreground: string = '#F3F6FC';
  static readonly card: string = '#10141E';
  static readonly cardForeground: string = '#F3F6FC';
  static readonly surfaceElevated: string = '#182032';
  static readonly secondary: string = '#161C2A';
  static readonly muted: string = '#121723';
  static readonly mutedForeground: string = '#8E9BB2';
  static readonly border: string = '#222A3B';
  static readonly primary: string = '#4A9EFF';
  static readonly primaryForeground: string = '#06111E';
  static readonly accent: string = '#142238';
  static readonly accentForeground: string = '#7CC0FF';
  static readonly signalLive: string = '#F0545C';
  static readonly signalSuccess: string = '#38D9C0';
  static readonly signalWarning: string = '#F5B841';
  static readonly signalInfo: string = '#4A9EFF';
  static readonly dockGlass: string = 'rgba(16, 20, 30, 0.84)';
  static readonly rimBorder: string = 'rgba(255, 255, 255, 0.14)';
}

export class NocturneRadius {
  static readonly modal: number = 24;
  static readonly dock: number = 20;
  static readonly card: number = 16;
  static readonly control: number = 12;
  static readonly badge: number = 8;
  static readonly pill: number = 999;
}

export class NocturneSpacing {
  static readonly xs: number = 4;
  static readonly sm: number = 8;
  static readonly md: number = 12;
  static readonly lg: number = 16;
  static readonly xl: number = 20;
  static readonly xxl: number = 24;
}
