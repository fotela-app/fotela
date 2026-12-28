import { type FormEvent, useState } from "react";
import { type InvitationRequest, useFamily, useGroups, useLibraries, useMakeInvitation, useOwnMember } from "../../api/queries";
import type { MadeInvitation } from "../../api/shapes";
import { formatEndDay, t } from "../../i18n";
import { endAfterDays, startOfLocalDay, tomorrowDay } from "../../sharing/ends";
import { ErrorText } from "../../shell/ErrorText";
import { Button, Dialog, Field, inputClass } from "../../ui";
import { QrCode } from "../../ui/QrCode";
import { useFixed, useOwnPassword } from "../console/parts";
import { LinkBox, linkFor } from "./LinkBox";
import { firstOther, othersOf, useHasAccount } from "./RelateForm";

type End = "never" | "week" | "month" | "date";

function accountEnds(end: End, date: string): string | undefined {
  if (end === "week") return endAfterDays(7);
  if (end === "month") return endAfterDays(30);
  if (end === "date" && date !== "") return startOfLocalDay(date);
  return undefined;
}

/** Makes an invitation, for an administrator with one's own password, then shows its link and QR code. */
export function InviteDialog({ onClose }: { onClose: () => void }) {
  const make = useMakeInvitation();
  const libraries = useLibraries();
  const groups = useGroups();
  const family = useFamily();
  const ownMember = useOwnMember();
  const password = useOwnPassword();
  const [made, setMade] = useState<MadeInvitation | null>(null);
  const [name, setName] = useState("");
  const [role, setRole] = useState("member");
  const [levels, setLevels] = useState<Record<string, string>>({});
  const [ticked, setTicked] = useState<string[]>([]);
  const [own, setOwn] = useState(true);
  // No library can be made here, so none is promised.
  const librariesFixed = useFixed("libraries");
  const [end, setEnd] = useState<End>("never");
  const [date, setDate] = useState("");
  const [kind, setKind] = useState("");
  const hasAccount = useHasAccount();
  const [picked, setOf] = useState<string | null>(null);
  const of = picked ?? firstOther(hasAccount, othersOf(family.data));
  const [tomorrow] = useState(() => tomorrowDay());

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const current = role === "administrator" ? password.current() : {};
    if (current === null) return;
    const body: InvitationRequest = { name: name.trim(), role, own_library: own && !librariesFixed, ...current };
    const grants = Object.entries(levels).map(([library, level]) => ({ library, level }));
    if (role === "member" && grants.length > 0) body.grants = grants;
    if (ticked.length > 0) body.groups = ticked;
    const ends = accountEnds(end, date);
    if (ends !== undefined) body.account_ends = ends;
    if (kind !== "" && of !== "") {
      let target = of;
      if (of === "me") {
        let me = family.data?.me;
        if (me === undefined) {
          try {
            me = (await ownMember.mutateAsync())?.me;
          } catch {
            return; // `ownMember.error` says why
          }
        }
        if (me === undefined) return;
        target = me;
      }
      body.relation = { kind, of: target };
    }
    password.send(make, body, setMade);
  };

  if (made !== null) {
    const link = linkFor("join", made.token);
    const ends = made.invitation.ends;
    return (
      <Dialog title={t("invite.title")} onClose={onClose}>
        <div className="mt-4 flex min-w-0 flex-col gap-3.5">
          <div className="flex justify-center">
            <QrCode text={link} label={t("invite.qrLabel")} />
          </div>
          <h3 className="break-words font-semibold">{t("invite.ready", { name: made.invitation.name })}</h3>
          <p>{t("invite.readyLead")}</p>
          <LinkBox link={link} />
          <p className="text-muted">{ends ? t("invite.readyNote", { date: formatEndDay(ends) ?? ends }) : t("invite.worksOnce")}</p>
          {made.invitation.role === "administrator" ? <p className="font-semibold">{t("invite.shownOnce")}</p> : null}
          <div className="flex flex-wrap justify-end gap-3">
            <Button variant="go" onClick={onClose}>
              {t("invite.done")}
            </Button>
          </div>
        </div>
      </Dialog>
    );
  }

  return (
    <Dialog title={t("invite.title")} onClose={onClose}>
      <form onSubmit={(event) => void submit(event)} className="mt-4 flex flex-col gap-3.5">
        <Field label={t("invite.name")}>
          {(props) => (
            <input {...props} className={inputClass} value={name} onChange={(event) => setName(event.target.value)} minLength={1} maxLength={64} autoComplete="off" required />
          )}
        </Field>
        <Field label={t("invite.role")} hint={t("invite.roleHint")}>
          {(props) => (
            <select {...props} className={inputClass} value={role} onChange={(event) => setRole(event.target.value)}>
              <option value="member">{t("invite.member")}</option>
              <option value="administrator">{t("invite.administrator")}</option>
            </select>
          )}
        </Field>
        {role === "administrator" ? (
          <p className="text-muted">{t("invite.seesAll")}</p>
        ) : (
          <fieldset className="flex min-w-0 flex-col gap-2">
            <legend className="font-semibold">{t("invite.libraries")}</legend>
            {(libraries.data ?? []).map((library) => {
              const level = levels[library.slug];
              return (
                <div key={library.slug} className="flex min-w-0 flex-wrap items-center gap-3">
                  <label className="flex min-h-11 min-w-0 items-center gap-3">
                    <input
                      type="checkbox"
                      className="size-5 shrink-0"
                      checked={level !== undefined}
                      onChange={(event) => {
                        const next = { ...levels };
                        if (event.target.checked) next[library.slug] = "reader";
                        else delete next[library.slug];
                        setLevels(next);
                      }}
                    />
                    <span translate="no" className="break-words">
                      {library.name}
                    </span>
                  </label>
                  {level !== undefined ? (
                    <select
                      aria-label={t("invite.levelOf", { library: library.name })}
                      className={`${inputClass} w-auto`}
                      value={level}
                      onChange={(event) => setLevels({ ...levels, [library.slug]: event.target.value })}
                    >
                      <option value="reader">{t("invite.canView")}</option>
                      <option value="writer">{t("invite.canAdd")}</option>
                    </select>
                  ) : null}
                </div>
              );
            })}
          </fieldset>
        )}
        {(groups.data ?? []).length > 0 && (
          <fieldset className="flex min-w-0 flex-col gap-2">
            <legend className="font-semibold">{t("invite.groups")}</legend>
            {(groups.data ?? []).map((group) => (
              <label key={group.group_id} className="flex min-h-11 min-w-0 items-center gap-3">
                <input
                  type="checkbox"
                  className="size-5 shrink-0"
                  checked={ticked.includes(group.group_id)}
                  onChange={(event) => setTicked(event.target.checked ? [...ticked, group.group_id] : ticked.filter((id) => id !== group.group_id))}
                />
                <span translate="no" className="break-words">
                  {group.name}
                </span>
              </label>
            ))}
          </fieldset>
        )}
        <fieldset className="flex min-w-0 flex-col gap-2">
          <legend className="font-semibold">{t("invite.relation")}</legend>
          <div className="flex min-w-0 flex-wrap items-center gap-3">
            <select aria-label={t("invite.theyAre")} className={`${inputClass} w-auto`} value={kind} onChange={(event) => setKind(event.target.value)}>
              <option value="">{t("relate.notSet")}</option>
              <option value="parent">{t("relate.parent")}</option>
              <option value="partner">{t("relate.partner")}</option>
              <option value="sibling">{t("relate.sibling")}</option>
              <option value="relative">{t("relate.relative")}</option>
              <option value="friend">{t("relate.friend")}</option>
            </select>
            <select aria-label={t("invite.ofWhom")} className={`${inputClass} w-auto`} value={of} onChange={(event) => setOf(event.target.value)}>
              {hasAccount ? <option value="me">{t("relate.you")}</option> : null}
              {othersOf(family.data).map((one) => (
                <option key={one.member_id} value={one.member_id} translate="no">
                  {one.name}
                </option>
              ))}
            </select>
          </div>
          <p className="text-sm text-muted">{t("invite.relationHint")}</p>
        </fieldset>
        {librariesFixed ? null : (
          <label className="flex min-h-11 items-center gap-3">
            <input type="checkbox" className="size-5 shrink-0" checked={own} onChange={(event) => setOwn(event.target.checked)} />
            <span>{t("invite.ownLibrary")}</span>
          </label>
        )}
        <Field label={t("invite.ends")}>
          {(props) => (
            <select {...props} className={inputClass} value={end} onChange={(event) => setEnd(event.target.value as End)}>
              <option value="never">{t("invite.never")}</option>
              <option value="week">{t("invite.inAWeek")}</option>
              <option value="month">{t("invite.inAMonth")}</option>
              <option value="date">{t("invite.onADate")}</option>
            </select>
          )}
        </Field>
        {end === "date" ? (
          <Field label={t("invite.endDate")}>
            {(props) => <input {...props} type="date" className={inputClass} min={tomorrow} value={date} onChange={(event) => setDate(event.target.value)} required />}
          </Field>
        ) : null}
        {role === "administrator" ? password.field : null}
        <ErrorText error={password.error ?? ownMember.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("invite.cancel")}</Button>
          <Button type="submit" variant="go" disabled={make.isPending}>
            {t("invite.make")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
