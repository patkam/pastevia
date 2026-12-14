const DELAYS = [1000, 2000, 4000, 8000, 16000];
const LONGEST = 30000;

export type Receiver = {
  receive(frame: Uint8Array): void;
  closed(): void;
};

export class Relay {
  private socket?: WebSocket;
  private failures = 0;
  private stopped = false;
  private retry?: ReturnType<typeof setTimeout>;

  constructor(private url: string) {}

  start(client: Receiver) {
    if (this.stopped) return;
    const socket = new WebSocket(this.url);
    socket.binaryType = "arraybuffer";
    socket.onmessage = (e) => client.receive(new Uint8Array(e.data));
    socket.onclose = () => {
      client.closed();
      this.socket = undefined;
      if (this.stopped) return;
      const wait = DELAYS[this.failures] ?? LONGEST;
      this.failures += 1;
      this.retry = setTimeout(() => this.start(client), wait);
    };
    this.socket = socket;
  }

  send(frame: Uint8Array<ArrayBuffer>) {
    this.socket?.send(frame);
  }

  ready() {
    this.failures = 0;
  }

  stop() {
    this.stopped = true;
    clearTimeout(this.retry);
    this.socket?.close();
  }
}
