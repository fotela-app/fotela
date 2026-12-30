import { Link } from "@tanstack/react-router";
import { type ReactNode, useEffect, useId, useRef, useState } from "react";
import { formatDuration, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { useAdministrator } from "../../shell/SettingsFrame";
import { useCurrentLibrary } from "../../shell/useCurrentLibrary";
import { Button, ButtonLink, Notice, PhoneIcon } from "../../ui";
import { QrCode } from "../../ui/QrCode";
import { linkFor, useDeviceCode } from "./deviceCode";

// The push button's look for the router's link, which `ui` has for the main button only.
const linkLook =
  "inline-flex min-h-11 items-center justify-center rounded-full border border-transparent bg-pressed px-4 text-center text-base font-medium text-ink no-underline hover:bg-[linear-gradient(var(--hover),var(--hover))] rail:pointer-fine:min-h-7 rail:pointer-fine:px-3.25";

export { linkFor };

export const MARK = "\u0001";

/** A sentence of the catalogue whose placeholder was filled with MARK, with `children` in its place. */
export function Sentence({ text, children }: { text: string; children: ReactNode }) {
  const [before = "", after = ""] = text.split(MARK);
  return (
    <span data-format>
      {before}
      {children}
      {after}
    </span>
  );
}

/** The seconds left, apart from the panel so that the QR code is not drawn again each second. */
export function TimeLeft({ ends }: { ends: number }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  return <span className="tabular-nums">{t("devices.codeEnds", { time: formatDuration(Math.ceil((ends - now) / 1000) * 1000) })}</span>;
}

/** A server no phone can reach, and for those who cannot change that, who can. */
export function NoAddress() {
  const administrator = useAdministrator();
  return (
    <>
      <Notice role="alert">{t("devices.noAddress")}</Notice>
      {administrator ? null : <p className="text-muted">{t("devices.askForAddress")}</p>}
    </>
  );
}

/** For an administrator, the way to where the server's address is set. */
export function SetAddress() {
  const administrator = useAdministrator();
  const library = useCurrentLibrary();
  if (!administrator) return null;
  return (
    <Link to="/admin/$section" params={{ section: "address" }} search={{ library: library?.slug }} className={linkLook}>
      {t("devices.setAddress")}
    </Link>
  );
}

/**
 * Asks for a code when mounted, shows it, and watches the account's devices until a phone has used it (`onIn`, with the
 * new device's id) or it has ended (`useDeviceCode`). Unmounted before that, it ends the code.
 */
export function AddPhone({ onClose, onIn }: { onClose: () => void; onIn: (deviceId: string) => void }) {
  const titleId = useId();
  const heading = useRef<HTMLHeadingElement>(null);
  const { phase, again: askAgain } = useDeviceCode(onIn);

  useEffect(() => heading.current?.focus(), []);

  const again = () => {
    askAgain();
    // The button goes away with the message it answered: keep the focus in the panel.
    heading.current?.focus();
  };

  return (
    // The first row of the group's box, so it has no ground of its own.
    <section aria-labelledby={titleId} className="flex min-w-0 flex-wrap items-center justify-center gap-5 px-3.5 py-4">
      {phase.kind === "starting" ? <span aria-hidden="true" className="size-37 flex-none rounded bg-tile" /> : null}
      {phase.kind === "ready" ? <QrCode text={phase.link} label={t("devices.qrLabel")} size={148} /> : null}
      <div className="flex min-w-0 flex-[1_1_13.75rem] flex-col items-start gap-1.5">
        <h3 id={titleId} ref={heading} tabIndex={-1} className="font-bold outline-none">
          {t("devices.add")}
        </h3>
        {phase.kind === "starting" ? <output className="text-muted">{t("devices.starting")}</output> : null}
        {phase.kind === "ready" ? (
          <>
            <p>
              <Sentence text={t("devices.scan", { button: MARK })}>
                <strong className="font-semibold">{t("devices.scanButton")}</strong>
              </Sentence>
            </p>
            <p className="text-xs text-muted">
              <Sentence text={t("devices.address", { address: MARK })}>
                <strong translate="no" className="font-semibold text-ink">
                  {phase.origin}
                </strong>
              </Sentence>
              <br />
              <TimeLeft ends={phase.ends} />
            </p>
          </>
        ) : null}
        {phase.kind === "ended" ? <Notice role="alert">{t("devices.ended")}</Notice> : null}
        {phase.kind === "noAddress" ? <NoAddress /> : null}
        {phase.kind === "failed" ? <ErrorText error={phase.error} /> : null}
        <div className="flex max-w-full flex-wrap items-center gap-2">
          {phase.kind === "ready" ? (
            <ButtonLink href={phase.link}>{t("devices.openHere")}</ButtonLink>
          ) : null}
          {phase.kind === "ended" ? <Button onClick={again}>{t("devices.newCode")}</Button> : null}
          {phase.kind === "failed" ? <Button onClick={again}>{t("common.tryAgain")}</Button> : null}
          {phase.kind === "noAddress" ? <SetAddress /> : null}
          <Button variant="bare" className="first:-ml-4" onClick={onClose}>
            {t("common.close")}
          </Button>
        </div>
      </div>
    </section>
  );
}

/**
 * Names the phone that came in; without a name it is empty and not seen, but there, so that a screen reader hears the
 * words arrive.
 */
export function PhoneIn({ name, children }: { name: string | undefined; children: ReactNode }) {
  return (
    <div className={name === undefined ? "sr-only" : "flex min-w-0 flex-wrap items-center gap-x-3.5 gap-y-3 rounded-[11px] bg-tint px-3.5 py-3 text-tint-ink"}>
      <output className="flex min-w-0 flex-[1_1_16rem] items-center gap-3.5">
        {name === undefined ? null : (
          <>
            <PhoneIcon size={22} />
            <span className="min-w-0 break-words">
              <strong className="font-semibold">
                <Sentence text={t("devices.isIn", { name: MARK })}>
                  <span translate="no">{name}</span>
                </Sentence>
              </strong>
              <br />
              {t("devices.notYours")}
            </span>
          </>
        )}
      </output>
      {name === undefined ? null : children}
    </div>
  );
}
