import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Relay } from "./relay";
import { FakeSocket } from "./test/fakes";

beforeEach(() => {
  vi.useFakeTimers();
  FakeSocket.all = [];
  vi.stubGlobal("WebSocket", FakeSocket);
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function client() {
  return { receive: vi.fn(), closed: vi.fn() };
}

it("reconnect_backs_off", () => {
  const relay = new Relay("wss://relay.example/v1/ws");
  const c = client();
  relay.start(c);
  expect(FakeSocket.all).toHaveLength(1);
  expect(FakeSocket.all[0].binaryType).toBe("arraybuffer");
  for (const [i, wait] of [
    1000, 2000, 4000, 8000, 16000, 30000, 30000,
  ].entries()) {
    FakeSocket.all[i].close();
    vi.advanceTimersByTime(wait - 1);
    expect(FakeSocket.all).toHaveLength(i + 1);
    vi.advanceTimersByTime(1);
    expect(FakeSocket.all).toHaveLength(i + 2);
  }
  expect(c.closed).toHaveBeenCalledTimes(7);
  relay.ready();
  FakeSocket.all[7].close();
  vi.advanceTimersByTime(1000);
  expect(FakeSocket.all).toHaveLength(9);
});

it("moves frames both ways", () => {
  const relay = new Relay("wss://relay.example/v1/ws");
  const c = client();
  relay.start(c);
  const socket = FakeSocket.all[0];
  socket.onmessage?.({ data: new Uint8Array([4]).buffer });
  expect(c.receive).toHaveBeenCalledWith(new Uint8Array([4]));
  relay.send(new Uint8Array([5]));
  expect(socket.sent).toEqual([new Uint8Array([5])]);
});

it("stop closes and never reconnects", () => {
  const relay = new Relay("wss://relay.example/v1/ws");
  const c = client();
  relay.start(c);
  relay.stop();
  vi.advanceTimersByTime(60000);
  expect(FakeSocket.all).toHaveLength(1);
  expect(c.closed).toHaveBeenCalledTimes(1);
  relay.send(new Uint8Array([1]));
  expect(FakeSocket.all[0].sent).toEqual([]);
});

it("stop_during_backoff_never_reconnects", () => {
  const relay = new Relay("wss://relay.example/v1/ws");
  relay.start(client());
  FakeSocket.all[0].close();
  relay.stop();
  vi.advanceTimersByTime(60000);
  expect(FakeSocket.all).toHaveLength(1);
});
