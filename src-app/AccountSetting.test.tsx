import { invoke } from "@tauri-apps/api/core";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { AccountSetting, type AccountStatus } from "./AccountSetting";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const invokeMock = vi.mocked(invoke);

const base: AccountStatus = {
  state: "signedOut",
  devices: [],
  offline: false,
  relay: false,
  error: null,
};
const signedIn: AccountStatus = {
  ...base,
  state: "signedIn",
  relay: true,
  devices: [
    { id: "a", name: "desk", own: true, paired: false },
    { id: "b", name: "phone", own: false, paired: true },
    { id: "c", name: "Your iPhone", own: false, paired: false },
  ],
};
const reload = vi.fn(async () => {});

beforeEach(() => {
  invokeMock.mockReset();
  invokeMock.mockResolvedValue(undefined);
  reload.mockClear();
});

const show = (status: AccountStatus) =>
  render(<AccountSetting status={status} reload={reload} />);
const button = (name: string) => screen.getByRole("button", { name });

it("signs in and reloads", async () => {
  show(base);
  await userEvent.click(button("ลงชื่อเข้าใช้ด้วย Google"));
  expect(invokeMock).toHaveBeenCalledExactlyOnceWith("account_sign_in");
  expect(reload).toHaveBeenCalledOnce();
});

it("explains why a sign-in could not start", async () => {
  invokeMock.mockRejectedValue("browser did not open");
  show({ ...base, error: "sign-in expired" });
  expect(screen.getByRole("alert")).toHaveTextContent("หมดเวลาลงชื่อเข้าใช้");
  await userEvent.click(button("ลงชื่อเข้าใช้ด้วย Google"));
  expect(screen.getByRole("alert")).toHaveTextContent("เปิดเบราว์เซอร์ไม่ได้");
});

it("falls back for an unknown code from the server", () => {
  show({ ...base, error: "<b>odd</b>" });
  expect(screen.getByRole("alert")).toHaveTextContent("ทำรายการกับบัญชีไม่สำเร็จ");
});

it("can cancel while the browser is open", async () => {
  show({ ...base, state: "waiting" });
  expect(screen.getByRole("status")).toHaveTextContent("ในเบราว์เซอร์");
  await userEvent.click(button("ยกเลิก"));
  expect(invokeMock).toHaveBeenCalledExactlyOnceWith("account_cancel");
});

it("tells own, paired and unpaired devices apart", () => {
  show({ ...signedIn, offline: true });
  const rows = within(
    screen.getByRole("list", { name: "อุปกรณ์ในบัญชี" }),
  ).getAllByRole("listitem");
  expect(rows.map((r) => r.textContent)).toEqual([
    "deskเครื่องนี้",
    "phoneจับคู่แล้ว",
    "Your iPhoneยังไม่ได้จับคู่",
  ]);
  expect(screen.getByRole("status")).toHaveTextContent("ติดต่อเซิร์ฟเวอร์");
});

it("signs out", async () => {
  show(signedIn);
  await userEvent.click(button("ออกจากระบบ"));
  expect(invokeMock).toHaveBeenCalledExactlyOnceWith("account_sign_out");
});

it("asks before deleting the account", async () => {
  show(signedIn);
  await userEvent.click(button("ลบบัญชี"));
  expect(button("ยกเลิก")).toHaveFocus();
  await userEvent.click(button("ยกเลิก"));
  expect(invokeMock).not.toHaveBeenCalled();
  await userEvent.click(button("ลบบัญชี"));
  await userEvent.click(button("ลบถาวร"));
  expect(invokeMock).toHaveBeenCalledExactlyOnceWith("account_delete");
});

it("keeps focus in the section when its buttons change", async () => {
  const view = show(base);
  await userEvent.click(button("ลงชื่อเข้าใช้ด้วย Google"));
  view.rerender(
    <AccountSetting status={{ ...base, state: "waiting" }} reload={reload} />,
  );
  expect(screen.getByRole("group", { name: "บัญชี" })).toHaveFocus();
});
