export function holdLock(onHeld: () => void, onBusy: () => void) {
  if (!navigator.locks) {
    onBusy();
    return;
  }
  navigator.locks.request(
    "pastevia-identity",
    { ifAvailable: true },
    (lock) => {
      if (!lock) {
        onBusy();
        return;
      }
      onHeld();
      return new Promise<void>(() => {});
    },
  );
}
