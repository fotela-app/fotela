// /admin/address: how people reach the server. The address to type comes first, then what waits or stands in the way of
// a change, then where the server listens (Listening.tsx).
import { useEffect, useRef, useState } from "react";
import { useServerState } from "../../api/queries";
import type { ServerState } from "../../api/shapes";
import { t } from "../../i18n";
import { useAdministrator } from "../../shell/SettingsFrame";
import { Button, CopyIcon, StatusCard } from "../../ui";
import { changeable, ChangeDialog, Hindrance, Listening } from "./Listening";
import { ConsolePage, useLoginOff } from "./parts";

/** How often the page reads the server again: a change may wait, or be kept, from elsewhere. */
const EVERY = 10_000;

/** An address that only the computer `serve` runs on can open. */
const LOCAL = /^https?:\/\/(127\.0\.0\.1|localhost|\[::1\])(:\d+)?\/?$/i;

/**
 * The address people type: the first name the server answers to that others can open, or else the one this page came to. It is copied, or
 * selected where the clipboard says no; one that only this computer can open is not offered to be copied.
 */
function Reached({ state }: { state: ServerState }) {
  const names = state.origins.value.length > 0 ? state.origins.value : [window.location.origin];
  const open = names.find((name) => !LOCAL.test(name));
  const local = open === undefined;
  const address = open ?? names[0] ?? "";
  const text = useRef<HTMLSpanElement>(null);
  const [copied, setCopied] = useState(false);
  const [refused, setRefused] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);

  const select = () => {
    setRefused(true);
    if (text.current !== null) window.getSelection()?.selectAllChildren(text.current);
  };
  const copy = () => {
    const clipboard = typeof navigator === "undefined" ? undefined : navigator.clipboard;
    if (!clipboard || typeof clipboard.writeText !== "function") {
      select();
      return;
    }
    clipboard.writeText(address).then(() => {
      setRefused(false);
      setCopied(true);
      clearTimeout(timer.current);
      timer.current = setTimeout(() => setCopied(false), 2000);
    }, select);
  };
  return (
    <StatusCard
      tone="neutral"
      title={
        <span ref={text} className="break-all" translate="no">
          {address}
        </span>
      }
      detail={t(local ? "server.reachLocal" : "server.reachDetail")}
      action={
        local ? undefined : (
          <Button onClick={copy}>
            <CopyIcon />
            {copied ? t("server.copied") : t("server.copy")}
          </Button>
        )
      }
    >
      {refused && !local ? <output className="text-muted">{t("server.selectAddress")}</output> : null}
    </StatusCard>
  );
}

export function Address() {
  const server = useServerState({ enabled: useAdministrator(), every: EVERY });
  const loginOff = useLoginOff();
  const [changing, setChanging] = useState(false);
  return (
    <ConsolePage
      title={t("server.addressTitle")}
      query={server}
      actions={(state) =>
        changeable(state, loginOff) ? (
          <Button aria-label={t("server.change")} onClick={() => setChanging(true)}>
            {t("server.changeShort")}
          </Button>
        ) : undefined
      }
    >
      {(state) => (
        <>
          <Reached state={state} />
          <Hindrance state={state} loginOff={loginOff} />
          <Listening state={state} />
          {changing ? <ChangeDialog state={state} onClose={() => setChanging(false)} /> : null}
        </>
      )}
    </ConsolePage>
  );
}
