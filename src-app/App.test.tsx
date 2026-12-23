import { invoke } from "@tauri-apps/api/core";
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import App from "./App";
import { PairedList, PairingPanel, usePairing } from "./Pairing";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const invokeMock = vi.mocked(invoke);

type Handler = (args?: Record<string, unknown>) => unknown;
let handlers: Record<string, Handler>;

beforeEach(() => {
  handlers = {
    list_devices: () => [],
    list_paired: () => [],
    pairing_status: () => ({ state: "idle" }),
    list_incoming: () => [],
    list_images: () => [],
    list_files: () => [],
    auto_sync_state: () => ({ on: false, paused: [] }),
    device_name: () => "PC-1",
    language: () => "th",
    set_language: () => undefined,
    take_shared: () => "",
    history_enabled: () => true,
    history_days: () => 7,
    pairing_qr: () => null,
  };
  invokeMock.mockReset();
  invokeMock.mockImplementation(async (cmd, args) =>
    handlers[cmd]?.(args as Record<string, unknown>),
  );
});

const reject = (msg: string) => () => {
  throw msg;
};

const ID = "0123456789abcdef0123456789abcdef";
const PIN = "ab".repeat(32);

const go = (name: string) =>
  act(async () => {
    fireEvent.click(screen.getByRole("button", { name }));
  });

it("shows the app heading inside the main landmark", () => {
  render(<App />);
  const main = screen.getByRole("main");
  expect(
    within(main).getByRole("heading", { level: 1, name: "Pastevia" }),
  ).toBeInTheDocument();
});

it("lists discovered devices", async () => {
  handlers.list_devices = () => [
    { id: ID, addr: "192.168.1.5:47321", manual: false },
  ];
  render(<App />);
  await go("อุปกรณ์");
  const devices = screen.getByRole("region", { name: "อุปกรณ์ในเครือข่าย" });
  expect(await within(devices).findByText("01234567")).toBeInTheDocument();
  expect(within(devices).getByText("192.168.1.5:47321")).toBeInTheDocument();
});

it("shows a manual entry label", async () => {
  handlers.list_devices = () => [
    { id: "manual-10.0.0.7:5000", addr: "10.0.0.7:5000", manual: true },
  ];
  render(<App />);
  await go("อุปกรณ์");
  expect(await screen.findByText("กรอกเอง")).toBeInTheDocument();
  expect(screen.getByText("10.0.0.7:5000")).toBeInTheDocument();
});

it("shows the empty device state", async () => {
  render(<App />);
  await go("อุปกรณ์");
  expect(await screen.findByText("ยังไม่พบอุปกรณ์")).toBeInTheDocument();
});

it("keeps the last list when a refresh fails", async () => {
  vi.useFakeTimers();
  try {
    handlers.list_devices = () => [
      { id: ID, addr: "192.168.1.5:47321", manual: false },
    ];
    render(<App />);
    await go("อุปกรณ์");
    await act(async () => {});
    handlers.list_devices = reject("boom");
    await act(async () => vi.advanceTimersByTime(2000));
    expect(screen.getByText("01234567")).toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it("polls every 2 seconds and stops on unmount", async () => {
  vi.useFakeTimers();
  try {
    const { unmount } = render(<App />);
    await act(async () => {});
    const count = () =>
      invokeMock.mock.calls.filter(([c]) => c === "list_devices").length;
    expect(count()).toBe(1);
    await act(async () => vi.advanceTimersByTime(2000));
    expect(count()).toBe(2);
    unmount();
    await act(async () => vi.advanceTimersByTime(4000));
    expect(count()).toBe(2);
  } finally {
    vi.useRealTimers();
  }
});

it("adds a device by IP", async () => {
  handlers.add_device = () => undefined;
  const user = userEvent.setup();
  render(<App />);
  await go("อุปกรณ์");
  await user.type(screen.getByLabelText("IP:พอร์ต"), "192.168.1.9");
  handlers.list_devices = () => [
    { id: "manual-192.168.1.9:47321", addr: "192.168.1.9:47321", manual: true },
  ];
  await user.click(screen.getByRole("button", { name: "เพิ่ม" }));
  expect(invokeMock).toHaveBeenCalledWith("add_device", {
    addr: "192.168.1.9",
  });
  expect(screen.getByLabelText("IP:พอร์ต")).toHaveValue("");
  expect(await screen.findByText("192.168.1.9:47321")).toBeInTheDocument();
});

it("removes a typed address but offers no remove for a found device", async () => {
  const typed = {
    id: "manual-192.168.1.9:47321",
    addr: "192.168.1.9:47321",
    manual: true,
  };
  const found = { id: "b".repeat(32), addr: "10.0.0.2:47321", manual: false };
  handlers.list_devices = () => [typed, found];
  handlers.remove_device = () => undefined;
  const user = userEvent.setup();
  render(<App />);
  await go("อุปกรณ์");
  const remove = await screen.findByRole("button", {
    name: "ลบที่อยู่ 192.168.1.9:47321",
  });
  expect(
    screen.queryByRole("button", { name: "ลบที่อยู่ 10.0.0.2:47321" }),
  ).toBeNull();
  handlers.list_devices = () => [found];
  await user.click(remove);
  expect(invokeMock).toHaveBeenCalledWith("remove_device", {
    addr: "192.168.1.9:47321",
  });
  expect(await screen.findByText("ลบที่อยู่แล้ว")).toBeInTheDocument();
  expect(screen.queryByText("192.168.1.9:47321")).toBeNull();
});

it("shows a Thai error for a bad IP", async () => {
  handlers.add_device = reject("invalid address");
  const user = userEvent.setup();
  render(<App />);
  await go("อุปกรณ์");
  await user.type(screen.getByLabelText("IP:พอร์ต"), "nope");
  await user.click(screen.getByRole("button", { name: "เพิ่ม" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("ที่อยู่ IP ไม่ถูกต้อง");
  expect(screen.getByLabelText("IP:พอร์ต")).toHaveValue("nope");
});

it("shows a Thai error when the manual list is full", async () => {
  handlers.add_device = reject("device list full");
  const user = userEvent.setup();
  render(<App />);
  await go("อุปกรณ์");
  await user.type(screen.getByLabelText("IP:พอร์ต"), "10.0.0.1");
  await user.click(screen.getByRole("button", { name: "เพิ่ม" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("รายการอุปกรณ์เต็ม");
});

it("add is disabled while the field is empty", async () => {
  const user = userEvent.setup();
  render(<App />);
  await go("อุปกรณ์");
  expect(screen.getByRole("button", { name: "เพิ่ม" })).toBeDisabled();
  await user.type(screen.getByLabelText("IP:พอร์ต"), "   ");
  expect(screen.getByRole("button", { name: "เพิ่ม" })).toBeDisabled();
});

it("shows the empty state with copy disabled", async () => {
  const user = userEvent.setup();
  render(<App />);
  expect(screen.getByText("ยังไม่มีข้อความ")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "คัดลอก" })).toBeDisabled();
  await user.type(screen.getByLabelText("ข้อความ"), "   ");
  expect(screen.getByRole("button", { name: "คัดลอก" })).toBeDisabled();
});

it("pastes clipboard text into the text area", async () => {
  handlers.read_clipboard = () => "สวัสดี\nบรรทัด 2";
  const user = userEvent.setup();
  render(<App />);
  await user.click(screen.getByRole("button", { name: "วางจากคลิปบอร์ด" }));
  expect(invokeMock).toHaveBeenCalledWith("read_clipboard");
  expect(screen.getByLabelText("ข้อความ")).toHaveValue("สวัสดี\nบรรทัด 2");
  expect(screen.getByRole("status")).toHaveTextContent("วางแล้ว");
});

it("shows an alert when the clipboard is empty", async () => {
  handlers.read_clipboard = reject("clipboard has no text");
  const user = userEvent.setup();
  render(<App />);
  await user.type(screen.getByLabelText("ข้อความ"), "เดิม");
  await user.click(screen.getByRole("button", { name: "วางจากคลิปบอร์ด" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "คลิปบอร์ดไม่มีข้อความ",
  );
  expect(screen.getByLabelText("ข้อความ")).toHaveValue("เดิม");
});

it("shows the too-long and unknown errors", async () => {
  handlers.write_clipboard = reject("text exceeds 64 KiB");
  handlers.read_clipboard = reject("clipboard unavailable: occupied");
  const user = userEvent.setup();
  render(<App />);
  await user.type(screen.getByLabelText("ข้อความ"), "x");
  await user.click(screen.getByRole("button", { name: "คัดลอก" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "ข้อความยาวเกิน 64 KiB",
  );
  await user.click(screen.getByRole("button", { name: "วางจากคลิปบอร์ด" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("ใช้คลิปบอร์ดไม่ได้");
});

it("copies the text and clears a stale alert", async () => {
  handlers.read_clipboard = reject("clipboard has no text");
  handlers.write_clipboard = () => undefined;
  const user = userEvent.setup();
  render(<App />);
  await user.click(screen.getByRole("button", { name: "วางจากคลิปบอร์ด" }));
  await screen.findByRole("alert");
  await user.type(screen.getByLabelText("ข้อความ"), "hi");
  await user.click(screen.getByRole("button", { name: "คัดลอก" }));
  expect(invokeMock).toHaveBeenLastCalledWith("write_clipboard", {
    text: "hi",
  });
  expect(screen.getByRole("status")).toHaveTextContent("คัดลอกแล้ว");
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});

it("works from the keyboard", async () => {
  handlers.read_clipboard = () => "จากคีย์บอร์ด";
  const user = userEvent.setup();
  render(<App />);
  await user.tab();
  expect(screen.getByRole("button", { name: "ส่งข้อความ" })).toHaveFocus();
  await user.tab();
  expect(screen.getByRole("button", { name: "อุปกรณ์" })).toHaveFocus();
  await user.tab();
  expect(screen.getByRole("button", { name: "ตั้งค่า" })).toHaveFocus();
  await user.tab();
  expect(screen.getByLabelText("ข้อความ")).toHaveFocus();
  await user.tab();
  expect(screen.getByRole("button", { name: "วางจากคลิปบอร์ด" })).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(invokeMock).toHaveBeenCalledWith("read_clipboard");
  expect(screen.getByLabelText("ข้อความ")).toHaveValue("จากคีย์บอร์ด");
  await user.tab();
  expect(screen.getByRole("button", { name: "คัดลอก" })).toHaveFocus();
});

describe("pairing", () => {
  type Status = Record<string, unknown>;
  let status: Status;
  const setStatus = (s: Status) => {
    status = s;
  };
  const tick = (ms = 300) => act(async () => vi.advanceTimersByTime(ms));
  const statusCalls = () =>
    invokeMock.mock.calls.filter(([c]) => c === "pairing_status").length;

  beforeEach(() => {
    vi.useFakeTimers();
    status = { state: "idle" };
    handlers.pairing_status = () => status;
    handlers.pairing_wait = () => setStatus({ state: "waiting" });
    handlers.pairing_connect = () => setStatus({ state: "connecting" });
    handlers.pairing_answer = () => setStatus({ state: "confirming" });
    handlers.pairing_cancel = () =>
      setStatus({ state: "failed", reason: "cancelled" });
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  const click = (el: HTMLElement) =>
    act(async () => {
      fireEvent.click(el);
    });
  const setup = async () => {
    render(<App />);
    await go("อุปกรณ์");
  };

  async function armToCode() {
    await click(screen.getByRole("button", { name: "รออุปกรณ์" }));
    await tick();
    setStatus({ state: "code", code: "012345", peer: "PC-2" });
    await tick();
  }

  it("keeps the focus where it is when pairing cannot start", async () => {
    handlers.pairing_wait = reject("key store unavailable");
    await setup();
    const wait = screen.getByRole("button", { name: "รออุปกรณ์" });
    wait.focus();
    await click(wait);
    await tick();
    expect(wait).toHaveFocus();
  });

  it("does not pull the focus back after the user moved it", async () => {
    await setup();
    const wait = screen.getByRole("button", { name: "รออุปกรณ์" });
    wait.focus();
    fireEvent.click(wait);
    const other = screen.getByRole("textbox", { name: "IP:พอร์ต" });
    other.focus();
    await tick();
    expect(other).toHaveFocus();
  });

  it("arms and shows the code", async () => {
    await setup();
    const wait = screen.getByRole("button", { name: "รออุปกรณ์" });
    wait.focus();
    await click(wait);
    expect(invokeMock).toHaveBeenCalledWith("pairing_wait");
    expect(screen.getByRole("heading", { name: "จับคู่อุปกรณ์" })).toHaveFocus();
    await tick();
    expect(screen.getByText("กำลังรออุปกรณ์อีกเครื่อง")).toBeInTheDocument();
    setStatus({ state: "code", code: "012345", peer: "PC-2" });
    await tick();
    expect(screen.getByLabelText("รหัสจับคู่")).toHaveTextContent("012345");
    expect(screen.getByText("PC-2")).toBeInTheDocument();
    expect(screen.getByText("ตรวจว่ารหัสตรงกับอีกเครื่อง")).toBeInTheDocument();
  });

  it("accepts a matching code", async () => {
    await setup();
    await armToCode();
    await click(screen.getByRole("button", { name: "ตรงกัน" }));
    expect(invokeMock).toHaveBeenCalledWith("pairing_answer", { accept: true });
    await tick();
    expect(screen.getByText("รออีกเครื่องยืนยัน")).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "ยกเลิก" }),
    ).not.toBeInTheDocument();
    handlers.list_paired = () => [{ id: ID, name: "PC-2" }];
    setStatus({ state: "paired", peer: "PC-2" });
    await tick();
    expect(screen.getByRole("status")).toHaveTextContent("จับคู่กับ PC-2 แล้ว");
    const paired = screen.getByRole("region", { name: "อุปกรณ์ที่จับคู่แล้ว" });
    expect(within(paired).getByText("PC-2")).toBeInTheDocument();
  });

  it("offers Auto Sync once a pairing succeeds", async () => {
    handlers.set_auto_sync = () => undefined;
    await setup();
    await armToCode();
    setStatus({ state: "paired", peer: "PC-2" });
    await tick();
    await click(screen.getByRole("button", { name: "เปิด Auto Sync" }));
    expect(invokeMock).toHaveBeenCalledWith("set_auto_sync", { on: true });
    expect(
      screen.queryByRole("button", { name: "เปิด Auto Sync" }),
    ).not.toBeInTheDocument();
  });

  it("does not offer Auto Sync when it is already on", async () => {
    handlers.auto_sync_state = () => ({ on: true, paused: [] });
    await setup();
    await armToCode();
    setStatus({ state: "paired", peer: "PC-2" });
    await tick();
    expect(
      screen.queryByRole("button", { name: "เปิด Auto Sync" }),
    ).not.toBeInTheDocument();
  });

  const QR = {
    size: 21,
    cells: Array.from({ length: 441 }, (_, i) => i % 3 === 0),
  };

  it("shows a QR code while waiting", async () => {
    handlers.pairing_qr = () => QR;
    await setup();
    await click(screen.getByRole("button", { name: "รออุปกรณ์" }));
    await tick();
    const img = screen.getByRole("img", { name: "QR สำหรับจับคู่" });
    expect(img.querySelectorAll("rect").length).toBe(
      1 + QR.cells.filter(Boolean).length,
    );
    expect(
      screen.getByText("สแกนด้วยกล้องของ iPhone เพื่อจับคู่"),
    ).toBeInTheDocument();
    setStatus({ state: "approve", peer: "iPhone" });
    await tick();
    expect(
      screen.queryByRole("img", { name: "QR สำหรับจับคู่" }),
    ).not.toBeInTheDocument();
  });

  it("shows no QR code when the app has none", async () => {
    handlers.pairing_qr = () => null;
    await setup();
    await click(screen.getByRole("button", { name: "รออุปกรณ์" }));
    await tick();
    expect(screen.getByText("กำลังรออุปกรณ์อีกเครื่อง")).toBeInTheDocument();
    expect(
      screen.queryByRole("img", { name: "QR สำหรับจับคู่" }),
    ).not.toBeInTheDocument();
  });

  it("asks to allow a device that scanned the QR code", async () => {
    handlers.pairing_qr = () => QR;
    await setup();
    await click(screen.getByRole("button", { name: "รออุปกรณ์" }));
    await tick();
    setStatus({ state: "approve", peer: "iPhone" });
    await tick();
    expect(
      screen.getByText("อนุญาตให้ iPhone จับคู่กับเครื่องนี้ไหม"),
    ).toBeInTheDocument();
    await click(screen.getByRole("button", { name: "อนุญาต" }));
    expect(invokeMock).toHaveBeenCalledWith("pairing_answer", { accept: true });
  });

  it("can deny a device that scanned the QR code", async () => {
    await setup();
    await click(screen.getByRole("button", { name: "รออุปกรณ์" }));
    await tick();
    setStatus({ state: "approve", peer: "iPhone" });
    await tick();
    await click(screen.getByRole("button", { name: "ไม่อนุญาต" }));
    expect(invokeMock).toHaveBeenCalledWith("pairing_answer", {
      accept: false,
    });
  });

  it("warns to reject a code the phone does not show", async () => {
    await setup();
    await armToCode();
    expect(
      screen.getByText("ถ้าอีกเครื่องไม่แสดงรหัสนี้ ให้กดไม่ตรง"),
    ).toBeInTheDocument();
  });

  it("rejects a code", async () => {
    await setup();
    await armToCode();
    await click(screen.getByRole("button", { name: "ไม่ตรง" }));
    expect(invokeMock).toHaveBeenCalledWith("pairing_answer", {
      accept: false,
    });
  });

  it("connects from a device row, not from IPv6 rows", async () => {
    handlers.list_devices = () => [
      { id: ID, addr: "192.168.1.5:47321", manual: false },
      { id: "f".repeat(32), addr: "[fe80::1]:47321", manual: false },
    ];
    await setup();
    await tick(0);
    await click(screen.getByRole("button", { name: "จับคู่ 192.168.1.5:47321" }));
    expect(invokeMock).toHaveBeenCalledWith("pairing_connect", {
      addr: "192.168.1.5:47321",
    });
    expect(
      screen.queryByRole("button", { name: "จับคู่ [fe80::1]:47321" }),
    ).not.toBeInTheDocument();
    await tick();
    expect(screen.getByText("กำลังเชื่อมต่อ")).toBeInTheDocument();
  });

  it.each([
    ["pairing wait expired", "หมดเวลารออุปกรณ์ จับคู่ไม่สำเร็จ"],
    ["pairing protocol error", "การจับคู่ถูกขัดจังหวะ อาจมีการรบกวนในเครือข่าย"],
    ["pairing connection failed", "การจับคู่ถูกขัดจังหวะ อาจมีการรบกวนในเครือข่าย"],
    ["pairing timed out", "หมดเวลายืนยัน จับคู่ไม่สำเร็จ"],
    ["pairing rejected", "การจับคู่ถูกปฏิเสธ"],
    ["pairing port in use", "พอร์ต 47322 ถูกใช้อยู่ เปิดรอไม่ได้"],
    ["could not save the paired device", "บันทึกอุปกรณ์ที่จับคู่ไม่ได้"],
    ["something new", "จับคู่ไม่สำเร็จ"],
  ])("maps failure %s", async (reason, text) => {
    await setup();
    await click(screen.getByRole("button", { name: "รออุปกรณ์" }));
    setStatus({ state: "failed", reason });
    await tick();
    expect(screen.getByRole("alert")).toHaveTextContent(text);
  });

  it("cancels while waiting", async () => {
    await setup();
    await click(screen.getByRole("button", { name: "รออุปกรณ์" }));
    await tick();
    await click(screen.getByRole("button", { name: "ยกเลิก" }));
    expect(invokeMock).toHaveBeenCalledWith("pairing_cancel");
    await tick();
    expect(screen.getByRole("status")).toHaveTextContent("ยกเลิกแล้ว");
  });

  it("disables starting while a pairing runs", async () => {
    handlers.list_devices = () => [
      { id: ID, addr: "192.168.1.5:47321", manual: false },
    ];
    await setup();
    await tick(0);
    await click(screen.getByRole("button", { name: "รออุปกรณ์" }));
    await tick();
    expect(screen.getByRole("button", { name: "รออุปกรณ์" })).toBeDisabled();
    expect(
      screen.getByRole("button", { name: "จับคู่ 192.168.1.5:47321" }),
    ).toBeDisabled();
  });

  it("stops polling at a final state", async () => {
    await setup();
    await click(screen.getByRole("button", { name: "รออุปกรณ์" }));
    setStatus({ state: "failed", reason: "pairing rejected" });
    await tick();
    const n = statusCalls();
    await tick(3000);
    expect(statusCalls()).toBe(n);
  });

  it("stops polling on unmount", async () => {
    const { unmount } = render(<App />);
    await go("อุปกรณ์");
    await click(screen.getByRole("button", { name: "รออุปกรณ์" }));
    await tick();
    const n = statusCalls();
    unmount();
    await tick(3000);
    expect(statusCalls()).toBe(n);
  });

  it("keeps the state when a poll fails", async () => {
    await setup();
    await armToCode();
    handlers.pairing_status = reject("boom");
    await tick();
    expect(screen.getByLabelText("รหัสจับคู่")).toHaveTextContent("012345");
    const n = statusCalls();
    await tick();
    expect(statusCalls()).toBe(n + 1);
  });

  it("shows the peer name as text", async () => {
    await setup();
    await click(screen.getByRole("button", { name: "รออุปกรณ์" }));
    setStatus({ state: "code", code: "000001", peer: "<b>x</b>" });
    await tick();
    expect(screen.getByText("<b>x</b>")).toBeInTheDocument();
  });

  it("lists and revokes paired devices", async () => {
    handlers.list_paired = () => [{ id: ID, name: "PC-2" }];
    handlers.revoke_device = () => {
      handlers.list_paired = () => [];
    };
    await setup();
    await tick(0);
    const unpair = screen.getByRole("button", { name: "ยกเลิกการจับคู่ PC-2" });
    unpair.focus();
    await click(unpair);
    expect(invokeMock).toHaveBeenCalledWith("revoke_device", { id: ID });
    await tick(0);
    expect(screen.getByText("ยังไม่มีอุปกรณ์ที่จับคู่")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "อุปกรณ์ที่จับคู่แล้ว" })).toHaveFocus();
  });

  it("explains a revoke of a device that is gone", async () => {
    handlers.list_paired = () => [{ id: ID, name: "PC-2" }];
    handlers.revoke_device = reject("device not paired");
    await setup();
    await tick(0);
    await click(screen.getByRole("button", { name: "ยกเลิกการจับคู่ PC-2" }));
    await tick(0);
    expect(screen.getByRole("alert")).toHaveTextContent("อุปกรณ์นี้ไม่ได้จับคู่แล้ว");
  });

  it("says at start-up when pairing is unavailable and disables it", async () => {
    handlers.list_paired = reject("paired-device list is invalid");
    handlers.list_devices = () => [
      { id: ID, addr: "192.168.1.5:47321", manual: false },
    ];
    await setup();
    await tick(0);
    expect(screen.getByRole("alert")).toHaveTextContent(
      "ใช้การจับคู่ไม่ได้: รายการอุปกรณ์ที่จับคู่เสียหาย",
    );
    expect(screen.getByRole("button", { name: "รออุปกรณ์" })).toBeDisabled();
    expect(
      screen.getByRole("button", { name: "จับคู่ 192.168.1.5:47321" }),
    ).toBeDisabled();
    expect(screen.queryByText("ยังไม่มีอุปกรณ์ที่จับคู่")).not.toBeInTheDocument();
  });

  it("explains when pairing is unavailable", async () => {
    handlers.pairing_wait = reject("key store unavailable");
    await setup();
    await click(screen.getByRole("button", { name: "รออุปกรณ์" }));
    await tick(0);
    expect(screen.getByRole("alert")).toHaveTextContent(
      "ใช้การจับคู่ไม่ได้: เข้าถึงที่เก็บกุญแจไม่ได้",
    );
    expect(statusCalls()).toBe(0);
  });
});

function PanelWithoutWebPairing() {
  const pairing = usePairing();
  return <PairingPanel pairing={pairing} webPairing={false} relayOn />;
}

describe("web pairing", () => {
  type Status = Record<string, unknown>;
  let status: Status;
  const STRING = "ABCD-EFGH-JKMN-PQRS-TVWX-YZ01";
  const tick = (ms = 300) => act(async () => vi.advanceTimersByTime(ms));
  const click = (el: HTMLElement) =>
    act(async () => {
      fireEvent.click(el);
    });
  const webButton = () =>
    screen.getByRole("button", { name: "จับคู่เว็บเบราว์เซอร์" });

  beforeEach(() => {
    vi.useFakeTimers();
    status = { state: "idle" };
    handlers.pairing_status = () => status;
    handlers.relay_config = () => ({ addr: "relay.example:47400", pin: PIN });
    handlers.pairing_web = () => {
      status = { state: "web", string: STRING };
    };
    handlers.pairing_cancel = () => {
      status = { state: "failed", reason: "cancelled" };
    };
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  const setup = async () => {
    render(<App />);
    await go("อุปกรณ์");
    await tick(0);
  };

  it("shows the pairing string and cancel", async () => {
    await setup();
    await click(webButton());
    expect(invokeMock).toHaveBeenCalledWith("pairing_web");
    await tick();
    expect(screen.getByLabelText("รหัสจับคู่เบราว์เซอร์")).toHaveTextContent(STRING);
    expect(
      screen.getByText("พิมพ์รหัสนี้ในหน้าเว็บ Pastevia ใช้ได้ครั้งเดียว ภายใน 2 นาที"),
    ).toBeInTheDocument();
    const section = screen.getByRole("region", { name: "จับคู่อุปกรณ์" });
    expect(
      within(section).queryByRole("button", { name: /คัดลอก|copy/i }),
    ).not.toBeInTheDocument();
    await click(within(section).getByRole("button", { name: "ยกเลิก" }));
    expect(invokeMock).toHaveBeenCalledWith("pairing_cancel");
  });

  it("does not offer auto sync after pairing a browser", async () => {
    await setup();
    await click(webButton());
    status = { state: "paired", peer: "tab" };
    await tick();
    expect(screen.getByText(/tab/)).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "เปิด Auto Sync" }),
    ).not.toBeInTheDocument();
  });

  it("names a platform without web pairing", async () => {
    handlers.pairing_web = reject("web pairing unavailable");
    await setup();
    await click(webButton());
    expect(screen.getByText("จับคู่เว็บเบราว์เซอร์ไม่ได้บนอุปกรณ์นี้")).toBeInTheDocument();
  });

  it("needs a relay", async () => {
    handlers.relay_config = () => null;
    await setup();
    expect(webButton()).toBeDisabled();
  });

  it("blocks LAN pairing while running", async () => {
    await setup();
    await click(webButton());
    await tick();
    expect(screen.getByRole("button", { name: "รออุปกรณ์" })).toBeDisabled();
    expect(webButton()).toBeDisabled();
  });

  it("pairing string is gone after failure", async () => {
    await setup();
    await click(webButton());
    await tick();
    status = { state: "failed", reason: "relay session ended" };
    await tick();
    expect(screen.queryByText(STRING)).not.toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent(
      "การเชื่อมต่อ relay หลุด จับคู่ไม่สำเร็จ",
    );
  });

  it.each([
    ["relay offline", "ต่อ relay ไม่ได้ ลองใหม่เมื่อ relay ออนไลน์"],
    ["relay session ended", "การเชื่อมต่อ relay หลุด จับคู่ไม่สำเร็จ"],
    ["pairing room failed", "relay ปฏิเสธห้องจับคู่ จับคู่ไม่สำเร็จ"],
    ["pairing device mismatch", "อุปกรณ์ที่ตอบไม่ใช่เครื่องที่คาดไว้ จับคู่ไม่สำเร็จ"],
    ["something new", "จับคู่ไม่สำเร็จ"],
  ])("maps the failure %s", async (reason, text) => {
    handlers.pairing_web = () => {
      status = { state: "failed", reason };
    };
    await setup();
    await click(webButton());
    await tick();
    expect(screen.getByRole("alert")).toHaveTextContent(text);
  });

  it("is absent without webPairing", async () => {
    render(<PanelWithoutWebPairing />);
    await tick(0);
    expect(
      screen.queryByRole("button", { name: "จับคู่เว็บเบราว์เซอร์" }),
    ).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "รออุปกรณ์" })).toBeEnabled();
  });

  it("a typed address says nothing about a web peer", async () => {
    const WEB = "fedcba9876543210fedcba9876543210";
    handlers.list_paired = () => [
      { id: ID, name: "PC-2", kind: "app" },
      { id: WEB, name: "Laptop Chrome", kind: "web" },
    ];
    handlers.list_devices = () => [
      { id: "manual-10.0.0.7:5000", addr: "10.0.0.7:5000", manual: true },
    ];
    render(<App />);
    await tick(0);
    const paired = screen.getByRole("region", { name: "อุปกรณ์ที่จับคู่แล้ว" });
    const row = (name: string) =>
      within(within(paired).getByText(name).closest("li") as HTMLElement);
    expect(row("PC-2").getByText("ผ่าน IP ที่กรอก")).toBeInTheDocument();
    expect(row("Laptop Chrome").getByText("ผ่าน relay")).toBeInTheDocument();
  });

  it("web peer shows its kind and gets no image button", async () => {
    const WEB = "fedcba9876543210fedcba9876543210";
    handlers.list_paired = () => [
      { id: ID, name: "PC-2", kind: "app" },
      { id: WEB, name: "Laptop Chrome", kind: "web" },
    ];
    handlers.list_devices = () => [];
    render(<App />);
    await tick(0);
    const paired = screen.getByRole("region", { name: "อุปกรณ์ที่จับคู่แล้ว" });
    const row = within(paired).getByText("Laptop Chrome").closest("li");
    expect(row).not.toBeNull();
    const web = within(row as HTMLElement);
    expect(web.getByText("เว็บเบราว์เซอร์")).toBeInTheDocument();
    expect(
      web.getByRole("button", { name: "ส่งภาพจากคลิปบอร์ดไปยัง Laptop Chrome" }),
    ).toBeDisabled();
    expect(
      screen.getByRole("button", { name: "ส่งภาพจากคลิปบอร์ดไปยัง PC-2" }),
    ).toBeEnabled();
  });
});

describe("manual send", () => {
  const PAIRED = [{ id: ID, name: "PC-2" }];
  const FOUND = [{ id: ID, addr: "192.168.1.5:47321", manual: false }];
  const sendButton = () => screen.getByRole("button", { name: "ส่งไปยัง PC-2" });

  async function ready(text = "สวัสดี\nhttps://x.y") {
    handlers.list_paired = () => PAIRED;
    handlers.list_devices = () => FOUND;
    const user = userEvent.setup();
    render(<App />);
    await screen.findByRole("button", { name: "ส่งไปยัง PC-2" });
    await screen.findByText("ออนไลน์");
    await user.type(screen.getByLabelText("ข้อความ"), text);
    return user;
  }

  it("paste denied shows the fallback, focuses the text field, and hand-pasted text still sends", async () => {
    handlers.read_clipboard = reject("clipboard unavailable: denied");
    handlers.send_text = () => undefined;
    handlers.list_paired = () => PAIRED;
    handlers.list_devices = () => FOUND;
    const user = userEvent.setup();
    render(<App />);
    await screen.findByText("ออนไลน์");
    await user.click(screen.getByRole("button", { name: "วางจากคลิปบอร์ด" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "ระบบไม่อนุญาตให้วาง วางข้อความลงในช่องด้วยตัวเอง",
    );
    expect(screen.getByLabelText("ข้อความ")).toHaveFocus();
    await user.keyboard("สวัสดี");
    await user.click(sendButton());
    expect(invokeMock).toHaveBeenCalledWith("send_text", {
      id: ID,
      text: "สวัสดี",
    });
  });

  it("enables send through a manual entry and labels it", async () => {
    handlers.list_paired = () => PAIRED;
    handlers.list_devices = () => [
      { id: "manual-10.0.2.2:47321", addr: "10.0.2.2:47321", manual: true },
    ];
    const user = userEvent.setup();
    render(<App />);
    await screen.findByText("ผ่าน IP ที่กรอก");
    await user.type(screen.getByLabelText("ข้อความ"), "x");
    expect(sendButton()).toBeEnabled();
  });

  it("disables send with neither an mDNS nor a manual entry", async () => {
    handlers.list_paired = () => PAIRED;
    handlers.list_devices = () => [];
    const user = userEvent.setup();
    render(<App />);
    await screen.findByText("ออฟไลน์");
    await user.type(screen.getByLabelText("ข้อความ"), "x");
    expect(sendButton()).toBeDisabled();
  });

  it("enables send through the relay and labels it", async () => {
    handlers.list_paired = () => PAIRED;
    handlers.list_devices = () => [];
    handlers.relay_config = () => ({ addr: "relay.example:47400", pin: PIN });
    const user = userEvent.setup();
    render(<App />);
    await screen.findByText("ผ่าน relay");
    await user.type(screen.getByLabelText("ข้อความ"), "x");
    expect(sendButton()).toBeEnabled();
  });

  it("turns relay sending on once the relay is saved", async () => {
    handlers.list_paired = () => PAIRED;
    handlers.list_devices = () => [];
    handlers.set_relay = () => undefined;
    const user = userEvent.setup();
    render(<App />);
    await screen.findByText("ออฟไลน์");
    await go("ตั้งค่า");
    await user.type(screen.getByLabelText("ที่อยู่ relay"), "relay.example:1");
    await user.type(screen.getByLabelText("PIN ของ relay"), PIN);
    await user.click(screen.getByRole("button", { name: "บันทึก relay" }));
    await go("ส่งข้อความ");
    expect(await screen.findByText("ผ่าน relay")).toBeInTheDocument();
  });

  it("disables send without text", async () => {
    handlers.list_paired = () => PAIRED;
    handlers.list_devices = () => FOUND;
    render(<App />);
    await screen.findByText("ออนไลน์");
    expect(sendButton()).toBeDisabled();
  });

  it("sends the text box to the picked device", async () => {
    handlers.send_text = () => undefined;
    const user = await ready();
    expect(sendButton()).toBeEnabled();
    await user.click(sendButton());
    expect(invokeMock).toHaveBeenCalledWith("send_text", {
      id: ID,
      text: "สวัสดี\nhttps://x.y",
    });
    expect(await screen.findByRole("status")).toHaveTextContent("ส่งแล้ว");
  });

  it.each([
    ["device offline", "อุปกรณ์ออฟไลน์หรือไม่พบในเครือข่าย"],
    ["no reply from device", "อุปกรณ์ไม่ตอบรับ ไม่แน่ใจว่าได้รับข้อความหรือไม่"],
    ["device not trusted", "อุปกรณ์ไม่น่าเชื่อถือ ไม่ได้ส่ง"],
    ["device not paired", "อุปกรณ์นี้ไม่ได้จับคู่แล้ว"],
    ["invalid device id", "รหัสอุปกรณ์ไม่ถูกต้อง"],
    ["send failed", "ส่งไม่สำเร็จ"],
    ["something else", "ส่งไม่สำเร็จ"],
  ])("shows %s in Thai", async (label, thai) => {
    handlers.send_text = reject(label);
    const user = await ready("x");
    await user.click(sendButton());
    expect(await screen.findByRole("alert")).toHaveTextContent(thai);
  });
});

describe("share target", () => {
  const PAIRED = [{ id: ID, name: "PC-2" }];
  const FOUND = [{ id: ID, addr: "192.168.1.5:47321", manual: false }];
  const URL = "https://example.com/ทดสอบ";
  const share = (text: string) => {
    let pending = text;
    handlers.take_shared = () => {
      const t = pending;
      pending = "";
      return t;
    };
  };
  const sendCalls = () =>
    invokeMock.mock.calls.filter(([c]) => c === "send_text");

  afterEach(() => {
    vi.useRealTimers();
  });

  it("fills the send view with a shared text", async () => {
    vi.useFakeTimers();
    render(<App />);
    await go("อุปกรณ์");
    share(URL);
    await act(async () => vi.advanceTimersByTime(2000));
    expect(screen.getByLabelText("ข้อความ")).toHaveValue(URL);
    expect(screen.getByRole("button", { name: "ส่งข้อความ" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    expect(screen.getByRole("status")).toHaveTextContent(
      "ได้รับข้อความที่แชร์ เลือกอุปกรณ์",
    );
  });

  it("cancel clears the share and sends nothing", async () => {
    share(URL);
    handlers.list_paired = () => PAIRED;
    handlers.list_devices = () => FOUND;
    render(<App />);
    await waitFor(() =>
      expect(screen.getByLabelText("ข้อความ")).toHaveValue(URL),
    );
    await go("ยกเลิก");
    expect(screen.getByLabelText("ข้อความ")).toHaveValue("");
    expect(screen.getByRole("status")).toHaveTextContent("ยกเลิกการแชร์แล้ว");
    expect(screen.queryByRole("button", { name: "ยกเลิก" })).toBeNull();
    expect(sendCalls()).toHaveLength(0);
  });

  it("sends a shared text once when the user picks a device", async () => {
    share(URL);
    handlers.send_text = () => undefined;
    handlers.list_paired = () => PAIRED;
    handlers.list_devices = () => FOUND;
    render(<App />);
    await screen.findByText("ออนไลน์");
    await waitFor(() =>
      expect(screen.getByLabelText("ข้อความ")).toHaveValue(URL),
    );
    expect(sendCalls()).toHaveLength(0);
    await go("ส่งไปยัง PC-2");
    expect(sendCalls()).toEqual([["send_text", { id: ID, text: URL }]]);
    expect(screen.queryByRole("button", { name: "ยกเลิก" })).toBeNull();
  });

  it("replaces typed text with a shared text", async () => {
    vi.useFakeTimers();
    render(<App />);
    await act(async () => {});
    fireEvent.change(screen.getByLabelText("ข้อความ"), {
      target: { value: "old" },
    });
    share("new");
    await act(async () => vi.advanceTimersByTime(2000));
    expect(screen.getByLabelText("ข้อความ")).toHaveValue("new");
  });

  it("stays silent when the share cannot be read", async () => {
    handlers.take_shared = reject("share unavailable");
    handlers.list_devices = () => FOUND;
    render(<App />);
    await go("อุปกรณ์");
    expect(await screen.findByText("192.168.1.5:47321")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows the too-long error for a share over 64 KiB", async () => {
    handlers.take_shared = reject("text exceeds 64 KiB");
    render(<App />);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "ข้อความยาวเกิน 64 KiB",
    );
  });
});

describe("incoming texts", () => {
  it("lists incoming texts and copies one", async () => {
    handlers.list_incoming = () => [{ id: 1, from: "PC-2", text: "a\r\nb" }];
    handlers.write_clipboard = () => undefined;
    const user = userEvent.setup();
    render(<App />);
    const section = screen.getByRole("region", { name: "ข้อความเข้า" });
    const copy = await within(section).findByRole("button", {
      name: "คัดลอกข้อความจาก PC-2",
    });
    const text = within(section).getByText(/a\s+b/);
    expect(text.textContent).toBe("a\r\nb");
    expect(text).toHaveClass("whitespace-pre-wrap");
    await user.click(copy);
    expect(invokeMock).toHaveBeenCalledWith("write_clipboard", {
      text: "a\r\nb",
    });
    expect(await within(section).findByRole("status")).toHaveTextContent(
      "คัดลอกแล้ว",
    );
  });

  describe("text longer than six lines", () => {
    let lines = 0;
    let resized = () => {};

    beforeEach(() => {
      vi.stubGlobal(
        "ResizeObserver",
        class {
          constructor(callback: () => void) {
            resized = callback;
          }
          observe() {}
          disconnect() {}
        },
      );
      vi.spyOn(Element.prototype, "clientHeight", "get").mockImplementation(
        () => Math.min(lines, 6) * 24,
      );
      vi.spyOn(Element.prototype, "scrollHeight", "get").mockImplementation(
        () => lines * 24,
      );
      handlers.list_incoming = () => [{ id: 1, from: "PC-2", text: "long" }];
    });

    afterEach(() => {
      vi.unstubAllGlobals();
      vi.restoreAllMocks();
    });

    it("says how many lines are hidden and shows them", async () => {
      lines = 9;
      const user = userEvent.setup();
      render(<App />);
      const more = await screen.findByRole("button", {
        name: "แสดงอีก 3 บรรทัด",
      });
      expect(more).toHaveAttribute("aria-expanded", "false");
      expect(screen.getByText("long")).toHaveClass("line-clamp-6");
      await user.click(more);
      expect(screen.getByText("long")).not.toHaveClass("line-clamp-6");
      const less = screen.getByRole("button", { name: "ย่อ" });
      expect(less).toHaveAttribute("aria-expanded", "true");
      await user.click(less);
      expect(screen.getByText("long")).toHaveClass("line-clamp-6");
    });

    it("offers nothing when every line is visible, until a resize cuts it", async () => {
      lines = 6;
      render(<App />);
      await screen.findByText("long");
      expect(screen.queryByRole("button", { name: /บรรทัด/ })).toBeNull();
      lines = 8;
      act(() => resized());
      expect(
        screen.getByRole("button", { name: "แสดงอีก 2 บรรทัด" }),
      ).toBeInTheDocument();
    });
  });

  it("shows the empty incoming state", async () => {
    render(<App />);
    expect(await screen.findByText("ยังไม่มีข้อความเข้า")).toBeInTheDocument();
  });

  it("shows the receiver error once", async () => {
    handlers.list_incoming = reject("receiver unavailable");
    render(<App />);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "รับข้อความเข้าไม่ได้",
    );
  });

  it("shows a failed copy", async () => {
    handlers.list_incoming = () => [{ id: 1, from: "PC-2", text: "a" }];
    handlers.write_clipboard = reject("clipboard busy");
    const user = userEvent.setup();
    render(<App />);
    await user.click(
      await screen.findByRole("button", { name: "คัดลอกข้อความจาก PC-2" }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent("ใช้คลิปบอร์ดไม่ได้");
  });
});

describe("received history", () => {
  it("clears the received list", async () => {
    let items = [{ id: 1, from: "PC-2", text: "a" }];
    handlers.list_incoming = () => items;
    handlers.clear_incoming = () => {
      items = [];
    };
    const user = userEvent.setup();
    render(<App />);
    const section = screen.getByRole("region", { name: "ข้อความเข้า" });
    await user.click(
      await within(section).findByRole("button", { name: "ล้าง" }),
    );
    expect(invokeMock).toHaveBeenCalledWith("clear_incoming");
    expect(within(section).queryByText("a")).not.toBeInTheDocument();
    expect(within(section).getByText("ยังไม่มีข้อความเข้า")).toBeInTheDocument();
  });

  it("has no clear button when nothing was received", async () => {
    render(<App />);
    await screen.findByText("ยังไม่มีข้อความเข้า");
    expect(
      screen.queryByRole("button", { name: "ล้าง" }),
    ).not.toBeInTheDocument();
  });

  it("shows a failed clear", async () => {
    handlers.list_incoming = () => [{ id: 1, from: "PC-2", text: "a" }];
    handlers.clear_incoming = reject("history unavailable");
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "ล้าง" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "ล้างข้อความเข้าไม่ได้",
    );
    expect(screen.getByText("a")).toBeInTheDocument();
  });

  const keep = () => screen.getByRole("checkbox", { name: "เก็บข้อความที่ได้รับ" });
  const days = () => screen.getByRole("combobox", { name: "เก็บไว้" });

  it("turns history off from settings", async () => {
    handlers.set_history = () => undefined;
    const user = userEvent.setup();
    render(<App />);
    await go("ตั้งค่า");
    await waitFor(() => expect(keep()).toBeChecked());
    await user.click(keep());
    expect(invokeMock).toHaveBeenCalledWith("set_history", { on: false });
    expect(keep()).not.toBeChecked();
  });

  it("shows history as off when the app says so", async () => {
    handlers.history_enabled = () => false;
    render(<App />);
    await go("ตั้งค่า");
    await act(async () => {});
    expect(keep()).not.toBeChecked();
  });

  it("shows the saved history days and offers 1, 7 and 30", async () => {
    render(<App />);
    await go("ตั้งค่า");
    await waitFor(() => expect(days()).toHaveValue("7"));
    expect(
      within(days())
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["1 วัน", "7 วัน", "30 วัน"]);
  });

  it("saves the chosen history days", async () => {
    handlers.set_history_days = () => undefined;
    const user = userEvent.setup();
    render(<App />);
    await go("ตั้งค่า");
    await waitFor(() => expect(days()).toBeEnabled());
    await user.selectOptions(days(), "30");
    expect(invokeMock).toHaveBeenCalledWith("set_history_days", { days: 30 });
    expect(days()).toHaveValue("30");
  });

  it("falls back to 7 days when the saved days cannot be read", async () => {
    handlers.history_days = reject("history unavailable");
    render(<App />);
    await go("ตั้งค่า");
    await act(async () => {});
    expect(days()).toHaveValue("7");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("disables the days while history is off", async () => {
    handlers.history_enabled = () => false;
    render(<App />);
    await go("ตั้งค่า");
    await act(async () => {});
    expect(days()).toBeDisabled();
  });

  it("explains a refused number of days", async () => {
    handlers.set_history_days = reject("invalid history days");
    const user = userEvent.setup();
    render(<App />);
    await go("ตั้งค่า");
    await waitFor(() => expect(days()).toBeEnabled());
    await user.selectOptions(days(), "1");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "จำนวนวันไม่ถูกต้อง",
    );
    expect(days()).toHaveValue("7");
  });

  it("keeps the switch when saving fails", async () => {
    handlers.set_history = reject("settings not saved");
    const user = userEvent.setup();
    render(<App />);
    await go("ตั้งค่า");
    await waitFor(() => expect(keep()).toBeChecked());
    await user.click(keep());
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "บันทึกการตั้งค่าไม่ได้",
    );
    expect(keep()).toBeChecked();
  });
});

it("clears the receiver error once a poll succeeds", async () => {
  vi.useFakeTimers();
  try {
    handlers.list_incoming = reject("receiver unavailable");
    render(<App />);
    await act(async () => {});
    expect(screen.getByText("รับข้อความเข้าไม่ได้")).toBeInTheDocument();
    handlers.list_incoming = () => [];
    await act(async () => vi.advanceTimersByTime(2000));
    expect(screen.queryByText("รับข้อความเข้าไม่ได้")).not.toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it("blocks a second send while one is running", async () => {
  let finish = () => {};
  handlers.list_paired = () => [{ id: ID, name: "PC-2" }];
  handlers.list_devices = () => [
    { id: ID, addr: "192.168.1.5:47321", manual: false },
  ];
  handlers.send_text = () =>
    new Promise<void>((resolve) => {
      finish = resolve;
    });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByText("ออนไลน์");
  await user.type(screen.getByLabelText("ข้อความ"), "x");
  const button = screen.getByRole("button", { name: "ส่งไปยัง PC-2" });
  await user.click(button);
  expect(await screen.findByRole("status")).toHaveTextContent("กำลังส่ง");
  expect(button).toBeDisabled();
  await user.click(button);
  const sends = () =>
    invokeMock.mock.calls.filter(([c]) => c === "send_text").length;
  expect(sends()).toBe(1);
  await act(async () => finish());
  expect(await screen.findByRole("status")).toHaveTextContent("ส่งแล้ว");
  expect(button).toBeEnabled();
});

describe("auto sync", () => {
  const box = () => screen.getByRole("checkbox", { name: "Auto Sync" });

  it("starts off", async () => {
    render(<App />);
    await act(async () => {});
    expect(box()).not.toBeChecked();
  });

  it("reflects the backend state", async () => {
    handlers.auto_sync_state = () => ({ on: true, paused: [] });
    render(<App />);
    await waitFor(() => expect(box()).toBeChecked());
  });

  it("turns on through set_auto_sync", async () => {
    handlers.set_auto_sync = () => undefined;
    const user = userEvent.setup();
    render(<App />);
    await user.click(box());
    expect(invokeMock).toHaveBeenCalledWith("set_auto_sync", { on: true });
    expect(box()).toBeChecked();
  });

  it("shows an error and stays off when it cannot start", async () => {
    handlers.set_auto_sync = reject("auto sync unavailable");
    const user = userEvent.setup();
    render(<App />);
    await user.click(box());
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "เปิด Auto Sync ไม่ได้",
    );
    expect(box()).not.toBeChecked();
  });

  it("shows not-supported message when auto sync is not supported", async () => {
    handlers.set_auto_sync = reject("auto sync not supported");
    const user = userEvent.setup();
    render(<App />);
    await user.click(box());
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "เดสก์ท็อปนี้ไม่รองรับ Auto Sync — ส่ง/รับเองได้ตามปกติ",
    );
    expect(box()).not.toBeChecked();
  });

  it("pauses and resumes a paired device", async () => {
    handlers.list_paired = () => [{ id: ID, name: "PC-2" }];
    handlers.set_paused = () => undefined;
    const user = userEvent.setup();
    render(<App />);
    await go("อุปกรณ์");
    const pause = await screen.findByRole("button", {
      name: "หยุดชั่วคราว PC-2",
    });
    expect(pause).toHaveAttribute("aria-pressed", "false");
    await user.click(pause);
    expect(invokeMock).toHaveBeenCalledWith("set_paused", {
      id: ID,
      paused: true,
    });
    const resume = screen.getByRole("button", { name: "ทำต่อ PC-2" });
    expect(resume).toHaveAttribute("aria-pressed", "true");
    await user.click(resume);
    expect(invokeMock).toHaveBeenCalledWith("set_paused", {
      id: ID,
      paused: false,
    });
  });

  it("shows devices paused in the backend", async () => {
    handlers.list_paired = () => [{ id: ID, name: "PC-2" }];
    handlers.auto_sync_state = () => ({ on: true, paused: [ID] });
    render(<App />);
    await go("อุปกรณ์");
    expect(
      await screen.findByRole("button", { name: "ทำต่อ PC-2" }),
    ).toBeInTheDocument();
  });

  it("keeps the pause state when set_paused fails", async () => {
    handlers.list_paired = () => [{ id: ID, name: "PC-2" }];
    handlers.set_paused = reject("device not paired");
    const user = userEvent.setup();
    render(<App />);
    await go("อุปกรณ์");
    await user.click(
      await screen.findByRole("button", { name: "หยุดชั่วคราว PC-2" }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "อุปกรณ์นี้ไม่ได้จับคู่แล้ว",
    );
    expect(
      screen.getByRole("button", { name: "หยุดชั่วคราว PC-2" }),
    ).toBeInTheDocument();
  });
});

describe("device name", () => {
  const field = () => screen.getByRole("textbox", { name: "ชื่ออุปกรณ์" });
  const save = () => screen.getByRole("button", { name: "บันทึกชื่อ" });

  it("shows the saved device name", async () => {
    render(<App />);
    await go("ตั้งค่า");
    await waitFor(() => expect(field()).toHaveValue("PC-1"));
  });

  it("saves the device name", async () => {
    let name = "PC-1";
    handlers.device_name = () => name;
    handlers.set_device_name = (args) => {
      name = String(args?.name);
    };
    const user = userEvent.setup();
    render(<App />);
    await go("ตั้งค่า");
    await waitFor(() => expect(field()).toHaveValue("PC-1"));
    await user.clear(field());
    await user.type(field(), "Laptop");
    await user.click(save());
    expect(invokeMock).toHaveBeenCalledWith("set_device_name", {
      name: "Laptop",
    });
    expect(await screen.findByRole("status")).toHaveTextContent("บันทึกชื่อแล้ว");
    expect(field()).toHaveValue("Laptop");
  });

  it("shows the name the backend kept after an empty save", async () => {
    handlers.set_device_name = () => undefined;
    const user = userEvent.setup();
    render(<App />);
    await go("ตั้งค่า");
    await waitFor(() => expect(field()).toHaveValue("PC-1"));
    await user.clear(field());
    await user.click(save());
    await waitFor(() => expect(field()).toHaveValue("PC-1"));
  });

  it("maps a bad name error", async () => {
    handlers.set_device_name = reject("invalid device name");
    const user = userEvent.setup();
    render(<App />);
    await go("ตั้งค่า");
    await user.click(save());
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "ชื่ออุปกรณ์ต้องยาว 1–64 ตัวอักษร",
    );
  });

  it("maps a save error", async () => {
    handlers.set_device_name = reject("settings not saved");
    const user = userEvent.setup();
    render(<App />);
    await go("ตั้งค่า");
    await user.click(save());
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "บันทึกการตั้งค่าไม่ได้",
    );
  });
});

describe("clipboard sync on open", () => {
  const syncCalls = () =>
    invokeMock.mock.calls.filter(([c]) => c === "sync_clipboard_now").length;
  const show = () =>
    act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
    });

  it("syncs the clipboard on start and on return while Auto Sync is on", async () => {
    handlers.auto_sync_state = () => ({ on: true, paused: [] });
    handlers.sync_clipboard_now = () => undefined;
    render(<App />);
    await waitFor(() => expect(syncCalls()).toBe(1));
    await show();
    expect(syncCalls()).toBe(2);
  });

  it("only receives where the clipboard is not sent by itself", async () => {
    handlers.auto_sync_state = () => ({ on: true, paused: [] });
    handlers.sync_clipboard_now = () => undefined;
    render(<App autoSend={false} />);
    const box = await screen.findByRole("checkbox", {
      name: "Auto Sync (รับอย่างเดียว)",
    });
    await waitFor(() => expect(box).toBeChecked());
    await show();
    expect(syncCalls()).toBe(0);
  });

  it("does not touch the clipboard while Auto Sync is off", async () => {
    render(<App />);
    await act(async () => {});
    await show();
    expect(syncCalls()).toBe(0);
  });

  it("skips a return while the page is hidden", async () => {
    handlers.auto_sync_state = () => ({ on: true, paused: [] });
    handlers.sync_clipboard_now = () => undefined;
    render(<App />);
    await waitFor(() => expect(syncCalls()).toBe(1));
    const spy = vi
      .spyOn(document, "visibilityState", "get")
      .mockReturnValue("hidden");
    try {
      await show();
      expect(syncCalls()).toBe(1);
    } finally {
      spy.mockRestore();
    }
  });

  it("stays quiet when the clipboard cannot be read", async () => {
    handlers.auto_sync_state = () => ({ on: true, paused: [] });
    handlers.sync_clipboard_now = reject("clipboard unavailable: denied");
    render(<App />);
    await waitFor(() => expect(syncCalls()).toBe(1));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
});

it("follows Auto Sync changes made from the tray", async () => {
  vi.useFakeTimers();
  try {
    render(<App />);
    await act(async () => {});
    const box = screen.getByRole("checkbox", { name: "Auto Sync" });
    expect(box).not.toBeChecked();
    handlers.auto_sync_state = () => ({ on: true, paused: [] });
    await act(async () => vi.advanceTimersByTime(2000));
    expect(box).toBeChecked();
  } finally {
    vi.useRealTimers();
  }
});

describe("language", () => {
  it("uses the saved language from the app", async () => {
    handlers.language = () => "en";
    render(<App />);
    expect(await screen.findByLabelText("Text")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Paste from clipboard" }),
    ).toBeInTheDocument();
    await waitFor(() => expect(document.documentElement.lang).toBe("en"));
  });

  it("keeps the system language when the app gives none", async () => {
    handlers.language = reject("x");
    render(<App />);
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("language"));
    await act(async () => {});
    expect(screen.getByLabelText("ข้อความ")).toBeInTheDocument();
    await waitFor(() => expect(document.documentElement.lang).toBe("th"));
  });

  it("ignores an unknown language code", async () => {
    handlers.language = () => "fr";
    render(<App />);
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("language"));
    await act(async () => {});
    expect(screen.getByLabelText("ข้อความ")).toBeInTheDocument();
  });

  it("switches and saves the language", async () => {
    const user = userEvent.setup();
    render(<App />);
    await go("ตั้งค่า");
    const english = screen.getByRole("button", { name: "English" });
    expect(english).toHaveAttribute("aria-pressed", "false");
    await user.click(english);
    expect(invokeMock).toHaveBeenCalledWith("set_language", { lang: "en" });
    expect(await screen.findByLabelText("Device name")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "English" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await go("Send");
    expect(screen.getByLabelText("Text")).toBeInTheDocument();
    expect(
      screen.getByRole("region", { name: "Paired devices" }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("region", { name: "Received" }),
    ).toBeInTheDocument();
    await go("Devices");
    expect(
      screen.getByRole("region", { name: "Pair a device" }),
    ).toBeInTheDocument();
  });

  it("does nothing when the current language is chosen again", async () => {
    const user = userEvent.setup();
    render(<App />);
    await go("ตั้งค่า");
    await user.click(screen.getByRole("button", { name: "ไทย" }));
    expect(invokeMock).not.toHaveBeenCalledWith(
      "set_language",
      expect.anything(),
    );
  });

  it("stays put and says why when saving fails", async () => {
    handlers.set_language = reject("settings not saved");
    const user = userEvent.setup();
    render(<App />);
    await go("ตั้งค่า");
    await user.click(screen.getByRole("button", { name: "English" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "บันทึกการตั้งค่าไม่ได้",
    );
    expect(screen.getByLabelText("ชื่ออุปกรณ์")).toBeInTheDocument();
  });

  it("clears the old message when the language changes", async () => {
    handlers.read_clipboard = reject("clipboard has no text");
    const user = userEvent.setup();
    render(<App />);
    await user.click(screen.getByRole("button", { name: "วางจากคลิปบอร์ด" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "คลิปบอร์ดไม่มีข้อความ",
    );
    handlers.set_language = () => undefined;
    await go("ตั้งค่า");
    expect(screen.getByRole("alert")).toHaveTextContent("คลิปบอร์ดไม่มีข้อความ");
    await user.click(screen.getByRole("button", { name: "English" }));
    expect(await screen.findByLabelText("Device name")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
});

describe("pages", () => {
  it("starts on the send page and marks it current", () => {
    render(<App />);
    expect(screen.getByRole("button", { name: "ส่งข้อความ" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    expect(screen.getByRole("button", { name: "อุปกรณ์" })).not.toHaveAttribute(
      "aria-current",
    );
    expect(screen.queryByLabelText("IP:พอร์ต")).not.toBeInTheDocument();
    expect(screen.queryByLabelText("ชื่ออุปกรณ์")).not.toBeInTheDocument();
  });

  it("opens settings from the gear and comes back", async () => {
    render(<App />);
    await go("ตั้งค่า");
    expect(screen.getByRole("button", { name: "ตั้งค่า" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    expect(screen.getByLabelText("ชื่ออุปกรณ์")).toHaveAccessibleDescription(
      "ชื่อนี้คืออุปกรณ์ที่เครื่องอื่นเห็นตอนจับคู่และรับข้อความ",
    );
    expect(screen.queryByLabelText("ข้อความ")).not.toBeInTheDocument();
    await go("ส่งข้อความ");
    expect(screen.getByLabelText("ข้อความ")).toBeInTheDocument();
  });

  it("sends the user to Devices when nothing is paired", async () => {
    render(<App />);
    await go("ไปหน้าอุปกรณ์");
    expect(
      screen.getByRole("region", { name: "จับคู่อุปกรณ์" }),
    ).toBeInTheDocument();
  });

  it("keeps send and management apart", async () => {
    handlers.list_paired = () => [{ id: ID, name: "PC-2" }];
    render(<App />);
    await screen.findByRole("button", { name: "ส่งไปยัง PC-2" });
    expect(
      screen.queryByRole("button", { name: "หยุดชั่วคราว PC-2" }),
    ).not.toBeInTheDocument();
    await go("อุปกรณ์");
    expect(
      screen.getByRole("button", { name: "หยุดชั่วคราว PC-2" }),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "ส่งไปยัง PC-2" }),
    ).not.toBeInTheDocument();
  });

  it("marks the Devices tab while a pairing runs on another page", async () => {
    render(<App />);
    await go("อุปกรณ์");
    expect(screen.queryByText("กำลังจับคู่")).not.toBeInTheDocument();
    await go("รออุปกรณ์");
    expect(screen.queryByText("กำลังจับคู่")).not.toBeInTheDocument();
    await go("ส่งข้อความ");
    expect(screen.getByText("กำลังจับคู่")).toBeInTheDocument();
  });

  it("shows the theme choices and app info in settings", async () => {
    localStorage.clear();
    render(<App />);
    await go("ตั้งค่า");
    expect(screen.getByRole("button", { name: "ตามระบบ" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await go("มืด");
    expect(document.documentElement).toHaveClass("dark");
    expect(screen.getByRole("button", { name: "มืด" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await go("มืด");
    await go("สว่าง");
    expect(document.documentElement).not.toHaveClass("dark");
    const about = screen.getByRole("region", { name: "เกี่ยวกับแอป" });
    expect(within(about).getByText(__APP_VERSION__)).toBeInTheDocument();
    expect(within(about).getByText(/47321/)).toHaveTextContent(
      "47321 รับข้อความ · 47322 จับคู่",
    );
    localStorage.clear();
  });
});

describe("history search and favorites", () => {
  const two = () => [
    { id: 2, from: "PC-2", text: "สวัสดีครับ", fav: false },
    { id: 1, from: "PC-3", text: "hello", fav: false },
  ];
  const search = () =>
    screen.findByRole("searchbox", { name: "ค้นหาข้อความเข้า" });

  it("filters by a Thai query", async () => {
    handlers.list_incoming = two;
    const user = userEvent.setup();
    render(<App />);
    await user.type(await search(), "สวัสดี");
    expect(screen.getByText("สวัสดีครับ")).toBeInTheDocument();
    expect(screen.queryByText("hello")).not.toBeInTheDocument();
  });

  it("matches a decomposed sara am", async () => {
    handlers.list_incoming = () => [
      { id: 1, from: "PC-2", text: "ท\u0E4D\u0E32งาน", fav: false },
    ];
    const user = userEvent.setup();
    render(<App />);
    await user.type(await search(), "ทำ");
    expect(screen.getByText("ท\u0E4D\u0E32งาน")).toBeInTheDocument();
  });

  it("matches the sender name", async () => {
    handlers.list_incoming = two;
    const user = userEvent.setup();
    render(<App />);
    await user.type(await search(), "pc-3");
    expect(screen.getByText("hello")).toBeInTheDocument();
    expect(screen.queryByText("สวัสดีครับ")).not.toBeInTheDocument();
  });

  it("shows everything for a query of spaces", async () => {
    handlers.list_incoming = two;
    const user = userEvent.setup();
    render(<App />);
    await user.type(await search(), "   ");
    expect(screen.getByText("สวัสดีครับ")).toBeInTheDocument();
    expect(screen.getByText("hello")).toBeInTheDocument();
  });

  it("says when nothing matches", async () => {
    handlers.list_incoming = two;
    const user = userEvent.setup();
    render(<App />);
    await user.type(await search(), "zzz");
    expect(screen.getByText("ไม่พบข้อความที่ค้นหา")).toBeInTheDocument();
  });

  it("deletes one item", async () => {
    let items = two();
    handlers.list_incoming = () => items;
    handlers.remove_incoming = (args) => {
      items = items.filter((i) => i.id !== args?.id);
    };
    const user = userEvent.setup();
    render(<App />);
    await user.click(
      await screen.findByRole("button", { name: "ลบข้อความจาก PC-3: hello" }),
    );
    expect(invokeMock).toHaveBeenCalledWith("remove_incoming", { id: 1 });
    await waitFor(() =>
      expect(screen.queryByText("hello")).not.toBeInTheDocument(),
    );
    expect(screen.getByText("สวัสดีครับ")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "ข้อความเข้า" })).toHaveFocus();
  });

  it("stars an item", async () => {
    let items = two();
    handlers.list_incoming = () => items;
    handlers.favorite_incoming = (args) => {
      items = items.map((i) =>
        i.id === args?.id ? { ...i, fav: args?.on === true } : i,
      );
    };
    const user = userEvent.setup();
    render(<App />);
    const star = await screen.findByRole("button", {
      name: "รายการโปรดจาก PC-2: สวัสดีครับ",
    });
    expect(star).toHaveAttribute("aria-pressed", "false");
    await user.click(star);
    expect(invokeMock).toHaveBeenCalledWith("favorite_incoming", {
      id: 2,
      on: true,
    });
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: "รายการโปรดจาก PC-2: สวัสดีครับ" }),
      ).toHaveAttribute("aria-pressed", "true"),
    );
  });

  it("unstars a favorite", async () => {
    handlers.list_incoming = () => [
      { id: 1, from: "PC-2", text: "a", fav: true },
    ];
    handlers.favorite_incoming = () => undefined;
    const user = userEvent.setup();
    render(<App />);
    await user.click(
      await screen.findByRole("button", { name: "รายการโปรดจาก PC-2: a" }),
    );
    expect(invokeMock).toHaveBeenCalledWith("favorite_incoming", {
      id: 1,
      on: false,
    });
  });

  it("shows a refused favorite", async () => {
    handlers.list_incoming = two;
    handlers.favorite_incoming = reject("favorite limit");
    const user = userEvent.setup();
    render(<App />);
    await user.click(
      await screen.findByRole("button", {
        name: "รายการโปรดจาก PC-2: สวัสดีครับ",
      }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "รายการโปรดเต็ม 50 รายการ",
    );
  });

  it("shows a failed delete", async () => {
    handlers.list_incoming = two;
    handlers.remove_incoming = reject("history unavailable");
    const user = userEvent.setup();
    render(<App />);
    await user.click(
      await screen.findByRole("button", { name: "ลบข้อความจาก PC-2: สวัสดีครับ" }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "เปลี่ยนรายการนี้ไม่ได้",
    );
    expect(screen.getByText("สวัสดีครับ")).toBeInTheDocument();
  });

  it("labels item buttons in English", async () => {
    handlers.language = () => "en";
    handlers.list_incoming = two;
    render(<App />);
    expect(
      await screen.findByRole("button", {
        name: "Favorite from PC-2: สวัสดีครับ",
      }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Delete text from PC-2: สวัสดีครับ" }),
    ).toBeInTheDocument();
  });

  it("names each item's buttons by its text", async () => {
    handlers.list_incoming = () => [
      { id: 2, from: "PC-2", text: "b\nline", fav: false },
      { id: 1, from: "PC-2", text: "x".repeat(40), fav: false },
    ];
    handlers.remove_incoming = () => undefined;
    const user = userEvent.setup();
    render(<App />);
    await screen.findByRole("button", { name: "ลบข้อความจาก PC-2: b line" });
    await user.click(
      screen.getByRole("button", {
        name: `ลบข้อความจาก PC-2: ${"x".repeat(30)}…`,
      }),
    );
    expect(invokeMock).toHaveBeenCalledWith("remove_incoming", { id: 1 });
  });

  it("clearing the list hides an item error", async () => {
    handlers.list_incoming = two;
    handlers.remove_incoming = reject("item not found");
    handlers.clear_incoming = () => undefined;
    const user = userEvent.setup();
    render(<App />);
    await user.click(
      await screen.findByRole("button", {
        name: "ลบข้อความจาก PC-2: สวัสดีครับ",
      }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "ไม่พบรายการนี้แล้ว",
    );
    await user.click(screen.getByRole("button", { name: "ล้าง" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("has no search box when nothing was received", async () => {
    render(<App />);
    await screen.findByText("ยังไม่มีข้อความเข้า");
    expect(screen.queryByRole("searchbox")).not.toBeInTheDocument();
  });
});

describe("images", () => {
  const PAIRED = [{ id: ID, name: "PC-2" }];
  const FOUND = [{ id: ID, addr: "192.168.1.5:47321", manual: false }];
  const IMAGE = {
    id: 1,
    from: "PC-2",
    mime: "image/png",
    size: 2048,
    width: 3,
    height: 2,
  };
  const URL = "data:image/png;base64,AAAA";
  const imageButton = () =>
    screen.getByRole("button", { name: "ส่งภาพจากคลิปบอร์ดไปยัง PC-2" });

  async function online() {
    handlers.list_paired = () => PAIRED;
    handlers.list_devices = () => FOUND;
    const user = userEvent.setup();
    render(<App />);
    await screen.findByText("ออนไลน์");
    return user;
  }

  afterEach(() => {
    vi.useRealTimers();
  });

  it("sends the clipboard image without any text", async () => {
    handlers.send_image = () => undefined;
    const user = await online();
    expect(imageButton()).toBeEnabled();
    await user.click(imageButton());
    expect(invokeMock).toHaveBeenCalledWith("send_image", { id: ID });
    expect(await screen.findByRole("status")).toHaveTextContent("ส่งแล้ว");
  });

  it("disables the image button for an unreachable device", async () => {
    handlers.list_paired = () => PAIRED;
    handlers.list_devices = () => [];
    render(<App />);
    await screen.findByText("ออฟไลน์");
    expect(imageButton()).toBeDisabled();
  });

  it.each([
    ["image exceeds 10 MiB", "ภาพใหญ่เกิน 10 MiB"],
    [
      "device has no room for the image",
      "อุปกรณ์ปลายทางไม่มีที่ว่างสำหรับภาพนี้ ให้ลบภาพที่ปลายทางก่อน",
    ],
    ["unsupported image", "รองรับเฉพาะภาพ PNG หรือ JPEG"],
    ["device does not support images", "อุปกรณ์ปลายทางยังรับภาพไม่ได้"],
    ["images not supported on this device", "อุปกรณ์นี้ยังไม่รองรับภาพ"],
    ["clipboard has no image", "คลิปบอร์ดไม่มีภาพ"],
  ])("shows %s in Thai", async (label, thai) => {
    handlers.send_image = reject(label);
    const user = await online();
    await user.click(imageButton());
    expect(await screen.findByRole("alert")).toHaveTextContent(thai);
  });

  it("shows received images with a preview fetched once", async () => {
    vi.useFakeTimers();
    handlers.list_images = () => [IMAGE];
    handlers.image_preview = () => URL;
    render(<App />);
    await act(async () => vi.advanceTimersByTime(0));
    expect(
      screen.getByRole("heading", { name: "ภาพที่ได้รับ (เฉพาะรอบนี้)" }),
    ).toBeInTheDocument();
    const img = screen.getByRole("img", { name: "ภาพจาก PC-2" });
    expect(img).toHaveAttribute("src", URL);
    expect(screen.getByText("3×2 · 2 KiB")).toBeInTheDocument();
    await act(async () => vi.advanceTimersByTime(4000));
    const previews = invokeMock.mock.calls.filter(
      ([c]) => c === "image_preview",
    );
    expect(previews).toEqual([["image_preview", { id: 1 }]]);
  });

  it("copies and deletes a received image", async () => {
    let list = [IMAGE];
    handlers.list_images = () => list;
    handlers.image_preview = () => URL;
    handlers.copy_image = () => undefined;
    handlers.remove_image = () => {
      list = [];
    };
    const user = userEvent.setup();
    render(<App />);
    await user.click(
      await screen.findByRole("button", { name: "คัดลอกภาพจาก PC-2" }),
    );
    expect(invokeMock).toHaveBeenCalledWith("copy_image", { id: 1 });
    expect(await screen.findByText("คัดลอกแล้ว")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "ลบภาพจาก PC-2" }));
    expect(invokeMock).toHaveBeenCalledWith("remove_image", { id: 1 });
    await waitFor(() =>
      expect(
        screen.queryByRole("img", { name: "ภาพจาก PC-2" }),
      ).not.toBeInTheDocument(),
    );
    expect(screen.getByRole("heading", { name: "Pastevia" })).toHaveFocus();
  });

  it("explains a failed image copy", async () => {
    handlers.list_images = () => [IMAGE];
    handlers.image_preview = () => URL;
    handlers.copy_image = reject("images not supported on this device");
    const user = userEvent.setup();
    render(<App />);
    await user.click(
      await screen.findByRole("button", { name: "คัดลอกภาพจาก PC-2" }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "อุปกรณ์นี้ยังไม่รองรับภาพ",
    );
  });

  it("renders no image section without images", async () => {
    handlers.list_images = () => [];
    render(<App />);
    await screen.findByText("ยังไม่มีข้อความเข้า");
    expect(
      screen.queryByRole("heading", { name: "ภาพที่ได้รับ (เฉพาะรอบนี้)" }),
    ).not.toBeInTheDocument();
  });

  it("keeps working when the image list fails", async () => {
    handlers.list_images = reject("boom");
    render(<App />);
    await screen.findByText("ยังไม่มีข้อความเข้า");
    expect(
      screen.queryByRole("heading", { name: "ภาพที่ได้รับ (เฉพาะรอบนี้)" }),
    ).not.toBeInTheDocument();
  });
});

function Rows() {
  return (
    <PairedList
      pairing={usePairing()}
      online={new Set([ID])}
      viaManual={false}
      viaRelay={false}
      paused={new Set()}
      canSend
      onSend={() => {}}
      canSendImage
      onSendImage={() => {}}
    />
  );
}

describe("formatted text", () => {
  const WEB = "fedcba9876543210fedcba9876543210";
  const NAME = "ส่งแบบคงรูปแบบจากคลิปบอร์ดไปยัง PC-2";
  const RICH = {
    id: 4,
    from: "PC-2",
    text: "bold link",
    fav: false,
    links: ["https://example.com/a", "https://example.org/b"],
  };

  async function online() {
    handlers.list_paired = () => [
      { id: ID, name: "PC-2" },
      { id: WEB, name: "Chrome", kind: "web" },
    ];
    handlers.list_devices = () => [
      { id: ID, addr: "192.168.1.5:47321", manual: false },
      { id: WEB, addr: "192.168.1.6:47321", manual: false },
    ];
    const user = userEvent.setup();
    render(<App />);
    await screen.findAllByText("ออนไลน์");
    return user;
  }

  const button = (name = NAME) => screen.getByRole("button", { name });

  it("sends the clipboard with its format", async () => {
    let finish = (_: boolean) => {};
    handlers.send_rich = () =>
      new Promise<boolean>((resolve) => {
        finish = resolve;
      });
    const user = await online();
    expect(button()).toHaveTextContent("คงรูปแบบ");
    await user.click(button());
    expect(invokeMock).toHaveBeenCalledWith("send_rich", { id: ID });
    expect(button()).toBeDisabled();
    await act(async () => finish(true));
    expect(screen.getByRole("status")).toHaveTextContent(/^ส่งแล้ว$/);
    expect(button()).toBeEnabled();
  });

  it("is disabled for a web browser", async () => {
    await online();
    expect(button("ส่งแบบคงรูปแบบจากคลิปบอร์ดไปยัง Chrome")).toBeDisabled();
  });

  it("is absent like the file button outside Windows", async () => {
    handlers.list_paired = () => [{ id: ID, name: "PC-2" }];
    render(<Rows />);
    await screen.findByText("PC-2");
    expect(screen.getAllByRole("button")).toHaveLength(2);
  });

  it("says when the format could not be kept", async () => {
    handlers.send_rich = () => false;
    const user = await online();
    await user.click(button());
    expect(
      await screen.findByText("ส่งเป็นข้อความล้วน เพราะคงรูปแบบไม่ได้"),
    ).toHaveRole("status");
  });

  it.each([
    [
      "formatted text is not sent to a web browser",
      "ส่งแบบคงรูปแบบไปยังเว็บเบราว์เซอร์ไม่ได้",
    ],
    [
      "device does not support formatted text",
      "อุปกรณ์ปลายทางยังรับแบบคงรูปแบบไม่ได้ กดส่งแทนได้",
    ],
    [
      "device has no room for the text",
      "อุปกรณ์ปลายทางไม่มีที่ว่างสำหรับข้อความนี้ ให้ลบรายการที่ปลายทางก่อน",
    ],
    ["formatted text refused", "อุปกรณ์ปลายทางไม่รับรูปแบบนี้ กดส่งแทนได้"],
  ])("explains %s", async (label, thai) => {
    handlers.send_rich = reject(label);
    const user = await online();
    await user.click(button());
    expect(await screen.findByRole("alert")).toHaveTextContent(thai);
  });

  it("lists every target as text and copies the item", async () => {
    handlers.list_incoming = () => [RICH];
    handlers.copy_incoming = () => undefined;
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByText("ลิงก์ 2 รายการ")).toBeInTheDocument();
    for (const target of RICH.links) {
      expect(screen.getByText(target)).toBeInTheDocument();
    }
    expect(screen.queryByRole("link")).toBeNull();
    await user.click(button("คัดลอกข้อความจาก PC-2"));
    expect(invokeMock).toHaveBeenCalledWith("copy_incoming", { id: 4 });
    expect(invokeMock).not.toHaveBeenCalledWith(
      "write_clipboard",
      expect.anything(),
    );
    expect(await screen.findByText("คัดลอกแล้ว")).toBeInTheDocument();
  });

  it("copies an item that lost its format as plain text", async () => {
    handlers.list_incoming = () => [{ ...RICH, links: null }];
    handlers.write_clipboard = () => undefined;
    const user = userEvent.setup();
    render(<App />);
    const copy = await screen.findByRole("button", {
      name: "คัดลอกข้อความจาก PC-2",
    });
    expect(screen.queryByText(/^ลิงก์/)).toBeNull();
    await user.click(copy);
    expect(invokeMock).toHaveBeenCalledWith("write_clipboard", {
      text: "bold link",
    });
  });

  it("shows no link heading for formatted text without links", async () => {
    handlers.list_incoming = () => [{ ...RICH, links: [] }];
    render(<App />);
    await screen.findByText("bold link");
    expect(screen.queryByText(/^ลิงก์/)).toBeNull();
  });
});

describe("files", () => {
  const WEB = "fedcba9876543210fedcba9876543210";
  const FILE = { id: 3, from: "PC-2", name: "report.pdf", size: 2048 };
  const OTHER = { id: 4, from: "PC-3", name: "a.txt", size: 0 };
  const HEADING = "ไฟล์ที่ได้รับ (เก็บไว้ 10 นาที)";

  const button = (name: string) => screen.getByRole("button", { name });
  const sendButton = (to = "PC-2") => button(`ส่งไฟล์จากคลิปบอร์ดไปยัง ${to}`);

  async function online() {
    handlers.list_paired = () => [
      { id: ID, name: "PC-2" },
      { id: WEB, name: "Chrome", kind: "web" },
    ];
    handlers.list_devices = () => [
      { id: ID, addr: "192.168.1.5:47321", manual: false },
      { id: WEB, addr: "192.168.1.6:47321", manual: false },
    ];
    const user = userEvent.setup();
    render(<App />);
    await screen.findAllByText("ออนไลน์");
    return user;
  }

  async function listed(files = [FILE]) {
    handlers.list_files = () => files;
    const user = userEvent.setup();
    render(<App />);
    await screen.findByText(files[0].name);
    return user;
  }

  it("sends the copied file and waits for it", async () => {
    let finish = () => {};
    handlers.send_file = () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      });
    const user = await online();
    expect(sendButton()).toHaveTextContent("ไฟล์");
    await user.click(sendButton());
    expect(invokeMock).toHaveBeenCalledWith("send_file", { id: ID });
    expect(sendButton()).toBeDisabled();
    await act(async () => finish());
    expect(screen.getByRole("status")).toHaveTextContent(/^ส่งแล้ว$/);
    expect(sendButton()).toBeEnabled();
  });

  it("is disabled for a web browser", async () => {
    await online();
    expect(sendButton("Chrome")).toBeDisabled();
  });

  it("is disabled for an unreachable device", async () => {
    handlers.list_paired = () => [{ id: ID, name: "PC-2" }];
    render(<App />);
    await screen.findByText("ออฟไลน์");
    expect(sendButton()).toBeDisabled();
  });

  it("explains a refused file", async () => {
    handlers.send_file = reject("only one file can be sent");
    const user = await online();
    await user.click(sendButton());
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "ส่งได้ครั้งละหนึ่งไฟล์ และส่งโฟลเดอร์ไม่ได้",
    );
  });

  it("lists name, size and sender without a way to open", async () => {
    await listed();
    const section = screen.getByRole("region", { name: HEADING });
    expect(section).toHaveTextContent("report.pdf");
    expect(section).toHaveTextContent("2 KiB");
    expect(section).toHaveTextContent("PC-2");
    const names = within(section)
      .getAllByRole("button")
      .map((b) => b.getAttribute("aria-label"));
    expect(names).toEqual(["บันทึกไฟล์ report.pdf", "ลบไฟล์ report.pdf"]);
    expect(within(section).queryByRole("link")).not.toBeInTheDocument();
  });

  it("saves by id and says so after the file is gone", async () => {
    let list = [FILE];
    const user = await listed();
    handlers.list_files = () => list;
    handlers.save_file = () => {
      list = [];
      return true;
    };
    await user.click(button("บันทึกไฟล์ report.pdf"));
    expect(invokeMock).toHaveBeenCalledWith("save_file", { id: 3 });
    expect(await screen.findByText("บันทึก report.pdf แล้ว")).toHaveRole("status");
    expect(screen.queryByText("report.pdf")).not.toBeInTheDocument();
  });

  it("disables every file button while the dialog is open", async () => {
    let close = (_: boolean) => {};
    handlers.save_file = () =>
      new Promise<boolean>((resolve) => {
        close = resolve;
      });
    const user = await listed([FILE, OTHER]);
    await user.click(button("บันทึกไฟล์ report.pdf"));
    for (const name of ["report.pdf", "a.txt"]) {
      expect(button(`บันทึกไฟล์ ${name}`)).toBeDisabled();
      expect(button(`ลบไฟล์ ${name}`)).toBeDisabled();
    }
    await act(async () => close(false));
    expect(button("บันทึกไฟล์ report.pdf")).toBeEnabled();
    expect(screen.queryByText(/^บันทึก .*แล้ว$/)).not.toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("explains a failed save and keeps the file", async () => {
    handlers.save_file = reject("a file with the safe name already exists");
    const user = await listed();
    await user.click(button("บันทึกไฟล์ report.pdf"));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "มีไฟล์ชื่อที่ปลอดภัยนี้อยู่แล้ว เลือกชื่ออื่น",
    );
    expect(screen.getByText("report.pdf")).toBeInTheDocument();
  });

  it("deletes a file", async () => {
    let list = [FILE];
    const user = await listed();
    handlers.list_files = () => list;
    handlers.remove_file = () => {
      list = [];
    };
    await user.click(button("ลบไฟล์ report.pdf"));
    expect(invokeMock).toHaveBeenCalledWith("remove_file", { id: 3 });
    await waitFor(() =>
      expect(
        screen.queryByRole("region", { name: HEADING }),
      ).not.toBeInTheDocument(),
    );
    expect(screen.getByRole("heading", { name: "Pastevia" })).toHaveFocus();
  });

  it("shows nothing when the file list fails", async () => {
    handlers.list_files = reject("boom");
    render(<App />);
    await screen.findByText("ยังไม่มีข้อความเข้า");
    expect(
      screen.queryByRole("region", { name: HEADING }),
    ).not.toBeInTheDocument();
  });
});

it("highlights only the received text that was copied last", async () => {
  handlers.list_incoming = () => [
    { id: 2, from: "PC-2", text: "second", fav: false },
    { id: 1, from: "PC-1", text: "first", fav: false },
  ];
  render(<App />);
  expect((await screen.findByText("first")).tagName).toBe("P");
  await go("คัดลอกข้อความจาก PC-1");
  expect(screen.getByText("first").tagName).toBe("MARK");
  expect(screen.getByText("second").tagName).toBe("P");
  await go("คัดลอกข้อความจาก PC-2");
  expect(screen.getByText("first").tagName).toBe("P");
  expect(screen.getByText("second").tagName).toBe("MARK");
});

const account = (more: object) => ({
  state: "signedOut",
  devices: [],
  joined: false,
  canJoin: false,
  revoked: false,
  approval: { step: "idle" },
  offline: false,
  relay: false,
  error: null,
  ...more,
});

it("hides the account section when this build has no account server", async () => {
  handlers.account_status = () => account({ state: "off" });
  render(<App />);
  await userEvent.click(await screen.findByRole("button", { name: "ตั้งค่า" }));
  expect(screen.queryByRole("group", { name: "บัญชี" })).toBeNull();
});

it("counts the account's relay as a relay", async () => {
  handlers.list_paired = () => [{ id: "a", name: "phone", kind: "app" }];
  handlers.account_status = () => account({ state: "signedIn", relay: true });
  render(<App />);
  expect(await screen.findByText("ผ่าน relay")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "ตั้งค่า" }));
  expect(screen.getByRole("group", { name: "บัญชี" })).toBeInTheDocument();
});

it("leaves unpairing an account device to the account section", async () => {
  handlers.list_paired = () => [
    { id: "a", name: "phone", kind: "app", account: true },
    { id: "b", name: "PC-2", kind: "app", account: false },
  ];
  render(<App />);
  await userEvent.click(await screen.findByRole("button", { name: "อุปกรณ์" }));
  expect(await screen.findByText("อยู่ในบัญชี")).toBeVisible();
  expect(
    screen.queryByRole("button", { name: "ยกเลิกการจับคู่ phone" }),
  ).toBeNull();
  expect(
    screen.getByRole("button", { name: "ยกเลิกการจับคู่ PC-2" }),
  ).toBeVisible();
});
