import { useEffect, useRef, useState } from "react";
import { useDevices, useRevokeDevice, useSession } from "../api/queries";
import { formatInstant, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { AddIcon, Button, Group, PhoneIcon, Row, Rows, SettingsPage } from "../ui";
import { AddPhone, PhoneIn } from "./devices/AddPhone";

/** Adding a phone: not asked for, the panel with the code, or the id of the phone that came in. */
type Adding = { kind: "no" } | { kind: "code" } | { kind: "in"; deviceId: string };

/** The phones and programs logged in to the account, each with a Revoke button, and adding a phone with a code. */
export function Devices() {
  const devices = useDevices();
  const revoke = useRevokeDevice();
  const session = useSession().data;
  const heading = useRef<HTMLHeadingElement>(null);
  const focused = useRef<string | null>(null);
  const [adding, setAdding] = useState<Adding>({ kind: "no" });
  const addButton = useRef<HTMLButtonElement>(null);
  const wasOpen = useRef(false);

  // The panel takes the focus when it opens. Once it has gone, the focus goes to the button that opens it, unless the
  // person had moved it out of the panel.
  useEffect(() => {
    if (wasOpen.current && adding.kind !== "code" && document.activeElement === document.body) addButton.current?.focus();
    wasOpen.current = adding.kind === "code";
  }, [adding]);

  // After the revoked row has gone from the list, focus goes to the heading, once.
  useEffect(() => {
    const id = revoke.variables;
    if (!revoke.isSuccess || id === undefined || focused.current === id) return;
    if (devices.data === undefined || devices.data.some((device) => device.device_id === id)) return;
    focused.current = id;
    heading.current?.focus();
  }, [devices.data, revoke.isSuccess, revoke.variables]);

  const list = devices.data;
  // Only while it is listed: the phone may be revoked right below the words that name it.
  const phone = adding.kind === "in" ? list?.find((device) => device.device_id === adding.deviceId) : undefined;
  const add = () => setAdding({ kind: "code" });
  // A password changed at the sign-in service logs no phone out; signing out everywhere there may.
  const intro =
    session?.account?.outside === true ? t("outside.devicesIntro", { name: session.sign_in?.name ?? t("outside.someService") }) : t("devices.intro");

  return (
    <SettingsPage title={t("devices.title")} headingRef={heading}>
      <PhoneIn name={phone?.name}>
        <Button ref={addButton} onClick={add}>
          {t("devices.addAnother")}
        </Button>
      </PhoneIn>
      {list !== undefined && adding.kind === "code" ? (
        <AddPhone onClose={() => setAdding({ kind: "no" })} onIn={(deviceId) => setAdding({ kind: "in", deviceId })} />
      ) : null}
      {list === undefined && devices.isError ? (
        <div className="flex flex-col items-start gap-3">
          <ErrorText error={devices.error} />
          <Button onClick={() => void devices.refetch()}>{t("common.tryAgain")}</Button>
        </div>
      ) : list === undefined ? (
        <output className="text-muted">{t("common.loading")}</output>
      ) : (
        <Group
          title={t("devices.loggedIn")}
          foot={intro}
          action={
            adding.kind === "code" || phone !== undefined ? undefined : (
              <Button ref={addButton} className="min-h-11 px-3 rail:min-h-9" onClick={add}>
                <AddIcon />
                {t("devices.add")}
              </Button>
            )
          }
        >
          {revoke.isError && <ErrorText error={revoke.error} />}
          <Rows>
            {list.length === 0 ? (
              <Row icon={<PhoneIcon />} label={<span className="text-muted">{t("devices.empty")}</span>} />
            ) : (
              list.map((device) => {
                const message =
                  device.last_used !== undefined
                    ? t("devices.seen", { created: formatInstant(device.created), used: formatInstant(device.last_used) })
                    : t("devices.notSeen", { created: formatInstant(device.created) });
                const busy = revoke.isPending && revoke.variables === device.device_id;
                return (
                  <Row
                    key={device.device_id}
                    head
                    icon={
                      <span className="flex size-10 items-center justify-center rounded-lg bg-tint text-tint-ink">
                        <PhoneIcon size={22} />
                      </span>
                    }
                    label={<strong translate="no" className="font-semibold">{device.name}</strong>}
                    hint={<span data-format>{message}</span>}
                  >
                    <Button
                      variant="plain"
                      className="min-h-11 px-3 text-sm rail:min-h-9"
                      disabled={busy}
                      aria-label={t("devices.revokeNamed", { name: device.name })}
                      onClick={() => revoke.mutate(device.device_id)}
                    >
                      {t("devices.revoke")}
                    </Button>
                  </Row>
                );
              })
            )}
          </Rows>
        </Group>
      )}
    </SettingsPage>
  );
}
