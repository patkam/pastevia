import { webPairingFor } from "./platform";

it("offers web pairing on desktop builds only", () => {
  expect(webPairingFor("android")).toBe(false);
  expect(webPairingFor("ios")).toBe(false);
  expect(webPairingFor("windows")).toBe(true);
  expect(webPairingFor("macos")).toBe(true);
  expect(webPairingFor("linux")).toBe(true);
  expect(webPairingFor(undefined)).toBe(true);
});
