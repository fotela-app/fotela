// The first-run wizard's steps: one table, in order, and which of them a run takes.

/** Every step, in the order a person goes through them. */
export const STEPS = ["account", "library", "duplicates", "photos", "done"] as const;
export type Step = (typeof STEPS)[number];

/**
 * What the server has, as the page last read it. `libraries` is undefined while the list is being read again;
 * `duplicates`, whether somebody answered the question about duplicates, is undefined while that is not known.
 */
export type Server = { setup: boolean; loginOff: boolean; libraries: number | undefined; duplicates: boolean | undefined };

type Row = {
  /**
   * For a step that makes something the server keeps: whether the server still lacks it. Undefined for a step that
   * makes nothing, or while it is not known.
   */
  lacking?: (server: Server) => boolean | undefined;
  /** Whether the page can do the step at all. */
  possible?: (server: Server) => boolean;
  /**
   * What the step lacks holds only within a run: asked for a later step, the run does not go back to it. Nobody is
   * stopped on a link to the ways to bring photos in by a question they can answer elsewhere at any time.
   */
  withinRun?: boolean;
};

const ROWS: Record<Step, Row> = {
  account: { lacking: (server) => server.setup },
  library: { lacking: (server) => (server.libraries === undefined ? undefined : server.libraries === 0) },
  duplicates: { lacking: (server) => (server.duplicates === undefined ? undefined : !server.duplicates), withinRun: true },
  // Bringing photos in is for someone logged in: under --no-login the run ends without it.
  photos: { possible: (server) => !server.loginOff },
  done: {},
};

const indexOfAsked = (asked: Step | undefined) => (asked === undefined ? 0 : STEPS.indexOf(asked));

/** Whether the run, asked for `asked`, is past a step whose question holds only within a run. */
const past = (step: Step, asked: Step | undefined) => ROWS[step].withinRun === true && STEPS.indexOf(step) < indexOfAsked(asked);

/**
 * The steps of one run, decided once, as it opens: a step whose work the server already has is passed over, and so
 * is one the page cannot do. Decided once, because making the account or the library must not take its step out of
 * the count while the person goes on.
 */
export function planOf(server: Server, asked: Step | undefined): Step[] {
  return STEPS.filter((step) => !past(step, asked) && ROWS[step].lacking?.(server) !== false && (ROWS[step].possible?.(server) ?? true));
}

/**
 * The step shown when `asked` is: a step whose work the server still lacks comes before any after it; one whose work
 * it has is never shown again, so nothing is made twice; otherwise the asked step, or the next one the run takes.
 */
export function resolve(plan: readonly Step[], asked: Step | undefined, server: Server): Step {
  const from = indexOfAsked(asked);
  for (const step of plan) {
    if (past(step, asked)) continue;
    const lacking = ROWS[step].lacking?.(server);
    if (lacking === true) return step;
    if (lacking === undefined && STEPS.indexOf(step) >= from) return step;
  }
  return "done";
}

/**
 * "Step n of m": m is how many steps the run took when it began, `of` when the address carries it, so that a reload,
 * which decides the plan again from a server that has more by then, keeps the count. n counts back from the run's
 * end, because the steps after this one are the same in both plans.
 */
export function positionOf(plan: readonly Step[], step: Step, of: number | undefined): { n: number; m: number } {
  const counted: readonly Step[] = plan.filter((one) => one !== "done");
  const left = counted.length - counted.indexOf(step);
  const m = of !== undefined && of >= left ? of : counted.length;
  return { n: m - left + 1, m };
}

/**
 * `/welcome?step=<step>`: the wizard, at that step; `/welcome` alone, or a step it does not know, is the wizard at the
 * first step its run takes. `?library=` is the library it is about, `?of=` how many steps its run began with, and
 * `?way=` the way of the photos step: `phone`, `folder` or a source's id. Any other shows the list.
 */
export type WelcomeSearch = { step?: Step; library?: string; of?: number; way?: string };

export function welcomeSearch(search: Record<string, unknown>): WelcomeSearch {
  const asked = STEPS.find((step) => step === search["step"]);
  const library = search["library"];
  const of = search["of"];
  const way = search["way"];
  return {
    ...(asked === undefined ? {} : { step: asked }),
    ...(typeof library === "string" ? { library } : {}),
    ...(typeof of === "number" && Number.isInteger(of) && of >= 1 && of < STEPS.length ? { of } : {}),
    ...(typeof way === "string" && /^[a-z-]{1,32}$/.test(way) ? { way } : {}),
  };
}

/** The names `Slug::parse` refuses besides those it cannot hold. */
const RESERVED = ["system", "audit"];

/** Whether the server takes this as a library's folder name (`Slug::parse`): 1 to 32 of a to z, 0 to 9 and -. */
export function isFolderName(text: string): boolean {
  return /^[a-z0-9-]{1,32}$/.test(text) && !RESERVED.includes(text);
}

/**
 * The folder name a library's name suggests: lower case, accents taken off, every run of anything else one -, at most
 * 32. A name with nothing of a to z or 0 to 9 in it, such as one in Chinese, suggests nothing.
 */
export function folderNameOf(name: string): string {
  const suggested = name
    .normalize("NFKD")
    .replace(/\p{M}/gu, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+/, "")
    .slice(0, 32)
    .replace(/-+$/, "");
  return isFolderName(suggested) ? suggested : "";
}
