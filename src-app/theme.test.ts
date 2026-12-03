import { act, renderHook } from "@testing-library/react";
import { readTheme, useTheme } from "./theme";

const root = document.documentElement;

function stubMedia(matches: boolean) {
  const listeners = new Set<() => void>();
  const media = {
    matches,
    addEventListener: (_: string, f: () => void) => listeners.add(f),
    removeEventListener: (_: string, f: () => void) => listeners.delete(f),
  };
  vi.stubGlobal("matchMedia", () => media);
  return {
    listeners,
    flip(next: boolean) {
      media.matches = next;
      for (const f of listeners) f();
    },
  };
}

beforeEach(() => {
  localStorage.clear();
  root.className = "";
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("reads a saved theme and ignores anything else", () => {
  expect(readTheme()).toBe("system");
  localStorage.setItem("pastevia.theme", "dark");
  expect(readTheme()).toBe("dark");
  localStorage.setItem("pastevia.theme", "neon");
  expect(readTheme()).toBe("system");
});

it("falls back to system when storage cannot be read", () => {
  vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
    throw new Error("blocked");
  });
  expect(readTheme()).toBe("system");
});

it("applies and saves light and dark", () => {
  stubMedia(true);
  const { result } = renderHook(() => useTheme());
  act(() => result.current[1]("dark"));
  expect(root).toHaveClass("dark");
  expect(localStorage.getItem("pastevia.theme")).toBe("dark");
  act(() => result.current[1]("light"));
  expect(root).not.toHaveClass("dark");
  expect(result.current[0]).toBe("light");
});

it("follows the system while set to system and stops when left", () => {
  const media = stubMedia(false);
  const { result, unmount } = renderHook(() => useTheme());
  expect(root).not.toHaveClass("dark");
  act(() => media.flip(true));
  expect(root).toHaveClass("dark");
  act(() => result.current[1]("light"));
  expect(media.listeners.size).toBe(0);
  act(() => result.current[1]("system"));
  expect(media.listeners.size).toBe(1);
  unmount();
  expect(media.listeners.size).toBe(0);
});

it("treats a missing matchMedia as light", () => {
  vi.stubGlobal("matchMedia", undefined);
  renderHook(() => useTheme());
  expect(root).not.toHaveClass("dark");
});

it("still switches when storage cannot be written", () => {
  stubMedia(false);
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
    throw new Error("full");
  });
  const { result } = renderHook(() => useTheme());
  act(() => result.current[1]("dark"));
  expect(root).toHaveClass("dark");
});
