const DB = "pastevia-web";

export type Pin = { id: string; name: string };

export type Store = {
  identity(): Promise<Uint8Array | undefined>;
  setIdentity(identity: Uint8Array): Promise<void>;
  pins(): Promise<Pin[]>;
  addPin(pin: Pin): Promise<void>;
  codeUsed(hash: string): Promise<boolean>;
  markCodeUsed(hash: string): Promise<void>;
  forget(): Promise<void>;
};

function done<T>(r: IDBRequest<T>): Promise<T> {
  return new Promise((ok, fail) => {
    r.onsuccess = () => ok(r.result);
    r.onerror = () => fail(r.error);
  });
}

export async function openStore(): Promise<Store> {
  const open = indexedDB.open(DB, 1);
  open.onupgradeneeded = () => {
    open.result.createObjectStore("identity");
    open.result.createObjectStore("pins", { keyPath: "id" });
    open.result.createObjectStore("usedCodes");
  };
  const db = await done(open);
  const read = <T>(name: string, op: (s: IDBObjectStore) => IDBRequest<T>) =>
    done(op(db.transaction(name).objectStore(name)));
  const write = (names: string[], op: (t: IDBTransaction) => void) =>
    new Promise<void>((ok, fail) => {
      const t = db.transaction(names, "readwrite");
      op(t);
      t.oncomplete = () => ok();
      t.onabort = () => fail(t.error);
    });
  return {
    identity: async () => {
      const v = await read("identity", (s) => s.get("self"));
      return v ? new Uint8Array(v as ArrayLike<number>) : undefined;
    },
    setIdentity: (identity) =>
      write(["identity"], (t) =>
        t.objectStore("identity").put(identity, "self"),
      ),
    pins: () => read("pins", (s) => s.getAll()),
    addPin: (pin) => write(["pins"], (t) => t.objectStore("pins").put(pin)),
    codeUsed: async (hash) =>
      (await read("usedCodes", (s) => s.count(hash))) > 0,
    markCodeUsed: (hash) =>
      write(["usedCodes"], (t) => t.objectStore("usedCodes").put(true, hash)),
    forget: () =>
      write(["identity", "pins"], (t) => {
        t.objectStore("identity").clear();
        t.objectStore("pins").clear();
      }),
  };
}
