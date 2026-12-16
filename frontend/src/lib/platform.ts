export function detectIsMac(backendPlatform?: string | null): boolean {
  if (backendPlatform === "macos") return true;
  if (backendPlatform === "windows") return false;
  if (typeof navigator !== "undefined") {
    return /Mac|iPhone|iPad/i.test(navigator.platform || navigator.userAgent);
  }
  return false;
}

export function modShortcut(isMac: boolean, key: string): string {
  return isMac ? `⌘${key}` : `Ctrl+${key}`;
}

export function cmdPaletteShortcut(isMac: boolean): string {
  return isMac ? "⌘⇧K" : "Ctrl+Shift+K";
}

export function radialShortcut(isMac: boolean): string {
  return isMac ? "⌥Q" : "Alt+Q";
}
