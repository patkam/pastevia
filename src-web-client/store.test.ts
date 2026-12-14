import { IDBFactory } from "fake-indexeddb";
import { beforeEach, expect, it, vi } from "vitest";
import { openStore } from "./store";

beforeEach(() => {
  vi.stubGlobal("indexedDB", new IDBFactory());
});

it("forget_keeps_used_codes", async () => {
  const s = await openStore();
  await s.setIdentity(new Uint8Array([9, 8]));
  await s.addPin({ id: "cd".repeat(32), name: "Home PC" });
  await s.markCodeUsed("hash-1");
  expect(await s.identity()).toEqual(new Uint8Array([9, 8]));
  expect(await s.pins()).toEqual([{ id: "cd".repeat(32), name: "Home PC" }]);
  await s.forget();
  const again = await openStore();
  expect(await again.identity()).toBeUndefined();
  expect(await again.pins()).toEqual([]);
  expect(await again.codeUsed("hash-1")).toBe(true);
  expect(await again.codeUsed("hash-2")).toBe(false);
});

it("replacing a pin keeps one entry per id", async () => {
  const s = await openStore();
  await s.addPin({ id: "cd".repeat(32), name: "Old" });
  await s.addPin({ id: "cd".repeat(32), name: "New" });
  expect(await s.pins()).toEqual([{ id: "cd".repeat(32), name: "New" }]);
});

it("a database that cannot open is an error", async () => {
  const newer = indexedDB.open("pastevia-web", 2);
  await new Promise((ok) => {
    newer.onsuccess = ok;
  });
  newer.result.close();
  await expect(openStore()).rejects.toBeTruthy();
});
