// The faces of the photo in the viewer: the people named in it in the information card, boxes over it on request, and from the boxes
// for whoever may answer: "Who is this?", "Is this Mum?" about one skipped, and "Not Mum" on a face that is hers. Answers go through the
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
import { useTakenOut } from "../../faces/takenOut";
import { t } from "../../i18n";
import { Button, Dialog } from "../../ui";

// The information card's chips, 22 px high (people here; tags and albums in the card). For a finger what is pressed is
// 44 px: it reaches above and below the chip, and the rows stand that much further apart.
export const chipList = "m-0 flex list-none flex-wrap gap-x-1.25 gap-y-5.5 p-0 py-2.75 rail:pointer-fine:gap-y-1.25 rail:pointer-fine:py-0";
export const chipTarget = "group -my-2.75 inline-flex min-h-11 min-w-11 max-w-full items-center text-ink no-underline rail:pointer-fine:my-0 rail:pointer-fine:min-h-5.5 rail:pointer-fine:min-w-0";
export const chip = "inline-flex min-h-5.5 min-w-0 items-center gap-1.5 rounded-[11px] bg-field px-2.25 break-words group-hover:underline";

/** Somebody's face: named by someone, or matched by fotela. */
const isTheirs = (face: AssetFace) => face.state === "assigned" || face.matched === true;

/** The faces a person is shown: a reader sees only those that are somebody's, who may answer sees the questions too. */
export function shownFaces(faces: readonly AssetFace[] | undefined, writer: boolean): AssetFace[] {
  return (faces ?? []).filter((one) => isTheirs(one) || (writer && (one.state === "suggested" || one.state === "unknown")));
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

/** What a face offers who may answer: "Not {name}" for somebody's, "Who is this?" for an unknown one, "Is this …?" for one skipped. */
export function FaceQuestion({ slug, asset, face, onClose }: { slug: string; asset: string; face: AssetFace; onClose(): void }) {
  const answer = useAnswer(slug, asset);
  const { takeOut } = useTakenOut();
  const people = usePersons(slug);
  const it = { asset, box: face.box };
  const give = (given: Answer) => {
    answer(face, given);
    onClose();
  };
  if (isTheirs(face) && face.person_id !== undefined) {
    const person = { id: face.person_id, name: face.name ?? "" };
    return (
      <Dialog title={person.name} onClose={onClose}>
        <div className="mt-4 flex flex-col items-center gap-4">
          <FaceCrop face={it} size={160} />
          <div className="flex w-full flex-wrap justify-end gap-2">
            <Button onClick={onClose}>{t("common.cancel")}</Button>
            <Button
              onClick={() => {
                takeOut(slug, person, [{ asset, faces: [{ box: face.box, named: face.state === "assigned" }] }]);
                onClose();
              }}
            >
              {t("faces.notThem", { name: person.name })}
            </Button>
          </div>
        </div>
      </Dialog>
    );
  }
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
 * In the information card: the people in the photo, each linked to their person. A face not named yet is asked
 * about from its box over the photo, not here; with none named there is no list.
 */
export function NamedPeople({ slug, asset, faces }: { slug: string; asset: string; faces: readonly AssetFace[] }) {
  const named = faces.filter((face) => isTheirs(face) && face.person_id !== undefined);
  if (named.length === 0) return null;
  return (
    <section aria-label={t("faces.viewerPeople")} className="flex min-w-0 flex-col gap-1.5">
      <h3 className="m-0 text-xs font-normal text-muted">{t("faces.viewerPeople")}</h3>
      <ul className={chipList}>
        {named.map((face) => (
          <li key={face.box.join(",")} className="flex min-w-0">
            <Link
              to="/people/$slug/$personId"
              params={{ slug, personId: face.person_id ?? "" }}
              className={chipTarget}
            >
              <span className={`${chip} pl-0.5`}>
                <FaceCrop face={{ asset, box: face.box }} size={18} />
                <span translate="no" className="min-w-0 break-words">
                  {face.name}
                </span>
              </span>
            </Link>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** A box over each face, where it is in the photo as shown, with its name; for who may answer, each opens its dialog. */
export function FaceBoxes({ faces, writer, onAsk }: { faces: readonly AssetFace[]; writer: boolean; onAsk(face: AssetFace): void }) {
  return (
    <>
      {faces.map((face) => {
        const [x = 0, y = 0, w = 0, h = 0] = face.box;
        const place = { left: `${x / 100}%`, top: `${y / 100}%`, width: `${w / 100}%`, height: `${h / 100}%` };
        const theirs = isTheirs(face);
        const label = theirs ? (face.name ?? "") : face.state === "suggested" ? t("faces.suggestedFace", { name: face.name ?? "" }) : t("faces.unknownFace");
        const edge = theirs ? "border-solid" : "border-dashed";
        // A white line with a dark one round it: one of the two shows on any photo.
        const box = `absolute block rounded-md border-2 ${edge} border-on-badge ring-1 ring-badge`;
        const name = (
          <span translate={face.state === "unknown" ? undefined : "no"} className="absolute top-full left-1/2 mt-1 max-w-40 -translate-x-1/2 truncate rounded bg-badge px-1.5 text-sm text-on-badge">
            {label}
          </span>
        );
        return writer ? (
          <button key={face.box.join(",")} type="button" data-face={face.state} aria-label={theirs ? (face.name ?? "") : face.state === "unknown" ? t("faces.nameFace") : t("faces.isThis", { name: face.name ?? "" })} onClick={() => onAsk(face)} style={place} className={`${box} cursor-pointer bg-transparent p-0`}>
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
