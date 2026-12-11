import { useSyncExternalStore } from "react";

/** Subscribes to a media query. `false` on the server and before hydration. */
export function useMediaQuery(query: string) {
  return useSyncExternalStore(
    (onChange) => {
      const list = window.matchMedia(query);
      list.addEventListener("change", onChange);
      return () => list.removeEventListener("change", onChange);
    },
    () => window.matchMedia(query).matches,
    () => false,
  );
}

/** Phone layout: sheets rise from the bottom instead of sliding in from the side. */
export function usePhone() {
  return useMediaQuery("(max-width: 639px)");
}
