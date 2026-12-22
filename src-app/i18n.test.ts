import { explain, MESSAGES, systemLang } from "./i18n";

const { th, en } = MESSAGES;

it("picks Thai only for a Thai locale", () => {
  expect(systemLang("th-TH")).toBe("th");
  expect(systemLang("TH")).toBe("th");
  expect(systemLang("en-US")).toBe("en");
  expect(systemLang("ja-JP")).toBe("en");
});

it("has the same keys in both languages", () => {
  expect(Object.keys(en).sort()).toEqual(Object.keys(th).sort());
  for (const map of ["errors", "pairErrors", "pairFailures"] as const) {
    expect(Object.keys(en[map]).sort()).toEqual(Object.keys(th[map]).sort());
  }
});

it("puts the argument into every message that takes one", () => {
  for (const m of [th, en]) {
    for (const f of [
      m.pairWith,
      m.pairedWith,
      m.sendTo,
      m.copyFrom,
      m.sendImageTo,
      m.sendRichTo,
      m.sendFileTo,
      m.saveFile,
      m.savedFile,
      m.deleteFile,
      m.imageFrom,
      m.copyImageFrom,
      m.deleteImageFrom,
    ]) {
      expect(f("PC-9")).toContain("PC-9");
    }
  }
});

it("explains a known code and falls back for an unknown one", () => {
  expect(explain(en, { code: "invalid address", fallback: "sendFailed" })).toBe(
    "Invalid IP address",
  );
  expect(explain(en, { code: "???", fallback: "sendFailed" })).toBe(
    "Send failed",
  );
  expect(
    explain(
      th,
      { code: "pairing already running", fallback: "pairFailed" },
      th.pairErrors,
    ),
  ).toBe("กำลังจับคู่อยู่");
});

it("explains every image error in English", () => {
  const codes = [
    "image exceeds 10 MiB",
    "device has no room for the image",
    "unsupported image",
    "device does not support images",
    "images not supported on this device",
    "clipboard has no image",
  ];
  for (const code of codes) {
    expect(en.errors[code]).toBeTruthy();
    expect(th.errors[code]).toBeTruthy();
  }
  expect(en.sendImageTo("PC-2")).toBe("Image: send from clipboard to PC-2");
});

it("starts each English send button's name with its visible text", () => {
  for (const [shown, name] of [
    [en.sendImage, en.sendImageTo("PC-2")],
    [en.sendRich, en.sendRichTo("PC-2")],
    [en.sendFile, en.sendFileTo("PC-2")],
    [en.send, en.sendTo("PC-2")],
  ]) {
    expect(name.startsWith(shown)).toBe(true);
  }
});

it("counts hidden lines in English", () => {
  expect(en.showMore(1)).toBe("Show 1 more line");
  expect(en.showMore(3)).toBe("Show 3 more lines");
});

it("explains every file error in both languages", () => {
  const codes = [
    "clipboard has no file",
    "only one file can be sent",
    "file exceeds 25 MiB",
    "file cannot be read",
    "files not supported on this device",
    "files are not sent to a web browser",
    "device has no room for the file",
    "device does not support files",
    "file refused",
    "sending took too long",
    "a save dialog is already open",
    "file cannot be saved there",
    "a file with the safe name already exists",
  ];
  for (const m of [th, en]) {
    for (const code of codes) {
      expect(m.errors[code], code).toBeTruthy();
    }
  }
});
