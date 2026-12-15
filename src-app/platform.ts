export function webPairingFor(platform: string | undefined): boolean {
  return platform !== "android" && platform !== "ios";
}
