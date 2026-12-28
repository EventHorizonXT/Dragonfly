/**
 * Nocturne Cinema shared design tokens for HarmonyOS Next ArkUI thin shell.
 * Aligned 1:1 with apps/nsh-app/theme.json (dark palette) and apps/nsh-app/src/design/tokens.rs (HIG-87).
 */
export const NocturneColors = {
  background: '#080A0F',
  foreground: '#F3F6FC',
  card: '#10141E',
  cardForeground: '#F3F6FC',
  surfaceElevated: '#182032',
  secondary: '#161C2A',
  muted: '#121723',
  mutedForeground: '#8E9BB2',
  border: '#222A3B',
  primary: '#4A9EFF',
  primaryForeground: '#06111E',
  accent: '#142238',
  accentForeground: '#7CC0FF',
  signalLive: '#F0545C',
  signalSuccess: '#38D9C0',
  signalWarning: '#F5B841',
  signalInfo: '#4A9EFF',
  dockGlass: 'rgba(16, 20, 30, 0.84)',
  rimBorder: 'rgba(255, 255, 255, 0.14)',
} as const;

export const NocturneRadius = {
  modal: 24,
  dock: 20,
  card: 16,
  control: 12,
  badge: 8,
  pill: 999,
} as const;

export const NocturneSpacing = {
  xs: 4,
  sm: 8,
  md: 12,
  lg: 16,
  xl: 20,
  xxl: 24,
} as const;
