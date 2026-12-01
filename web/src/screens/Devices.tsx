import { useEffect, useRef } from "react";
import { useDevices, useRevokeDevice } from "../api/queries";
import { formatInstant, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button } from "../ui";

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
    <main className="flex min-w-0 flex-col items-start gap-4 p-6">
      <h1 ref={heading} tabIndex={-1} className="break-words text-2xl">
        {t("devices.title")}
      </h1>
      <p className="break-words">{t("devices.intro")}</p>
      {list === undefined && devices.isError ? (
        <>
          <ErrorText error={devices.error} />
          <Button onClick={() => void devices.refetch()}>{t("common.tryAgain")}</Button>
        </>
      ) : list === undefined ? (
        <output className="text-muted">{t("common.loading")}</output>
      ) : (
        <div className="flex w-full min-w-0 flex-col gap-2">
          {revoke.isError && <ErrorText error={revoke.error} />}
          {list.length === 0 ? (
            <p>{t("devices.empty")}</p>
          ) : (
            <ul className="w-full min-w-0">
              {list.map((device) => {
                const message =
                  device.last_used !== undefined
                    ? t("devices.seen", { created: formatInstant(device.created), used: formatInstant(device.last_used) })
                    : t("devices.notSeen", { created: formatInstant(device.created) });
                const busy = revoke.isPending && revoke.variables === device.device_id;
                return (
                  <li key={device.device_id} className="flex flex-wrap items-center gap-3 border-b border-line py-3">
                    <div className="min-w-0 flex-1 basis-48">
                      <strong translate="no" className="break-words">
                        {device.name}
                      </strong>
                      <p className="break-words text-muted text-sm">
                        <span data-format>{message}</span>
                      </p>
                    </div>
                    <Button
                      variant="plain"
                      disabled={busy}
                      aria-label={t("devices.revokeNamed", { name: device.name })}
                      onClick={() => revoke.mutate(device.device_id)}
                    >
                      {t("devices.revoke")}
                    </Button>
                  </li>
                );
              })}
            </ul>
          )}
        </div>
      )}
    </main>
  );
}
