/**
 * Nocturne Cinema shared design tokens for HarmonyOS Next ArkUI thin shell.
 * Mirrors apps/nsh-app/theme.json and apps/nsh-app/src/design/tokens.rs.
 */
export const NocturneColors = {
  background: '#09090B',
  foreground: '#F2F2F5',
  card: '#121216',
  cardForeground: '#F2F2F5',
  surfaceElevated: '#1E1F26',
  secondary: '#1A1B21',
  muted: '#15161C',
  mutedForeground: '#9A9BAA',
  border: '#242630',
  primary: '#E5A93C',
  primaryForeground: '#0D0B07',
  accent: '#252017',
  accentForeground: '#F4C76B',
  signalLive: '#E5484D',
  signalSuccess: '#30A46C',
  signalWarning: '#F5A623',
  signalInfo: '#3E8EDE',
  dockGlass: 'rgba(18, 18, 22, 0.78)',
  rimBorder: 'rgba(255, 255, 255, 0.14)',
} as const;

export const NocturneRadius = {
  modal: 24,
  dock: 28,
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
