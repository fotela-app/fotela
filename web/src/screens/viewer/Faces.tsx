// The faces of the photo in the viewer: the people named in it under it, boxes over it on request, and from the boxes
// the same questions as the review ("Is this Mum?", "Who is this?") for whoever may answer them. Answers go through the
// outbox, and the asset's faces change on screen at once.
import { useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { opId } from "../../api/opId";
import { usePersons } from "../../api/queries";
import type { Asset, AssetFace } from "../../api/shapes";
import { recordsOf, type Answer } from "../../faces/answers";
import { FaceCrop } from "../../faces/FaceCrop";
import { useOutbox } from "../../faces/outbox";
import { PersonPicker } from "../../faces/PersonPicker";
import { Unsaved } from "../../faces/Unsaved";
import { t } from "../../i18n";
import { Button, Dialog } from "../../ui";

/** The faces a person is shown: a reader sees only the named ones, who may answer sees the questions too. */
export function shownFaces(faces: readonly AssetFace[] | undefined, writer: boolean): AssetFace[] {
  return (faces ?? []).filter((one) => one.state === "assigned" || (writer && (one.state === "suggested" || one.state === "unknown")));
}

const sameBox = (a: readonly number[], b: readonly number[]) => a.length === b.length && a.every((n, i) => n === b[i]);

/** Sends an answer about one face of the asset, and shows it at once in the asset's faces. */
function useAnswer(slug: string, asset: string) {
  const client = useQueryClient();
  const outbox = useOutbox();
  return (face: AssetFace, answer: Answer) => {
    outbox.send(slug, recordsOf(answer));
    client.setQueryData<Asset>(["asset", asset], (now) =>
      now === undefined
        ? now
        : {
            ...now,
            faces: (now.faces ?? []).flatMap((one): AssetFace[] => {
              if (!sameBox(one.box, face.box)) return [one];
              if (answer.verdict === "yes" || answer.verdict === "name") {
                return [{ box: one.box, state: "assigned", person_id: answer.person_id, name: answer.verdict === "name" ? answer.name : (one.name ?? "") }];
              }
              if (answer.verdict === "no") return [{ box: one.box, state: "unknown" }];
              return answer.verdict === "notFace" ? [] : [one];
            }),
          },
    );
  };
}

/** What a face asks of who may answer: "Who is this?" for an unknown one, "Is this …?" for a suggestion. */
export function FaceQuestion({ slug, asset, face, onClose }: { slug: string; asset: string; face: AssetFace; onClose(): void }) {
  const answer = useAnswer(slug, asset);
  const people = usePersons(slug);
  const it = { asset, box: face.box };
  const give = (given: Answer) => {
    answer(face, given);
    onClose();
  };
  if (face.state === "suggested" && face.person_id !== undefined) {
    const person_id = face.person_id;
    const name = face.name ?? "";
    return (
      <Dialog title={t("faces.isThis", { name })} onClose={onClose}>
        <div className="mt-4 flex flex-col items-center gap-4">
          <FaceCrop face={it} size={160} />
          <div className="flex w-full gap-3">
            <Button variant="go" className="flex-1" onClick={() => give({ verdict: "yes", person_id, faces: [it] })}>
              {t("faces.yes")}
            </Button>
            <Button className="flex-1" onClick={() => give({ verdict: "no", person_id, faces: [it] })}>
              {t("faces.no")}
            </Button>
          </div>
        </div>
      </Dialog>
    );
  }
  return (
    <Dialog title={t("faces.whoIsThis")} onClose={onClose}>
      <div className="mt-4 flex flex-col gap-4">
        <div className="flex justify-center">
          <FaceCrop face={it} size={160} />
        </div>
        <PersonPicker
          people={people.data ?? []}
          label={t("faces.name")}
          allowNew
          autoFocus
          onPick={(pick) =>
            give(
              "person" in pick
                ? { verdict: "name", person_id: pick.person.person_id, name: pick.person.name, created: false, faces: [it] }
                : { verdict: "name", person_id: opId(), name: pick.name, created: true, faces: [it] },
            )
          }
        />
        <div className="flex flex-wrap justify-end gap-2">
          <Button onClick={() => give({ verdict: "notFace", faces: [it] })}>{t("faces.notAFace")}</Button>
          <Button onClick={onClose}>{t("common.cancel")}</Button>
        </div>
      </div>
    </Dialog>
  );
}

/**
 * Under the photo: the people named in it, each linked to their person, and whether the answers about its faces were
 * saved. A face not named yet is asked about from its box over the photo, not here; with none named there is no list.
 */
export function FacesRow({ slug, asset, faces }: { slug: string; asset: string; faces: readonly AssetFace[] }) {
  const named = faces.filter((face) => face.state === "assigned" && face.person_id !== undefined);
  return (
    <div className="flex min-w-0 flex-col gap-2 px-4 pb-2 empty:hidden">
      <Unsaved />
      {named.length > 0 ? (
        <section aria-label={t("faces.viewerPeople")} className="flex min-w-0 items-center gap-2 overflow-x-auto">
          <h2 className="sr-only">{t("faces.viewerPeople")}</h2>
          {named.map((face) => (
            <Link
              key={face.box.join(",")}
              to="/people/$slug/$personId"
              params={{ slug, personId: face.person_id ?? "" }}
              className="flex min-h-11 min-w-0 flex-none items-center gap-2 rounded-full bg-badge py-1 pr-3 pl-1 text-on-badge hover:underline"
            >
              <FaceCrop face={{ asset, box: face.box }} size={32} />
              <span translate="no" className="break-words">
                {face.name}
              </span>
            </Link>
          ))}
        </section>
      ) : null}
    </div>
  );
}

/** A box over each face, where it is in the photo as shown, with its name; a question opens its dialog. */
export function FaceBoxes({ faces, writer, onAsk }: { faces: readonly AssetFace[]; writer: boolean; onAsk(face: AssetFace): void }) {
  return (
    <>
      {faces.map((face) => {
        const [x = 0, y = 0, w = 0, h = 0] = face.box;
        const place = { left: `${x / 100}%`, top: `${y / 100}%`, width: `${w / 100}%`, height: `${h / 100}%` };
        const label = face.state === "assigned" ? (face.name ?? "") : face.state === "suggested" ? t("faces.suggestedFace", { name: face.name ?? "" }) : t("faces.unknownFace");
        const asks = writer && face.state !== "assigned";
        const edge = face.state === "assigned" ? "border-solid" : "border-dashed";
        const box = `absolute block rounded-md border-2 ${edge} border-on-badge shadow-panel`;
        const name = (
          <span translate={face.state === "unknown" ? undefined : "no"} className="absolute top-full left-1/2 mt-1 max-w-40 -translate-x-1/2 truncate rounded bg-badge px-1.5 text-sm text-on-badge">
            {label}
          </span>
        );
        return asks ? (
          <button key={face.box.join(",")} type="button" data-face={face.state} aria-label={face.state === "unknown" ? t("faces.nameFace") : t("faces.isThis", { name: face.name ?? "" })} onClick={() => onAsk(face)} style={place} className={`${box} cursor-pointer bg-transparent p-0`}>
            {name}
          </button>
        ) : (
          <span key={face.box.join(",")} data-face={face.state} style={place} className={box}>
            {name}
          </span>
        );
      })}
    </>
  );
}
