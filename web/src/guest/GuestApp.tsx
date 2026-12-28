import { useCallback, useEffect, useRef, useState } from "react";
import { t } from "../i18n";
import { Button, Field, inputClass, Mark, progressBar, Row, Rows } from "../ui";
import * as api from "./api";

const NAME_KEY = "fotela-guest-name";

type Closed = "gone" | "link_off" | "link_ended";
type Screen =
  | { at: "start" }
  | { at: "name"; token: string }
  | { at: "reopen" }
  | { at: "add"; name: string; album: string; guestsSee: boolean | null }
  | { at: "closed"; why: Closed; sent: boolean };

type Row = { key: number; file: File; state: State };
type State =
  | { is: "waiting" }
  | { is: "sending"; percent: number }
  | { is: "done"; kind: "added" | "already" }
  | { is: "refused"; kind: "notTaken" | "full" | "noRoom" | "failed" | "removed" }
  | { is: "slowed" }
  | { is: "dropped" };

function Page({ children }: { children: React.ReactNode }) {
  return (
    <main className="flex min-h-dvh w-full justify-center px-4 pt-12 pb-8">
      <div className="flex w-full max-w-140 min-w-0 flex-col gap-6">
        <div className="flex justify-center">
          <Mark size={56} />
        </div>
        {children}
      </div>
    </main>
  );
}

function Footer() {
  return <p className="text-center text-sm text-muted">{t("guest.footer")}</p>;
}

function ClosedScreen({ why, sent }: { why: Closed; sent: boolean }) {
  return (
    <Page>
      <div className="flex flex-col gap-2 text-center">
        <h1 className="text-2xl font-semibold">{t(why === "gone" ? "guest.goneTitle" : "guest.offTitle")}</h1>
        <p>{t(why === "gone" ? "guest.goneText" : why === "link_off" ? "guest.offText" : "guest.endedText")}</p>
      </div>
      {sent ? null : <p className="text-center text-sm text-muted">{t("guest.nothingSent")}</p>}
    </Page>
  );
}

function NameForm({ token, onIn, onClosed }: { token: string; onIn: (entered: api.Entered) => void; onClosed: (why: Closed) => void }) {
  const [name, setName] = useState("");
  const [message, setMessage] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const submit = (event: React.SyntheticEvent) => {
    event.preventDefault();
    const trimmed = name.trim();
    setMessage(null);
    setBusy(true);
    api.enter(token, trimmed).then(
      (entered) => {
        window.sessionStorage.setItem(NAME_KEY, entered.name);
        api.forgetToken();
        onIn(entered);
      },
      (error: unknown) => {
        setBusy(false);
        if (error instanceof api.GuestError) {
          if (error.status === 404) return onClosed("gone");
          if (error.status === 403 && error.code === "link_off") return onClosed("link_off");
          if (error.status === 403 && error.code === "link_ended") return onClosed("link_ended");
          if (error.status === 429) return setMessage(t("guest.tooMany"));
          if (error.status === 400) return setMessage(t("guest.badName"));
        }
        setMessage(t("guest.askFailed"));
      },
    );
  };

  return (
    <Page>
      <h1 className="text-center text-2xl font-semibold">{t("guest.title")}</h1>
      <form onSubmit={submit} className="flex flex-col gap-4">
        <Field label={t("guest.name")} hint={t("guest.nameHint")} error={message}>
          {(props) => (
            <input
              {...props}
              name="name"
              className={inputClass}
              autoComplete="name"
              required
              maxLength={64}
              value={name}
              onChange={(event) => setName(event.target.value)}
            />
          )}
        </Field>
        <Button type="submit" variant="go" disabled={busy || name.trim() === ""}>
          {t("guest.continue")}
        </Button>
      </form>
      <Footer />
    </Page>
  );
}

/** `reviews`: the link makes new files wait, as the newest of the guest's files does; the answer to an upload never says so. */
function stateText(state: State, reviews: boolean): string {
  switch (state.is) {
    case "waiting":
      return t("guest.waiting");
    case "sending":
      return t("guest.sending", { percent: state.percent });
    case "done":
      if (state.kind === "already") return t("guest.alreadyThere");
      return t(reviews ? "guest.sentWaiting" : "guest.added");
    case "slowed":
      return t("guest.slowed");
    case "dropped":
      return t("guest.dropped");
    case "refused":
      return t(
        state.kind === "notTaken"
          ? "guest.notTaken"
          : state.kind === "full"
            ? "guest.full"
            : state.kind === "noRoom"
              ? "guest.noRoom"
              : state.kind === "removed"
                ? "guest.linkRemoved"
                : "guest.failed",
      );
  }
}

function FileRow({ row, reviews, onAgain }: { row: Row; reviews: boolean; onAgain: () => void }) {
  const { state } = row;
  const bad = state.is === "dropped" || state.is === "slowed" || state.is === "refused";
  return (
    <li>
      <Row
        label={
          <span className="block truncate" translate="no">
            {row.file.name}
          </span>
        }
        hint={
          <>
            {state.is === "sending" ? (
              <progress
                className={`${progressBar} my-1 w-full`}
                aria-label={t("guest.sendingFile", { name: row.file.name })}
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={state.percent}
                value={state.percent}
                max={100}
              />
            ) : null}
            <span className={bad ? "text-danger" : undefined}>{stateText(state, reviews)}</span>
          </>
        }
      >
        {state.is === "dropped" ? <Button onClick={onAgain}>{t("guest.tryAgain")}</Button> : null}
      </Row>
    </li>
  );
}

function Thumbs({ ids, waiting }: { ids: Array<{ id: string; version?: string; waiting?: boolean }>; waiting?: boolean }) {
  return (
    <ul className="grid grid-cols-3 gap-2">
      {ids.map((item) => (
        <li key={item.id} className="flex min-w-0 flex-col gap-1">
          <img
            src={api.thumbnail(item.id) + (item.version ? `?v=${encodeURIComponent(item.version)}` : "")}
            alt={t("guest.photo")}
            loading="lazy"
            className="aspect-square w-full rounded bg-tile object-cover"
          />
          {waiting && item.waiting ? <span className="text-sm text-muted">{t("guest.mineWaiting")}</span> : null}
        </li>
      ))}
    </ul>
  );
}

function Add({
  name,
  album,
  guestsSee,
  onClosed,
  onReopen,
}: {
  name: string;
  album: string;
  guestsSee: boolean | null;
  onClosed: (why: Closed, sent: boolean) => void;
  onReopen: () => void;
}) {
  const [rows, setRows] = useState<Row[]>([]);
  const [mine, setMine] = useState<api.MineItem[]>([]);
  const [seen, setSeen] = useState<api.AlbumItem[] | null>(null);
  const [over, setOver] = useState(false);
  const next = useRef(0);
  const sent = useRef(false);
  const picker = useRef<HTMLInputElement>(null);
  const timers = useRef<number[]>([]);
  const again = useRef<(row: Row) => void>(() => undefined);

  const change = useCallback((key: number, state: State) => {
    setRows((all) => all.map((row) => (row.key === key ? { ...row, state } : row)));
  }, []);

  const refresh = useCallback(() => {
    api.mine().then((items) => {
      setMine(items);
      if (items.length > 0) sent.current = true;
    }, (error: unknown) => {
      if (!(error instanceof api.GuestError)) return;
      if (error.status === 401) onReopen();
      else if (error.status === 404) onClosed("gone", sent.current);
      else if (error.code === "link_off" || error.code === "link_ended") onClosed(error.code, sent.current);
    });
  }, [onClosed, onReopen]);

  useEffect(() => {
    refresh();
    if (guestsSee !== false) api.album().then(setSeen, () => undefined);
    const pending = timers.current;
    return () => {
      for (const timer of pending) window.clearTimeout(timer);
    };
  }, [refresh, guestsSee]);

  const start = useCallback(
    (row: Row) => {
      change(row.key, { is: "waiting" });
      api.send(row.file, name, (percent) => {
        sent.current = true;
        change(row.key, { is: "sending", percent });
      }).then((outcome) => {
        switch (outcome.kind) {
          case "added":
          case "already":
            sent.current = true;
            change(row.key, { is: "done", kind: outcome.kind });
            break;
          case "slowed":
            change(row.key, { is: "slowed" });
            timers.current.push(window.setTimeout(() => again.current(row), Math.max(0, outcome.after) * 1000));
            return;
          case "dropped":
            change(row.key, { is: "dropped" });
            return;
          case "reopen":
            onReopen();
            return;
          case "stopped":
            return;
          case "link":
            if (outcome.code === "link_gone") {
              change(row.key, { is: "refused", kind: "removed" });
              onClosed("gone", sent.current);
            } else onClosed(outcome.code === "gone" ? "gone" : outcome.code, sent.current);
            return;
          default:
            change(row.key, { is: "refused", kind: outcome.kind });
        }
        refresh();
      });
    },
    [change, name, onClosed, onReopen, refresh],
  );

  useEffect(() => {
    again.current = start;
  }, [start]);

  const take = (files: FileList | File[]) => {
    const made = Array.from(files).map((file) => ({ key: next.current++, file, state: { is: "waiting" } as State }));
    if (made.length === 0) return;
    setRows((all) => [...all, ...made]);
    for (const row of made) start(row);
  };

  return (
    <Page>
      <h1 className="text-center text-2xl font-semibold" translate="no">
        {album === "" ? t("guest.title") : album}
      </h1>
      <div
        className={`flex flex-col items-center gap-3 rounded-[11px] border border-dashed p-4 text-center ${over ? "border-accent bg-tint" : "border-edge"}`}
        onDragOver={(event) => {
          event.preventDefault();
          setOver(true);
        }}
        onDragLeave={() => setOver(false)}
        onDrop={(event) => {
          event.preventDefault();
          setOver(false);
          take(event.dataTransfer.files);
        }}
      >
        <input
          ref={picker}
          type="file"
          multiple
          accept="image/*,video/*"
          className="sr-only"
          tabIndex={-1}
          aria-label={t("guest.choose")}
          data-testid="picker"
          onChange={(event) => {
            take(event.target.files ?? []);
            event.target.value = "";
          }}
        />
        <Button variant="go" onClick={() => picker.current?.click()}>
          {t("guest.choose")}
        </Button>
        <p className="text-sm text-muted">{t("guest.drop")}</p>
      </div>
      {rows.length > 0 ? (
        <div aria-live="polite">
          <Rows list label={t("guest.files")}>
            {rows.map((row) => (
              <FileRow key={row.key} row={row} reviews={mine.at(-1)?.waiting === true} onAgain={() => start(row)} />
            ))}
          </Rows>
        </div>
      ) : null}
      <section className="flex flex-col gap-3">
        <h2 className="text-xl font-semibold">{t("guest.mine")}</h2>
        {mine.length === 0 ? <p className="text-muted">{t("guest.mineEmpty")}</p> : <Thumbs ids={mine} waiting />}
      </section>
      {seen !== null ? (
        <section className="flex flex-col gap-3">
          <h2 className="text-xl font-semibold">{t("guest.album")}</h2>
          <Thumbs ids={seen} />
        </section>
      ) : null}
      <Footer />
    </Page>
  );
}

/** The guests' page: a name, then photos and videos sent one request each, and what was added. */
export function GuestApp() {
  const [screen, setScreen] = useState<Screen>(() => {
    const token = api.takeToken();
    if (token !== "") return { at: "name", token };
    return window.sessionStorage.getItem(NAME_KEY) === null ? { at: "reopen" } : { at: "start" };
  });

  useEffect(() => {
    const kept = window.sessionStorage.getItem(NAME_KEY);
    if (screen.at !== "start" || kept === null) return;
    api.mine().then(
      () => setScreen({ at: "add", name: kept, album: "", guestsSee: null }),
      (error: unknown) => {
        // A link that stopped says so; what was sent before the reload is not known, so "nothing was sent" is not claimed.
        if (error instanceof api.GuestError && error.status === 404) return setScreen({ at: "closed", why: "gone", sent: true });
        if (error instanceof api.GuestError && (error.code === "link_off" || error.code === "link_ended")) return setScreen({ at: "closed", why: error.code, sent: true });
        setScreen({ at: "reopen" });
      },
    );
  }, [screen.at]);

  const closed = useCallback((why: Closed, sent: boolean) => {
    // A link that stopped takes nothing more: the files still to go are not sent.
    api.stopSending();
    setScreen({ at: "closed", why, sent });
  }, []);
  const reopen = useCallback(() => setScreen({ at: "reopen" }), []);

  switch (screen.at) {
    case "start":
      return (
        <Page>
          <p className="text-center text-muted">{t("guest.checking")}</p>
        </Page>
      );
    case "name":
      return (
        <NameForm
          token={screen.token}
          onIn={(entered) => setScreen({ at: "add", name: entered.name, album: entered.album, guestsSee: entered.guests_see })}
          onClosed={(why) => closed(why, false)}
        />
      );
    case "reopen":
      return (
        <Page>
          <div className="flex flex-col gap-2 text-center">
            <h1 className="text-2xl font-semibold">{t("guest.reopenTitle")}</h1>
            <p>{t("guest.reopenText")}</p>
          </div>
        </Page>
      );
    case "closed":
      return <ClosedScreen why={screen.why} sent={screen.sent} />;
    case "add":
      return <Add name={screen.name} album={screen.album} guestsSee={screen.guestsSee} onClosed={closed} onReopen={reopen} />;
  }
}
