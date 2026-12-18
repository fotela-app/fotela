import { useEffect, useRef } from "react";
import { useDevices, useRevokeDevice } from "../api/queries";
import { formatInstant, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button, Group, PhoneIcon, Row, Rows, SettingsPage } from "../ui";

/** The phones and programs logged in to the account, each with a Revoke button. */
export function Devices() {
  const devices = useDevices();
  const revoke = useRevokeDevice();
  const heading = useRef<HTMLHeadingElement>(null);
  const focused = useRef<string | null>(null);

  // After the revoked row has gone from the list, focus goes to the heading, once.
  useEffect(() => {
    const id = revoke.variables;
    if (!revoke.isSuccess || id === undefined || focused.current === id) return;
    if (devices.data === undefined || devices.data.some((device) => device.device_id === id)) return;
    focused.current = id;
    heading.current?.focus();
  }, [devices.data, revoke.isSuccess, revoke.variables]);

  const list = devices.data;

  return (
    <SettingsPage title={t("devices.title")} headingRef={heading}>
      {list === undefined && devices.isError ? (
        <div className="flex flex-col items-start gap-3">
          <ErrorText error={devices.error} />
          <Button onClick={() => void devices.refetch()}>{t("common.tryAgain")}</Button>
        </div>
      ) : list === undefined ? (
        <output className="text-muted">{t("common.loading")}</output>
      ) : (
        <Group title={t("devices.loggedIn")} foot={t("devices.intro")}>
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
