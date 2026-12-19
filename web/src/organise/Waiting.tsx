import { useState } from "react";
import type { WaitingFile } from "../api/shapes";
import { useLeaveOut, useLetIn, useWaiting } from "../api/queries";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button } from "../ui";

const MARK = "\uE000"; // a private-use character, which no name or sentence holds

type Guest = { name: string; files: WaitingFile[] };

/** The waiting files by the guest who added them, in the order the first file of each came. */
function byGuest(files: readonly WaitingFile[]): Guest[] {
  const guests: Guest[] = [];
  for (const file of files) {
    const one = guests.find((guest) => guest.name === file.guest_name);
    if (one) one.files.push(file);
    else guests.push({ name: file.guest_name, files: [file] });
  }
  return guests;
}

/** The sentence with the name set in a span that is not translated. */
function Sentence({ count, name }: { count: number; name: string }) {
  const [before = "", after = ""] = t("collect.waitingFrom", { count, name: MARK }).split(MARK);
  return (
    <span className="min-w-0 break-words">
      {before}
      <span translate="no" className="font-semibold">
        {name}
      </span>
      {after}
    </span>
  );
}

function GuestBox({ slug, albumId, guest }: { slug: string; albumId: string; guest: Guest }) {
  const letIn = useLetIn(slug, albumId);
  const leaveOut = useLeaveOut(slug, albumId);
  const [looking, setLooking] = useState(false);
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set());
  // What is to be left out, while the question is asked.
  const [asking, setAsking] = useState<string[] | null>(null);
  const pending = letIn.isPending || leaveOut.isPending;
  const picked = guest.files.filter((file) => chosen.has(file.id)).map((file) => file.id);
  const all = guest.files.map((file) => file.id);
  function toggle(id: string) {
    const next = new Set(chosen);
    if (!next.delete(id)) next.add(id);
    setChosen(next);
  }
  return (
    <section className="flex min-w-0 flex-col gap-2 rounded border border-edge bg-surface p-3">
      <div className="flex min-w-0 flex-wrap items-center gap-2">
        <Sentence count={guest.files.length} name={guest.name} />
        <div className="flex flex-wrap gap-2">
          <Button variant="go" disabled={pending} onClick={() => letIn.mutate(all)}>
            {t("collect.addAll")}
          </Button>
          <Button aria-expanded={looking} onClick={() => setLooking(!looking)}>
            {t("collect.look")}
          </Button>
          <Button disabled={pending} onClick={() => setAsking(all)}>
            {t("collect.leaveOut")}
          </Button>
        </div>
      </div>
      {looking ? (
        <>
          <div className="flex flex-wrap gap-2">
            {guest.files.map((file, index) => (
              <label key={file.id} className="relative block size-24 cursor-pointer overflow-hidden rounded border border-edge">
                <input
                  type="checkbox"
                  className="peer absolute top-1 left-1 z-10 size-5"
                  aria-label={t("collect.photoFrom", { n: index + 1, name: guest.name })}
                  checked={chosen.has(file.id)}
                  onChange={() => toggle(file.id)}
                />
                <img src={`/t/${encodeURIComponent(file.id)}/256?v=${encodeURIComponent(file.version)}`} alt="" className="size-full object-cover peer-checked:opacity-60 peer-focus-visible:outline-2" />
              </label>
            ))}
          </div>
          <div className="flex flex-wrap gap-2">
            <Button variant="go" disabled={pending || picked.length === 0} onClick={() => letIn.mutate(picked, { onSuccess: () => setChosen(new Set()) })}>
              {t("collect.addChosen")}
            </Button>
            <Button disabled={pending || picked.length === 0} onClick={() => setAsking(picked)}>
              {t("collect.leaveOutChosen")}
            </Button>
          </div>
        </>
      ) : null}
      {asking !== null ? (
        <fieldset aria-label={t("collect.leaveOut")} className="m-0 flex min-w-0 flex-col gap-2 border-0 p-0">
          <p className="m-0 break-words">{t("collect.leaveOutAsk", { count: asking.length })}</p>
          <div className="flex flex-wrap gap-2">
            <Button onClick={() => setAsking(null)}>{t("common.cancel")}</Button>
            <Button
              variant="bad"
              disabled={pending}
              onClick={() =>
                leaveOut.mutate(asking, {
                  onSuccess: () => {
                    setAsking(null);
                    setChosen(new Set());
                  },
                })
              }
            >
              {t("collect.leaveOut")}
            </Button>
          </div>
        </fieldset>
      ) : null}
      <ErrorText error={letIn.error ?? leaveOut.error} />
    </section>
  );
}

/**
 * The guests' photos waiting for a writer, by guest: let in, or left out, all of a guest's or the ones chosen. Nothing
 * when none waits. Without `read` it shows what is known and asks for nothing: the album is being deleted.
 */
export function Waiting({ slug, albumId, read = true }: { slug: string; albumId: string; read?: boolean }) {
  const waiting = useWaiting(albumId, { enabled: read });
  if (waiting.isError) return <ErrorText error={waiting.error} />;
  const guests = byGuest(waiting.data?.assets ?? []);
  if (guests.length === 0) return null;
  return (
    <div className="flex w-full min-w-0 flex-col gap-2 pt-2">
      {guests.map((guest) => (
        <GuestBox key={guest.name} slug={slug} albumId={albumId} guest={guest} />
      ))}
    </div>
  );
}
