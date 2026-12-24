import { invoke } from "@tauri-apps/api/core";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import {
  type AccountDevice,
  AccountSetting,
  type AccountStatus,
  type Approval,
} from "./AccountSetting";
import { MESSAGES, MessagesContext } from "./i18n";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const invokeMock = vi.mocked(invoke);

const base: AccountStatus = {
  state: "signedOut",
  devices: [],
  joined: false,
  canJoin: false,
  revoked: false,
  approval: { step: "idle" },
  offline: false,
  relay: false,
  error: null,
};
const device = (
  id: string,
  name: string,
  more: Partial<AccountDevice> = {},
): AccountDevice => ({
  id,
  name,
  own: false,
  paired: false,
  member: false,
  listed: true,
  addable: false,
  by: null,
  drops: [],
  ...more,
});
const signedIn: AccountStatus = {
  ...base,
  joined: true,
  state: "signedIn",
  relay: true,
  devices: [
    device("a", "desk", { own: true, member: true }),
    device("b", "phone", { member: true, paired: true, drops: ["tablet"] }),
    device("t", "tablet", { member: true, by: "phone" }),
    device("o", "old", { member: true, listed: false }),
    device("l", "lan", { paired: true, addable: true }),
    device("c", "Your iPhone", { addable: true }),
  ],
};
const newcomer: AccountStatus = {
  ...signedIn,
  joined: false,
  canJoin: true,
  devices: [
    device("c", "new", { own: true }),
    device("a", "desk"),
    device("l", "lan", { paired: true }),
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
const during = (approval: Approval) => show({ ...signedIn, approval });
const calls = () =>
  invokeMock.mock.calls.filter(([command]) => command !== "account_refresh");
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
    "phoneอนุมัติแล้วนำออก",
    "tabletเพิ่มโดย phoneนำออก",
    "oldเซิร์ฟเวอร์ไม่แสดงเครื่องนี้แล้ว ยังเชื่อถือกันอยู่จนกว่าคุณจะนำออกนำออก",
    "lanจับคู่ในวง LAN ยังไม่ได้เพิ่มในบัญชีเพิ่มนำออก",
    "Your iPhoneยังไม่ได้อนุมัติเพิ่มนำออก",
  ]);
  expect(screen.getByRole("status")).toHaveTextContent("ติดต่อเซิร์ฟเวอร์");
});

it("signs out", async () => {
  show(signedIn);
  await userEvent.click(button("ออกจากระบบ"));
  expect(calls()).toEqual([["account_sign_out"]]);
});

it("asks before deleting the account", async () => {
  show(signedIn);
  await userEvent.click(button("ลบบัญชี"));
  expect(button("ยกเลิก")).toHaveFocus();
  await userEvent.click(button("ยกเลิก"));
  expect(calls()).toEqual([]);
  await userEvent.click(button("ลบบัญชี"));
  await userEvent.click(button("ลบถาวร"));
  expect(calls()).toEqual([["account_delete"]]);
});

it("keeps focus in the section when its buttons change", async () => {
  const view = show(base);
  await userEvent.click(button("ลงชื่อเข้าใช้ด้วย Google"));
  view.rerender(
    <AccountSetting status={{ ...base, state: "waiting" }} reload={reload} />,
  );
  expect(screen.getByRole("group", { name: "บัญชี" })).toHaveFocus();
});

it("adds a listed device", async () => {
  show(signedIn);
  await userEvent.click(button("เพิ่ม Your iPhone"));
  expect(calls()).toEqual([["account_add", { id: "c" }]]);
});

it("names every device that goes before removing one", async () => {
  show(signedIn);
  await userEvent.click(button("นำ phone ออก"));
  expect(screen.getByText(/เลิกเชื่อถือ phone, tablet ใช่ไหม/)).toBeVisible();
  await userEvent.click(button("นำออก"));
  expect(calls()).toEqual([["account_remove", { id: "b" }]]);
});

it("removes a device that was never approved from the list only", async () => {
  show(signedIn);
  await userEvent.click(button("นำ Your iPhone ออก"));
  expect(screen.getByText("นำ Your iPhone ออกจากรายชื่อใช่ไหม")).toBeVisible();
});

it("lets a new device wait, join a paired one or start over", async () => {
  show(newcomer);
  expect(
    screen.queryByRole("button", { name: "นำ desk ออก" }),
  ).not.toBeInTheDocument();
  await userEvent.click(button("รออนุมัติ"));
  await userEvent.click(button("เข้าร่วมผ่าน lan"));
  await userEvent.click(button("เริ่มใหม่ด้วยเครื่องนี้"));
  await userEvent.click(button("เริ่มใหม่ด้วยเครื่องนี้"));
  expect(calls()).toEqual([
    ["account_wait"],
    ["account_join", { id: "l" }],
    ["account_start"],
  ]);
});

it("offers waiting to a first device, and nothing when it is alone", () => {
  const view = show({ ...signedIn, canJoin: true });
  expect(button("รออนุมัติ")).toBeVisible();
  view.rerender(
    <AccountSetting
      status={{
        ...signedIn,
        canJoin: true,
        devices: [device("a", "desk", { own: true })],
      }}
      reload={reload}
    />,
  );
  expect(
    screen.queryByRole("button", { name: "รออนุมัติ" }),
  ).not.toBeInTheDocument();
});

it("shows the code to type on the other device", async () => {
  during({ step: "showing", code: "042137" });
  expect(screen.getByLabelText("รหัสอนุมัติ")).toHaveTextContent("042137");
  expect(button("เพิ่ม Your iPhone")).toBeDisabled();
  await userEvent.click(button("ยกเลิก"));
  expect(calls()).toEqual([["account_stop"]]);
});

it("sends a typed code only when it has six digits", async () => {
  during({ step: "typing", peer: "new" });
  const field = screen.getByLabelText("พิมพ์รหัส 6 หลักที่เห็นบน new");
  expect(field).toHaveFocus();
  await userEvent.type(field, "04213{Enter}");
  expect(button("อนุมัติ")).toBeDisabled();
  expect(calls()).toEqual([]);
  await userEvent.clear(field);
  await userEvent.type(field, "042 137{Enter}");
  expect(calls()).toEqual([["account_code", { code: "042137" }]]);
});

it("shows the code on both screens before the new device accepts", async () => {
  const view = during({ step: "checking", code: "042137", peer: "new" });
  expect(screen.getByLabelText("รหัสอนุมัติ")).toHaveTextContent("042137");
  expect(screen.getByText(/กด “ตรงกัน” ที่ new/)).toBeVisible();
  view.rerender(
    <AccountSetting
      status={{
        ...newcomer,
        approval: { step: "asking", code: "042137", peer: "desk" },
      }}
      reload={reload}
    />,
  );
  expect(screen.getByLabelText("รหัสอนุมัติ")).toHaveTextContent("042137");
  expect(screen.getByText(/ถ้าเครื่องเดิมไม่ขึ้น/)).toBeVisible();
  await userEvent.click(button("ตรงกัน"));
  await userEvent.click(button("ไม่ตรง"));
  expect(calls()).toEqual([
    ["account_accept", { accept: true }],
    ["account_accept", { accept: false }],
  ]);
});

it.each<[Approval, string]>([
  [{ step: "waiting" }, "กำลังรอเครื่องเดิม"],
  [{ step: "dialing", peer: "new" }, "กำลังติดต่อ new"],
  [{ step: "joined", peer: "desk" }, "เข้าร่วมผ่าน desk แล้ว"],
  [{ step: "approved", peer: "new" }, "เพิ่ม new แล้ว"],
])("says where the approval is: %o", (approval, text) => {
  during(approval);
  expect(screen.getByRole("status")).toHaveTextContent(text);
});

it("says why an approval failed", () => {
  const view = during({ step: "failed", reason: "approval code wrong" });
  expect(screen.getByRole("alert")).toHaveTextContent("ให้เริ่มใหม่ทั้งสองเครื่อง");
  view.rerender(
    <AccountSetting
      status={{ ...signedIn, approval: { step: "failed", reason: "?" } }}
      reload={reload}
    />,
  );
  expect(screen.getByRole("alert")).toHaveTextContent("อนุมัติไม่สำเร็จ");
});

it("asks before resetting the identity of a revoked device", async () => {
  show({ ...base, revoked: true, error: "device removed from account" });
  expect(screen.queryByRole("alert")).toBeNull();
  expect(
    screen.queryByRole("button", { name: "ลงชื่อเข้าใช้ด้วย Google" }),
  ).toBeNull();
  expect(screen.getByText(/ถูกนำออกจากบัญชี/)).toBeVisible();
  await userEvent.click(button("รีเซ็ตตัวตน"));
  expect(calls()).toEqual([]);
  await userEvent.click(button("รีเซ็ต"));
  expect(calls()).toEqual([["account_reset"]]);
});

it("refreshes the list while open and polls faster during an approval", () => {
  vi.useFakeTimers();
  invokeMock.mockRejectedValue("offline");
  const view = during({ step: "waiting" });
  act(() => vi.advanceTimersByTime(5000));
  expect(invokeMock.mock.calls).toEqual([
    ["account_refresh"],
    ["account_refresh"],
  ]);
  expect(reload).toHaveBeenCalledTimes(10);
  view.unmount();
  vi.advanceTimersByTime(5000);
  expect(reload).toHaveBeenCalledTimes(10);
  vi.useRealTimers();
});

it("names the devices in English too", async () => {
  const english = (status: AccountStatus) => (
    <MessagesContext value={MESSAGES.en}>
      <AccountSetting status={status} reload={reload} />
    </MessagesContext>
  );
  const view = render(english(signedIn));
  expect(screen.getByText("Added by phone")).toBeVisible();
  expect(button("Add Your iPhone")).toBeVisible();
  await userEvent.click(button("Remove phone"));
  expect(screen.getByText(/stop trusting phone, tablet\?/)).toBeVisible();
  await userEvent.click(button("Remove Your iPhone"));
  expect(screen.getByText("Remove Your iPhone from the list?")).toBeVisible();
  view.rerender(english(newcomer));
  expect(button("Join through lan")).toBeVisible();
  const code = "042137";
  const steps: [Approval, string][] = [
    [{ step: "dialing", peer: "new" }, "Contacting new"],
    [{ step: "typing", peer: "new" }, "code shown on new"],
    [{ step: "checking", code, peer: "new" }, "“Codes match” on new"],
    [{ step: "asking", code, peer: "desk" }, "named desk says"],
    [{ step: "joined", peer: "desk" }, "Joined through desk"],
    [{ step: "approved", peer: "new" }, "Added new"],
  ];
  for (const [approval, text] of steps) {
    view.rerender(english({ ...signedIn, approval }));
    expect(screen.getByRole("group")).toHaveTextContent(text);
  }
});

it("explains the same codes in both languages", () => {
  expect(Object.keys(MESSAGES.en.errors)).toEqual(
    Object.keys(MESSAGES.th.errors),
  );
});
