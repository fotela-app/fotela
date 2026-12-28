import { useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { useEffect, useId, useRef, useState } from "react";
import { useApplyZone, useFlagged, useLibraries, usePreviewZone, useSession, useZoneNames } from "../api/queries";
import type { Conversion } from "../api/shapes";
import { formatMonth, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { BackLink } from "../shell/RowLink";
import { Button, CheckIcon, ClockIcon, Field, Group, inputClass, RadioRow, Row, Rows, SettingsPage, StatusCard } from "../ui";
import { monthBounds, sameValues } from "./zonePreview";
import type { ZoneValues } from "./zonePreview";

type Shown =
  | { kind: "preview"; values: ZoneValues; answer: Conversion }
  | { kind: "applied"; values: ZoneValues; answer: Conversion }
  | { kind: "error"; values: ZoneValues; error: unknown };

/** The choice that is not a month: the two dates are typed, or left empty for every photo. */
const OTHER = "other";

export function TimeZones({ slug }: { slug: string }) {
  const libraries = useLibraries();
  const account = useSession().data?.account;
  const library = libraries.data?.find((library) => library.slug === slug);
  const level = library?.level;
  const flagged = useFlagged(slug, { enabled: level !== undefined && level !== "reader" });
  const names = useZoneNames({ enabled: level !== undefined && level !== "reader" });
  const preview = usePreviewZone(slug);
  const apply = useApplyZone(slug);
  const client = useQueryClient();
  const navigate = useNavigate();
  const listId = useId();
  const radioName = useId();

  const [zone, setZone] = useState("");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [picked, setPicked] = useState<{ slug: string; choice: string } | null>(null);
  const [shown, setShown] = useState<Shown | null>(null);
  // What the inputs say now, for an answer that comes late.
  const now = useRef<ZoneValues>({ slug, zone: "", from: null, to: null });
  // The first month is chosen at the start, and again when the chosen one has left the list. Not through
  // `edit`: the message that says what was converted stays.
  const months = flagged.data?.months ?? [];
  const kept = picked?.slug === slug && (picked.choice === OTHER || months.some((month) => month.month === picked.choice));
  const choice = kept ? picked.choice : (months[0]?.month ?? OTHER);
  if (flagged.data && !kept) setPicked({ slug, choice });
  const [first, last] = choice === OTHER ? [from || null, to || null] : monthBounds(choice);
  const current: ZoneValues = { slug, zone: zone.trim(), from: first, to: last };
  useEffect(() => {
    now.current = current;
  });
  const busy = useRef(false);

  const total = (flagged.data?.months.reduce((sum, month) => sum + month.count, 0) ?? 0) + (flagged.data?.other ?? 0);

  // Back to where the page was opened from: the account's settings, or with login off the library's page.
  const back = account ? (
    <BackLink link={{ to: "/settings/$section", params: { section: "account" }, search: (search) => search }} label={t("shell.yourAccount")} />
  ) : (
    <BackLink link={{ to: "/admin/libraries/$library", params: { library: slug }, search: (search) => search }} label={library?.name ?? slug} />
  );

  if (level === "reader") {
    return (
      <SettingsPage title={t("zones.title")} back={back}>
        <p>{t("zones.readOnly")}</p>
      </SettingsPage>
    );
  }
  if (level === undefined || !flagged.data) {
    return (
      <SettingsPage title={t("zones.title")} back={back}>
        {libraries.data && flagged.isError ? (
          <>
            <ErrorText error={flagged.error} />
            <Button onClick={() => void flagged.refetch()}>{t("common.tryAgain")}</Button>
          </>
        ) : libraries.isError && !libraries.data ? (
          <ErrorText error={libraries.error} />
        ) : (
          <p aria-busy="true" className="text-muted">{t("common.loading")}</p>
        )}
      </SettingsPage>
    );
  }

  const data = flagged.data;
  // After an apply the message stays until the person changes something, even when nothing is left.
  const ofThisLibrary = shown !== null && shown.values.slug === slug ? shown : null;
  // A preview is of what was sent: the chosen month can change under it when the list is read again.
  const previewed = ofThisLibrary?.kind === "preview" && sameValues(ofThisLibrary.values, current) ? ofThisLibrary : null;

  if (total === 0 && ofThisLibrary?.kind !== "applied") {
    return (
      <SettingsPage title={t("zones.title")} back={back}>
        <StatusCard tone="ok" icon={<CheckIcon size={24} />} title={t("zones.allSet")} />
      </SettingsPage>
    );
  }

  function edit(change: () => void) {
    change();
    setShown(null);
  }

  async function sendPreview() {
    const sent = { ...now.current };
    setShown(null);
    try {
      const answer = await preview.mutateAsync({ zone: sent.zone, from: sent.from, to: sent.to });
      if (answer === null) throw new Error("empty answer");
      // The inputs or the library may have changed while the answer was on its way.
      if (!sameValues(sent, now.current)) return;
      setShown({ kind: "preview", values: sent, answer });
    } catch (error) {
      if (!sameValues(sent, now.current)) return;
      setShown({ kind: "error", values: sent, error });
    }
  }

  async function sendApply() {
    if (busy.current || previewed === null || !sameValues(previewed.values, now.current)) return;
    const sent = previewed.values;
    busy.current = true; // a second press must not post again while this one runs
    setShown(null);
    try {
      const answer = await apply.mutateAsync({ zone: sent.zone, from: sent.from, to: sent.to });
      if (answer === null) throw new Error("empty answer");
      if (sent.slug !== now.current.slug) return;
      setShown({ kind: "applied", values: sent, answer });
      const left = client.getQueryData<{ months: { count: number }[]; other: number }>(["flagged", sent.slug]);
      const remaining = (left?.months.reduce((sum, month) => sum + month.count, 0) ?? 0) + (left?.other ?? 0);
      if (left !== undefined && remaining === 0) {
        await navigate({ to: "/photos/$slug", params: { slug: sent.slug }, replace: true });
      }
    } catch (error) {
      if (sent.slug !== now.current.slug) return;
      setShown({ kind: "error", values: sent, error });
    } finally {
      busy.current = false;
    }
  }

  return (
    <SettingsPage title={t("zones.title")} back={back}>
      <StatusCard
        tone={total === 0 ? "ok" : "attention"}
        icon={total === 0 ? <CheckIcon size={24} /> : <ClockIcon size={24} />}
        title={total === 0 ? t("zones.allSet") : t("zones.without", { count: total })}
        detail={total === 0 ? undefined : t("zones.intro")}
      />
      <form
        className="flex min-w-0 flex-col gap-5.5"
        onSubmit={(event) => {
          event.preventDefault();
          void sendApply();
        }}
      >
        <Group title={t("zones.which")} foot={data.other > 0 ? t("zones.other", { count: data.other }) : undefined}>
          <div role="radiogroup" aria-label={t("zones.which")}>
            <Rows>
              {data.months.map((month) => (
                <RadioRow
                  key={month.month}
                  name={radioName}
                  value={month.month}
                  checked={choice === month.month}
                  onChange={() => edit(() => setPicked({ slug, choice: month.month }))}
                  label={<span data-format>{formatMonth(`${month.month}-01T00:00:00`) ?? month.month}</span>}
                  end={t("zones.count", { count: month.count })}
                />
              ))}
              <RadioRow
                name={radioName}
                value={OTHER}
                checked={choice === OTHER}
                onChange={() => edit(() => setPicked({ slug, choice: OTHER }))}
                label={t("zones.otherDates")}
              />
            </Rows>
          </div>
          {choice === OTHER ? (
            <Rows>
              <Row>
                <div className="flex min-w-0 flex-1 flex-wrap gap-4 py-1">
                  <div className="min-w-0 flex-1 basis-40">
                    <Field label={t("zones.from")}>
                      {(props) => (
                        <input {...props} type="date" className={inputClass} value={from} onChange={(event) => edit(() => setFrom(event.target.value))} />
                      )}
                    </Field>
                  </div>
                  <div className="min-w-0 flex-1 basis-40">
                    <Field label={t("zones.to")}>
                      {(props) => (
                        <input {...props} type="date" className={inputClass} value={to} onChange={(event) => edit(() => setTo(event.target.value))} />
                      )}
                    </Field>
                  </div>
                </div>
              </Row>
            </Rows>
          ) : null}
        </Group>
        <Group title={t("zones.where")}>
          <Rows>
            <Row>
              <div className="min-w-0 flex-1 py-1">
                <Field label={t("zones.zone")}>
                  {(props) => (
                    <>
                      <input
                        {...props}
                        type="text"
                        list={listId}
                        autoComplete="off"
                        spellCheck={false}
                        translate="no"
                        placeholder={t("zones.zonePlaceholder")}
                        className={inputClass}
                        value={zone}
                        onChange={(event) => edit(() => setZone(event.target.value))}
                      />
                      <datalist id={listId}>
                        {(names.data ?? []).map((name) => (
                          <option key={name} value={name} translate="no">
                            {name}
                          </option>
                        ))}
                      </datalist>
                    </>
                  )}
                </Field>
              </div>
            </Row>
          </Rows>
          <output className="block px-1 text-xs text-muted empty:sr-only">
            {previewed ? (
              <>
                {[
                  t("zones.wouldConvert", { count: previewed.answer.converted, zone: previewed.answer.zone }),
                  t("zones.outside", { count: previewed.answer.outside_range }),
                  t("zones.byHand", { count: previewed.answer.changed_since }),
                ].join(" ")}
              </>
            ) : ofThisLibrary?.kind === "applied" ? (
              t("zones.converted", { count: ofThisLibrary.answer.converted, zone: ofThisLibrary.answer.zone })
            ) : null}
          </output>
          {ofThisLibrary?.kind === "error" ? <ErrorText error={ofThisLibrary.error} /> : null}
        </Group>
        <div className="flex flex-wrap justify-end gap-2">
          <Button onClick={() => void sendPreview()}>{t("zones.preview")}</Button>
          <Button type="submit" variant="go" disabled={previewed === null}>
            {t("zones.apply")}
          </Button>
        </div>
      </form>
    </SettingsPage>
  );
}
