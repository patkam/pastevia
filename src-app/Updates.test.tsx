import { type Channel, invoke } from "@tauri-apps/api/core";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { UpdateButton, UpdateSetting, useUpdates } from "./Updates";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  Channel: class {
    onmessage = () => {};
  },
}));
const invokeMock = vi.mocked(invoke);
type Sent = { received: number; total: number | null };

let answers: Record<string, (args: Record<string, unknown>) => unknown>;
const onOpen = vi.fn();

beforeEach(() => {
  answers = {
    can_update: () => true,
    update_checks: () => false,
    set_update_checks: () => undefined,
    find_update: () => "1.0.1",
    install_update: () => new Promise(() => {}),
  };
  invokeMock.mockReset();
  invokeMock.mockImplementation(async (cmd, args) =>
    answers[cmd]?.(args as Record<string, unknown>),
  );
  onOpen.mockReset();
});

const reject = () => {
  throw "no";
};

function Screen({ desktop }: { desktop: boolean }) {
  const updates = useUpdates(desktop);
  return (
    <>
      <UpdateButton updates={updates} onOpen={onOpen} />
      <UpdateSetting updates={updates} />
    </>
  );
}

const open = (desktop = true) =>
  act(async () => {
    render(<Screen desktop={desktop} />);
  });

const go = (name: string) =>
  act(async () => {
    fireEvent.click(screen.getByRole("button", { name }));
  });

const calls = (name: string) =>
  invokeMock.mock.calls.filter(([cmd]) => cmd === name);

it("asks for a new version only when told to while checks are off", async () => {
  await open();
  expect(calls("find_update")).toHaveLength(0);
  await go("ตรวจหาเวอร์ชันใหม่");
  expect(screen.getByText("มีเวอร์ชัน 1.0.1 แล้ว")).toBeInTheDocument();
  await go("อัปเดตเป็น 1.0.1");
  expect(onOpen).toHaveBeenCalledOnce();
  expect(calls("install_update")).toHaveLength(0);
});

it("says so when there is nothing newer or no answer", async () => {
  answers.find_update = () => null;
  await open();
  await go("ตรวจหาเวอร์ชันใหม่");
  expect(screen.getByRole("status")).toHaveTextContent("เป็นเวอร์ชันล่าสุดแล้ว");
  answers.find_update = reject;
  await go("ตรวจหาเวอร์ชันใหม่");
  expect(screen.getByRole("alert")).toHaveTextContent("ตรวจหาเวอร์ชันใหม่ไม่ได้");
});

it("shows that a check is running", async () => {
  answers.find_update = () => new Promise(() => {});
  await open();
  await go("ตรวจหาเวอร์ชันใหม่");
  expect(screen.getByRole("button", { name: "กำลังตรวจ…" })).toBeDisabled();
});

it("checks at the start and every 24 hours, and stays quiet on failure", async () => {
  vi.useFakeTimers();
  try {
    answers.update_checks = () => true;
    answers.find_update = reject;
    await open();
    expect(calls("find_update")).toHaveLength(1);
    expect(screen.queryByRole("alert")).toBeNull();
    answers.find_update = () => "1.0.1";
    await act(() => vi.advanceTimersByTimeAsync(24 * 3_600_000));
    expect(calls("find_update")).toHaveLength(2);
    expect(
      screen.getByRole("button", { name: "อัปเดตเป็น 1.0.1" }),
    ).toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it("turns automatic checks on and off, and says when that is not saved", async () => {
  await open();
  const box = screen.getByRole("checkbox", {
    name: "ตรวจหาเวอร์ชันใหม่ให้อัตโนมัติ",
  });
  await act(async () => {
    fireEvent.click(box);
  });
  expect(invokeMock).toHaveBeenCalledWith("set_update_checks", { on: true });
  expect(box).toBeChecked();
  expect(calls("find_update")).toHaveLength(1);
  answers.set_update_checks = reject;
  await act(async () => {
    fireEvent.click(box);
  });
  expect(box).toBeChecked();
  expect(screen.getByRole("alert")).toHaveTextContent("บันทึกการตั้งค่าไม่ได้");
});

it("shows the download, then offers to try again when it fails", async () => {
  let fail = (_: string) => {};
  answers.install_update = () =>
    new Promise((_, no) => {
      fail = no;
    });
  await open();
  await go("ตรวจหาเวอร์ชันใหม่");
  await go("อัปเดตและเปิดใหม่");
  const { progress } = calls("install_update")[0][1] as {
    progress: Channel<Sent>;
  };
  const send = (received: number, total: number | null) =>
    act(async () => progress.onmessage({ received, total }));
  const bar = screen.getByRole("progressbar", { name: "กำลังดาวน์โหลด…" });
  await send(10, null);
  expect(bar).not.toHaveAttribute("value");
  await send(50, 200);
  expect(bar).toHaveAttribute("value", "25");
  await send(200, 200);
  expect(screen.getByRole("status")).toHaveTextContent("กำลังติดตั้ง…");
  await act(async () => fail("no"));
  expect(screen.getByRole("alert")).toHaveTextContent("อัปเดตไม่สำเร็จ");
  await send(200, 200);
  expect(
    screen.getByRole("button", { name: "อัปเดตและเปิดใหม่" }),
  ).toBeInTheDocument();
});

it("keeps showing the download when a timed check answers", async () => {
  vi.useFakeTimers();
  try {
    answers.update_checks = () => true;
    await open();
    await go("อัปเดตและเปิดใหม่");
    await act(() => vi.advanceTimersByTimeAsync(24 * 3_600_000));
    expect(screen.getByRole("progressbar")).toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it("explains a copy that cannot update, and never asks for it", async () => {
  answers.can_update = reject;
  answers.update_checks = () => true;
  await open();
  expect(screen.getByText(/อัปเดตตัวเองไม่ได้/)).toBeInTheDocument();
  expect(screen.queryByRole("button")).toBeNull();
  expect(calls("find_update")).toHaveLength(0);
});

it("stays away on phones", async () => {
  await open(false);
  expect(screen.queryByRole("region")).toBeNull();
  expect(calls("can_update")).toHaveLength(0);
});
