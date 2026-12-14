import { type ReactNode, useState } from "react";
import type { CollectAnswer } from "../api/shapes";
import { collectAddress, useChangeCollect, useCollect, useMakeCollect, useRemoveCollect } from "../api/queries";
import { formatAgo, formatDay, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button, inputClass } from "../ui";
import { QrCode } from "../ui/QrCode";
import { LinkBox } from "../screens/family/LinkBox";

const DAY = 86_400_000;

/** The 00:00 UTC that starts the day after `ms`, written as the server reads it. */
const nextMidnight = (ms: number): string => new Date((Math.floor(ms / DAY) + 1) * DAY).toISOString().replace(".000Z", "Z");

type End = "tomorrow" | "week" | "days30" | "date" | "never";
const CHOICES: readonly End[] = ["tomorrow", "week", "days30", "date", "never"];

/** The end a choice stands for: an ISO time, null for never, undefined while a date is not yet chosen. */
function endOf(choice: End, date: string): string | null | undefined {
  const now = Date.now();
  if (choice === "tomorrow") return nextMidnight(now + DAY);
  if (choice === "week") return nextMidnight(now + 7 * DAY);
  if (choice === "days30") return nextMidnight(now + 30 * DAY);
  if (choice === "never") return null;
  return date === "" ? undefined : `${date}T00:00:00Z`;
}

function Option({ checked, onChange, label, hint }: { checked: boolean; onChange(on: boolean): void; label: string; hint: string }) {
  return (
    <label className="flex min-h-11 items-start gap-3">
      <input type="checkbox" aria-label={label} className="mt-1 size-5" checked={checked} onChange={(event) => onChange(event.target.checked)} />
      <span className="flex min-w-0 flex-col">
        <span>{label}</span>
        <small className="text-muted">{hint}</small>
      </span>
    </label>
  );
}

/** The choices of when a link ends; a date field shows when "On a date…" is chosen. `onPick` hears each finished choice. */
function EndChoices({ name, value, onChoose, onPick }: { name: string; value: End | null; onChoose(choice: End): void; onPick?: (ends: string | null) => void }) {
  const [date, setDate] = useState("");
  const [tomorrow] = useState(() => new Date(Date.now() + DAY).toISOString().slice(0, 10));
  return (
    <fieldset className="m-0 flex min-w-0 flex-col gap-1 border-0 p-0">
      <legend className="p-0 font-semibold">{t("collect.ends")}</legend>
      {CHOICES.map((choice) => (
        <label key={choice} className="flex min-h-11 items-center gap-3">
          <input
            type="radio"
            name={name}
            className="size-5"
            checked={value === choice}
            onChange={() => {
              onChoose(choice);
              const ends = endOf(choice, date);
              if (ends !== undefined) onPick?.(ends);
            }}
          />
          <span>{t(`collect.${choice === "date" ? "onDate" : choice}`)}</span>
        </label>
      ))}
      {value === "date" ? (
        <input
          type="date"
          aria-label={t("collect.endDate")}
          className={inputClass}
          min={tomorrow}
          value={date}
          onChange={(event) => {
            setDate(event.target.value);
            const ends = endOf("date", event.target.value);
            if (ends !== undefined) onPick?.(ends);
          }}
        />
      ) : null}
    </fieldset>
  );
}

function NoLink({ albumId }: { albumId: string }) {
  const make = useMakeCollect(albumId);
  const [choice, setChoice] = useState<End>("days30");
  const [date, setDate] = useState("");
  const [review, setReview] = useState(true);
  const [see, setSee] = useState(false);
  const [tomorrow] = useState(() => new Date(Date.now() + DAY).toISOString().slice(0, 10));
  const ends = endOf(choice, date);
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <p className="m-0 text-muted">{t("collect.lead")}</p>
      <fieldset className="m-0 flex min-w-0 flex-col gap-1 border-0 p-0">
        <legend className="p-0 font-semibold">{t("collect.ends")}</legend>
        {CHOICES.map((one) => (
          <label key={one} className="flex min-h-11 items-center gap-3">
            <input type="radio" name="collect-new-ends" className="size-5" checked={choice === one} onChange={() => setChoice(one)} />
            <span>{t(`collect.${one === "date" ? "onDate" : one}`)}</span>
          </label>
        ))}
        {choice === "date" ? (
          <input type="date" aria-label={t("collect.endDate")} className={inputClass} min={tomorrow} value={date} onChange={(event) => setDate(event.target.value)} />
        ) : null}
      </fieldset>
      <Option checked={review} onChange={setReview} label={t("collect.review")} hint={t("collect.reviewHint")} />
      <Option checked={see} onChange={setSee} label={t("collect.see")} hint={t("collect.seeHint")} />
      <ErrorText error={make.error} />
      <div>
        <Button variant="go" disabled={make.isPending || ends === undefined} onClick={() => make.mutate({ ends: ends ?? null, review, guests_see: see })}>
          {t("collect.make")}
        </Button>
      </div>
    </div>
  );
}

function Link({ albumId, answer }: { albumId: string; answer: CollectAnswer }) {
  const change = useChangeCollect(albumId);
  const remove = useRemoveCollect(albumId);
  const [asking, setAsking] = useState(false);
  const [choice, setChoice] = useState<End | null>(null);
  const { link } = answer;
  const [now] = useState(() => Date.now());
  const ended = link.ends !== undefined && Date.parse(link.ends) <= now;
  const address = collectAddress(answer);
  const send = (fields: { ends?: string | null; on?: boolean; review?: boolean; guests_see?: boolean }) => change.mutate({ linkId: link.link_id, ...fields });
  let current: ReactNode;
  if (ended) current = <span>{t("collect.ended")}</span>;
  else if (link.ends === undefined) current = <span>{t("collect.never")}</span>;
  else current = <time dateTime={link.ends}>{formatDay(link.ends) ?? link.ends}</time>;
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <div className="flex min-w-0 items-start justify-between gap-3">
        {link.on ? (
          <p className="m-0 min-w-0">
            <b>{t("collect.on")}</b>
            {t("family.dot")}
            {t("collect.onHint")}
          </p>
        ) : (
          <p className="m-0 min-w-0">{t("collect.off", { when: formatAgo(link.changed) })}</p>
        )}
        <label className="flex min-h-11 shrink-0 items-center">
          <input type="checkbox" role="switch" aria-checked={link.on} className="size-5" aria-label={t("collect.switch")} checked={link.on} disabled={change.isPending} onChange={(event) => send({ on: event.target.checked })} />
        </label>
      </div>
      {link.on ? (
        <>
          <LinkBox link={address} />
          <div className="flex min-w-0 flex-wrap items-center gap-3">
            <QrCode text={address} label={t("collect.qr")} size={140} />
            <p className="m-0 min-w-0 flex-1 basis-40 text-muted">{t("collect.show")}</p>
          </div>
        </>
      ) : null}
      <div className="flex min-w-0 flex-col gap-1">
        <EndChoices name="collect-ends" value={choice} onChoose={setChoice} onPick={(ends) => send({ ends })} />
        <p className="m-0">{current}</p>
        <small className="text-muted">{t("collect.endsHint")}</small>
      </div>
      <Option checked={link.review} onChange={(review) => send({ review })} label={t("collect.review")} hint={t("collect.reviewHint")} />
      <Option checked={link.guests_see} onChange={(guests_see) => send({ guests_see })} label={t("collect.see")} hint={t("collect.seeHint")} />
      <p className="m-0 text-muted">{t("collect.files", { count: link.files })}</p>
      <ErrorText error={change.error ?? remove.error} />
      {asking ? (
        <div className="flex min-w-0 flex-col gap-2">
          <p className="m-0">{t("collect.removeAsk")}</p>
          <div className="flex flex-wrap gap-2">
            <Button variant="bad" disabled={remove.isPending} onClick={() => remove.mutate(link.link_id)}>
              {t("collect.remove")}
            </Button>
            <Button onClick={() => setAsking(false)}>{t("common.cancel")}</Button>
          </div>
        </div>
      ) : (
        <div>
          <Button variant="bad" onClick={() => setAsking(true)}>
            {t("collect.remove")}
          </Button>
        </div>
      )}
    </div>
  );
}

/** An album's collect link: made, switched off and on, its end and options changed, and removed. */
export function CollectPanel({ albumId }: { albumId: string }) {
  const collect = useCollect(albumId);
  return (
    <section aria-labelledby="collect-title" className="flex min-w-0 flex-col gap-3">
      <h3 id="collect-title" className="m-0 text-base font-semibold">
        {t("collect.title")}
      </h3>
      {collect.isError ? <ErrorText error={collect.error} /> : null}
      {collect.data === null ? <NoLink albumId={albumId} /> : collect.data ? <Link albumId={albumId} answer={collect.data} /> : null}
    </section>
  );
}
