import { useEffect, useState } from "react";

const WIDE = "(min-width: 600px)";

/** Whether the window is `rail` wide or more (not a phone's); without `matchMedia` it is taken to be. */
export function useWide(): boolean {
  const query = () => (typeof window.matchMedia === "function" ? window.matchMedia(WIDE) : null);
  const [wide, setWide] = useState(() => query()?.matches ?? true);
  useEffect(() => {
    const media = query();
    if (media === null) return;
    const change = () => setWide(media.matches);
    change();
    media.addEventListener("change", change);
    return () => media.removeEventListener("change", change);
  }, []);
  return wide;
}
