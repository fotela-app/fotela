import { type FormEvent, useState } from "react";
import { useChangeLibraryAccess, useGroups, useLibraryAccess, usePeople, useSession } from "../api/queries";
import type { Library } from "../api/shapes";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button, Dialog, FamilyIcon, inputClass, Rows } from "../ui";

const initials = (name: string): string =>
  name
    .split(/\s+/)
    .filter((word) => word !== "")
    .slice(0, 2)
    .map((word) => Array.from(word)[0] ?? "")
    .join("")
    .toUpperCase();

// A short name shares its line with the controls; a long one takes the rest of the line beside the picture, and they go under it.
const naming = "min-w-0 max-w-[calc(100%-3.25rem)] flex-auto break-words";

const avatar = "inline-flex size-10 flex-none items-center justify-center rounded-full bg-tint font-semibold text-tint-ink";

function LevelSelect({ label, value, onChange, disabled }: { label: string; value: string; onChange: (level: string) => void; disabled?: boolean }) {
  return (
    <select aria-label={label} className={`${inputClass} w-auto! max-w-full`} value={value} disabled={disabled} onChange={(event) => onChange(event.target.value)}>
      <option value="reader">{t("access.canView")}</option>
      <option value="writer">{t("access.canAdd")}</option>
    </select>
  );
}

/** Who has a library by a grant of their own, giving it to a person or a group, and stopping it. */
export function LibraryShareDialog({ library, onClose }: { library: Library; onClose: () => void }) {
  const access = useLibraryAccess(library.slug);
  const change = useChangeLibraryAccess(library.slug);
  const people = usePeople().data ?? [];
  const groups = useGroups().data ?? [];
  const viewer = useSession().data?.account?.account_id;
  const [pick, setPick] = useState("");
  const [level, setLevel] = useState("reader");

  const send = (body: { account_id: string; level: string | null } | { group_id: string; level: string | null }) => change.mutate(body);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (pick === "" || change.isPending) return;
    const id = pick.slice(pick.indexOf(":") + 1);
    change.mutate(pick.startsWith("group:") ? { group_id: id, level } : { account_id: id, level }, { onSuccess: () => setPick("") });
  };

  const body = () => {
    const list = access.data;
    if (list === undefined) {
      return access.isError ? (
        <div className="flex min-w-0 flex-col gap-3">
          <ErrorText error={access.error} />
          <div>
            <Button onClick={() => void access.refetch()}>{t("common.tryAgain")}</Button>
          </div>
        </div>
      ) : (
        <output className="text-muted">{t("common.loading")}</output>
      );
    }
    const freePeople = people.filter((one) => one.account_id !== viewer && !list.accounts.some((has) => has.account_id === one.account_id));
    const freeGroups = groups.filter((one) => !list.groups.some((has) => has.group_id === one.group_id));
    const chosen = pick !== "" && [...freePeople.map((one) => `account:${one.account_id}`), ...freeGroups.map((one) => `group:${one.group_id}`)].includes(pick) ? pick : "";
    // The closed select cuts a long name: the whole of it is in the tooltip.
    const chosenName = [...freePeople.map((one) => [`account:${one.account_id}`, one.name]), ...freeGroups.map((one) => [`group:${one.group_id}`, one.name])].find(([value]) => value === chosen)?.[1];
    return (
      <>
        <form onSubmit={submit} className="flex min-w-0 flex-wrap items-center gap-3">
          <select aria-label={t("access.who")} className={`${inputClass} w-auto! max-w-full min-w-0 flex-1 basis-full rail:pointer-fine:basis-36`} title={chosenName} value={chosen} onChange={(event) => setPick(event.target.value)}>
            <option value="" disabled>
              {t("access.who")}
            </option>
            {freePeople.length > 0 ? (
              <optgroup label={t("access.people")}>
                {freePeople.map((one) => (
                  <option key={one.account_id} value={`account:${one.account_id}`} translate="no">
                    {one.name}
                  </option>
                ))}
              </optgroup>
            ) : null}
            {freeGroups.length > 0 ? (
              <optgroup label={t("access.groups")}>
                {freeGroups.map((one) => (
                  <option key={one.group_id} value={`group:${one.group_id}`} translate="no">
                    {one.name}
                  </option>
                ))}
              </optgroup>
            ) : null}
          </select>
          <LevelSelect label={t("access.canView")} value={level} onChange={setLevel} />
          <Button type="submit" variant="go" disabled={chosen === "" || change.isPending}>
            {t("access.share")}
          </Button>
        </form>
        <Rows list>
          {list.accounts.map((one) => (
            <li key={one.account_id} className="flex min-w-0 flex-wrap items-center gap-3 px-3.5 py-2.5">
              <span aria-hidden="true" translate="no" className={avatar}>
                {initials(one.name)}
              </span>
              <p className={`${naming} font-semibold`}>
                <span translate="no">{one.name}</span>
                {one.account_id === viewer ? <span className="font-normal text-muted"> {t("access.you")}</span> : null}
              </p>
              {one.level === "owner" ? (
                <span className="text-muted">{t("access.owner")}</span>
              ) : (
                <div className="ml-auto flex max-w-full min-w-0 flex-wrap items-center justify-end gap-3">
                  <LevelSelect label={t("access.levelOf", { name: one.name })} value={one.level} disabled={change.isPending} onChange={(next) => send({ account_id: one.account_id, level: next })} />
                  <Button disabled={change.isPending} aria-label={t("access.stopNamed", { name: one.name })} onClick={() => send({ account_id: one.account_id, level: null })}>
                    {t("access.stop")}
                  </Button>
                </div>
              )}
            </li>
          ))}
          {list.groups.map((one) => {
            const members = groups.find((group) => group.group_id === one.group_id)?.members ?? [];
            const first = members.slice(0, 3).map((member) => member.name).join(", ");
            const [before = "", after = ""] = t("access.group", { names: "\u0001" }).split("\u0001");
            return (
              <li key={one.group_id} className="flex min-w-0 flex-wrap items-center gap-3 px-3.5 py-2.5">
                <span aria-hidden="true" className={avatar}>
                  <FamilyIcon />
                </span>
                <div className={naming}>
                  <p translate="no" className="break-words font-semibold">
                    {one.name}
                  </p>
                  <p className="break-words text-xs text-muted">
                    {before}
                    <span translate="no">{first}</span>
                    {after}
                    {members.length > 3 ? ` ${t("access.andOthers", { count: members.length - 3 })}` : null}
                  </p>
                </div>
                <div className="ml-auto flex max-w-full min-w-0 flex-wrap items-center justify-end gap-3">
                  <LevelSelect label={t("access.levelOf", { name: one.name })} value={one.level} disabled={change.isPending} onChange={(next) => send({ group_id: one.group_id, level: next })} />
                  <Button disabled={change.isPending} aria-label={t("access.stopNamed", { name: one.name })} onClick={() => send({ group_id: one.group_id, level: null })}>
                    {t("access.stop")}
                  </Button>
                </div>
              </li>
            );
          })}
        </Rows>
        <ErrorText error={change.error} />
      </>
    );
  };

  return (
    <Dialog title={t("access.title", { library: library.name })} onClose={onClose}>
      <div className="mt-4 flex min-w-0 flex-col gap-3.5">
        <p>{t("access.lead", { count: library.dated + library.undated })}</p>
        {body()}
        <p>{t("access.albumsNote")}</p>
        <p className="text-sm text-muted">{t("access.whoShares")}</p>
        <div className="flex justify-end">
          <Button onClick={onClose}>{t("common.close")}</Button>
        </div>
      </div>
    </Dialog>
  );
}
