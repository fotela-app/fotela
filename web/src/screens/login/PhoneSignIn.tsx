import { useEffect, useRef, useState } from "react";
import { cancelSignIn, startSignIn, useAfterSignIn, waitSignIn } from "../../api/queries";
import { ApiError } from "../../api/client";
import { t } from "../../i18n";
import { Button, Notice } from "../../ui";
import { QrCode } from "../../ui/QrCode";

type Phase =
  | { kind: "starting" }
  | { kind: "ready"; link: string; number: number; ends: number }
  | { kind: "refused" | "ended" | "tooMany" | "failed" };

/** The link the phone opens: the code only in the fragment, with the address of this server. */
function linkFor(code: string): string {
  return `fotela://sign-in#o=${encodeURIComponent(window.location.origin)}&c=${code}`;
}

function clock(ms: number): string {
  const seconds = Math.max(0, Math.ceil(ms / 1000));
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

function pause(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    const done = () => {
      clearTimeout(timer);
      resolve();
    };
    const timer = setTimeout(() => {
      signal.removeEventListener("abort", done);
      resolve();
    }, ms);
    signal.addEventListener("abort", done, { once: true });
  });
}

/** Signing in with a phone: asks for a code only when mounted, then waits for the phone. The secret and the code stay in this component. */
export function PhoneSignIn({ onClose }: { onClose: () => void }) {
  const afterSignIn = useAfterSignIn();
  const afterRef = useRef(afterSignIn);
  useEffect(() => {
    afterRef.current = afterSignIn;
  });
  const headingRef = useRef<HTMLHeadingElement>(null);
  const [attempt, setAttempt] = useState(0);
  const [asked, setPhase] = useState<Phase>({ kind: "starting" });
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    const control = new AbortController();
    const { signal } = control;
    // Known once the start has answered; whichever of the cleanup and the start's answer comes second sends the one cancel.
    let secret: string | null = null;
    let signedIn = false;
    const run = async () => {
      let ends = 0;
      try {
        // Not aborted: a start the server has already made must be cancelled, which needs its secret.
        const started = await startSignIn();
        if (signal.aborted) {
          void cancelSignIn(started.secret).catch(() => {});
          return;
        }
        secret = started.secret;
        ends = Date.parse(started.ends);
        setNow(Date.now());
        setPhase({ kind: "ready", link: linkFor(started.code), number: started.number, ends });
      } catch (error) {
        if (signal.aborted) return;
        setPhase({ kind: error instanceof ApiError && error.status === 429 ? "tooMany" : "failed" });
        return;
      }
      while (!signal.aborted) {
        if (Date.now() >= ends) {
          setPhase({ kind: "ended" });
          return;
        }
        try {
          const answer = await waitSignIn(secret, signal);
          // A 200 has set the session cookie: start over even if the panel was just closed.
          if (answer?.account) {
            signedIn = true;
            await afterRef.current();
            return;
          }
        } catch (error) {
          if (signal.aborted) return;
          if (error instanceof ApiError && error.kind === "answer") {
            if (error.status === 403 && error.code === "refused") setPhase({ kind: "refused" });
            else if (error.status === 429) setPhase({ kind: "tooMany" });
            else setPhase({ kind: "ended" });
            return;
          }
          // A network error: ask again after 2 s, until the code ends (checked at the top of the loop).
          await pause(2000, signal);
        }
      }
    };
    // After a macrotask: StrictMode's mount, unmount and mount again sends one start, not two.
    const timer = setTimeout(() => void run(), 0);

    return () => {
      clearTimeout(timer);
      control.abort();
      if (secret && !signedIn) void cancelSignIn(secret).catch(() => {});
    };
  }, [attempt]);

  const ends = asked.kind === "ready" ? asked.ends : null;
  useEffect(() => {
    if (ends === null) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [ends]);

  // The countdown reaching zero ends the code at once; the pending wait then answers 404, or the loop sees `ends` before asking again.
  const phase: Phase = asked.kind === "ready" && now >= asked.ends ? { kind: "ended" } : asked;

  const again = () => {
    setPhase({ kind: "starting" });
    setAttempt((n) => n + 1);
    // "Try again" goes away with the message it answered: keep the focus in the panel.
    headingRef.current?.focus();
  };

  return (
    <section aria-labelledby="phone-title" className="flex min-w-0 flex-col gap-4 rounded border border-edge p-4">
      <h2 id="phone-title" ref={headingRef} tabIndex={-1} className="font-semibold outline-none">
        {t("login.phoneTitle")}
      </h2>
      {phase.kind === "starting" ? <output className="text-muted">{t("login.phoneStarting")}</output> : null}
      {phase.kind === "ready" ? (
        <div className="flex min-w-0 flex-col gap-4">
          <div className="flex flex-wrap items-center justify-center gap-4">
            <QrCode text={phase.link} label={t("login.phoneQrLabel")} size={200} />
            <div className="flex flex-col items-center gap-1">
              <span className="text-5xl font-bold tabular-nums" data-testid="sign-in-number">
                {phase.number}
              </span>
              <span className="text-muted">{t("login.phoneNumberHint")}</span>
            </div>
          </div>
          <p>{t("login.phoneScan")}</p>
          <a
            href={phase.link}
            className="inline-flex min-h-11 cursor-pointer items-center justify-center gap-2 rounded border border-edge bg-surface px-4 text-base text-ink hover:bg-hover"
          >
            {t("login.phoneOpen")}
          </a>
          <p className="text-muted">{t("login.phoneEnds", { time: clock(phase.ends - now) })}</p>
        </div>
      ) : null}
      {phase.kind === "refused" ? <Notice role="alert">{t("login.phoneRefused")}</Notice> : null}
      {phase.kind === "ended" ? <Notice role="alert">{t("login.phoneEnded")}</Notice> : null}
      {phase.kind === "tooMany" ? <Notice role="alert">{t("login.phoneTooMany")}</Notice> : null}
      {phase.kind === "failed" ? <Notice role="alert">{t("login.phoneFailed")}</Notice> : null}
      <div className="flex flex-wrap gap-3">
        {phase.kind !== "starting" && phase.kind !== "ready" ? <Button onClick={again}>{t("login.phoneAgain")}</Button> : null}
        <Button variant="bare" onClick={onClose}>
          {t("login.phonePassword")}
        </Button>
      </div>
    </section>
  );
}
