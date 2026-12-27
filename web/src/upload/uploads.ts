// The files being added to libraries. One module-level store, so that a run goes on while the person moves from page to
// page: the panel, the toolbar's button and the drop area only look at it and ask it.
import type { QueryClient } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { planBatch, runBatch, type BatchPlan } from "../api/batch";
import { getJson, sessionEnded } from "../api/client";
import { opId } from "../api/opId";
import { refreshAfterChange } from "../api/queries";
import { asset } from "../api/shapes";
import { sort, type Found } from "./files";
import { readable, send } from "./send";

/** Where files go: a library and, from an album's page, that album too. */
export type Destination = { slug: string; library: string; album?: { id: string; title: string } };

export type Why = "notMedia" | "refused" | "lost" | "unreadable" | "full" | "notAllowed" | "tooLarge" | "failed" | "stopped";

/** The files that were not added for one reason. `said`: the server's own words, for `refused`. */
export type Failure = { why: Why; said?: string; names: string[] };

export type Uploads = {
  /** Files are still being sent, or wait for someone to log in again. */
  running: boolean;
  /** The session ended while files were being sent: they go on once the same person has logged in again. */
  paused: boolean;
  /** The server takes nothing for now, as the storage of the originals does not keep up. */
  behind: boolean;
  total: number;
  finished: number;
  bytes: number;
  bytesTotal: number;
  added: number;
  /** How many the library had before. */
  already: number;
  /** The last ones that came in, the newest first. */
  newest: Array<{ id: string; to: Destination }>;
  failures: Failure[];
  /** Some of the failures may go better another time. */
  again: boolean;
  /** The albums the photos could not be added to; the photos are in the library. */
  notInAlbum: string[];
  destinations: Destination[];
};

/** The most files in flight at once: the server takes eight from everybody together. */
export const AT_ONCE = 3;
/** How long to wait before a file whose connection was lost is sent again; after the last it has failed. */
const AGAIN_AFTER_MS = [2000, 5000, 15_000];
/** How often what came in is added to its album and read again by the page while files are sent. */
const SETTLE_MS = 10_000;
const PROGRESS_MS = 200;
const NEWEST = 5;
const WORTH_ANOTHER_TRY: readonly Why[] = ["lost", "full", "failed", "stopped"];

type Part = { file: File; done: boolean; sent: number };
type Job = {
  to: Destination;
  parts: Part[];
  /** The key the two halves of a Live Photo share. */
  group: string | null;
  state: "waiting" | "sending" | "in" | "failed";
  /** Changed whenever the job is taken out of the hands of whoever is sending it. */
  turn: number;
  stop: (() => void) | null;
  assets: string[];
  already: boolean;
  /** For a picture sent again by itself: the video it was sent with. */
  video?: Job;
  why?: Why;
  said?: string;
  /** The order in which it came in. */
  at: number;
};
type ToAlbum = { to: Destination; ids: string[]; plan?: BatchPlan };

let jobs: Job[] = [];
let turnedAway: string[] = [];
let client: QueryClient | null = null;
/** Whose files these are: an account's id, "" where there are no accounts. */
let owner: string | null = null;
let who: string | null = null;
let paused = false;
let behind = false;
let holding: ReturnType<typeof setTimeout> | null = null;
let settling: ReturnType<typeof setTimeout> | null = null;
let settlement: Promise<void> | null = null;
let changed = new Set<string>();
let toAlbum: ToAlbum[] = [];
let notInAlbum: ToAlbum[] = [];
let came = 0;

// ---- what the page sees ------------------------------------------------------

const listeners = new Set<() => void>();
let seen: Uploads | null = null;
let progress: ReturnType<typeof setTimeout> | null = null;

const under = (state: Job["state"]) => jobs.some((job) => job.state === state);
const unsettled = () => changed.size > 0 || toAlbum.length > 0 || settlement !== null;

function look(): Uploads | null {
  if (jobs.length === 0 && turnedAway.length === 0) return null;
  const done = jobs.filter((job) => job.state === "in").sort((a, b) => b.at - a.at);
  const fresh = done.filter((job) => !job.already);
  const failures: Failure[] = turnedAway.length > 0 ? [{ why: "notMedia", names: turnedAway }] : [];
  for (const job of jobs) {
    if (job.state !== "failed" || job.why === undefined) continue;
    const name = (job.parts.find((part) => !part.done) ?? job.parts[0]!).file.name;
    const same = failures.find((one) => one.why === job.why && one.said === job.said);
    if (same === undefined) failures.push({ why: job.why, ...(job.said === undefined ? {} : { said: job.said }), names: [name] });
    else same.names.push(name);
  }
  const destinations: Destination[] = [];
  for (const { to } of jobs) {
    if (!destinations.some((one) => one.slug === to.slug && one.album?.id === to.album?.id)) destinations.push(to);
  }
  const parts = jobs.flatMap((job) => job.parts);
  return {
    running: under("waiting") || under("sending") || unsettled(),
    paused,
    behind: behind && under("waiting"),
    total: jobs.length,
    finished: jobs.filter((job) => job.state === "in" || job.state === "failed").length,
    bytes: parts.reduce((sum, part) => sum + (part.done ? part.file.size : part.sent), 0),
    bytesTotal: parts.reduce((sum, part) => sum + part.file.size, 0),
    added: fresh.length,
    already: done.length - fresh.length,
    newest: (fresh.length > 0 ? fresh : done).slice(0, NEWEST).map((job) => ({ id: job.assets[0]!, to: job.to })),
    failures,
    again: notInAlbum.length > 0 || jobs.some((job) => job.state === "failed" && WORTH_ANOTHER_TRY.includes(job.why!)),
    notInAlbum: [...new Set(notInAlbum.map((one) => one.to.album!.title))],
    destinations,
  };
}

/** The browser asks before the page is closed or left, while there is something to lose. */
function askFirst(event: BeforeUnloadEvent): void {
  event.preventDefault();
}

function tell(): void {
  if (progress !== null) clearTimeout(progress);
  progress = null;
  seen = look();
  if (seen?.running === true) window.addEventListener("beforeunload", askFirst);
  else window.removeEventListener("beforeunload", askFirst);
  for (const listener of listeners) listener();
}

function tellSoon(): void {
  progress ??= setTimeout(tell, PROGRESS_MS);
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The run, or `null` when there is none. */
export function useUploads(): Uploads | null {
  return useSyncExternalStore(subscribe, () => seen);
}

// ---- sending -----------------------------------------------------------------

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

function fail(job: Job, why: Why, said?: string): void {
  job.state = "failed";
  job.why = why;
  job.said = said;
  job.turn += 1;
  for (const part of job.parts) if (!part.done) part.sent = 0;
}

/**
 * A request ended without its answer, so whether the server has that file is not known. If it was the last half, the
 * pair is in the library and that half sent again under the old key would only be held, waiting for the other. The pair
 * begins again under a new key; what the server kept of the old one it finds to be there already.
 */
function beginAgain(job: Job): void {
  if (job.group === null) return;
  job.group = opId();
  for (const part of job.parts) {
    part.done = false;
    part.sent = 0;
  }
}

/** Back to waiting for its turn, as if it had not been begun (a half that arrived stays arrived). */
function putBack(job: Job): void {
  job.turn += 1;
  if (job.stop !== null) beginAgain(job);
  job.stop?.();
  job.stop = null;
  job.state = "waiting";
  for (const part of job.parts) if (!part.done) part.sent = 0;
}

function hold(seconds: number): void {
  if (holding !== null) clearTimeout(holding);
  holding = setTimeout(() => {
    holding = null;
    pump();
  }, seconds * 1000);
}

function pump(): void {
  if (paused || holding !== null) return;
  let free = AT_ONCE - jobs.filter((job) => job.state === "sending").length;
  for (const job of jobs) {
    if (free <= 0) break;
    if (job.state !== "waiting") continue;
    free -= 1;
    void work(job);
  }
}

/** Sends what is left of one job, and says in it what became of it. */
async function work(job: Job): Promise<void> {
  job.state = "sending";
  const turn = ++job.turn;
  const mine = () => job.turn === turn;
  let held = job.parts.some((part) => part.done);
  let losses = 0;
  while (mine()) {
    const part = job.parts.find((one) => !one.done);
    if (part === undefined) break;
    const sending = send(job.to.slug, part.file, job.group, (bytes) => {
      if (!mine()) return;
      part.sent = bytes;
      tellSoon();
    });
    job.stop = sending.stop;
    const answer = await sending.answer;
    if (!mine()) return;
    job.stop = null;
    if (answer.kind !== "busy" && answer.kind !== "lost") behind = false;
    if (answer.kind === "in") {
      part.done = true;
      job.already = (job.assets.length === 0 || job.already) && answer.already;
      if (!job.assets.includes(answer.assetId)) job.assets.push(answer.assetId);
    } else if (answer.kind === "held") {
      part.done = true;
      held = true;
    } else if (answer.kind === "refused" || answer.kind === "tooLarge") {
      alone(job, part);
      fail(job, answer.kind, answer.kind === "refused" ? answer.why : undefined);
    } else if (answer.kind === "busy") {
      putBack(job);
      behind = answer.behind;
      hold(answer.seconds);
    } else if (answer.kind === "loggedOut") {
      for (const one of jobs) if (one.state === "sending") putBack(one);
      paused = true;
      sessionEnded();
    } else if (answer.kind === "full" || answer.kind === "notAllowed") {
      fail(job, answer.kind);
      // The same for all that is still to go there.
      for (const one of jobs) if (one.state === "waiting" && one.to.slug === job.to.slug) fail(one, answer.kind);
    } else if (answer.kind === "lost") {
      part.sent = 0;
      beginAgain(job);
      held = false;
      if (!(await readable(part.file))) {
        if (mine()) {
          alone(job, part);
          fail(job, "unreadable");
        }
      } else {
        const wait = AGAIN_AFTER_MS[losses++];
        // Whether anyone is still there, and still knows us, is asked the ordinary way: the page says what it finds.
        void client?.refetchQueries({ queryKey: ["session"] });
        tell();
        if (wait !== undefined) await sleep(wait);
        else if (mine()) fail(job, "lost");
      }
    } else if (answer.kind === "stopped") return;
    else {
      beginAgain(job);
      fail(job, answer.kind);
    }
    tell();
  }
  if (mine() && job.parts.length === 2 && held && job.assets.length === 1) await both(job);
  if (mine()) cameIn(job);
  pump();
  settleSoon();
  tell();
}

/**
 * A picture and a video of one name that were not one Live Photo after all (a long video, or a picture that is none)
 * are two things, and the answer named only the video. The picture then goes once more by itself, and its own answer
 * says what became of it: mostly that the library has it.
 */
async function both(job: Job): Promise<void> {
  try {
    if ((await getJson(`/api/v1/assets/${encodeURIComponent(job.assets[0]!)}`, asset)).live_video === true) return;
  } catch {
    // Not known: the picture's own answer tells, as it names the same photo if they are one.
  }
  const picture = made(job.to, [job.parts[0]!.file]);
  picture.video = job;
  job.parts = [job.parts[1]!];
  jobs.push(picture);
}

/** One half is not wanted or cannot be sent: the other goes on by itself. */
function alone(job: Job, part: Part): void {
  const other = job.parts.find((one) => one !== part);
  if (other === undefined) return;
  job.parts = [part];
  job.group = null;
  jobs.push(made(job.to, [other.file]));
}

function cameIn(job: Job): void {
  if (job.video !== undefined) {
    // They were one Live Photo after all: counted already.
    if (job.video.assets.includes(job.assets[0]!)) {
      jobs = jobs.filter((one) => one !== job);
      return;
    }
    // There already because it came with the video, unless that was there before too.
    job.already = job.video.already;
  }
  job.state = "in";
  job.at = ++came;
  changed.add(job.to.slug);
  const { to, assets } = job;
  if (to.album === undefined) return;
  const same = toAlbum.find((one) => one.plan === undefined && one.to.album?.id === to.album!.id);
  if (same === undefined) toAlbum.push({ to, ids: [...assets] });
  else same.ids.push(...assets);
}

// ---- what came in, put where it belongs and shown ----------------------------

function settleSoon(): void {
  // Nobody is logged in: it is done once they are.
  if (paused) return;
  if (!under("waiting") && !under("sending")) {
    if (settling !== null) clearTimeout(settling);
    settling = null;
    void settle();
  } else if (settling === null && (changed.size > 0 || toAlbum.length > 0)) {
    settling = setTimeout(() => {
      settling = null;
      void settle();
    }, SETTLE_MS);
  }
}

async function settle(): Promise<void> {
  if (paused) return;
  if (settlement !== null) {
    await settlement;
    settleSoon();
    return;
  }
  if (changed.size === 0 && toAlbum.length === 0) return;
  const slugs = changed;
  const albums = toAlbum;
  changed = new Set();
  toAlbum = [];
  settlement = (async () => {
    const mine = owner;
    for (const one of albums) {
      // The same plan when it is sent again: its operations keep their ids, so nothing is recorded twice.
      one.plan ??= planBatch(one.to.slug, "album.add", { album_id: one.to.album!.id }, one.ids);
      const outcome = await runBatch(one.plan);
      if (owner !== mine) return;
      if (outcome.status === "stopped") notInAlbum.push(one);
      slugs.add(one.to.slug);
    }
    if (client !== null) for (const slug of slugs) void refreshAfterChange(client, slug);
  })();
  tell();
  await settlement;
  settlement = null;
  tell();
  settleSoon();
}

// ---- what the page asks ------------------------------------------------------

function made(to: Destination, files: File[]): Job {
  return {
    to,
    parts: files.map((file) => ({ file, done: false, sent: 0 })),
    group: files.length === 2 ? opId() : null,
    state: "waiting",
    turn: 0,
    stop: null,
    assets: [],
    already: false,
    at: 0,
  };
}

/** Adds the files to the run, or begins one: what an ended run said is gone then. */
export function upload(queries: QueryClient, to: Destination, found: readonly Found[]): void {
  const { units, refused } = sort(found);
  if (units.length === 0 && refused.length === 0) return;
  client = queries;
  if (seen?.running !== true) forget();
  owner = who;
  turnedAway = [...turnedAway, ...refused.map((file) => file.name)];
  for (const unit of units) jobs.push(made(to, unit));
  tell();
  pump();
}

/** Sends nothing more. What was not sent can still be, with `tryAgain`. */
export function stopUploads(): void {
  for (const job of jobs) {
    if (job.state !== "waiting" && job.state !== "sending") continue;
    const stop = job.stop;
    job.stop = null;
    if (stop !== null) beginAgain(job);
    fail(job, "stopped");
    stop?.();
  }
  paused = false;
  settleSoon();
  tell();
}

/** Sends again what may go better another time, and adds to its album what could not be added. */
export function tryAgain(): void {
  for (const job of jobs) if (job.state === "failed" && WORTH_ANOTHER_TRY.includes(job.why!)) putBack(job);
  toAlbum.push(...notInAlbum);
  notInAlbum = [];
  tell();
  pump();
  settleSoon();
}

/** The run is over and seen, or it is no longer this person's: nothing of it stays. */
export function forget(): void {
  const going = jobs;
  jobs = [];
  for (const job of going) {
    job.turn += 1;
    job.stop?.();
  }
  for (const timer of [holding, settling]) if (timer !== null) clearTimeout(timer);
  holding = null;
  settling = null;
  turnedAway = [];
  changed = new Set();
  toAlbum = [];
  notInAlbum = [];
  paused = false;
  behind = false;
  owner = null;
  tell();
}

/**
 * Who is here: an account's id, "" where there are no accounts, `null` for nobody. Files wait while nobody is, go on
 * for the same person, and are forgotten when it is another.
 */
export function uploadsFor(account: string | null): void {
  if (account === who) return;
  who = account;
  if (owner === null) return;
  if (account === null) {
    for (const job of jobs) if (job.state === "sending") putBack(job);
    paused = under("waiting") || unsettled();
    tell();
  } else if (account !== owner) forget();
  else {
    paused = false;
    // An album may have been refused because the session had ended.
    toAlbum.push(...notInAlbum);
    notInAlbum = [];
    tell();
    pump();
    settleSoon();
  }
}
