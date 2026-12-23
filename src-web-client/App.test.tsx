import {
  act,
  configure,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { IDBFactory, IDBObjectStore } from "fake-indexeddb";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import App from "./App";
import { strings } from "./i18n";
import { openStore, type Pin } from "./store";
import { clipboard, FakeSocket, fakeWasm, grantLock } from "./test/fakes";
import { loadWasm } from "./wasm";

vi.mock("./wasm", () => ({ loadWasm: vi.fn() }));

configure({ asyncUtilTimeout: 5000 });

const t = strings.th;
const HOME: Pin = { id: "cd".repeat(32), name: "Home PC" };
const CODE = "0123-4567-89AB-CDEF-GHJK-MNPQ";

let fake: ReturnType<typeof fakeWasm>;

beforeEach(() => {
  vi.stubGlobal("indexedDB", new IDBFactory());
  FakeSocket.all = [];
  vi.stubGlobal("WebSocket", FakeSocket);
  grantLock(true);
  fake = fakeWasm();
  vi.mocked(loadWasm).mockResolvedValue(fake.wasm);
  clipboard(undefined);
});

afterEach(() => {
  vi.unstubAllGlobals();
  window.location.hash = "";
});

async function seed(pins: Pin[]) {
  const s = await openStore();
  await s.setIdentity(new Uint8Array([7, 7]));
  for (const p of pins) await s.addPin(p);
}

async function boot(pins: Pin[] = []) {
  if (pins.length > 0) await seed(pins);
  const view = render(<App />);
  await waitFor(() => expect(fake.clients.length).toBeGreaterThan(0));
  const client = fake.clients[fake.clients.length - 1];
  act(() => client.emit({ type: "ready" }));
  return { view, client };
}

it("second_tab_is_inert", async () => {
  grantLock(false);
  const open = vi.spyOn(indexedDB, "open");
  render(<App />);
  expect(await screen.findByText(t.secondTab)).toBeInTheDocument();
  expect(open).not.toHaveBeenCalled();
  expect(FakeSocket.all).toHaveLength(0);
  expect(loadWasm).not.toHaveBeenCalled();
});

it("first_visit_shows_device_id_and_allow_list_hint", async () => {
  await boot();
  expect(fake.wasm.generateIdentity).toHaveBeenCalledTimes(1);
  expect(await (await openStore()).identity()).toEqual(
    new Uint8Array([1, 2, 3]),
  );
  expect(screen.getByText("ab".repeat(32))).toBeInTheDocument();
  expect(screen.getByText(t.allowHint)).toBeInTheDocument();
  expect(FakeSocket.all[0].url).toBe("ws://localhost:3000/v1/ws");
  fake.clients[0].send(new Uint8Array([3]));
  expect(FakeSocket.all[0].sent).toEqual([new Uint8Array([3])]);
  expect(fake.clients[0].origin).toBe("http://localhost:3000");
});

it("pairing_field_has_c21_attributes", async () => {
  await boot();
  const field = screen.getByLabelText(t.pairingCode);
  expect(field).toHaveAttribute("autocomplete", "off");
  expect(field).toHaveAttribute("spellcheck", "false");
  expect(field).toHaveAttribute("autocapitalize", "off");
  expect(field).toHaveAttribute("autocorrect", "off");
  expect(field).not.toHaveAttribute("type", "password");
  expect(document.querySelector("form")).toBeNull();
});

it("url_is_ignored", async () => {
  window.location.hash = CODE;
  await boot();
  expect(screen.getByLabelText(t.pairingCode)).toHaveValue("");
  expect(fake.clients[0].pair).not.toHaveBeenCalled();
});

it("code_hash_is_stored_before_pair", async () => {
  const { client } = await boot();
  let usedAtPair: boolean | undefined;
  client.pair.mockImplementation(async () => {
    usedAtPair = await (await openStore()).codeUsed(`hash-${CODE}`);
    return HOME;
  });
  await userEvent.type(screen.getByLabelText(t.pairingCode), CODE);
  await userEvent.click(screen.getByRole("button", { name: t.pair }));
  await waitFor(() =>
    expect(client.pair).toHaveBeenCalledWith(CODE, t.browserName),
  );
  await waitFor(() => expect(usedAtPair).toBe(true));
});

it("invalid_code_is_refused_without_pairing", async () => {
  const { client } = await boot();
  await userEvent.type(screen.getByLabelText(t.pairingCode), "nope");
  await userEvent.click(screen.getByRole("button", { name: t.pair }));
  expect(
    await screen.findByText(t.errors["check the pairing code"]),
  ).toBeInTheDocument();
  expect(client.pair).not.toHaveBeenCalled();
});

it("used_code_is_refused_after_reload", async () => {
  const first = await boot();
  first.client.pair.mockRejectedValue("pairing failed");
  await userEvent.type(screen.getByLabelText(t.pairingCode), CODE);
  await userEvent.click(screen.getByRole("button", { name: t.pair }));
  await screen.findByText(t.errors["pairing failed"]);
  first.view.unmount();
  fake.clients.length = 0;
  const second = await boot();
  await userEvent.type(screen.getByLabelText(t.pairingCode), CODE);
  await userEvent.click(screen.getByRole("button", { name: t.pair }));
  expect(await screen.findByText(t.codeUsed)).toBeInTheDocument();
  expect(second.client.pair).not.toHaveBeenCalled();
});

it("pairing_failure_stays_until_dismissed", async () => {
  const { client } = await boot();
  client.pair.mockRejectedValue("wrong pairing code or device");
  await userEvent.type(screen.getByLabelText(t.pairingCode), CODE);
  await userEvent.click(screen.getByRole("button", { name: t.pair }));
  const shown = t.errors["wrong pairing code or device"];
  expect(await screen.findByText(shown)).toBeInTheDocument();
  expect(client.pair).toHaveBeenCalledTimes(1);
  act(() => client.emit({ type: "closed" }));
  expect(screen.getByText(shown)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: t.dismiss }));
  expect(screen.queryByText(shown)).toBeNull();
});

it("unknown_pairing_error_shows_the_generic_string", async () => {
  const { client } = await boot();
  client.pair.mockRejectedValue(new Error("boom"));
  await userEvent.type(screen.getByLabelText(t.pairingCode), CODE);
  await userEvent.click(screen.getByRole("button", { name: t.pair }));
  expect(
    await screen.findByText(t.errors["pairing failed"]),
  ).toBeInTheDocument();
});

it("paired_device_is_stored_and_session_restarts", async () => {
  const { client } = await boot();
  await userEvent.type(screen.getByLabelText(t.pairingCode), CODE);
  await userEvent.click(screen.getByRole("button", { name: t.pair }));
  await waitFor(() => expect(fake.clients).toHaveLength(2));
  expect(await (await openStore()).pins()).toEqual([HOME]);
  expect(FakeSocket.all[0].closed).toBe(true);
  expect(FakeSocket.all).toHaveLength(2);
  expect(JSON.parse(fake.clients[1].pins)).toEqual([HOME]);
  expect(client.closed).toHaveBeenCalled();
  expect(screen.getByLabelText(t.pairingCode)).toHaveValue("");
  expect(screen.getByText(t.paired("Home PC"))).toBeInTheDocument();
});

it("dropped_socket_fails_a_running_pairing", async () => {
  const { client } = await boot();
  let reject: (e: unknown) => void = () => {};
  client.pair.mockImplementation(
    () =>
      new Promise((_, no) => {
        reject = no;
      }),
  );
  await userEvent.type(screen.getByLabelText(t.pairingCode), CODE);
  await userEvent.click(screen.getByRole("button", { name: t.pair }));
  await waitFor(() => expect(client.pair).toHaveBeenCalled());
  act(() => FakeSocket.all[0].close());
  expect(client.closed).toHaveBeenCalledTimes(1);
  await act(async () => reject("pairing cancelled"));
  expect(
    await screen.findByText(t.errors["pairing cancelled"]),
  ).toBeInTheDocument();
  expect(client.pair).toHaveBeenCalledTimes(1);
});

it("paste_and_send_uses_read_text", async () => {
  const { client } = await boot([HOME]);
  clipboard({ readText: vi.fn(async () => "สวัสดี") });
  await userEvent.click(
    await screen.findByRole("button", { name: t.pasteSend }),
  );
  await waitFor(() =>
    expect(client.send_text).toHaveBeenCalledWith(HOME.id, "สวัสดี"),
  );
  expect(await screen.findByText(t.sent)).toBeInTheDocument();
});

it("clipboard_denial_falls_back_to_the_text_box", async () => {
  const { client } = await boot([HOME]);
  const denied = Object.assign(new Error("no"), { name: "NotAllowedError" });
  clipboard({ readText: vi.fn(async () => Promise.reject(denied)) });
  await userEvent.click(
    await screen.findByRole("button", { name: t.pasteSend }),
  );
  expect(await screen.findByText(t.clipboardDenied)).toBeInTheDocument();
  expect(screen.getByLabelText(t.typeHere)).toHaveFocus();
  clipboard(undefined);
  screen.getByRole("button", { name: t.pasteSend }).focus();
  await userEvent.click(screen.getByRole("button", { name: t.pasteSend }));
  await waitFor(() => expect(screen.getByLabelText(t.typeHere)).toHaveFocus());
  expect(client.send_text).not.toHaveBeenCalled();
});

it("typed_text_is_sent_to_the_chosen_device", async () => {
  const other: Pin = { id: "ef".repeat(32), name: "Laptop" };
  const { client } = await boot([HOME, other]);
  await userEvent.selectOptions(
    await screen.findByLabelText(t.sendTo),
    other.id,
  );
  await userEvent.type(screen.getByLabelText(t.typeHere), "hello");
  await userEvent.click(screen.getByRole("button", { name: t.send }));
  await waitFor(() =>
    expect(client.send_text).toHaveBeenCalledWith(other.id, "hello"),
  );
});

it("send_error_is_shown_with_a_fixed_string", async () => {
  const { client } = await boot([HOME]);
  client.send_text.mockRejectedValueOnce("device offline");
  await userEvent.type(await screen.findByLabelText(t.typeHere), "x");
  await userEvent.click(screen.getByRole("button", { name: t.send }));
  expect(
    await screen.findByText(t.errors["device offline"]),
  ).toBeInTheDocument();
  client.send_text.mockRejectedValueOnce("???");
  await userEvent.click(screen.getByRole("button", { name: t.send }));
  expect(await screen.findByText(t.errors["send failed"])).toBeInTheDocument();
});

it("oversize_text_is_refused", async () => {
  const { client } = await boot([HOME]);
  const box = await screen.findByLabelText(t.typeHere);
  const ok = "ก".repeat(21845) + "a";
  expect(new TextEncoder().encode(ok).length).toBe(65536);
  await userEvent.click(box);
  await userEvent.paste(`${ok}a`);
  await userEvent.click(screen.getByRole("button", { name: t.send }));
  expect(await screen.findByText(t.tooLarge)).toBeInTheDocument();
  expect(client.send_text).not.toHaveBeenCalled();
  await userEvent.clear(box);
  await userEvent.click(box);
  await userEvent.paste(ok);
  await userEvent.click(screen.getByRole("button", { name: t.send }));
  await waitFor(() =>
    expect(client.send_text).toHaveBeenCalledWith(HOME.id, ok),
  );
});

it("copy_uses_write_text", async () => {
  const { client } = await boot([HOME]);
  const writeText = vi.fn(async () => {});
  clipboard({ writeText });
  act(() =>
    client.emit({
      type: "received",
      from: "Home PC",
      fromId: HOME.id,
      text: "ข้อความ",
    }),
  );
  expect(screen.getByText("ข้อความ")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: t.copy }));
  expect(writeText).toHaveBeenCalledWith("ข้อความ");
  expect(await screen.findByText(t.copied)).toBeInTheDocument();
});

it("copy_failure_selects_the_text", async () => {
  const { client } = await boot([HOME]);
  clipboard({ writeText: vi.fn(async () => Promise.reject(new Error("no"))) });
  act(() =>
    client.emit({
      type: "received",
      from: "Home PC",
      fromId: HOME.id,
      text: "เลือกฉัน",
    }),
  );
  await userEvent.click(screen.getByRole("button", { name: t.copy }));
  expect(await screen.findByText(t.pressCopy)).toBeInTheDocument();
  const box = screen.getByDisplayValue("เลือกฉัน") as HTMLTextAreaElement;
  expect(box).toHaveAttribute("readonly");
  expect(box.selectionStart).toBe(0);
  expect(box.selectionEnd).toBe("เลือกฉัน".length);
});

it("received_text_is_not_stored", async () => {
  const { client } = await boot([HOME]);
  act(() =>
    client.emit({
      type: "received",
      from: "Home PC",
      fromId: HOME.id,
      text: "ลับมาก",
    }),
  );
  await screen.findByText("ลับมาก");
  const db = await new Promise<IDBDatabase>((ok) => {
    const r = indexedDB.open("pastevia-web");
    r.onsuccess = () => ok(r.result);
  });
  expect([...db.objectStoreNames].sort()).toEqual([
    "identity",
    "pins",
    "usedCodes",
  ]);
  for (const name of db.objectStoreNames) {
    const all = await new Promise<unknown[]>((ok) => {
      const r = db.transaction(name).objectStore(name).getAll();
      r.onsuccess = () => ok(r.result);
    });
    expect(
      JSON.stringify(
        all.map((v) => (ArrayBuffer.isView(v) ? [...(v as Uint8Array)] : v)),
      ),
    ).not.toContain("ลับมาก");
  }
  db.close();
  expect(localStorage.length).toBe(0);
});

it("devices_screen_states_the_risk_and_forget_clears_the_browser", async () => {
  await boot([HOME]);
  expect(await screen.findByText(t.risk)).toBeInTheDocument();
  expect(screen.getByRole("listitem")).toHaveTextContent("Home PC");
  await userEvent.click(screen.getByRole("button", { name: t.forget }));
  expect(await screen.findByText(t.forgotten)).toBeInTheDocument();
  const s = await openStore();
  expect(await s.identity()).toBeUndefined();
  expect(await s.pins()).toEqual([]);
  expect(FakeSocket.all[0].closed).toBe(true);
});

it("relay_state_is_shown", async () => {
  const { client } = await boot();
  expect(screen.getByText(t.connected)).toBeInTheDocument();
  act(() => client.emit({ type: "closed" }));
  expect(screen.getByText(t.offline)).toBeInTheDocument();
});

it("english_strings_are_used_outside_thai", async () => {
  Object.defineProperty(navigator, "language", {
    value: "en-US",
    configurable: true,
  });
  try {
    await boot();
    expect(screen.getByText(strings.en.allowHint)).toBeInTheDocument();
  } finally {
    Object.defineProperty(navigator, "language", {
      value: "th-TH",
      configurable: true,
    });
  }
});

it("browser_without_web_locks_is_inert", async () => {
  Object.defineProperty(navigator, "locks", {
    value: undefined,
    configurable: true,
  });
  render(<App />);
  expect(await screen.findByText(t.secondTab)).toBeInTheDocument();
  expect(FakeSocket.all).toHaveLength(0);
});

it("load_failure_is_shown", async () => {
  vi.mocked(loadWasm).mockRejectedValue(new Error("wasm missing"));
  render(<App />);
  expect(await screen.findByText(t.loadFailed)).toBeInTheDocument();
  expect(FakeSocket.all).toHaveLength(0);
});

it("pairing_needs_a_relay_connection", async () => {
  const { client } = await boot();
  act(() => client.emit({ type: "closed" }));
  await userEvent.type(screen.getByLabelText(t.pairingCode), CODE);
  expect(screen.getByRole("button", { name: t.pair })).toBeDisabled();
  expect(await (await openStore()).codeUsed(`hash-${CODE}`)).toBe(false);
  act(() => client.emit({ type: "ready" }));
  expect(screen.getByRole("button", { name: t.pair })).toBeEnabled();
});

it("pairing_string_is_cleared_when_pairing_ends", async () => {
  const { client } = await boot();
  client.pair.mockRejectedValue("pairing timed out");
  await userEvent.type(screen.getByLabelText(t.pairingCode), CODE);
  await userEvent.click(screen.getByRole("button", { name: t.pair }));
  await screen.findByText(t.errors["pairing timed out"]);
  expect(screen.getByLabelText(t.pairingCode)).toHaveValue("");
});

it("a_replaced_session_cannot_mark_the_page_offline", async () => {
  const { client } = await boot();
  await userEvent.type(screen.getByLabelText(t.pairingCode), CODE);
  await userEvent.click(screen.getByRole("button", { name: t.pair }));
  await waitFor(() => expect(fake.clients).toHaveLength(2));
  act(() => fake.clients[1].emit({ type: "ready" }));
  act(() => client.emit({ type: "closed" }));
  expect(screen.getByText(t.connected)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: t.pair })).toBeEnabled();
});

it("forget_failure_is_shown", async () => {
  await boot([HOME]);
  vi.spyOn(IDBObjectStore.prototype, "clear").mockImplementation(() => {
    throw new Error("blocked");
  });
  await userEvent.click(await screen.findByRole("button", { name: t.forget }));
  expect(await screen.findByText(t.loadFailed)).toBeInTheDocument();
  vi.restoreAllMocks();
});

it("declares the language it is shown in", async () => {
  for (const [language, lang] of [
    ["en-GB", "en"],
    ["th-TH", "th"],
  ]) {
    vi.spyOn(navigator, "language", "get").mockReturnValue(language);
    const { view } = await boot();
    expect(document.documentElement.lang).toBe(lang);
    view.unmount();
  }
});
