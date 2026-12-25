import {
  autoSendFor,
  updateNoticeFor,
  webPairingFor,
  windowsFor,
} from "./platform";

it("offers web pairing on desktop builds only", () => {
  expect(webPairingFor("android")).toBe(false);
  expect(webPairingFor("ios")).toBe(false);
  expect(webPairingFor("windows")).toBe(true);
  expect(webPairingFor("macos")).toBe(true);
  expect(webPairingFor("linux")).toBe(true);
  expect(webPairingFor(undefined)).toBe(true);
});

it("sends the clipboard by itself everywhere but iOS", () => {
  expect(autoSendFor("ios")).toBe(false);
  for (const other of ["windows", "macos", "linux", "android", undefined]) {
    expect(autoSendFor(other)).toBe(true);
  }
});

it("offers formatted text and files on Windows only", () => {
  expect(windowsFor("windows")).toBe(true);
  expect(windowsFor(undefined)).toBe(true);
  for (const other of ["macos", "linux", "android", "ios"]) {
    expect(windowsFor(other)).toBe(false);
  }
});

it("tells about new versions on Android only", () => {
  expect(updateNoticeFor("android")).toBe(true);
  for (const other of ["windows", "macos", "linux", "ios", undefined]) {
    expect(updateNoticeFor(other)).toBe(false);
  }
});
