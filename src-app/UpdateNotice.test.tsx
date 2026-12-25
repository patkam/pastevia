import { invoke } from "@tauri-apps/api/core";
import { act, fireEvent, render, screen } from "@testing-library/react";
import App from "./App";
import { findNewerApk } from "./release";
import { UpdateNotice } from "./UpdateNotice";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("./release", () => ({ findNewerApk: vi.fn() }));
const invokeMock = vi.mocked(invoke);
const find = vi.mocked(findNewerApk);

const HOUR = 60 * 60 * 1000;
const TITLE = "มี Pastevia รุ่น 9.0.0 แล้ว";

let visibility: DocumentVisibilityState;

beforeEach(() => {
  vi.useFakeTimers();
  visibility = "visible";
  vi.spyOn(document, "visibilityState", "get").mockImplementation(
    () => visibility,
  );
  invokeMock.mockReset().mockResolvedValue(undefined);
  find.mockReset().mockResolvedValue("9.0.0");
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const answer = (update_checks: boolean) => {
  const answers: Record<string, unknown> = {
    auto_sync_state: { on: false, paused: [] },
    device_name: "Phone",
    history_days: 7,
    pairing_status: { state: "idle" },
    relay_config: null,
    take_shared: "",
    update_checks,
  };
  invokeMock.mockImplementation(async (cmd) =>
    cmd in answers ? answers[cmd] : [],
  );
};
const show = (ui = <UpdateNotice />) => act(async () => render(ui));
const press = (name: string) =>
  act(async () => {
    fireEvent.click(screen.getByRole("button", { name }));
  });
const comeBackAfter = (ms: number) =>
  act(async () => {
    vi.advanceTimersByTime(ms);
    document.dispatchEvent(new Event("visibilitychange"));
  });

it("tells about a newer version and opens its page", async () => {
  await show();
  expect(find).toHaveBeenCalledWith(__APP_VERSION__);
  expect(screen.getByRole("status")).toHaveTextContent(TITLE);
  await press("ไปหน้าอัปเดต");
  expect(invokeMock).toHaveBeenCalledWith("open_update_page", {
    version: "9.0.0",
  });
  expect(screen.queryByRole("alert")).toBeNull();
});

it("says so when the page does not open", async () => {
  invokeMock.mockRejectedValueOnce("update page unavailable");
  await show();
  await press("ไปหน้าอัปเดต");
  expect(screen.getByRole("alert")).toHaveTextContent("เปิดหน้าอัปเดตไม่ได้");
  await press("ไปหน้าอัปเดต");
  expect(screen.queryByRole("alert")).toBeNull();
});

it("stays quiet when there is nothing newer", async () => {
  find.mockResolvedValue(null);
  await show();
  expect(screen.queryByRole("status")).toBeNull();
});

it("goes away until an even newer version comes", async () => {
  await show();
  await press("ไว้ทีหลัง");
  expect(screen.queryByText(TITLE)).toBeNull();
  await comeBackAfter(24 * HOUR);
  expect(find).toHaveBeenCalledTimes(2);
  expect(screen.queryByText(TITLE)).toBeNull();
  find.mockResolvedValue("9.0.1");
  await comeBackAfter(24 * HOUR);
  expect(screen.getByText("มี Pastevia รุ่น 9.0.1 แล้ว")).toBeInTheDocument();
});

it("asks at most once a day, and not from the background", async () => {
  await show();
  await comeBackAfter(23 * HOUR);
  expect(find).toHaveBeenCalledTimes(1);
  visibility = "hidden";
  await comeBackAfter(2 * HOUR);
  expect(find).toHaveBeenCalledTimes(1);
  visibility = "visible";
  await comeBackAfter(0);
  expect(find).toHaveBeenCalledTimes(2);
});

it("is silent offline and tries again when the app comes back", async () => {
  find.mockRejectedValueOnce(new TypeError("offline"));
  await show();
  expect(screen.queryByRole("status")).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
  await comeBackAfter(HOUR);
  expect(screen.getByText(TITLE)).toBeInTheDocument();
});

it("is part of the Android app only", async () => {
  answer(true);
  await show(<App updateNotice />);
  expect(screen.getByText(TITLE)).toBeInTheDocument();
  find.mockClear();
  await show(<App />);
  expect(find).not.toHaveBeenCalled();
});

it("stops asking GitHub when update checks are off", async () => {
  answer(true);
  await show(<App updateNotice />);
  await press("ตั้งค่า");
  const box = screen.getByRole("checkbox", {
    name: "ตรวจหาเวอร์ชันใหม่ให้อัตโนมัติ",
  });
  expect(box).toBeChecked();
  await act(async () => {
    fireEvent.click(box);
  });
  expect(invokeMock).toHaveBeenCalledWith("set_update_checks", { on: false });
  expect(screen.queryByText(TITLE)).toBeNull();
  find.mockClear();
  await comeBackAfter(48 * HOUR);
  expect(find).not.toHaveBeenCalled();
});

it("does not ask GitHub when update checks were turned off before", async () => {
  answer(false);
  await show(<App updateNotice />);
  expect(find).not.toHaveBeenCalled();
});
