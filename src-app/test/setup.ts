import "@testing-library/jest-dom/vitest";

Object.defineProperty(navigator, "language", {
  value: "th-TH",
  configurable: true,
});

globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
};
