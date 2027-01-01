// The first-run wizard (`/welcome?step=<step>`): from a new server to the photos in the page, one step at a time, as a
// page of its own outside the frame. The steps, and which a run takes, are in `steps.ts`.
import { Link, useNavigate } from "@tanstack/react-router";
import { type FormEvent, type ReactNode, useState } from "react";
import { useBackup, useChangeWatch, useCreateLibrary, useLibraries, useMoving, useSession, useSetUp, useSimilarSettings, useWatch } from "../../api/queries";
import type { Library } from "../../api/shapes";
import { formatNumber, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { FolderInput } from "../../shell/FolderInput";
import { OutcomeBar } from "../../shell/outside";
import { ErrorPage, LoadingPage } from "../../shell/states";
import { useAdministrator } from "../../shell/SettingsFrame";
import { useCurrentLibrary } from "../../shell/useCurrentLibrary";
import { Questions } from "../../similar/Questions";
import { Button, Field, goLink, inputClass, Mark } from "../../ui";
import { ChooseExport } from "../console/Moving";
import { Said, useEncrypted, useFixed } from "../console/parts";
import { PhoneWay } from "./PhoneWay";
import { folderNameOf, isFolderName, planOf, positionOf, resolve, type Server, type Step } from "./steps";
import { Heading, Ways } from "./Ways";

/** What is wrong with a field before anything is sent, said under it. */
type Problem<F extends string> = { field: F; text: string } | null;

const errorOf = <F extends string>(problem: Problem<F>, field: F) => (problem?.field === field ? problem.text : null);

export function Welcome({ asked, of, way }: { asked: Step | undefined; of: number | undefined; way: string | undefined }) {
  const session = useSession().data;
  const libraries = useLibraries();
  const current = useCurrentLibrary();
  // An external library takes nothing in: the first that does stands in for it.
  const library = current?.uploads === false ? (libraries.data?.find((one) => one.uploads) ?? current) : current;
  const navigate = useNavigate();
  const [plan, setPlan] = useState<readonly Step[]>();
  // The folder the photos step added, as the server answered: its list shows it only once the watcher has read it.
  const [added, setAdded] = useState<string | null>(null);
  // Whether the question about duplicates is answered, which only an administrator may read: not before there is one.
  const administrator = useAdministrator();
  const similar = useSimilarSettings({ enabled: administrator });
  // When it cannot be read it counts as answered, also while it is read again: the wizard never stands still.
  const duplicates = similar.data?.asked ?? (similar.errorUpdateCount > 0 ? true : undefined);
  const server: Server = { setup: session?.setup ?? false, loginOff: session?.no_login === true, libraries: libraries.data?.length, duplicates };
  if (plan === undefined && session !== undefined && server.libraries !== undefined && (!administrator || duplicates !== undefined)) {
    setPlan(planOf(server, asked));
  }
  if (plan === undefined) {
    return libraries.isError ? <ErrorPage error={libraries.error} onRetry={() => void libraries.refetch()} /> : <LoadingPage />;
  }
  const step = resolve(plan, asked, server);
  const { n, m } = positionOf(plan, step, of);
  // On to the run's next step, in place of this address: no step is gone back to, as each one before has written.
  const next = (slug = library?.slug) =>
    void navigate({
      to: "/welcome",
      search: { step: plan[plan.indexOf(step) + 1] ?? "done", ...(slug === undefined ? {} : { library: slug }), of: m },
      replace: true,
    });

  // A way adds an entry to the history, so that the browser's Back returns to the list; a way's own button replaces.
  const goWay = (slug: string, to?: string) =>
    void navigate({
      to: "/welcome",
      search: { step: "photos", library: slug, of: m, ...(to === undefined ? {} : { way: to }) },
      replace: to === undefined,
    });
  const stepOf = t("welcome.stepOf", { n: formatNumber(n), m: formatNumber(m) });

  return (
    <main className="flex min-h-dvh w-full justify-center px-4 py-10">
      <div className="flex w-full max-w-120 min-w-0 flex-col gap-6">
        <OutcomeBar />
        <header className="flex flex-col items-center gap-1">
          <span className="flex flex-col items-center gap-2">
            <Mark size={56} />
            <span translate="no" className="text-lg font-bold tracking-[-0.015em]">
              {t("common.product")}
            </span>
          </span>
          {/* The photos step has its line on the list alone, over the list's own heading. */}
          {step === "photos" ? null : <p className="text-sm text-muted">{step === "done" ? t("welcome.allSet") : stepOf}</p>}
        </header>
        {step === "account" ? (
          <AccountStep loginOff={server.loginOff} onDone={() => next()} />
        ) : step === "library" ? (
          <LibraryStep onDone={(slug) => next(slug)} />
        ) : step === "duplicates" ? (
          <Questions where="wizard" onAnswered={() => next()} />
        ) : library === undefined ? (
          <Loading />
        ) : step === "photos" ? (
          <PhotosStep
            library={library}
            way={way}
            over={m > 1 ? stepOf : undefined}
            added={added}
            onAdded={setAdded}
            onWay={(to) => goWay(library.slug, to)}
            onBack={() => goWay(library.slug)}
          />
        ) : (
          <DoneStep library={library} />
        )}
      </div>
    </main>
  );
}

function StepForm({ onSubmit, busy, action, children }: { onSubmit: () => Promise<void>; busy: boolean; action: string; children: ReactNode }) {
  const submit = (event: FormEvent) => {
    event.preventDefault();
    void onSubmit();
  };
  return (
    <form onSubmit={submit} noValidate className="flex flex-col gap-4">
      {children}
      <div className="flex flex-wrap justify-end gap-3">
        <Button type="submit" variant="go" disabled={busy}>
          {action}
        </Button>
      </div>
    </form>
  );
}

function AccountStep({ loginOff, onDone }: { loginOff: boolean; onDone: () => void }) {
  const setUp = useSetUp();
  const [login, setLogin] = useState("");
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [problem, setProblem] = useState<Problem<"login" | "name" | "password">>(null);
  const submit = async () => {
    const found: Problem<"login" | "name" | "password"> =
      login.trim() === ""
        ? { field: "login", text: t("welcome.loginEmpty") }
        : name.trim() === ""
          ? { field: "name", text: t("welcome.nameEmpty") }
          : password.length < 8
            ? { field: "password", text: t("welcome.passwordShort") }
            : null;
    setProblem(found);
    if (found !== null) return;
    try {
      await setUp.mutateAsync({ login: login.trim(), name: name.trim(), password });
      onDone();
    } catch {
      setPassword("");
    }
  };
  return (
    <StepForm onSubmit={submit} busy={setUp.isPending} action={t("login.createAdministrator")}>
      <Heading title={t("welcome.accountTitle")} lead={loginOff ? t("welcome.accountLeadLoginOff") : t("welcome.accountLead")} />
      <Field label={t("login.login")} error={errorOf(problem, "login")}>
        {(props) => (
          <input
            {...props}
            name="login"
            className={inputClass}
            autoComplete="username"
            autoCapitalize="none"
            spellCheck={false}
            value={login}
            onChange={(event) => setLogin(event.target.value)}
          />
        )}
      </Field>
      <Field label={t("login.name")} error={errorOf(problem, "name")}>
        {(props) => <input {...props} name="name" className={inputClass} autoComplete="name" value={name} onChange={(event) => setName(event.target.value)} />}
      </Field>
      <Field label={t("login.password")} hint={t("welcome.passwordHint")} error={errorOf(problem, "password")}>
        {(props) => (
          <input
            {...props}
            name="password"
            type="password"
            className={inputClass}
            autoComplete="new-password"
            value={password}
            onChange={(event) => setPassword(event.target.value)}
          />
        )}
      </Field>
      <ErrorText error={setUp.error} />
    </StepForm>
  );
}

function LibraryStep({ onDone }: { onDone: (slug: string) => void }) {
  const create = useCreateLibrary();
  const fixed = useFixed("libraries");
  const [name, setName] = useState("");
  // The folder name follows the name until the person types one of their own.
  const [typed, setTyped] = useState<string | null>(null);
  const folder = (typed ?? folderNameOf(name)).trim();
  const [problem, setProblem] = useState<Problem<"name" | "folder">>(null);
  const submit = async () => {
    const found: Problem<"name" | "folder"> =
      name.trim() === ""
        ? { field: "name", text: t("welcome.nameEmpty") }
        : folder === ""
          ? { field: "folder", text: t("welcome.folderEmpty") }
          : !isFolderName(folder)
            ? { field: "folder", text: t("welcome.folderBad") }
            : null;
    setProblem(found);
    if (found !== null) return;
    try {
      const made = await create.mutateAsync({ slug: folder, name: name.trim() });
      onDone(made?.slug ?? folder);
    } catch {
      // Said by the error under the fields.
    }
  };
  if (fixed) return <Heading title={t("welcome.libraryFixedTitle")} lead={t("welcome.libraryFixedLead")} />;
  return (
    <StepForm onSubmit={submit} busy={create.isPending} action={t("welcome.next")}>
      <Heading title={t("welcome.libraryTitle")} lead={t("welcome.libraryLead")} />
      <Field label={t("welcome.libraryName")} error={errorOf(problem, "name")}>
        {(props) => <input {...props} name="library" translate="no" className={inputClass} autoComplete="off" value={name} onChange={(event) => setName(event.target.value)} />}
      </Field>
      <Field label={t("welcome.folder")} hint={t("welcome.folderHint")} error={errorOf(problem, "folder")}>
        {(props) => (
          <input
            {...props}
            name="folder"
            translate="no"
            className={inputClass}
            autoCapitalize="none"
            autoComplete="off"
            spellCheck={false}
            value={typed ?? folderNameOf(name)}
            onChange={(event) => setTyped(event.target.value)}
          />
        )}
      </Field>
      <ErrorText error={create.error} />
    </StepForm>
  );
}

/** The photos step: the list of the ways, or the one the address names, if the server offers it. */
function PhotosStep({
  library,
  way,
  over,
  added,
  onAdded,
  onWay,
  onBack,
}: {
  library: Library;
  way: string | undefined;
  over: string | undefined;
  added: string | null;
  onAdded: (dir: string) => void;
  onWay: (way: string) => void;
  onBack: () => void;
}) {
  const navigate = useNavigate();
  const fixed = useFixed("folders");
  const sourceAsked = way !== undefined && way !== "phone" && way !== "folder" && !fixed;
  const moving = useMoving({ enabled: sourceAsked });
  if (way === "phone") return <PhoneWay onBack={onBack} onDone={onBack} />;
  if (way === "folder" && !fixed) {
    return (
      <FolderWay
        library={library}
        onBack={onBack}
        onAdded={(dir) => {
          onAdded(dir);
          onBack();
        }}
      />
    );
  }
  if (sourceAsked) {
    const source = moving.data?.sources.find((one) => one.id === way);
    if (source !== undefined) {
      return (
        <div>
          <Heading title={t("welcome.sourceTitle", { service: source.service })} />
          <ChooseExport
            source={source.id}
            into={library.slug}
            last={moving.data?.last}
            onStarted={() => void navigate({ to: "/admin/imports/last", search: { library: library.slug } })}
            cancel={
              <Button variant="bare" className="mr-auto" onClick={onBack}>
                {t("welcome.back")}
              </Button>
            }
            note={t("welcome.containerNote")}
          />
        </div>
      );
    }
    // Which sources there are is not yet known.
    if (moving.data === undefined && !moving.isError) return <Loading />;
  }
  return <Ways library={library} over={over} added={added} onWay={onWay} />;
}

/** A folder on the server to watch: its files stay in it, and the password is not asked for. */
function FolderWay({ library, onBack, onAdded }: { library: Library; onBack: () => void; onAdded: (dir: string) => void }) {
  const change = useChangeWatch();
  const encrypted = useEncrypted();
  const [dir, setDir] = useState("");
  const [problem, setProblem] = useState<Problem<"dir">>(null);
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const found: Problem<"dir"> = dir.trim() === "" ? { field: "dir", text: t("watched.dirEmpty") } : null;
    setProblem(found);
    if (found !== null) return;
    try {
      const answer = await change.mutateAsync({ action: "add", dir: dir.trim(), library: library.slug, delete_after_import: false });
      onAdded(answer?.dir ?? dir.trim());
    } catch {
      // Said by the error under the field.
    }
  };
  const hint = `${t("watched.dirHint")} ${t("welcome.containerNote")}`;
  return (
    <form onSubmit={(event) => void submit(event)} noValidate className="flex flex-col gap-4">
      <Heading title={t("welcome.fromFolder")} lead={t("welcome.folderLead")} />
      <Field label={t("watched.dir")} hint={encrypted ? `${hint} ${t("watched.notEncrypted")}` : hint} error={errorOf(problem, "dir")}>
        {(props) => <FolderInput {...props} name="dir" value={dir} onChange={setDir} prompt={t("watched.dirPrompt")} />}
      </Field>
      <ErrorText error={change.error} />
      <div className="flex flex-wrap justify-between gap-3">
        <Button variant="bare" onClick={onBack}>
          {t("welcome.back")}
        </Button>
        <Button type="submit" variant="go" disabled={change.isPending}>
          {t("welcome.watchThis")}
        </Button>
      </div>
    </form>
  );
}

function Loading() {
  return (
    <p aria-busy="true" className="text-muted">
      {t("common.loading")}
    </p>
  );
}

function DoneStep({ library }: { library: Library }) {
  const from = (useWatch().data?.folders ?? []).filter((folder) => folder.library === library.slug).map((folder) => folder.dir);
  const backup = useBackup().data;
  return (
    <div className="flex flex-col gap-4">
      <Heading title={t("welcome.doneTitle")} lead={t("welcome.doneLead")} />
      <dl className="grid grid-cols-[8rem_minmax(0,1fr)] gap-x-4 gap-y-2">
        <dt className="text-muted">{t("welcome.address")}</dt>
        <dd translate="no" className="break-all">
          {window.location.origin}
        </dd>
        <dt className="text-muted">{t("shell.library")}</dt>
        <dd translate="no">{library.name}</dd>
        <dt className="text-muted">{t("welcome.photosFrom")}</dt>
        <dd>
          {from.length === 0 ? (
            t("welcome.nothingYet")
          ) : (
            <ul>
              {from.map((dir) => (
                <li key={dir} className="break-all">
                  <Said>{dir}</Said>
                </li>
              ))}
            </ul>
          )}
        </dd>
        <dt className="text-muted">{t("shell.backup")}</dt>
        <dd>
          {backup?.dir !== undefined ? (
            <Said className="break-all">{backup.dir}</Said>
          ) : (
            <>
              {backup === undefined ? null : <>{t("welcome.backupNone")} </>}
              <Link to="/admin/$section" params={{ section: "backup" }} search={{ library: library.slug }} className="font-semibold text-accent">
                {t("welcome.backupSetUp")}
              </Link>
            </>
          )}
        </dd>
      </dl>
      <div className="flex flex-wrap justify-end gap-3">
        <Link to="/photos/$slug" params={{ slug: library.slug }} className={goLink}>
          {t("welcome.open")}
        </Link>
      </div>
    </div>
  );
}
