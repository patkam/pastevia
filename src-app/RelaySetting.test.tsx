import { invoke } from "@tauri-apps/api/core";
import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { RelaySetting } from "./RelaySetting";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const invokeMock = vi.mocked(invoke);

const PIN = "ab".repeat(32);
type Handler = (args?: Record<string, unknown>) => unknown;
let handlers: Record<string, Handler>;

beforeEach(() => {
  handlers = {
    relay_config: () => null,
    set_relay: () => undefined,
  };
  invokeMock.mockReset();
  invokeMock.mockImplementation(async (cmd, args) =>
    handlers[cmd]?.(args as Record<string, unknown>),
  );
});

const addr = () => screen.getByLabelText("ที่อยู่ relay");
const pin = () => screen.getByLabelText("PIN ของ relay");

it("loads the saved address and pin into the inputs", async () => {
  handlers.relay_config = () => ({ addr: "relay.example:47400", pin: PIN });
  const onChange = vi.fn();
  render(<RelaySetting onChange={onChange} />);
  await act(async () => {});
  expect(addr()).toHaveValue("relay.example:47400");
  expect(pin()).toHaveValue(PIN);
  expect(onChange).not.toHaveBeenCalled();
});

it("saves the address and pin", async () => {
  const onChange = vi.fn();
  const user = userEvent.setup();
  render(<RelaySetting onChange={onChange} />);
  await user.type(addr(), "relay.example:1");
  await user.type(pin(), PIN);
  await user.click(screen.getByRole("button", { name: "บันทึก relay" }));
  expect(invokeMock).toHaveBeenCalledWith("set_relay", {
    relay: { addr: "relay.example:1", pin: PIN },
  });
  expect(onChange).toHaveBeenCalledWith(true);
});

it("clears the relay", async () => {
  handlers.relay_config = () => ({ addr: "relay.example:47400", pin: PIN });
  const onChange = vi.fn();
  const user = userEvent.setup();
  render(<RelaySetting onChange={onChange} />);
  await act(async () => {});
  await user.click(screen.getByRole("button", { name: "ปิด relay" }));
  expect(invokeMock).toHaveBeenCalledWith("set_relay", { relay: null });
  expect(onChange).toHaveBeenCalledWith(false);
  expect(addr()).toHaveValue("");
  expect(pin()).toHaveValue("");
});

it("saving empty fields turns the relay off", async () => {
  const onChange = vi.fn();
  const user = userEvent.setup();
  render(<RelaySetting onChange={onChange} />);
  await user.type(addr(), "  ");
  await user.click(screen.getByRole("button", { name: "บันทึก relay" }));
  expect(invokeMock).toHaveBeenCalledWith("set_relay", { relay: null });
  expect(onChange).toHaveBeenCalledWith(false);
});

it("explains an invalid relay", async () => {
  handlers.set_relay = () => {
    throw "invalid relay";
  };
  const onChange = vi.fn();
  const user = userEvent.setup();
  render(<RelaySetting onChange={onChange} />);
  await user.type(addr(), "bad");
  await user.click(screen.getByRole("button", { name: "บันทึก relay" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "ที่อยู่หรือ PIN ของ relay ไม่ถูกต้อง",
  );
  expect(onChange).not.toHaveBeenCalled();
});

it("starts empty when the saved relay cannot be read", async () => {
  handlers.relay_config = () => {
    throw "settings unavailable";
  };
  render(<RelaySetting onChange={vi.fn()} />);
  await act(async () => {});
  expect(addr()).toHaveValue("");
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});
