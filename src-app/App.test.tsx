import { invoke } from "@tauri-apps/api/core";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import App from "./App";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const invokeMock = vi.mocked(invoke);

type Handler = (args?: Record<string, unknown>) => unknown;
let handlers: Record<string, Handler>;

// Each command answers from `handlers`; a thrown string becomes a rejection.
beforeEach(() => {
  handlers = { list_devices: () => [] };
  invokeMock.mockReset();
  invokeMock.mockImplementation(async (cmd, args) =>
    handlers[cmd]?.(args as Record<string, unknown>),
  );
});

const reject = (msg: string) => () => {
  throw msg;
};

const ID = "0123456789abcdef0123456789abcdef";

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
  const devices = screen.getByRole("region", { name: "อุปกรณ์" });
  expect(await within(devices).findByText("01234567")).toBeInTheDocument();
  expect(within(devices).getByText("192.168.1.5:47321")).toBeInTheDocument();
});

it("shows a manual entry label", async () => {
  handlers.list_devices = () => [
    { id: "manual-10.0.0.7:5000", addr: "10.0.0.7:5000", manual: true },
  ];
  render(<App />);
  expect(await screen.findByText("กรอกเอง")).toBeInTheDocument();
  expect(screen.getByText("10.0.0.7:5000")).toBeInTheDocument();
});

it("shows the empty device state", async () => {
  render(<App />);
  expect(await screen.findByText("ยังไม่พบอุปกรณ์")).toBeInTheDocument();
});

it("keeps the last list when a refresh fails", async () => {
  vi.useFakeTimers();
  try {
    handlers.list_devices = () => [
      { id: ID, addr: "192.168.1.5:47321", manual: false },
    ];
    render(<App />);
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

it("shows a Thai error for a bad IP", async () => {
  handlers.add_device = reject("invalid address");
  const user = userEvent.setup();
  render(<App />);
  await user.type(screen.getByLabelText("IP:พอร์ต"), "nope");
  await user.click(screen.getByRole("button", { name: "เพิ่ม" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("ที่อยู่ IP ไม่ถูกต้อง");
  expect(screen.getByLabelText("IP:พอร์ต")).toHaveValue("nope");
});

it("shows a Thai error when the manual list is full", async () => {
  handlers.add_device = reject("device list full");
  const user = userEvent.setup();
  render(<App />);
  await user.type(screen.getByLabelText("IP:พอร์ต"), "10.0.0.1");
  await user.click(screen.getByRole("button", { name: "เพิ่ม" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("รายการอุปกรณ์เต็ม");
});

it("add is disabled while the field is empty", async () => {
  const user = userEvent.setup();
  render(<App />);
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
  expect(screen.getByLabelText("IP:พอร์ต")).toHaveFocus();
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
