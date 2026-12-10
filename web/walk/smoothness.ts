// How smoothly the dated timeline scrolls: real Chrome on the real binary over a large library, frame by frame.
//
// node walk/smoothness.ts --data <dir> --bin <fotela> [--bin <another fotela>] [--runs 3] [--only <condition>] [--profile <folder>]
//
// `--data` is a data directory with one library, `big` (made once by `makeLarge`; when the folder does not exist it is
// made there, of `FOTELA_WALK_LARGE` photos or 100,000). Each `--bin` is one side; the sides take turns (A, B, A, B…)
// for every run, so that what else the machine is doing falls on both. Every run is a new browser context, so each
// starts from nothing read. One line of JSON per run, then the median and the range of each condition and side.
// With `--profile`, each condition is run once per side with the sampling profiler on, its profile written there and
// its heaviest functions printed: those runs are slowed by the profiler and are not counted.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { type CDPSession, chromium, type Browser, type Page } from "playwright-core";
import { timeline as timelineWords } from "../src/i18n/en/timeline.ts";
import { makeLarge, start } from "./server.ts";

const SLUG = "big";
// The pixel ratios of a Mac's display and of an iPhone's.
const DESKTOP = { viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 } as const;
const PHONE = { viewport: { width: 375, height: 812 }, deviceScaleFactor: 3, hasTouch: true, isMobile: true } as const;
/** How long the page is scrolled or the scrubber dragged, and how long it is watched after. */
const MOVE_MS = 5000;
const DRAG_MS = 2000;
const AFTER_MS = 1500;
/** A frame of a 60 Hz display. */
const FRAME = 1000 / 60;

/** Scrolling down from the top, dragging the scrubber, or scrolling up from a month deep in the list. */
type How = "down" | "drag" | "up";
/** `latency`: how long each month and each thumbnail takes to arrive, in ms, as from a server across a network. */
type Condition = { name: string; phone: boolean; throttle: number; how: How; latency: number };

const CONDITIONS: Condition[] = [];
for (const phone of [false, true]) {
  const form = phone ? "phone" : "desktop";
  for (const throttle of [1, 4]) {
    CONDITIONS.push({ name: `${form}-${phone ? "touch" : "wheel"}-x${throttle}`, phone, throttle, how: "down", latency: 0 });
    CONDITIONS.push({ name: `${form}-scrubber-x${throttle}`, phone, throttle, how: "drag", latency: 0 });
  }
  // Up through months not read yet, each 150 ms away: what a person sees (grey months, tiles without pictures) counts here.
  CONDITIONS.push({ name: `${form}-up-150ms-x1`, phone, throttle: 1, how: "up", latency: 150 });
}

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));

type Options = { data: string; bins: string[]; runs: number; only?: string; profile?: string };

function parse(argv: string[]): Options {
  const options: Options = { data: "", bins: [], runs: 3 };
  for (let i = 0; i < argv.length; i++) {
    const flag = argv[i];
    const value = () => {
      const next = argv[++i];
      if (next === undefined) throw new Error(`${flag} needs a value`);
      return next;
    };
    if (flag === "--data") options.data = resolve(value());
    else if (flag === "--bin") options.bins.push(resolve(value()));
    else if (flag === "--runs") options.runs = Number(value());
    else if (flag === "--only") options.only = value();
    else if (flag === "--profile") options.profile = resolve(value());
    else throw new Error(`unknown argument ${flag}`);
  }
  if (options.data === "" || options.bins.length === 0) throw new Error("usage: node walk/smoothness.ts --data <dir> --bin <fotela> [--bin <fotela>] [--runs n] [--only name] [--profile dir]");
  return options;
}

/** What one run saw. */
type Run = {
  condition: string;
  side: string;
  /** The page's script, by its file name: two sides that claim to differ do. */
  build: string;
  run: number;
  load: string;
  frames: number;
  p50: number;
  p95: number;
  p99: number;
  worst: number;
  /** Frames that a 60 Hz display would have missed: each interval counts as round(interval ÷ 16.7) − 1. */
  dropped: number;
  longTasks: number;
  longTaskMs: number;
  /** Long animation frames, and the part of them that blocked input. */
  loafs: number;
  blockingMs: number;
  scriptMs: number;
  layoutMs: number;
  styleMs: number;
  taskMs: number;
  layouts: number;
  /** From a trace: the main thread's tasks of 8 ms or more (a frame at 120 Hz), of a 60 Hz frame or more, the longest, and all of them. */
  tasks8: number;
  tasks16: number;
  worstTask: number;
  busyMs: number;
  /** The same tasks by the thread's own clock: what the machine's other work does not add to. */
  threadMs: number;
  /** What a person sees, every fourth frame: the share of tiles in the window still without their picture, and of frames with a month not read yet (grey) in the window, in %. */
  blankShare: number;
  greyShare: number;
  /** The work happened: how far the page went, which months it read, the tiles in the document at the end. */
  scrolled: number;
  monthsRead: number;
  tiles: number;
  /** Tiles at the end whose picture is one of the real-sized thumbnails, loaded. */
  real: number;
  /** The heaviest scripts of the long animation frames, by what called them. */
  heaviest: { what: string; ms: number; forcedLayoutMs: number }[];
};

const quantile = (sorted: number[], q: number) => (sorted.length === 0 ? 0 : sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))]!);
const round = (n: number) => Math.round(n * 10) / 10;

/** Waits until the page has asked for nothing for `calm` ms. */
async function quietFor(open: Set<unknown>, calm = 400, most = 30000): Promise<void> {
  const end = Date.now() + most;
  let since = Date.now();
  while (Date.now() < end) {
    if (open.size > 0) since = Date.now();
    else if (Date.now() - since >= calm) return;
    await sleep(25);
  }
}

async function metrics(cdp: CDPSession): Promise<Record<string, number>> {
  const { metrics: list } = (await cdp.send("Performance.getMetrics")) as { metrics: { name: string; value: number }[] };
  return Object.fromEntries(list.map((one) => [one.name, one.value]));
}

/** Starts recording in the page: every animation frame, long tasks and long animation frames with their scripts. */
const record = () =>
  (() => {
    const seen = {
      frames: [] as number[],
      long: [] as number[],
      loaf: [] as { duration: number; blocking: number; scripts: { what: string; ms: number; forced: number }[] }[],
      stop: false,
      startY: window.scrollY,
      samples: 0,
      shown: 0,
      blank: 0,
      grey: 0,
    };
    (window as unknown as { __seen: typeof seen }).__seen = seen;
    const tick = (time: number) => {
      if (seen.stop) return;
      seen.frames.push(time);
      // Every fourth frame: the tiles in the window, how many of them still have no picture, and whether a month
      // not read yet (its grey placeholder) is in the window.
      if (seen.frames.length % 4 === 0) {
        const bottom = window.innerHeight;
        for (const one of Array.from(document.querySelectorAll<HTMLElement>("[data-asset]"))) {
          const rect = one.getBoundingClientRect();
          if (rect.bottom <= 56 || rect.top >= bottom) continue;
          seen.shown++;
          const image = one.querySelector("img");
          if (image !== null && !(image.complete && image.naturalWidth > 0)) seen.blank++;
        }
        seen.samples++;
        for (const one of Array.from(document.querySelectorAll<HTMLElement>('[aria-busy="true"]'))) {
          const rect = one.getBoundingClientRect();
          if (rect.bottom > 56 && rect.top < bottom) {
            seen.grey++;
            break;
          }
        }
      }
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
    new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) seen.long.push(entry.duration);
    }).observe({ type: "longtask" });
    new PerformanceObserver((list) => {
      for (const entry of list.getEntries() as unknown as {
        duration: number;
        blockingDuration: number;
        scripts: { invoker: string; sourceFunctionName: string; sourceCharPosition: number; duration: number; forcedStyleAndLayoutDuration: number }[];
      }[]) {
        seen.loaf.push({
          duration: entry.duration,
          blocking: entry.blockingDuration,
          scripts: entry.scripts.map((one) => ({
            what: `${one.invoker} ${one.sourceFunctionName || "?"}@${one.sourceCharPosition}`,
            ms: one.duration,
            forced: one.forcedStyleAndLayoutDuration,
          })),
        });
      }
    }).observe({ type: "long-animation-frame" });
  })();

/** Moves the page as the condition says, for its time. */
async function perform(page: Page, cdp: CDPSession, condition: Condition): Promise<void> {
  const viewport = page.viewportSize()!;
  const sign = condition.how === "up" ? -1 : 1;
  if (condition.how !== "drag" && !condition.phone) {
    // A wheel of 100 px notches at 60 a second, 6,000 px/s, aimed at the middle of the photos: a quick flick, through months not read yet.
    const started = Date.now();
    for (let i = 0; Date.now() - started < MOVE_MS; i++) {
      await cdp.send("Input.dispatchMouseEvent", { type: "mouseWheel", x: viewport.width / 2, y: viewport.height / 2, deltaX: 0, deltaY: 100 * sign });
      await sleep(Math.max(0, started + ((i + 1) * 1000) / 60 - Date.now()));
    }
    return;
  }
  if (condition.how !== "drag") {
    // Swipes up of 600 px at 6,000 px/s, each let go into a fling, until the time is up.
    const started = Date.now();
    while (Date.now() - started < MOVE_MS) {
      await cdp.send("Input.synthesizeScrollGesture", {
        x: viewport.width / 2,
        y: viewport.height * (sign > 0 ? 0.8 : 0.2),
        yDistance: -600 * sign,
        speed: 6000,
        gestureSourceType: "touch",
        preventFling: false,
      });
      await sleep(100);
    }
    return;
  }
  // The scrubber, from where it is to 60 % of its track, in steps of 33 ms, then let go.
  const slider = page.getByRole("slider", { name: timelineWords.scrubber });
  if (condition.phone) {
    // The tab shows while the page scrolls.
    await page.evaluate(() => window.scrollBy({ top: 40, behavior: "instant" }));
    await sleep(50);
  }
  const box = await slider.boundingBox();
  if (box === null) throw new Error("the scrubber has no box");
  const track = condition.phone
    ? await slider.evaluate((one) => {
        const rect = one.parentElement!.getBoundingClientRect();
        return { top: rect.top, height: rect.height };
      })
    : { top: box.y, height: box.height };
  const x = condition.phone ? box.x + box.width - 20 : box.x + box.width / 2;
  const from = condition.phone ? box.y + box.height / 2 : track.top + 4;
  const to = track.top + track.height * 0.6;
  const steps = Math.round(DRAG_MS / 33);
  const touch = (type: "touchStart" | "touchMove" | "touchEnd", y: number) =>
    cdp.send("Input.dispatchTouchEvent", { type, touchPoints: type === "touchEnd" ? [] : [{ x, y }] });
  if (condition.phone) await touch("touchStart", from);
  else {
    await page.mouse.move(x, from);
    await page.mouse.down();
  }
  const started = Date.now();
  for (let step = 1; step <= steps; step++) {
    const y = from + ((to - from) * step) / steps;
    if (condition.phone) await touch("touchMove", y);
    else await page.mouse.move(x, y);
    await sleep(Math.max(0, started + step * 33 - Date.now()));
  }
  if (condition.phone) await touch("touchEnd", to);
  else await page.mouse.up();
}

/**
 * Thumbnails the size of real ones: the library's made-up photos are 64 px wide, so its own thumbnails cost almost
 * nothing to load and decode. Sixteen JPEGs of 256 × 192 (and 192 × 256), a gradient with grain, as a camera's are.
 */
async function realThumbnails(browser: Browser): Promise<Buffer[]> {
  const page = await browser.newPage();
  try {
    const urls = await page.evaluate(() =>
      Array.from({ length: 16 }, (_, n) => {
        const canvas = document.createElement("canvas");
        canvas.width = n % 2 === 0 ? 256 : 192;
        canvas.height = n % 2 === 0 ? 192 : 256;
        const context = canvas.getContext("2d")!;
        const image = context.createImageData(canvas.width, canvas.height);
        let seed = n * 7919 + 1;
        for (let i = 0; i < image.data.length; i += 4) {
          seed = (seed * 1103515245 + 12345) & 0x7fffffff;
          const x = (i / 4) % canvas.width;
          const y = Math.floor(i / 4 / canvas.width);
          const grain = (seed % 48) - 24;
          image.data[i] = (x + n * 16 + grain) & 255;
          image.data[i + 1] = (y * 1.5 + grain) & 255;
          image.data[i + 2] = (((x * y) >> 6) + n * 32 + grain) & 255;
          image.data[i + 3] = 255;
        }
        context.putImageData(image, 0, 0);
        return canvas.toDataURL("image/jpeg", 0.8);
      }),
    );
    return urls.map((url) => Buffer.from(url.slice(url.indexOf(",") + 1), "base64"));
  } finally {
    await page.close();
  }
}

async function once(browser: Browser, origin: string, condition: Condition, side: string, run: number, thumbs: Buffer[], deep: string, profile?: string): Promise<Run> {
  const context = await browser.newContext(condition.phone ? PHONE : DESKTOP);
  // Only while measuring: the page is opened and settles at full speed.
  let late = 0;
  await context.route(/\/t\/[^/]+\/256/, async (route) => {
    const id = new URL(route.request().url()).pathname.split("/")[2] ?? "";
    let hash = 0;
    for (const char of id) hash = (hash * 31 + char.charCodeAt(0)) >>> 0;
    if (late > 0) await sleep(late);
    await route.fulfill({ status: 200, contentType: "image/jpeg", headers: { "cache-control": "private, max-age=31536000, immutable" }, body: thumbs[hash % thumbs.length]! });
  });
  if (condition.latency > 0) {
    await context.route(/\/months\/\d{4}-\d{2}/, async (route) => {
      const answer = await route.fetch();
      if (late > 0) await sleep(late);
      await route.fulfill({ response: answer });
    });
  }
  const page = await context.newPage();
  const open = new Set<unknown>();
  const months = new Set<string>();
  page.on("request", (request) => {
    open.add(request);
    const month = new URL(request.url()).pathname.match(/\/months\/(\d{4}-\d{2})$/)?.[1];
    if (month !== undefined) months.add(month);
  });
  page.on("requestfinished", (request) => open.delete(request));
  page.on("requestfailed", (request) => open.delete(request));
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const cdp = await context.newCDPSession(page);
  try {
    await page.goto(`${origin}/photos/${SLUG}${condition.how === "up" ? `?month=${deep}` : ""}`);
    await page.locator("[data-asset]").first().waitFor({ timeout: 30000 });
    await quietFor(open);
    await sleep(300);
    months.clear();
    late = condition.latency;
    const build = await page.evaluate(() => document.querySelector<HTMLScriptElement>("script[type=module]")?.src.split("/").at(-1) ?? "");
    await cdp.send("Performance.enable", { timeDomain: "timeTicks" });
    if (condition.throttle !== 1) await cdp.send("Emulation.setCPUThrottlingRate", { rate: condition.throttle });
    if (profile !== undefined) {
      await cdp.send("Profiler.enable");
      await cdp.send("Profiler.setSamplingInterval", { interval: 200 });
      await cdp.send("Profiler.start");
    }
    const load = execFileSync("sysctl", ["-n", "vm.loadavg"], { encoding: "utf8" }).trim();
    const before = await metrics(cdp);
    if (profile === undefined) await browser.startTracing(page, { categories: ["toplevel", "disabled-by-default-devtools.timeline"] });
    await page.evaluate(record);
    await perform(page, cdp, condition);
    await sleep(AFTER_MS);
    const seen = await page.evaluate(() => {
      const found = (
        window as unknown as {
          __seen: {
            frames: number[];
            long: number[];
            loaf: { duration: number; blocking: number; scripts: { what: string; ms: number; forced: number }[] }[];
            stop: boolean;
            startY: number;
            samples: number;
            shown: number;
            blank: number;
            grey: number;
          };
        }
      ).__seen;
      found.stop = true;
      const images = Array.from(document.querySelectorAll<HTMLImageElement>("[data-asset] img"));
      return { ...found, endY: window.scrollY, tiles: document.querySelectorAll("[data-asset]").length, real: images.filter((one) => one.complete && one.naturalWidth >= 192).length };
    });
    const after = await metrics(cdp);
    const traced = profile === undefined ? mainTasks(await browser.stopTracing()) : [];
    const tasks = traced.map((one) => one.wall);
    if (profile !== undefined) {
      const { profile: taken } = (await cdp.send("Profiler.stop")) as { profile: unknown };
      mkdirSync(profile, { recursive: true });
      writeFileSync(join(profile, `${condition.name}-${side}.cpuprofile`), JSON.stringify(taken));
    }
    if (errors.length > 0) throw new Error(`the page went wrong: ${errors.join("; ")}`);
    const gaps = seen.frames.slice(1).map((time, index) => time - seen.frames[index]!);
    const sorted = [...gaps].sort((a, b) => a - b);
    const delta = (name: string) => ((after[name] ?? 0) - (before[name] ?? 0)) * 1000;
    const heaviest = new Map<string, { ms: number; forced: number }>();
    for (const frame of seen.loaf) {
      for (const script of frame.scripts) {
        const was = heaviest.get(script.what) ?? { ms: 0, forced: 0 };
        heaviest.set(script.what, { ms: was.ms + script.ms, forced: was.forced + script.forced });
      }
    }
    return {
      condition: condition.name,
      side,
      build,
      run,
      load,
      frames: gaps.length,
      p50: round(quantile(sorted, 0.5)),
      p95: round(quantile(sorted, 0.95)),
      p99: round(quantile(sorted, 0.99)),
      worst: round(sorted.at(-1) ?? 0),
      dropped: gaps.reduce((sum, gap) => sum + Math.max(0, Math.round(gap / FRAME) - 1), 0),
      longTasks: seen.long.length,
      longTaskMs: round(seen.long.reduce((sum, one) => sum + one, 0)),
      loafs: seen.loaf.length,
      blockingMs: round(seen.loaf.reduce((sum, one) => sum + one.blocking, 0)),
      scriptMs: round(delta("ScriptDuration")),
      layoutMs: round(delta("LayoutDuration")),
      styleMs: round(delta("RecalcStyleDuration")),
      taskMs: round(delta("TaskDuration")),
      layouts: (after["LayoutCount"] ?? 0) - (before["LayoutCount"] ?? 0),
      tasks8: tasks.filter((one) => one >= 8).length,
      tasks16: tasks.filter((one) => one >= FRAME).length,
      worstTask: round(Math.max(0, ...tasks)),
      busyMs: round(tasks.reduce((sum, one) => sum + one, 0)),
      threadMs: round(traced.reduce((sum, one) => sum + one.thread, 0)),
      blankShare: seen.shown === 0 ? 0 : round((seen.blank / seen.shown) * 100),
      greyShare: seen.samples === 0 ? 0 : round((seen.grey / seen.samples) * 100),
      scrolled: Math.round(seen.endY - seen.startY),
      monthsRead: months.size,
      tiles: seen.tiles,
      real: seen.real,
      heaviest: [...heaviest]
        .sort((a, b) => b[1].ms - a[1].ms)
        .slice(0, 4)
        .map(([what, one]) => ({ what, ms: round(one.ms), forcedLayoutMs: round(one.forced) })),
    };
  } finally {
    await context.close();
  }
}

type TraceEvent = { name: string; ph: string; pid: number; tid: number; dur?: number; tdur?: number; args?: { name?: string } };

/** The durations in ms of the tasks of the busiest renderer main thread in a trace, by the wall clock and by the thread's own clock. */
function mainTasks(trace: Buffer): { wall: number; thread: number }[] {
  const events = (JSON.parse(trace.toString("utf8")) as { traceEvents: TraceEvent[] }).traceEvents;
  const mains = new Set(events.filter((one) => one.ph === "M" && one.name === "thread_name" && one.args?.name === "CrRendererMain").map((one) => `${one.pid}:${one.tid}`));
  const byThread = new Map<string, { wall: number; thread: number }[]>();
  for (const one of events) {
    const thread = `${one.pid}:${one.tid}`;
    if (one.name !== "RunTask" || one.ph !== "X" || one.dur === undefined || !mains.has(thread)) continue;
    byThread.set(thread, [...(byThread.get(thread) ?? []), { wall: one.dur / 1000, thread: (one.tdur ?? one.dur) / 1000 }]);
  }
  const sum = (list: { wall: number }[]) => list.reduce((total, one) => total + one.wall, 0);
  return [...byThread.values()].sort((a, b) => sum(b) - sum(a))[0] ?? [];
}

/** The functions with the most self time in a profile, with their share of all samples. */
function heaviestIn(profile: { nodes: { id: number; callFrame: { functionName: string; url: string; lineNumber: number; columnNumber: number } }[]; samples: number[] }): string[] {
  const byId = new Map(profile.nodes.map((node) => [node.id, node]));
  const self = new Map<string, number>();
  for (const sample of profile.samples) {
    const frame = byId.get(sample)?.callFrame;
    if (frame === undefined) continue;
    const key = `${frame.functionName || "(anonymous)"} ${basename(frame.url)}:${frame.lineNumber + 1}:${frame.columnNumber + 1}`;
    self.set(key, (self.get(key) ?? 0) + 1);
  }
  const total = profile.samples.length;
  return [...self]
    .sort((a, b) => b[1] - a[1])
    .slice(0, 15)
    .map(([key, count]) => `${((count / total) * 100).toFixed(1).padStart(5)} %  ${key}`);
}

function summary(runs: Run[]): void {
  const keys = ["p99", "worst", "dropped", "tasks8", "tasks16", "worstTask", "busyMs", "threadMs", "scriptMs", "layoutMs", "styleMs", "blankShare", "greyShare", "scrolled"] as const;
  const groups = new Map<string, Run[]>();
  for (const one of runs) {
    const key = `${one.condition}  ${one.side}`;
    groups.set(key, [...(groups.get(key) ?? []), one]);
  }
  for (const [key, list] of groups) {
    const parts = keys.map((name) => {
      const values = list.map((one) => one[name]).sort((a, b) => a - b);
      return `${name} ${values[Math.floor((values.length - 1) / 2)]} [${values[0]}–${values.at(-1)}]`;
    });
    console.log(`${key}  (${list.length} runs)  ${parts.join("  ")}`);
  }
}

async function main(): Promise<void> {
  const options = parse(process.argv.slice(2));
  if (!existsSync(options.data)) {
    const count = Number(process.env["FOTELA_WALK_LARGE"] ?? 100000);
    mkdirSync(options.data, { recursive: true });
    const made = makeLarge(options.data, options.bins[0]!, count);
    console.error(`made a library of ${count} photos: --data ${made}`);
    options.data = made;
  }
  const conditions = CONDITIONS.filter((one) => options.only === undefined || one.name.includes(options.only));
  let deep = "";
  const browser = await chromium.launch({ channel: "chrome", headless: true });
  const runs: Run[] = [];
  try {
    const thumbs = await realThumbnails(browser);
    console.error(`thumbnails of ${thumbs.map((one) => Math.round(one.length / 1024)).join(", ")} KB`);
    const rounds = options.profile === undefined ? options.runs : 1;
    for (let run = 0; run < rounds; run++) {
      for (const [index, bin] of options.bins.entries()) {
        const side = `${String.fromCharCode(65 + index)}:${basename(bin)}`;
        const server = await start(options.data, bin);
        try {
          if (deep === "") {
            const list = ((await (await fetch(`${server.url}/api/v1/libraries/${SLUG}/months`)).json()) as { months: { month: string }[] }).months;
            deep = list[Math.floor(list.length * 0.4)]!.month;
            console.error(`scrolling up from ${deep}, ${Math.floor(list.length * 0.4)} months down of ${list.length}`);
          }
          for (const condition of conditions) {
            const found = await once(browser, server.url, condition, side, run, thumbs, deep, options.profile);
            if (options.profile !== undefined) {
              const file = join(options.profile, `${condition.name}-${side}.cpuprofile`);
              const profile = JSON.parse(readFileSync(file, "utf8")) as Parameters<typeof heaviestIn>[0];
              console.log(`${condition.name} ${side}\n  ${heaviestIn(profile).join("\n  ")}`);
              continue;
            }
            runs.push(found);
            console.log(JSON.stringify(found));
          }
        } finally {
          await server.stop();
        }
      }
    }
  } finally {
    await browser.close();
  }
  if (runs.length > 0) summary(runs);
}

main().catch((error: unknown) => {
  console.error(`FAILED  ${error instanceof Error ? (error.stack ?? error.message) : String(error)}`);
  process.exit(1);
});
