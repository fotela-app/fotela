// The first-run wizard's "From your phone": get the app, log in with a code, and what is left to do on the phone. The
// code and its watch are those of Settings, "Add a phone" (`../devices/deviceCode.ts`).
import { type ReactNode, type RefObject, useEffect, useRef, useState } from "react";
import { useDevices } from "../../api/queries";
import { t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, ButtonLink, Notice, PhoneIcon } from "../../ui";
import { QrCode } from "../../ui/QrCode";
import { MARK, NoAddress, Sentence, SetAddress, TimeLeft } from "../devices/AddPhone";
import { useDeviceCode } from "../devices/deviceCode";

/** The page with the apps. It is only drawn and linked: nothing is asked of it. */
const APPS = "https://fotela.app/apps";

const box = "flex flex-wrap items-center justify-center gap-5 rounded-[11px] bg-group p-4";
const words = "flex min-w-0 flex-[1_1_13.75rem] flex-col items-start gap-1.5";

/** Part of the way: getting the app, logging in, or the phone that came in. */
type Part = { kind: "get" } | { kind: "logIn" } | { kind: "in"; deviceId: string };

/** Whether this is a phone, which cannot scan its own screen. */
export function onPhone(): boolean {
  return typeof window.matchMedia === "function" && window.matchMedia("(pointer: coarse) and (max-width: 599px)").matches;
}

/** An address only the server's own network reaches: a private IPv4 address, or a `.local` name. */
function onlyOnThisNetwork(origin: string): boolean {
  const host = new URL(origin).hostname;
  return host.endsWith(".local") || /^(10|192\.168|172\.(1[6-9]|2\d|3[01]))(\.\d+)+$/.test(host);
}

export function PhoneWay({ onBack, onDone }: { onBack: () => void; onDone: () => void }) {
  const [part, setPart] = useState<Part>({ kind: "get" });
  const [phone] = useState(onPhone);
  return part.kind === "get" ? (
    <GetApp phone={phone} onBack={onBack} onNext={() => setPart({ kind: "logIn" })} />
  ) : part.kind === "logIn" ? (
    <LogIn phone={phone} onBack={() => setPart({ kind: "get" })} onIn={(deviceId) => setPart({ kind: "in", deviceId })} />
  ) : (
    <PhoneIsIn deviceId={part.deviceId} onAnother={() => setPart({ kind: "get" })} onDone={onDone} />
  );
}

/** A part's heading takes the focus when the part appears, so that it is announced. */
function useFocusedHeading() {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => heading.current?.focus(), []);
  return heading;
}

/** What every part has: a line over the heading, the heading, the lead, the body and the buttons at the end. */
function Frame({
  heading,
  over,
  title,
  lead,
  back,
  actions,
  children,
}: {
  heading: RefObject<HTMLHeadingElement | null>;
  over: string;
  title: ReactNode;
  lead: string;
  back?: () => void;
  actions?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-col gap-1.5 text-center">
        <p className="text-center text-sm text-muted">{over}</p>
        <h1 ref={heading} tabIndex={-1} className="break-words outline-none">
          {title}
        </h1>
        <p className="text-center text-muted">{lead}</p>
      </div>
      {children}
      <div className="flex flex-wrap items-center justify-between gap-3">
        {back === undefined ? null : (
          <Button variant="bare" onClick={back}>
            {t("phoneWay.back")}
          </Button>
        )}
        {actions === undefined ? null : <div className="ml-auto flex flex-wrap justify-end gap-3">{actions}</div>}
      </div>
    </div>
  );
}

function GetApp({ phone, onBack, onNext }: { phone: boolean; onBack: () => void; onNext: () => void }) {
  const heading = useFocusedHeading();
  return (
    <Frame
      heading={heading}
      over={t("phoneWay.overGet")}
      title={t("phoneWay.getTitle")}
      lead={phone ? t("phoneWay.onPhoneLead") : t("phoneWay.getLead")}
      back={onBack}
      actions={
        phone ? undefined : (
          <Button variant="go" onClick={onNext}>
            {t("phoneWay.haveApp")}
          </Button>
        )
      }
    >
      {phone ? (
        <div className="flex flex-col gap-3">
          <ButtonLink variant="go" href={APPS} target="_blank" rel="noreferrer" className="w-full">
            {t("phoneWay.getApp")}
          </ButtonLink>
          <Button className="w-full" onClick={onNext}>
            {t("phoneWay.haveAppHere")}
          </Button>
          <p className="text-center text-sm text-muted">{t("phoneWay.anotherPhone")}</p>
        </div>
      ) : (
        <div className={box}>
          <QrCode text={APPS} label={t("phoneWay.qrLabel")} size={148} />
          <div className={words}>
            <p>{t("phoneWay.opens")}</p>
            <p className="text-sm text-muted">
              <Sentence text={t("phoneWay.orType", { address: MARK })}>
                <strong translate="no" className="font-semibold text-ink">
                  {APPS.replace("https://", "")}
                </strong>
              </Sentence>
            </p>
          </div>
        </div>
      )}
    </Frame>
  );
}

/** Mounted only when the person has the app: a code ends after a few minutes, and leaving this part ends it. */
function LogIn({ phone, onBack, onIn }: { phone: boolean; onBack: () => void; onIn: (deviceId: string) => void }) {
  const heading = useFocusedHeading();
  const { phase, again: askAgain } = useDeviceCode(onIn);

  const again = () => {
    askAgain();
    // The button goes away with the message it answered: keep the focus on this part.
    heading.current?.focus();
  };

  const address =
    phase.kind === "ready" ? (
      <p className="text-xs text-muted">
        <Sentence text={t("devices.address", { address: MARK })}>
          <strong translate="no" className="font-semibold text-ink">
            {phase.origin}
          </strong>
        </Sentence>
        <br />
        <TimeLeft ends={phase.ends} />
      </p>
    ) : null;
  const notReady = (
    <>
      {phase.kind === "starting" ? <output className="text-muted">{t("devices.starting")}</output> : null}
      {phase.kind === "ended" ? <Notice role="alert">{t("devices.ended")}</Notice> : null}
      {phase.kind === "noAddress" ? <NoAddress /> : null}
      {phase.kind === "failed" ? <ErrorText error={phase.error} /> : null}
      {phase.kind === "ended" ? <Button onClick={again}>{t("devices.newCode")}</Button> : null}
      {phase.kind === "failed" ? <Button onClick={again}>{t("common.tryAgain")}</Button> : null}
      {phase.kind === "noAddress" ? <SetAddress /> : null}
    </>
  );

  return (
    <Frame heading={heading} over={t("phoneWay.overLogIn")} title={t("phoneWay.logInTitle")} lead={t("phoneWay.logInLead")} back={onBack}>
      {phone ? (
        <div className="flex flex-col items-center gap-3 text-center">
          {phase.kind === "ready" ? (
            <ButtonLink variant="go" href={phase.link} className="w-full">
              {t("phoneWay.logInHere")}
            </ButtonLink>
          ) : null}
          {notReady}
          {address}
        </div>
      ) : (
        <>
          <div className={box}>
            {phase.kind === "starting" ? <span aria-hidden="true" className="size-37 flex-none rounded bg-tile" /> : null}
            {phase.kind === "ready" ? <QrCode text={phase.link} label={t("devices.qrLabel")} size={148} /> : null}
            <div className={words}>
              {phase.kind === "ready" ? (
                <>
                  <ol className="list-decimal pl-5">
                    <li>{t("phoneWay.openApp")}</li>
                    <li>
                      <Sentence text={t("phoneWay.tap", { button: MARK })}>
                        <strong className="font-semibold">{t("devices.scanButton")}</strong>
                      </Sentence>
                    </li>
                    <li>{t("phoneWay.point")}</li>
                  </ol>
                  {address}
                </>
              ) : (
                notReady
              )}
            </div>
          </div>
          {phase.kind === "ready" && onlyOnThisNetwork(phase.origin) ? <p className="px-1 text-sm text-muted">{t("phoneWay.sameNetwork")}</p> : null}
        </>
      )}
    </Frame>
  );
}

function PhoneIsIn({ deviceId, onAnother, onDone }: { deviceId: string; onAnother: () => void; onDone: () => void }) {
  const heading = useFocusedHeading();
  // In the cache already: the watch that found the phone has just read the list.
  const name = useDevices().data?.find((device) => device.device_id === deviceId)?.name ?? "";
  return (
    <Frame
      heading={heading}
      over={t("phoneWay.overIn")}
      title={
        <Sentence text={t("devices.isIn", { name: MARK })}>
          <span translate="no">{name}</span>
        </Sentence>
      }
      lead={t("phoneWay.inLead")}
      actions={
        <>
          <Button onClick={onAnother}>{t("devices.addAnother")}</Button>
          <Button variant="go" onClick={onDone}>
            {t("phoneWay.proceed")}
          </Button>
        </>
      }
    >
      <div className="flex gap-3.5 rounded-[11px] bg-tint p-4 text-tint-ink">
        <PhoneIcon size={22} />
        <p className="min-w-0">
          <Sentence text={t("phoneWay.nowShows", { screen: MARK })}>
            <strong className="font-semibold">{t("phoneWay.syncScreen")}</strong>
          </Sentence>
        </p>
      </div>
      <p className="text-center text-sm text-muted">{t("phoneWay.notYours")}</p>
    </Frame>
  );
}
