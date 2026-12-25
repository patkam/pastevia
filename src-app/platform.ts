export function desktopFor(platform: string | undefined): boolean {
  return platform !== "android" && platform !== "ios";
}

export const webPairingFor = desktopFor;

export function autoSendFor(platform: string | undefined): boolean {
  return platform !== "ios";
}

export function updateNoticeFor(platform: string | undefined): boolean {
  return platform === "android";
}

export function windowsFor(platform: string | undefined): boolean {
  return platform === undefined || platform === "windows";
}
