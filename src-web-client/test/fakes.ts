import { vi } from "vitest";
import type { ClientApi, Wasm, WebEvent } from "../wasm";

export class FakeSocket {
  static all: FakeSocket[] = [];
  binaryType = "blob";
  onmessage: ((e: { data: ArrayBuffer }) => void) | null = null;
  onclose: (() => void) | null = null;
  sent: Uint8Array[] = [];
  closed = false;
  constructor(public url: string) {
    FakeSocket.all.push(this);
  }
  send(b: Uint8Array) {
    this.sent.push(b);
  }
  close() {
    if (this.closed) return;
    this.closed = true;
    this.onclose?.();
  }
}

export type FakeClient = ClientApi & {
  pins: string;
  origin: string;
  send: (b: Uint8Array) => void;
  emit: (e: WebEvent) => void;
  receive: ReturnType<typeof vi.fn>;
  closed: ReturnType<typeof vi.fn>;
  send_text: ReturnType<typeof vi.fn>;
  pair: ReturnType<typeof vi.fn>;
};

export function fakeWasm() {
  const clients: FakeClient[] = [];
  const wasm: Wasm & {
    generateIdentity: ReturnType<typeof vi.fn>;
    roomCodeHash: ReturnType<typeof vi.fn>;
  } = {
    newClient: (_identity, pins, origin, send, onEvent) => {
      const c = {
        pins,
        origin,
        send,
        emit: onEvent,
        receive: vi.fn(),
        closed: vi.fn(),
        send_text: vi.fn(async () => {}),
        pair: vi.fn(async () => ({ id: "cd".repeat(32), name: "Home PC" })),
      } as FakeClient;
      clients.push(c);
      return c;
    },
    generateIdentity: vi.fn(() => new Uint8Array([1, 2, 3])),
    deviceId: () => "ab".repeat(32),
    roomCodeHash: vi.fn((s: string) =>
      s.startsWith("0123") ? `hash-${s}` : undefined,
    ),
  };
  return { wasm, clients };
}

export function grantLock(held: boolean) {
  const request = vi.fn(
    (_name: string, _opts: unknown, cb: (lock: unknown) => unknown) => {
      cb(held ? { name: "pastevia-identity" } : null);
      return Promise.resolve();
    },
  );
  Object.defineProperty(navigator, "locks", {
    value: { request },
    configurable: true,
  });
  return request;
}

export function clipboard(value: Partial<Clipboard> | undefined) {
  Object.defineProperty(navigator, "clipboard", {
    value,
    configurable: true,
  });
}
