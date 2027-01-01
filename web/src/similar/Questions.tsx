// Look for duplicates? How fast? External libraries? Asked in the first-run wizard, and on the Duplicates page while
// it is off.
import { type FormEvent, type ReactNode, useId, useState } from "react";
import { useSetSimilar, useSimilarSettings } from "../api/queries";
import { t } from "../i18n";
import { useFixed } from "../screens/console/parts";
import { Heading } from "../screens/welcome/Ways";
import { ErrorText } from "../shell/ErrorText";
import { Button } from "../ui";
import { Group, RadioRow, Row, Rows, Switch } from "../ui/Settings";

const SPEEDS = [
  ["low", "similar.speedLow", "similar.lowHint"],
  ["normal", "similar.speedNormal", "similar.normalHint"],
  ["full", "similar.speedFull", "similar.fullHint"],
] as const;

export function Questions({ where, onAnswered }: { where: "wizard" | "page"; onAnswered?: () => void }): ReactNode {
  const settings = useSimilarSettings();
  const set = useSetSimilar();
  const fixed = useFixed("folders");
  const [yes, setYes] = useState(true);
  const [chosenSpeed, setSpeed] = useState<string>();
  const [chosenExternal, setExternal] = useState<boolean>();
  // Turned on again, it begins with what was chosen before; a speed that is not offered here is none.
  const before = settings.data?.asked === true ? settings.data : undefined;
  const speed = chosenSpeed ?? SPEEDS.find(([one]) => one === before?.speed)?.[0] ?? "low";
  const external = chosenExternal ?? before?.external ?? false;
  const answer = useId();
  const speeds = useId();
  const externalHint = useId();
  const wizard = where === "wizard";
  // In the first screens there may be no external library yet, and one can be added unless the folders are fixed.
  const offersExternal = settings.data?.has_external === true || (wizard && !fixed);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    try {
      await set.mutateAsync(yes ? { on: true, speed, external: offersExternal && external } : { on: false });
      onAnswered?.();
    } catch {
      // Said by the error above the button.
    }
  };

  return (
    <form onSubmit={(event) => void submit(event)} noValidate className={`flex min-w-0 flex-col gap-4 ${wizard ? "" : "mx-auto w-full max-w-120 px-3.5 pt-6 pb-10"}`}>
      {wizard ? (
        <Heading title={t("similar.askTitle")} lead={t("similar.askLead")} />
      ) : (
        // The page has its own heading, and the focus stays where the person put it.
        <div className="flex flex-col gap-1.5">
          <h2 className="m-0 text-2xl font-bold tracking-[-0.015em]">{t("similar.askTitle")}</h2>
          <p className="m-0 text-muted">{t("similar.askLead")}</p>
        </div>
      )}
      {wizard ? (
        <div role="radiogroup" aria-label={t("similar.askTitle")}>
          <Rows>
            <RadioRow name={answer} value="yes" checked={yes} onChange={() => setYes(true)} label={t("similar.yes")} />
            <RadioRow name={answer} value="no" checked={!yes} onChange={() => setYes(false)} label={t("similar.notNow")} hint={t("similar.notNowHint")} />
          </Rows>
        </div>
      ) : null}
      {yes ? (
        <>
          <Group title={t("similar.speed")}>
            <div role="radiogroup" aria-label={t("similar.speed")}>
              <Rows>
                {SPEEDS.map(([value, label, hint]) => (
                  <RadioRow key={value} name={speeds} value={value} checked={speed === value} onChange={() => setSpeed(value)} label={t(label)} hint={t(hint)} />
                ))}
              </Rows>
            </div>
          </Group>
          {offersExternal ? (
            <Rows>
              <Row label={t("similar.external")} hint={<span id={externalHint}>{t("similar.externalHint")}</span>}>
                <Switch label={t("similar.external")} checked={external} onChange={setExternal} describedBy={externalHint} />
              </Row>
            </Rows>
          ) : null}
          <p className="m-0 px-1 text-xs text-muted">{wizard ? `${t("similar.beginsLater")} ${t("similar.needsSearch")}` : t("similar.needsSearch")}</p>
        </>
      ) : null}
      <ErrorText error={set.error} />
      <div className="flex flex-wrap justify-end gap-3">
        <Button type="submit" variant="go" disabled={set.isPending}>
          {wizard ? t("similar.proceed") : t("similar.turnOn")}
        </Button>
      </div>
    </form>
  );
}
