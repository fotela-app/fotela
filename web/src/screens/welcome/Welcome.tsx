// The first-run wizard (`/welcome?step=<step>`): from a new server to the photos in the page, one step at a time, as a
// page of its own outside the frame. The steps, and which a run takes, are in `steps.ts`.
import { Link, useNavigate } from "@tanstack/react-router";
import { type FormEvent, type ReactNode, useEffect, useRef, useState } from "react";
import { useBackup, useChangeWatch, useCreateLibrary, useLibraries, useSession, useSetUp, useWatch } from "../../api/queries";
import type { Library } from "../../api/shapes";
import { formatNumber, t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { FolderInput } from "../../shell/FolderInput";
import { OutcomeBar } from "../../shell/outside";
import { ErrorPage, LoadingPage } from "../../shell/states";
import { useCurrentLibrary } from "../../shell/useCurrentLibrary";
import { Button, Field, FolderIcon, inputClass, LaterIcon, Mark } from "../../ui";
import { OwnPassword, Said, useEncrypted, useFixed, useLack, wrongPassword } from "../console/parts";
import { folderNameOf, isFolderName, planOf, positionOf, resolve, type Server, type Step } from "./steps";

/** What is wrong with a field before anything is sent, said under it. */
type Problem<F extends string> = { field: F; text: string } | null;

const errorOf = <F extends string>(problem: Problem<F>, field: F) => (problem?.field === field ? problem.text : null);

export function Welcome({ asked, of }: { asked: Step | undefined; of: number | undefined }) {
  const session = useSession().data;
  const libraries = useLibraries();
  const library = useCurrentLibrary();
  const navigate = useNavigate();
  const [plan, setPlan] = useState<readonly Step[]>();
  // The folder the photos step added, as the server answered: its list shows it only once the watcher has read it.
  const [added, setAdded] = useState<string | null>(null);
  const server: Server = { setup: session?.setup ?? false, loginOff: session?.no_login === true, libraries: libraries.data?.length };
  if (plan === undefined && session !== undefined && server.libraries !== undefined) setPlan(planOf(server));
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

  return (
    <main className="flex min-h-dvh w-full justify-center px-4 py-10">
      <div className="flex w-full max-w-120 min-w-0 flex-col gap-6">
        <OutcomeBar />
        <header className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
          <span className="flex items-center gap-2.25">
            <Mark />
            <span translate="no" className="text-lg font-bold tracking-[-0.015em]">
              {t("common.product")}
            </span>
          </span>
          <p className="text-sm text-muted">
            {step === "done" ? t("welcome.allSet") : t("welcome.stepOf", { n: formatNumber(n), m: formatNumber(m) })}
          </p>
        </header>
        {step === "account" ? (
          <AccountStep loginOff={server.loginOff} onDone={() => next()} />
        ) : step === "library" ? (
          <LibraryStep onDone={(slug) => next(slug)} />
        ) : library === undefined ? (
          <p aria-busy="true" className="text-muted">
            {t("common.loading")}
          </p>
        ) : step === "photos" ? (
          <PhotosStep
            library={library}
            onDone={(dir) => {
              setAdded(dir);
              next(library.slug);
            }}
          />
        ) : (
          <DoneStep library={library} added={added} />
        )}
      </div>
    </main>
  );
}

/** A step's heading, which takes the focus when the step appears, so that it is announced; and what it says. */
function Heading({ title, lead }: { title: string; lead: string }) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => heading.current?.focus(), []);
  return (
    <div className="flex flex-col gap-1.5">
      <h1 ref={heading} tabIndex={-1} className="outline-none">
        {title}
      </h1>
      <p className="text-muted">{lead}</p>
    </div>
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

type Source = "watch" | "later";

/** One way for photos to come in: a radio button, pressed through the whole row. */
function Choice({ value, chosen, onChoose, icon, title, hint }: { value: Source; chosen: Source; onChoose: (value: Source) => void; icon: ReactNode; title: string; hint: string }) {
  return (
    <label className="group flex min-h-15 cursor-pointer items-center gap-3.5 rounded-xl border border-line bg-surface px-3.5 py-2.5 hover:bg-hover has-checked:border-accent has-checked:bg-tint">
      <input type="radio" name="source" value={value} checked={chosen === value} onChange={() => onChoose(value)} className="size-5 flex-none" />
      <span className="flex-none text-accent">{icon}</span>
      <span className="flex min-w-0 flex-col">
        <span className="font-semibold">{title}</span>
        <span className="text-sm text-muted group-has-checked:text-tint-ink">{hint}</span>
      </span>
    </label>
  );
}

function PhotosStep({ library, onDone }: { library: Library; onDone: (dir: string | null) => void }) {
  const change = useChangeWatch();
  const lack = useLack();
  const fixed = useFixed("folders");
  const encrypted = useEncrypted();
  const [chosen, setSource] = useState<Source>("watch");
  const source = fixed ? "later" : chosen;
  const [dir, setDir] = useState("");
  const [own, setOwn] = useState("");
  const [problem, setProblem] = useState<Problem<"dir" | "own">>(null);
  const ownField = useRef<HTMLInputElement>(null);
  const submit = async () => {
    if (source === "later") return onDone(null);
    const lacking = lack(own);
    const found: Problem<"dir" | "own"> =
      dir.trim() === "" ? { field: "dir", text: t("watched.dirEmpty") } : lacking !== null ? { field: "own", text: lacking } : null;
    setProblem(found);
    if (found !== null) return;
    try {
      const answer = await change.mutateAsync({ action: "add", dir: dir.trim(), library: library.slug, delete_after_import: false, password: own });
      setOwn("");
      onDone(answer?.dir ?? dir.trim());
    } catch (error) {
      if (!wrongPassword(error)) return;
      setOwn("");
      ownField.current?.focus();
    }
  };
  return (
    <StepForm onSubmit={submit} busy={change.isPending} action={t("welcome.next")}>
      <Heading title={t("welcome.photosTitle")} lead={t("welcome.photosLead")} />
      <fieldset className="flex min-w-0 flex-col gap-2">
        <legend className="sr-only">{t("welcome.sources")}</legend>
        {fixed ? null : <Choice value="watch" chosen={source} onChoose={setSource} icon={<FolderIcon />} title={t("welcome.watch")} hint={t("welcome.watchHint")} />}
        <Choice value="later" chosen={source} onChoose={setSource} icon={<LaterIcon />} title={t("welcome.later")} hint={t("welcome.laterHint")} />
      </fieldset>
      {source === "watch" ? (
        <>
          <Field label={t("watched.dir")} hint={encrypted ? `${t("watched.dirHint")} ${t("watched.notEncrypted")}` : t("watched.dirHint")} error={errorOf(problem, "dir")}>
            {(props) => (
              <FolderInput {...props} name="dir" value={dir} onChange={setDir} prompt={t("watched.dirPrompt")} />
            )}
          </Field>
          <OwnPassword value={own} onChange={setOwn} inputRef={ownField} error={errorOf(problem, "own")} hint={t("welcome.passwordAgainHint")} />
          <ErrorText error={change.error} />
        </>
      ) : null}
    </StepForm>
  );
}

const goLink = "inline-flex min-h-11 items-center justify-center rounded border border-accent bg-accent px-4 font-semibold text-on-accent hover:brightness-110";

function DoneStep({ library, added }: { library: Library; added: string | null }) {
  const watched = (useWatch().data?.folders ?? []).filter((folder) => folder.library === library.slug).map((folder) => folder.dir);
  const backup = useBackup().data;
  const from = added === null || watched.includes(added) ? watched : [added, ...watched];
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
              <Link to="/settings/$section" params={{ section: "backup" }} search={{ library: library.slug }} className="font-semibold text-accent">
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
