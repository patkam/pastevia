export function webPairingFor(platform: string | undefined): boolean {
  return platform !== "android" && platform !== "ios";
}

export function richTextFor(platform: string | undefined): boolean {
  return platform === undefined || platform === "windows";
}
