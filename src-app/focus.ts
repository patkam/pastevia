import { useLayoutEffect, useRef } from "react";

export function useFocusReturn(headingId: string) {
  const pressed = useRef<Element | null>(null);

  useLayoutEffect(() => {
    const button = pressed.current;
    if (!button) return;
    const active = document.activeElement;
    if (active !== document.body && active !== button) {
      pressed.current = null;
      return;
    }
    if (button.isConnected && !button.matches(":disabled")) return;
    const heading =
      document.getElementById(headingId) ??
      document.querySelector<HTMLElement>("h1");
    heading?.focus();
    pressed.current = heading;
  });

  return () => {
    pressed.current = document.activeElement;
  };
}
