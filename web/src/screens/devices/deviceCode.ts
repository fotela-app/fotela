import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { ApiError } from "../../api/client";
import { pause } from "../../api/pause";
import { cancelDeviceCode, devicesQuery, makeDeviceCode } from "../../api/queries";

export type Phase =
  | { kind: "starting" }
  | { kind: "ready"; link: string; origin: string; ends: number }
  | { kind: "ended" }
  | { kind: "noAddress" }
  | { kind: "failed"; error: unknown };

const LOOK_EVERY_MS = 2000;

/** The link the phone opens, with the address the server chose for it and the code, both only in the fragment. */
export function linkFor(origin: string, code: string): string {
  return `fotela://phone#o=${encodeURIComponent(origin)}&c=${code}`;
}

/**
 * Asks for a code when mounted and watches the account's devices until a phone has used it (`onIn`, with the new
 * device's id) or it has ended. Unmounted before that, it ends the code. `again` asks for another. The code stays in
 * the state of the component that uses this.
 */
export function useDeviceCode(onIn: (deviceId: string) => void): { phase: Phase; again: () => void } {
  const client = useQueryClient();
  const onInRef = useRef(onIn);
  useEffect(() => {
    onInRef.current = onIn;
  });
  const [attempt, setAttempt] = useState(0);
  const [phase, setPhase] = useState<Phase>({ kind: "starting" });

  useEffect(() => {
    const control = new AbortController();
    const { signal } = control;
    // Whether there may be a code of this panel's to end. True from the start: a request on its way may still make one.
    let live = true;
    const cancel = async () => {
      if (!live) return;
      live = false;
      // Not answered, the code ends by itself in a few minutes.
      await cancelDeviceCode().catch(() => {});
    };
    const read = async () => (await client.fetchQuery(devicesQuery)).devices;

    const run = async () => {
      let ends: number;
      let known: Set<string>;
      try {
        const made = await makeDeviceCode();
        // Read once the code is made and before it is shown: a phone that is not in this list came in after it.
        known = new Set((await read()).map((device) => device.device_id));
        if (signal.aborted) return;
        ends = Date.parse(made.ends);
        setPhase({ kind: "ready", link: linkFor(made.origin, made.code), origin: made.origin, ends });
      } catch (error) {
        if (signal.aborted) return;
        setPhase(error instanceof ApiError && error.code === "no_address" ? { kind: "noAddress" } : { kind: "failed", error });
        return;
      }
      for (;;) {
        await pause(Math.min(LOOK_EVERY_MS, ends - Date.now()), signal);
        if (signal.aborted) return;
        const over = Date.now() >= ends;
        // After the cancel no phone can come in, whatever this computer's clock says: the list read next is the last word.
        if (over) await cancel();
        // Not answered: the next look asks again.
        const devices = await read().catch(() => []);
        if (signal.aborted) return;
        const phone = devices.find((device) => device.by === "code" && !known.has(device.device_id));
        if (phone !== undefined) {
          live = false;
          onInRef.current(phone.device_id);
          return;
        }
        if (over) {
          setPhase({ kind: "ended" });
          return;
        }
      }
    };
    void run();

    // The tab is closed, reloaded, or left for another site: no unmount comes then. Not on `visibilitychange`: "Open in
    // fotela" on a phone hides this page while the app uses the code. If the browser keeps the page and shows it again,
    // it says that the code has ended.
    const leave = () => {
      control.abort();
      void cancel();
      setPhase((now) => (now.kind === "starting" || now.kind === "ready" ? { kind: "ended" } : now));
    };
    window.addEventListener("pagehide", leave);

    return () => {
      window.removeEventListener("pagehide", leave);
      control.abort();
      // A phone that came in since the last look is in the list then.
      if (live) void cancel().then(() => client.invalidateQueries({ queryKey: devicesQuery.queryKey }));
    };
  }, [attempt, client]);

  const again = () => {
    setPhase({ kind: "starting" });
    setAttempt((n) => n + 1);
  };
  return { phase, again };
}
