import { useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { useEffect, useId, useRef, useState } from "react";
import { useApplyZone, useFlagged, useLibraries, usePreviewZone, useZoneNames } from "../api/queries";
import type { Conversion } from "../api/shapes";
import { formatMonth, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button, CheckIcon, ClockIcon, Field, Group, inputClass, Row, Rows, SettingsPage, StatusCard } from "../ui";
import { monthBounds, sameValues } from "./zonePreview";
import type { ZoneValues } from "./zonePreview";

type Shown =
  | { kind: "preview"; values: ZoneValues; answer: Conversion }
  | { kind: "applied"; values: ZoneValues; answer: Conversion }
  | { kind: "error"; values: ZoneValues; error: unknown };

export function TimeZones({ slug }: { slug: string }) {
  const libraries = useLibraries();
  const level = libraries.data?.find((library) => library.slug === slug)?.level;
  const flagged = useFlagged(slug, { enabled: level !== undefined && level !== "reader" });
  const names = useZoneNames({ enabled: level !== undefined && level !== "reader" });
  const preview = usePreviewZone(slug);
  const apply = useApplyZone(slug);
  const client = useQueryClient();
  const navigate = useNavigate();
  const listId = useId();

  const [zone, setZone] = useState("");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [shown, setShown] = useState<Shown | null>(null);
  // What the inputs say now, for an answer that comes late.
  const now = useRef<ZoneValues>({ slug, zone: "", from: null, to: null });
  const current: ZoneValues = { slug, zone: zone.trim(), from: from || null, to: to || null };
  useEffect(() => {
    now.current = current;
  });
  const busy = useRef(false);

  const total = (flagged.data?.months.reduce((sum, month) => sum + month.count, 0) ?? 0) + (flagged.data?.other ?? 0);

  if (level === "reader") {
    return (
      <SettingsPage title={t("zones.title")}>
        <p>{t("zones.readOnly")}</p>
      </SettingsPage>
    );
  }
  if (level === undefined || !flagged.data) {
    return (
      <SettingsPage title={t("zones.title")}>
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
  const previewed = ofThisLibrary?.kind === "preview" ? ofThisLibrary : null;
  const canApply = previewed !== null && sameValues(previewed.values, current);

  if (total === 0 && ofThisLibrary?.kind !== "applied") {
    return (
      <SettingsPage title={t("zones.title")}>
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
    <SettingsPage title={t("zones.title")}>
      <StatusCard
        tone={total === 0 ? "ok" : "attention"}
        icon={total === 0 ? <CheckIcon size={24} /> : <ClockIcon size={24} />}
        title={total === 0 ? t("zones.allSet") : t("zones.without", { count: total })}
        detail={total === 0 ? undefined : t("zones.intro")}
      />
      {data.months.length > 0 || data.other > 0 ? (
        <Group title={t("zones.byMonth")} foot={data.other > 0 ? t("zones.other", { count: data.other }) : undefined}>
          {data.months.length > 0 ? (
            <ul className="min-w-0 divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
              {data.months.map((month) => (
                <li key={month.month}>
                  <button
                    type="button"
                    className="flex min-h-12 w-full min-w-0 cursor-pointer items-center gap-3.5 px-4 py-2.5 text-left break-words hover:bg-hover"
                    onClick={() => {
                      const [first, last] = monthBounds(month.month);
                      edit(() => {
                        setFrom(first);
                        setTo(last);
                      });
                    }}
                  >
                    <span className="flex flex-none text-muted">
                      <ClockIcon />
                    </span>
                    {t("zones.month", { month: formatMonth(`${month.month}-01T00:00:00`) ?? month.month, count: month.count })}
                  </button>
                </li>
              ))}
            </ul>
          ) : null}
        </Group>
      ) : null}
      <Group title={t("zones.choose")}>
        <Rows>
          <Row>
            <form
              className="flex min-w-0 flex-1 flex-col gap-4 py-1"
              onSubmit={(event) => {
                event.preventDefault();
                void sendApply();
              }}
            >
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
              <div className="flex flex-wrap gap-4">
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
              <div className="flex flex-wrap gap-3">
                <Button onClick={() => void sendPreview()}>{t("zones.preview")}</Button>
                <Button type="submit" variant="go" disabled={!canApply}>
                  {t("zones.apply")}
                </Button>
              </div>
            </form>
          </Row>
        </Rows>
        <output className="block px-1 text-sm text-muted empty:sr-only">
          {ofThisLibrary && ofThisLibrary.kind !== "error" ? (
            ofThisLibrary.kind === "preview" ? (
              <>
                {[
                  t("zones.wouldConvert", { count: ofThisLibrary.answer.converted, zone: ofThisLibrary.answer.zone }),
                  t("zones.outside", { count: ofThisLibrary.answer.outside_range }),
                  t("zones.byHand", { count: ofThisLibrary.answer.changed_since }),
                ].join(" ")}
              </>
            ) : (
              t("zones.converted", { count: ofThisLibrary.answer.converted, zone: ofThisLibrary.answer.zone })
            )
          ) : null}
        </output>
        {ofThisLibrary?.kind === "error" ? <ErrorText error={ofThisLibrary.error} /> : null}
      </Group>
    </SettingsPage>
  );
}
