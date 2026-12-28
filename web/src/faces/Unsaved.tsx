import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button } from "../ui";
import { useOutbox } from "./outbox";

/** What became of the answers sent: nothing while they go through, a way to send them again when they stopped, a refusal. */
export function Unsaved() {
  const { state, tryAgain } = useOutbox();
  if (state.stopped === null && state.refused === null) return null;
  return (
    <output className="flex min-w-0 flex-wrap items-center gap-x-4 gap-y-2 rounded-xl bg-warn px-3.5 py-2.5 text-warn-ink">
      {state.stopped !== null ? (
        <>
          <div className="min-w-0 flex-1 break-words">
            <p className="m-0 font-semibold">{t("faces.notSaved", { count: state.waiting })}</p>
            <ErrorText error={state.stopped} />
          </div>
          <Button onClick={tryAgain}>{t("common.tryAgain")}</Button>
        </>
      ) : (
        <p className="m-0 min-w-0 flex-1 break-words">
          {t("faces.refused")}{" "}
          <span lang="en" translate="no">
            {state.refused}
          </span>
        </p>
      )}
    </output>
  );
}
