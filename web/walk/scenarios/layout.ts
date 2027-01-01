// Every screen in the made-up language and in English, at three widths, in both themes: nothing cut off, nothing over anything
// else, readable, reachable without a pointer, big enough to press.
import type { Opened, RecordingPage } from "../browser.ts";
import type { Report } from "../report.ts";
import { browse, type Ctx, pageOf, quiet, scenarios, serve, succeeded, ulid, until, withSessionOf } from "../walks.ts";
import { annaOf, lookedData } from "./duplicates.ts";
import { routeTo, SCREEN_COUNT, visitScreens, type Visit, type Walked } from "./language.ts";

const SIZES = [
  { width: 375, height: 812 },
  { width: 820, height: 1180 },
  { width: 1440, height: 900 },
] as const;
const THEMES = ["light", "dark"] as const;

type Inspection = {
  cut: string[];
  overlap: string[];
  contrast: string[];
  targets: string[];
  side: { width: number; unnamed: string[]; show: boolean; toolbar: boolean };
  tile: { bottom: number; top: number } | null;
  height: number;
  background: string;
  dark: boolean;
  texts: number;
  pressed: number;
};

/**
 * In the page: everything that is measured. It is one function because it is sent to the browser as text: it can use nothing
 * outside itself.
 */
function inspect(arg: { width: number }): Inspection {
  const INTERACTIVE = 'a[href], button, input:not([type="hidden"]), select, textarea, summary, [role="button"], [role="link"], [tabindex]:not([tabindex="-1"])';
  const modal = document.querySelector("dialog:modal");
  const shown = (element: Element) => element.checkVisibility({ visibilityProperty: true });
  // With a modal window open only it can be reached. An open photo beside the sidebar is not one: the page behind it is inert.
  const scoped = (element: Element) => (modal !== null ? modal.contains(element) : element.closest("[inert]") === null);
  const describe = (element: Element) => {
    if (element.hasAttribute("data-asset")) return "a tile";
    const text = (element.getAttribute("aria-label") ?? element.textContent ?? "").trim().replace(/\s+/g, " ").slice(0, 40);
    return `<${element.tagName.toLowerCase()}>${text === "" ? "" : ` “${text}”`}`;
  };
  // Text drawn in a box of 1 px or less is the visually hidden kind (the skip link before it is focused, a label for a screen reader).
  const drawn = (rect: DOMRect) => rect.width > 2 && rect.height > 2;
  const scrollsOnPurpose = (element: Element) => {
    for (let one: Element | null = element; one !== null && one !== document.body; one = one.parentElement) {
      const overflow = getComputedStyle(one).overflowX;
      if (overflow === "auto" || overflow === "scroll") return true;
    }
    return false;
  };
  // One line that may end in an ellipsis: a name in the sidebar or a title, whose tooltip says the whole of it; or a line of
  // the toolbar, or of the open photo's, as long as it has the room.
  const cutOnPurpose = (element: Element) => {
    const line = element.closest(".truncate, [class*=':truncate']");
    if (line === null) return false;
    return line.closest("[title]") !== null || (line.closest("[data-toolbar], dialog > header") !== null && line.scrollWidth <= line.clientWidth + 1);
  };
  const ownText = (element: Element) => Array.from(element.childNodes).some((node) => node.nodeType === Node.TEXT_NODE && /\S/.test(node.textContent ?? ""));

  // ---- nothing is cut off
  const cut: string[] = [];
  const root = document.documentElement;
  if (root.scrollWidth > root.clientWidth + 1) cut.push(`the document scrolls sideways (${root.scrollWidth} px of content in ${root.clientWidth})`);
  for (const element of Array.from(document.body.querySelectorAll("*"))) {
    if (!shown(element) || !ownText(element) || !drawn(element.getBoundingClientRect()) || cutOnPurpose(element)) continue;
    const style = getComputedStyle(element);
    if (style.textOverflow === "ellipsis") cut.push(`${describe(element)} ends in an ellipsis`);
    // An inline box has no width of its own to compare with.
    if (style.display !== "inline" && element.scrollWidth > element.clientWidth + 1 && !scrollsOnPurpose(element)) {
      cut.push(`${describe(element)} has ${element.scrollWidth} px of content in ${element.clientWidth}`);
    }
  }
  const words = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let node = words.nextNode(); node !== null; node = words.nextNode()) {
    const parent = node.parentElement;
    if (parent === null || !/\S/.test(node.textContent ?? "") || !shown(parent) || !drawn(parent.getBoundingClientRect())) continue;
    const range = document.createRange();
    range.selectNodeContents(node);
    const text = range.getBoundingClientRect();
    if (text.width <= 0 || cutOnPurpose(parent)) continue;
    if (!scrollsOnPurpose(parent) && (text.right > window.innerWidth + 1 || text.left < -1)) cut.push(`${describe(parent)} is drawn outside the window`);
    for (let one: Element | null = parent; one !== null && one !== document.body && one !== root; one = one.parentElement) {
      const style = getComputedStyle(one);
      if (style.overflowX === "auto" || style.overflowX === "scroll" || style.overflowY === "auto" || style.overflowY === "scroll") break;
      const clipsX = style.overflowX === "hidden" || style.overflowX === "clip";
      const clipsY = style.overflowY === "hidden" || style.overflowY === "clip";
      if (!clipsX && !clipsY) continue;
      const box = one.getBoundingClientRect();
      // Clipped to a box of 1 px: the text is visually hidden on purpose (a day's heading in the dated timeline, a `<time>` in it).
      if (!drawn(box)) break;
      if ((clipsX && (text.right > box.right + 1 || text.left < box.left - 1)) || (clipsY && (text.bottom > box.bottom + 1 || text.top < box.top - 1))) {
        cut.push(`${describe(parent)} is cut off by ${describe(one)}`);
        break;
      }
    }
  }

  // ---- what can be pressed
  const pressable = Array.from(document.querySelectorAll(INTERACTIVE)).filter((element) => shown(element) && scoped(element) && drawn(element.getBoundingClientRect()));

  // ---- nothing overlaps
  // The layers are the page, and each bar that stays (fixed or sticky): the page's tiles go under the bars by design.
  const layerOf = (element: Element) => {
    for (let one: Element | null = element; one !== null; one = one.parentElement) {
      const position = getComputedStyle(one).position;
      if (position === "fixed" || position === "sticky") return one;
    }
    return null;
  };
  // The previous and next buttons float over the stage in a box that lets pointers through: that is their place (listed in the brief).
  const floats = (element: Element) => element.parentElement !== null && getComputedStyle(element.parentElement).pointerEvents === "none";
  // A writer's tile has its selection check drawn over its corner (web-organise): the link and the check are siblings in the tile's box.
  const ownCheck = (one: Element, other: Element) =>
    one.parentElement !== null && one.parentElement === other.parentElement && (one.hasAttribute("data-asset") || other.hasAttribute("data-asset"));
  // What of an element can be seen: its box cut to every box above it that clips or scrolls. A control scrolled out of a
  // scrolling box (the information card's body, after Tab went through it) is under nothing: it is not drawn there.
  const seenBox = (element: Element): { left: number; top: number; right: number; bottom: number } => {
    const box = element.getBoundingClientRect();
    let { left, top, right, bottom } = box;
    for (let one = element.parentElement; one !== null && one !== document.body; one = one.parentElement) {
      const style = getComputedStyle(one);
      if (style.overflowX === "visible" && style.overflowY === "visible") continue;
      const clip = one.getBoundingClientRect();
      if (style.overflowX !== "visible") [left, right] = [Math.max(left, clip.left), Math.min(right, clip.right)];
      if (style.overflowY !== "visible") [top, bottom] = [Math.max(top, clip.top), Math.min(bottom, clip.bottom)];
    }
    return { left, top, right, bottom };
  };
  const overlap: string[] = [];
  for (let a = 0; a < pressable.length; a++) {
    for (let b = a + 1; b < pressable.length; b++) {
      const one = pressable[a];
      const other = pressable[b];
      if (one === undefined || other === undefined || one.contains(other) || other.contains(one)) continue;
      if (layerOf(one) !== layerOf(other) || floats(one) || floats(other) || ownCheck(one, other)) continue;
      const x = seenBox(one);
      const y = seenBox(other);
      if (Math.min(x.right, y.right) - Math.max(x.left, y.left) > 1 && Math.min(x.bottom, y.bottom) - Math.max(x.top, y.top) > 1) {
        overlap.push(`${describe(one)} and ${describe(other)}`);
      }
    }
  }

  // ---- reading
  const paint = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
  const parse = (css: string): [number, number, number, number] => {
    const match = /^rgba?\(([^)]+)\)$/.exec(css.trim());
    if (match !== null) {
      const part = (match[1] ?? "").split(/[\s,/]+/).filter(Boolean).map(Number);
      return [part[0] ?? 0, part[1] ?? 0, part[2] ?? 0, part[3] ?? 1];
    }
    // Another notation (oklch, color()): the browser's own canvas turns it into pixels.
    if (paint === null) return [0, 0, 0, 1];
    paint.clearRect(0, 0, 1, 1);
    paint.fillStyle = "#000";
    paint.fillStyle = css;
    paint.fillRect(0, 0, 1, 1);
    const pixel = paint.getImageData(0, 0, 1, 1).data;
    return [pixel[0] ?? 0, pixel[1] ?? 0, pixel[2] ?? 0, (pixel[3] ?? 255) / 255];
  };
  const probe = document.createElement("div");
  probe.style.backgroundColor = "Canvas";
  document.body.append(probe);
  const canvas = parse(getComputedStyle(probe).backgroundColor);
  probe.remove();
  /** The colour under an element's text, from the backgrounds up its ancestors; null when there is a picture or gradient. */
  const backdrop = (element: Element): [number, number, number] | null => {
    const layers: [number, number, number, number][] = [];
    let base: [number, number, number] = [canvas[0], canvas[1], canvas[2]];
    for (let one: Element | null = element; one !== null; one = one.parentElement) {
      const style = getComputedStyle(one);
      if (style.backgroundImage !== "none") return null;
      const colour = parse(style.backgroundColor);
      if (colour[3] > 0) layers.push(colour);
      if (colour[3] >= 1) {
        base = [colour[0], colour[1], colour[2]];
        layers.pop();
        break;
      }
    }
    for (const layer of layers.reverse()) {
      base = [0, 1, 2].map((index) => (layer[index] ?? 0) * layer[3] + (base[index] ?? 0) * (1 - layer[3])) as [number, number, number];
    }
    return base;
  };
  const luminance = (colour: number[]) => {
    const [r = 0, g = 0, b = 0] = colour.map((value) => {
      const unit = value / 255;
      return unit <= 0.03928 ? unit / 12.92 : ((unit + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const opacityOf = (element: Element) => {
    let opacity = 1;
    for (let one: Element | null = element; one !== null; one = one.parentElement) opacity *= Number(getComputedStyle(one).opacity);
    return opacity;
  };
  const contrast: string[] = [];
  const measured = new Set<Element>();
  const measure = (element: Element, text: string, colour: string) => {
    if (measured.has(element) && colour === "") return;
    measured.add(element);
    // A disabled control is exempt from the rule.
    if (element.closest(":disabled") !== null || element.closest("label")?.control?.matches(":disabled") === true) return;
    const back = backdrop(element);
    if (back === null) return;
    const front = parse(colour === "" ? getComputedStyle(element).color : colour);
    const opacity = opacityOf(element);
    // Not seen until the pointer comes near (the years beside the photos): there is nothing to read.
    if (opacity === 0) return;
    const alpha = front[3] * opacity;
    const mixed = [0, 1, 2].map((index) => (front[index] ?? 0) * alpha + (back[index] ?? 0) * (1 - alpha));
    const [light, dark] = [luminance(mixed), luminance(back)].sort((a, b) => b - a);
    const ratio = ((light ?? 0) + 0.05) / ((dark ?? 0) + 0.05);
    const need = Number.parseFloat(getComputedStyle(element).fontSize) >= 18 ? 3 : 4.5;
    if (ratio < need) contrast.push(`“${text.trim().replace(/\s+/g, " ").slice(0, 40)}” in ${describe(element)}: ${ratio.toFixed(2)} to 1, needs ${need}`);
  };
  const reading = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let node = reading.nextNode(); node !== null; node = reading.nextNode()) {
    const parent = node.parentElement;
    const text = node.textContent ?? "";
    if (parent === null || !/\S/.test(text) || ["SCRIPT", "STYLE", "NOSCRIPT", "TEMPLATE", "OPTION"].includes(parent.tagName)) continue;
    if (!shown(parent) || !scoped(parent) || !drawn(parent.getBoundingClientRect())) continue;
    measure(parent, text, "");
  }
  for (const field of Array.from(document.querySelectorAll<HTMLInputElement>("input:not([type=hidden]), textarea, select"))) {
    if (!shown(field) || !scoped(field) || !drawn(field.getBoundingClientRect())) continue;
    measure(field, field.value || field.getAttribute("aria-label") || "field", "");
    if (field.getAttribute("placeholder") && !field.value) measure(field, field.getAttribute("placeholder") ?? "", getComputedStyle(field, "::placeholder").color);
  }

  // ---- the size of what is pressed
  const targets: string[] = [];
  if (arg.width <= 400) {
    for (const element of pressable) {
      // A box that is a link in a sentence is as high as the line; a checkbox or a radio button is pressed through its label.
      const parent = element.parentElement;
      if (element.tagName === "A" && getComputedStyle(element).display === "inline" && parent !== null && ownText(parent)) continue;
      const box = element instanceof HTMLInputElement && ["checkbox", "radio"].includes(element.type) && element.labels?.[0] ? element.labels[0] : element;
      const height = box.getBoundingClientRect().height;
      if (height < 43.9) targets.push(`${describe(element)} is ${Math.round(height * 10) / 10} px high`);
    }
    // iOS zooms the page in on a field whose text is smaller than this, and leaves it so.
    for (const field of Array.from(document.querySelectorAll("input:not([type=checkbox]):not([type=radio]), select, textarea"))) {
      const text = parseFloat(getComputedStyle(field).fontSize);
      if (shown(field) && text < 16) targets.push(`${describe(field)} has text of ${text} px`);
    }
  }

  // ---- the sidebar
  const aside = Array.from(document.querySelectorAll("[data-sidebar]")).find(shown);
  const unnamed: string[] = [];
  if (aside !== undefined) {
    for (const control of Array.from(aside.querySelectorAll("a[href], button"))) {
      if (!shown(control)) continue;
      const name = control.getAttribute("aria-label") || (control as HTMLElement).innerText.trim() || control.getAttribute("title") || "";
      if (name === "") unnamed.push(describe(control));
    }
  }
  const first = document.querySelector("[data-asset]");
  const firstBox = first === null || !shown(first) || modal !== null ? null : first.getBoundingClientRect();
  return {
    cut,
    overlap,
    contrast,
    targets,
    side: {
      width: aside?.getBoundingClientRect().width ?? 0,
      unnamed,
      show: Array.from(document.querySelectorAll("[data-toolbar] [data-show-sidebar]")).some(shown),
      toolbar: document.querySelector("[data-toolbar]") !== null,
    },
    tile: firstBox === null ? null : { top: firstBox.top, bottom: firstBox.bottom },
    height: window.innerHeight,
    background: getComputedStyle(document.body.parentElement ?? document.body).backgroundColor,
    dark: matchMedia("(prefers-color-scheme: dark)").matches,
    texts: measured.size,
    pressed: pressable.length,
  };
}

// ---- Tab

type Stop = { i: number; name: string; body: boolean; video: boolean; tile: boolean; shown: boolean };

type Walking = { list: Element[]; before: string[]; tiles: number[] };

/** In the page: the elements Tab can reach, with how each looks unfocused; and the focus put at the start. */
function prepareTab(): { count: number; modal: boolean } {
  const INTERACTIVE = 'a[href], button, input:not([type="hidden"]), select, textarea, summary, [tabindex]:not([tabindex="-1"])';
  const modal = document.querySelector("dialog:modal");
  const look = (element: Element) => {
    const style = getComputedStyle(element);
    return [style.outlineStyle, style.outlineWidth, style.boxShadow, style.backgroundColor, style.borderTopColor, style.textDecorationLine, style.color, style.opacity].join("|");
  };
  // A group of radio buttons is one stop for Tab, at the one chosen; the arrow keys go between them.
  const arrowed = (element: Element) =>
    element instanceof HTMLInputElement &&
    element.type === "radio" &&
    !element.checked &&
    (element.form ?? document).querySelector(`input[type="radio"][name="${CSS.escape(element.name)}"]:checked`) !== null;
  const list = Array.from(document.querySelectorAll(INTERACTIVE)).filter(
    (element) =>
      element.checkVisibility({ visibilityProperty: true }) &&
      (modal !== null ? modal.contains(element) : element.closest("[inert]") === null) &&
      (element as HTMLElement).tabIndex >= 0 &&
      !(element as HTMLInputElement).disabled &&
      !arrowed(element),
  );
  const walking: Walking = { list, before: list.map(look), tiles: list.flatMap((element, index) => (element.hasAttribute("data-asset") ? [index] : [])) };
  (window as unknown as { __walk: Walking & { look: typeof look } }).__walk = { ...walking, look };
  // The focus starts from the top of the screen (or of the window): a node that is put there, given the focus and taken away
  // again leaves the browser's starting point for Tab where it stood.
  const marker = document.createElement("span");
  marker.tabIndex = -1;
  (modal ?? document.body).prepend(marker);
  marker.focus({ preventScroll: true });
  marker.remove();
  return { count: list.length, modal: modal !== null };
}

/** In the page: where the focus is, and whether it shows. */
function whereIsFocus(): Stop & { outline: boolean; changed: boolean } {
  const walk = (window as unknown as { __walk: Walking & { look: (element: Element) => string } }).__walk;
  const active = document.activeElement;
  // The window itself is where the focus comes round to, after its last control.
  const body = active === null || active === document.body || active === document.documentElement || active.tagName === "DIALOG";
  const i = active === null ? -1 : walk.list.indexOf(active);
  // A field in a capsule shows its focus on the capsule, its label; a switch on its track, which stands after it.
  const shows = (element: Element | null | undefined) => element != null && getComputedStyle(element).outlineStyle !== "none" && Number.parseFloat(getComputedStyle(element).outlineWidth) > 0;
  const text = active === null ? "" : (active.getAttribute("aria-label") ?? active.textContent ?? "").trim().replace(/\s+/g, " ").slice(0, 40);
  return {
    i,
    name: active === null ? "nothing" : `<${active.tagName.toLowerCase()}>${text === "" ? "" : ` “${text}”`}`,
    body,
    video: active?.tagName === "VIDEO",
    tile: active?.hasAttribute("data-asset") === true,
    shown: true,
    outline:
      shows(active) ||
      (active instanceof HTMLInputElement && shows(active.closest("label"))) ||
      (active?.getAttribute("role") === "switch" && shows(active.nextElementSibling)),
    changed: active !== null && i >= 0 && walk.look(active) !== walk.before[i],
  };
}

/** Goes through the screen with Tab alone; what was wrong, as lines. */
async function tabThrough(page: RecordingPage): Promise<string[]> {
  const problems: string[] = [];
  const start = await page.evaluate(prepareTab);
  // A video's controls and a date field hold the focus for several presses; the tiles are jumped, below.
  const cap = start.count + 40;
  const seen = new Set<number>();
  let last = -1;
  let tiles = 0;
  let wrapped = 0;
  for (let press = 0; press < cap; press++) {
    await page.keyboard.press("Tab");
    const stop = await page.evaluate(whereIsFocus);
    // Once off the page's controls (the browser's own, after the last one) is the end; the next press would begin again.
    if (stop.body && ++wrapped > 1) break;
    if (stop.body) continue;
    if (stop.video) continue;
    if (stop.i < 0) {
      problems.push(`Tab reached ${stop.name}, which is not among the controls of the screen`);
      continue;
    }
    // A date field keeps the focus through its day, month and year.
    if (stop.i === last) continue;
    if (seen.has(stop.i)) break;
    seen.add(stop.i);
    if (stop.i < last) problems.push(`${stop.name} comes after a control that is later in the document`);
    last = stop.i;
    if (!stop.outline && !stop.changed) problems.push(`${stop.name} shows no sign that it has the focus`);
    if (stop.tile && ++tiles === 3) {
      // A timeline has hundreds of tiles in a row. The first three are reached by Tab; the focus is then put on the last
      // one (a script, not Tab), so that what comes after the list is still reached by Tab.
      const end = await page.evaluate(() => {
        const walk = (window as unknown as { __walk: Walking }).__walk;
        const index = walk.tiles.at(-1) ?? -1;
        (walk.list[index] as HTMLElement | undefined)?.focus();
        return { index, tiles: walk.tiles };
      });
      for (const index of end.tiles) seen.add(index);
      last = end.index;
    }
  }
  const missed = await page.evaluate(() => {
    const walk = (window as unknown as { __walk: Walking }).__walk;
    return walk.list.map((element, index) => ({ index, text: (element.getAttribute("aria-label") ?? element.textContent ?? "").trim().replace(/\s+/g, " ").slice(0, 40), tag: element.tagName.toLowerCase() }));
  });
  const left = missed.filter((one) => !seen.has(one.index));
  if (left.length > 0) problems.push(`Tab did not reach ${left.length} of ${missed.length}: ${left.map((one) => `<${one.tag}> “${one.text}”`).join(", ")}`);
  return problems;
}

// ---- the pages of duplicates, which need a library with copies in it

type Own = { name: string; open(page: RecordingPage, origin: string): Promise<void> };

const OWN: Own[] = [
  {
    name: "the Duplicates page",
    async open(page, origin) {
      await page.goto(`${origin}/duplicates/family`);
      await page.locator("main section[data-group]").first().waitFor();
    },
  },
  {
    name: "the Duplicates page, the dialog of many groups",
    async open(page, origin) {
      await page.goto(`${origin}/duplicates/family`);
      // The first button of the bar of many, by its place under the toolbar: its words are in either language.
      await page.locator("main .sticky.top-13 button").first().click();
      // What was read of the groups is drawn: the merge switch.
      await page.locator('dialog[open] input[role="switch"]').waitFor();
    },
  },
  {
    name: "the kept groups",
    async open(page, origin) {
      await page.goto(`${origin}/duplicates/family/kept`);
      await page.locator("main li img").first().waitFor();
    },
  },
];

/** Opens each of `OWN` in each language, on a library with copies and one group kept whole, and calls what `visitScreens` calls. */
async function visitDuplicates(ctx: Ctx, browser: Opened, each: (visit: Visit) => Promise<void>, finish: (visit: Visit) => Promise<void>): Promise<string[]> {
  const unopened: string[] = [];
  const server = await serve(ctx, await lookedData(ctx));
  try {
    const anna = await annaOf(server.url);
    const groups = async () =>
      succeeded(await anna.get("/api/v1/libraries/family/similar"), "similar groups") as { total: number; groups: { decided: number; photos: { asset_id: string; name: string }[] }[] };
    const harbour = await until(
      "the groups",
      async () => {
        const now = await groups();
        return now.total === 6 ? now.groups.find((group) => group.photos.some((photo) => photo.name === "harbour.jpg")) : undefined;
      },
      60000,
    );
    const keep = harbour.photos.map((photo) => photo.asset_id);
    succeeded(await anna.post("/api/v1/libraries/family/similar/keep", { groups: [{ op_id: ulid(), keep, trash: [], merge: false, decided: harbour.decided }] }), "keep a group");
    for (const pseudo of [true, false]) {
      const page = await pageOf(browser, server.url, `duplicates, ${pseudo ? "made-up" : "English"}`, { viewport: { width: 1440, height: 900 } });
      await withSessionOf(page, server.url, anna);
      await routeTo(page, server.url, { pseudo });
      for (const screen of OWN) {
        try {
          await page.setViewportSize({ width: 1440, height: 900 });
          await screen.open(page, server.url);
          await quiet(page);
          const lang = await page.evaluate(() => document.documentElement.lang);
          if (pseudo ? lang !== "de-DE" : !lang.startsWith("en")) throw new Error(`the page says its language is "${lang}"`);
          const visit = { screen: screen.name, pseudo, page };
          await each(visit);
          await page.setViewportSize({ width: 1440, height: 900 });
          await screen.open(page, server.url);
          await quiet(page);
          await finish(visit);
        } catch (error) {
          unopened.push(`${pseudo ? "made-up" : "English"}: ${screen.name}: ${(error instanceof Error ? error.message : String(error)).split("\n")[0]}`);
        }
      }
      await page.context().close();
    }
  } finally {
    await server.stop();
  }
  return unopened;
}

// ---- the walk

type Kind = "cut off" | "overlap" | "contrast" | "tablet" | "keys" | "targets";

const KINDS: Kind[] = ["cut off", "overlap", "contrast", "tablet", "keys", "targets"];

/** Lets the page lay itself out again after the window or the theme changed. */
async function settle(page: RecordingPage): Promise<void> {
  await page.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));
  await quiet(page);
}

export async function layout(report: Report, ctx: Ctx): Promise<void> {
  const browser = await browse(ctx);
  try {
    const found = new Map<Kind, Map<string, Set<string>>>(KINDS.map((kind) => [kind, new Map()]));
    const add = (kind: Kind, what: string, where: string) => {
      const list = found.get(kind) ?? new Map<string, Set<string>>();
      const places = list.get(what) ?? new Set<string>();
      places.add(where);
      list.set(what, places);
      found.set(kind, list);
    };
    const backgrounds = new Map<string, Set<string>>();
    let walked: Walked = { visits: 0, expected: 0, unopened: [] };
    let combinations = 0;
    let sides = 0;
    let folds = 0;
    let texts = 0;
    let pressed = 0;
    const where = (visit: Visit, width: number, theme: string) => `${visit.pseudo ? "made-up" : "English"} · ${visit.screen} · ${width} px · ${theme}`;
    const everyCombination = async (visit: Visit) => {
      const { page } = visit;
      for (const size of SIZES) {
        for (const theme of THEMES) {
          await page.setViewportSize(size);
          await page.emulateMedia({ colorScheme: theme });
          await settle(page);
          if ((await page.locator("dialog[open]").count()) === 0) await page.evaluate(() => window.scrollTo(0, 0));
          combinations += 1;
          const here = where(visit, size.width, theme);
          const seen = await page.evaluate(inspect, { width: size.width });
          texts += seen.texts;
          pressed += seen.pressed;
          if (seen.dark !== (theme === "dark")) add("contrast", `the page does not follow the ${theme} theme`, here);
          const set = backgrounds.get(theme) ?? new Set<string>();
          set.add(seen.background);
          backgrounds.set(theme, set);
          for (const what of seen.cut) add("cut off", what, here);
          for (const what of seen.overlap) add("overlap", what, here);
          for (const what of seen.contrast) add("contrast", what, here);
          for (const what of seen.targets) add("targets", what, here);
          for (const what of seen.side.unnamed) add("tablet", `${what} in the sidebar has no accessible name`, here);
          if (size.width === 1440 && seen.side.width > 0 && Math.abs(seen.side.width - 236) > 1) add("tablet", `the sidebar is ${seen.side.width} px wide, not 236`, here);
          if (size.width === 820 && seen.side.toolbar) {
            sides += 1;
            if (seen.side.width > 0) add("tablet", "the sidebar is open over the page before anyone asked for it", here);
            if (!seen.side.show) add("tablet", "the toolbar has no button that shows the sidebar", here);
          }
          if (size.width === 820 && seen.tile !== null) {
            folds += 1;
            if (seen.tile.bottom > seen.height) add("tablet", `the first photo ends at ${Math.round(seen.tile.bottom)} px, below the fold at ${seen.height}`, here);
          }
          for (const what of await tabThrough(page)) add("keys", what, here);
        }
      }
    };
    // Enter and Escape, once for each screen, last: they leave the screen.
    const lastly = async (visit: Visit) => {
      const { page } = visit;
      const here = `${visit.pseudo ? "made-up" : "English"} · ${visit.screen}`;
      const focused = async (): Promise<boolean> => {
        try {
          await until("the focus to be on something", async () => ((await page.evaluate(() => document.activeElement !== document.body && document.activeElement !== null)) ? true : undefined), 2000);
          return true;
        } catch {
          return false;
        }
      };
      if ((await page.locator("dialog[open]").count()) === 0) {
        const tile = page.locator("[data-asset]").first();
        if ((await tile.count()) === 0) return;
        await tile.focus();
        await page.keyboard.press("Enter");
        try {
          await page.locator("dialog[open]").waitFor({ timeout: 3000 });
        } catch {
          add("keys", "Enter on a tile does not open the viewer", here);
          return;
        }
      }
      const what = (await page.locator("[data-asset]").count()) > 0 ? "the viewer" : "the dialog";
      await page.keyboard.press("Escape");
      try {
        await page.locator("dialog[open]").waitFor({ state: "detached", timeout: 3000 });
      } catch {
        add("keys", `Escape does not close ${what}`, here);
        return;
      }
      if (!(await focused())) add("keys", `after Escape closed ${what}, the focus is on the body`, here);
    };
    await scenarios(report, [
      [
        "Every screen is opened in each language, width and theme",
        async () => {
          walked = await visitScreens(ctx, browser, [true, false], everyCombination, lastly);
          report.note(`layout: ${walked.visits} of ${walked.expected} screen visits made (${SCREEN_COUNT} screens, 2 languages), ${combinations} combinations of width and theme checked, ${sides} with the sidebar's button and ${folds} with a first photo to place; ${texts} texts read for contrast, ${pressed} controls measured`);
          if (walked.unopened.length > 0) throw new Error(`${walked.unopened.length} screen(s) could not be opened:\n  ${walked.unopened.join("\n  ")}`);
        },
      ],
      [
        "The Duplicates page, its dialog and the kept groups are opened likewise",
        async () => {
          const before = combinations;
          const unopened = await visitDuplicates(ctx, browser, everyCombination, lastly);
          report.note(`layout: ${OWN.length} screens of duplicates in 2 languages, ${combinations - before} combinations of width and theme checked`);
          if (unopened.length > 0) throw new Error(`${unopened.length} screen(s) could not be opened:\n  ${unopened.join("\n  ")}`);
        },
      ],
      [
        "The dark theme is not the light one",
        async () => {
          const light = backgrounds.get("light") ?? new Set<string>();
          const dark = backgrounds.get("dark") ?? new Set<string>();
          if ([...dark].some((one) => light.has(one))) throw new Error(`the page has the same background in both themes: ${[...dark].filter((one) => light.has(one)).join(", ")}`);
          if (light.size === 0 || dark.size === 0) throw new Error("no page was measured in one of the themes");
        },
      ],
      ...(
        [
          ["Nothing is cut off", "cut off"],
          ["Nothing overlaps", "overlap"],
          ["A tablet has a button for the sidebar, whose links are named, and its first photo above the fold", "tablet"],
          ["Text can be read", "contrast"],
          ["Everything is reached with the keys", "keys"],
          ["What is pressed is big enough on a phone", "targets"],
        ] as const
      ).map(
        ([name, kind]): [string, () => Promise<void>] => [
          name,
          async () => {
            const list = [...(found.get(kind) ?? [])];
            if (list.length === 0) return;
            const lines = list.map(([what, places]) => `${what}\n      on ${places.size} screen(s): ${[...places].slice(0, 6).join("; ")}${places.size > 6 ? "; …" : ""}`);
            throw new Error(`${list.length} thing(s):\n  ${lines.join("\n  ")}`);
          },
        ],
      ),
    ]);
  } finally {
    await browser.close();
  }
}
