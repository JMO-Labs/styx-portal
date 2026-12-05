/** Styx identity (DESIGN.md). globals.css must use exactly these values. */
export const TOKENS = {
  light: { background: "#FAFAF9", foreground: "#0C0C0B", card: "#FFFFFF", muted: "#F1F0EC",
    mutedForeground: "#6F6F6A", border: "#E7E6E1", primary: "#1F5F8B", primaryForeground: "#FFFFFF",
    destructive: "#B42318", success: "#16A34A", successForeground: "#15803D",
    warningForeground: "#A15C07", ring: "#1F5F8B" },
  dark: { background: "#0E0E0D", foreground: "#ECECE7", card: "#161615", muted: "#1E1E1C",
    mutedForeground: "#9A9A92", border: "#262624", primary: "#6AA3D3", primaryForeground: "#0C0C0B",
    destructive: "#F08A7E", success: "#22C55E", successForeground: "#4ADE80",
    warningForeground: "#FBBF24", ring: "#6AA3D3" },
} as const;

/** [fg, bg, label] pairs that carry text. */
export const TEXT_PAIRS: [string, string, string][] = [
  [TOKENS.light.foreground, TOKENS.light.background, "light body"],
  [TOKENS.light.mutedForeground, TOKENS.light.background, "light muted"],
  [TOKENS.light.mutedForeground, TOKENS.light.card, "light muted on card"],
  [TOKENS.light.primaryForeground, TOKENS.light.primary, "light button"],
  [TOKENS.light.primary, TOKENS.light.background, "light link"],
  [TOKENS.light.destructive, TOKENS.light.background, "light danger"],
  [TOKENS.light.successForeground, TOKENS.light.background, "light ok text"],
  [TOKENS.light.warningForeground, TOKENS.light.card, "light warning text on card"],
  [TOKENS.light.warningForeground, TOKENS.light.background, "light warning text"],
  [TOKENS.dark.warningForeground, TOKENS.dark.card, "dark warning text on card"],
  [TOKENS.dark.warningForeground, TOKENS.dark.background, "dark warning text"],
  [TOKENS.dark.foreground, TOKENS.dark.background, "dark body"],
  [TOKENS.dark.mutedForeground, TOKENS.dark.card, "dark muted on card"],
  [TOKENS.dark.primaryForeground, TOKENS.dark.primary, "dark button"],
  [TOKENS.dark.primary, TOKENS.dark.background, "dark primary text"],
  [TOKENS.dark.ring, TOKENS.dark.background, "dark link"],
  [TOKENS.dark.destructive, TOKENS.dark.background, "dark danger"],
  [TOKENS.dark.successForeground, TOKENS.dark.background, "dark ok text"],
];

const lum = (hex: string) => {
  const c = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255)
    .map((x) => (x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0]! + 0.7152 * c[1]! + 0.0722 * c[2]!;
};
export const contrast = (a: string, b: string) => {
  const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p);
  return (x! + 0.05) / (y! + 0.05);
};
