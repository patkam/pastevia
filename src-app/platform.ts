export function webPairingFor(platform: string | undefined): boolean {
  return platform !== "android" && platform !== "ios";
}

export function autoSendFor(platform: string | undefined): boolean {
  return platform !== "ios";
}

export function windowsFor(platform: string | undefined): boolean {
  return platform === undefined || platform === "windows";
}
