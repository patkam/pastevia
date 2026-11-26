import { invoke } from "@tauri-apps/api/core";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import App from "./App";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const invokeMock = vi.mocked(invoke);

beforeEach(() => invokeMock.mockReset());

it("shows the app heading inside the main landmark", () => {
  render(<App />);
  const main = screen.getByRole("main");
  expect(
    within(main).getByRole("heading", { level: 1, name: "Pastevia" }),
  ).toBeInTheDocument();
});

it("lists the simulated devices", () => {
  render(<App />);
  const devices = screen.getByRole("region", { name: "อุปกรณ์ (จำลอง)" });
  expect(within(devices).getByText("โน้ตบุ๊กที่ทำงาน")).toBeInTheDocument();
  expect(within(devices).getByText("คอมพิวเตอร์ที่บ้าน")).toBeInTheDocument();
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
  invokeMock.mockResolvedValueOnce("สวัสดี\nบรรทัด 2");
  const user = userEvent.setup();
  render(<App />);
  await user.click(screen.getByRole("button", { name: "วางจากคลิปบอร์ด" }));
  expect(invokeMock).toHaveBeenCalledWith("read_clipboard");
  expect(screen.getByLabelText("ข้อความ")).toHaveValue("สวัสดี\nบรรทัด 2");
  expect(screen.getByRole("status")).toHaveTextContent("วางแล้ว");
});

it("shows an alert when the clipboard is empty", async () => {
  invokeMock.mockRejectedValueOnce("clipboard has no text");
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
  invokeMock
    .mockRejectedValueOnce("text exceeds 64 KiB")
    .mockRejectedValueOnce("clipboard unavailable: occupied");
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
  invokeMock
    .mockRejectedValueOnce("clipboard has no text")
    .mockResolvedValueOnce(undefined);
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
  invokeMock.mockResolvedValueOnce("จากคีย์บอร์ด");
  const user = userEvent.setup();
  render(<App />);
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
