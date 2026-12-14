import init, {
  Client,
  generate_identity,
  identity_device_id,
  room_code_hash,
} from "./pkg/pastevia_wasm.js";

export type WebEvent =
  | { type: "ready" }
  | { type: "closed" }
  | { type: "received"; from: string; fromId: string; text: string };

export type ClientApi = {
  receive(frame: Uint8Array): void;
  closed(): void;
  send_text(to: string, text: string): Promise<void>;
  pair(pairing: string, name: string): Promise<{ id: string; name: string }>;
};

export type Wasm = {
  newClient(
    identity: Uint8Array,
    pins: string,
    origin: string,
    send: (frame: Uint8Array<ArrayBuffer>) => void,
    onEvent: (event: WebEvent) => void,
  ): ClientApi;
  generateIdentity(): Uint8Array;
  deviceId(identity: Uint8Array): string;
  roomCodeHash(pairing: string): string | undefined;
};

export async function loadWasm(): Promise<Wasm> {
  await init();
  return {
    newClient: (identity, pins, origin, send, onEvent) =>
      new Client(identity, pins, origin, send, onEvent),
    generateIdentity: generate_identity,
    deviceId: identity_device_id,
    roomCodeHash: room_code_hash,
  };
}
