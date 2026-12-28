// The sign-in service this server names (docs/architecture/outside-sign-in.md): how coming back from it ended, and
// signing in there again where others type their password. The way there and back are the server's own addresses.
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { useSession } from "../api/queries";
import { t } from "../i18n";
import { Button, ButtonLink } from "../ui";

export const START = "/sign-in/start";

const OUTCOMES = ["stale", "cancelled", "refused", "wait", "insecure"] as const;
export type Outcome = (typeof OUTCOMES)[number];

let kept: Outcome | null | undefined;

/** How it ended when it signed nobody in: the word the server put behind the `#`, read once per page load and taken out of the address. Later calls give the same. */
export function takeOutcome(): Outcome | null {
  if (kept !== undefined) return kept;
  const said = /^#sign-in=(.*)$/.exec(window.location.hash)?.[1];
  kept = OUTCOMES.find((one) => one === said) ?? null;
  if (said !== undefined) window.history.replaceState(window.history.state, "", window.location.pathname + window.location.search);
  return kept;
}

/** Nothing to say any more. */
export function forgetOutcome(): void {
  kept = null;
}

/** For the tests: as a page that has just been loaded. */
export function loadedAgain(): void {
  kept = undefined;
}

/** How it ended, said by the one that shows it, until that is closed or gone. */
export function useOutcome(): [Outcome | null, () => void] {
  const [outcome, setOutcome] = useState(takeOutcome);
  useEffect(() => forgetOutcome, []);
  return [outcome, () => setOutcome(null)];
}

/** To a person who was not signed in here. */
export function outcomeText(outcome: Outcome, name: string): string {
  if (outcome === "stale" || outcome === "wait") return t(`outside.${outcome}`);
  return t(`outside.${outcome}`, { name });
}

/** To a person who is signed in here, and went there to prove once more who they are. */
export function OutcomeBar() {
  const service = useSession().data?.sign_in?.name;
  const [outcome, close] = useOutcome();
  if (outcome === null || service === undefined) return null;
  return (
    <div role="alert" className="flex flex-wrap items-center gap-x-4 gap-y-2 bg-warn px-4 py-2 text-base text-warn-ink">
      <p className="min-w-0 flex-1 break-words">{outcome === "refused" ? t("outside.againRefused", { name: service }) : outcomeText(outcome, service)}</p>
      <Button onClick={close}>{t("common.close")}</Button>
    </div>
  );
}

export type Again = { name: string; done: boolean };

/** For a person who signs in with the service, whether they have just done so again; null for one who has a password. */
export function useSignInAgain(): Again | null {
  const session = useSession().data;
  if (session?.account?.outside !== true) return null;
  return { name: session.sign_in?.name ?? t("outside.someService"), done: session.confirmed_s !== undefined };
}

/** What stands where the password would be asked again. */
export function SignInAgain({ again, error }: { again: Again; error: string | null }) {
  const client = useQueryClient();
  const session = useSession();
  const left = session.data?.confirmed_s;
  const read = session.dataUpdatedAt;
  // It ends while the dialog is open: read again then, so that the page does not offer what the server refuses.
  useEffect(() => {
    if (left === undefined) return;
    const timer = setTimeout(() => void client.invalidateQueries({ queryKey: ["session"] }), left * 1000);
    return () => clearTimeout(timer);
  }, [client, left, read]);
  // The server knows the screens it sends a person back to by the section of `/admin/<section>` or `/settings/<section>`,
  // and `/welcome` and `/family` by their own names. It knows none under `/settings` now.
  const [first = "", second = ""] = window.location.pathname.split("/").slice(1);
  const to = first === "settings" || first === "admin" ? second : first;
  return (
    <fieldset className="flex min-w-0 flex-col gap-1.5">
      <legend className="mb-1.5 font-semibold">{t("outside.again")}</legend>
      {again.done ? (
        <output>{t("outside.againDone", { name: again.name })}</output>
      ) : (
        <>
          <p className="text-sm text-muted">{t("outside.againHint", { name: again.name })}</p>
          <ButtonLink href={`${START}?again=1&to=${encodeURIComponent(to)}`}>{t("outside.againLink", { name: again.name })}</ButtonLink>
          {error === null ? null : (
            <p role="alert" className="break-words text-danger">
              {error}
            </p>
          )}
        </>
      )}
    </fieldset>
  );
}
