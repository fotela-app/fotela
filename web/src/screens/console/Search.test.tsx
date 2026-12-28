import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, test, vi } from "vitest";
import { mismatch, searchModel } from "../../api/shapes";
import { fill, openAt, refusal, serverState, type Route } from "./world.test-helper";

vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const PATH = "/admin/search?library=family";
const GB = 1024 ** 3;

const eg2 = {
  id: "eg2",
  name: "EmbeddingGemma 2",
  family: "eg2",
  dim: 512,
  licence: "Apache-2.0, with the Gemma Prohibited Use Policy",
  size: 1_200_000_000,
  installed: true,
  removable: false,
  memory: { minimum: 4 * GB, recommended: 8 * GB },
};
const other = { id: "b", name: "Other model", family: "b", dim: 768, licence: "MIT", size: 800_000_000, installed: true, removable: true };

/** What the server answers when search is ready on this computer with EmbeddingGemma 2. */
const model = (more: Record<string, unknown> = {}) => ({
  ready: true,
  model: "eg2",
  speed: "low",
  identity: "eg2-1",
  serving: "eg2",
  packs: [eg2, other],
  speeds: ["paused", "low", "normal", "full"],
  helper: { where: "this", version: "0.0.1", outdated: false, memory: 16 * GB },
  ...more,
});

const routes = (answer: () => unknown = () => model()) => ({ "GET /api/admin/search/model": () => ({ body: answer() }) });
const pack = (name: string) => within(screen.getByRole("main")).getByText(name, { selector: "span" }).closest("li")!;

describe("the search section", () => {
  it("is held to the shape the server answers", () => {
    expect(mismatch(searchModel, model())).toBeNull();
    expect(mismatch(searchModel, model({ switch: { model: "eg2", identity: "eg2-2", why: "upgrade", progress: { done: 40, total: 100, passed_over: 0 } } }))).toBeNull();
  });

  it("says search is ready, and of each model its licence, the policy, its size and the memory it needs", async () => {
    openAt(PATH, routes());
    expect(await screen.findByText("Search is ready")).toBeTruthy();
    const card = pack("EmbeddingGemma 2");
    expect(within(card).getByText("In use")).toBeTruthy();
    expect(within(card).getByText("Apache-2.0, with the Gemma Prohibited Use Policy")).toBeTruthy();
    const policy = within(card).getByRole("link", { name: "Gemma Prohibited Use Policy" }) as HTMLAnchorElement;
    expect(policy.href).toBe("https://ai.google.dev/gemma/prohibited_use_policy");
    expect(within(card).getByText("Memory: at least 4 GB, 8 GB recommended.")).toBeTruthy();
    expect(within(card).queryByRole("button", { name: "Delete EmbeddingGemma 2" })).toBeNull();
    expect(within(pack("Other model")).queryByRole("link")).toBeNull();
    expect(screen.getByText("The computer search runs on has 16 GB.")).toBeTruthy();
  });

  it("shows how far each library's photos have been looked at, the time left, and those that could not be read", async () => {
    const state = (progress: Record<string, unknown>) => ({ body: { ready: true, model: "eg2", speed: "low", progress } });
    openAt(PATH, {
      ...routes(),
      "GET /api/v1/libraries/family/search/state": () => state({ done: 812, total: 905, passed_over: 2, running: true, seconds_left: 290 }),
      "GET /api/v1/libraries/trips/search/state": () => state({ done: 40, total: 40, passed_over: 0, running: false }),
    });
    expect(await screen.findByText("812 of 905 photos")).toBeTruthy();
    expect(screen.getByRole("progressbar", { name: "812 of 905 photos" })).toBeTruthy();
    expect(screen.getByText("About 5 minutes left.")).toBeTruthy();
    expect(screen.getByText("2 photos could not be read.")).toBeTruthy();
    expect(screen.getByText("Name family")).toBeTruthy();
    expect(screen.getByText("All 40 photos have been looked at.")).toBeTruthy();
  });

  it("says photos wait while looking at them is paused", async () => {
    openAt(PATH, {
      ...routes(() => model({ speed: "paused" })),
      "GET /api/v1/libraries/family/search/state": () => ({ body: { ready: true, model: "eg2", speed: "paused", progress: { done: 3, total: 10, passed_over: 0, running: false } } }),
      "GET /api/v1/libraries/trips/search/state": () => ({ body: { ready: true, model: "eg2", speed: "paused", progress: { done: 0, total: 0, passed_over: 0, running: false } } }),
    });
    expect(await screen.findByText("Paused: 7 photos wait.")).toBeTruthy();
    expect(screen.getByText("No photos yet.")).toBeTruthy();
  });

  it("shows an upgrade as search being updated, with its progress", async () => {
    openAt(PATH, routes(() => model({ switch: { model: "eg2", identity: "eg2-2", why: "upgrade", progress: { done: 40, total: 100, passed_over: 0 } } })));
    expect(await screen.findByText("Search is being updated: 40%")).toBeTruthy();
    expect(screen.getByRole("progressbar", { name: "Search is being updated: 40%" })).toBeTruthy();
    expect(screen.getByText("Searches are answered as before until every photo has been looked at again.")).toBeTruthy();
  });

  it("shows a switch to another model with the one answering meanwhile, or why it waits", async () => {
    openAt(PATH, routes(() => model({ model: "b", switch: { model: "b", identity: "b-1", why: "chosen", progress: { done: 1, total: 4, passed_over: 0 } } })));
    expect(await screen.findByText("Switching to Other model: 25%")).toBeTruthy();
    expect(screen.getByText("Searches are answered with EmbeddingGemma 2 until every photo has been looked at with Other model.")).toBeTruthy();
    cleanup();
    openAt(PATH, routes(() => model({ model: "b", switch: { model: "b", why: "chosen", held: "The search model failed its check." } })));
    expect(await screen.findByText("The search model failed its check.")).toBeTruthy();
  });

  it("says why the photos of a switch or an upgrade wait for a photo worker, and since when", async () => {
    const progress = { done: 1, total: 4, passed_over: 0 };
    const upgrade = { model: "eg2", identity: "eg2-2", why: "upgrade", progress, waiting: { reason: "No photo worker has this search model." } };
    expect(mismatch(searchModel, model({ switch: upgrade }))).toBeNull();
    openAt(PATH, routes(() => model({ workers: true, switch: upgrade })));
    expect(await screen.findByText("No photo worker has this search model.")).toBeTruthy();
    expect(screen.getByText("Search is being updated: 25%")).toBeTruthy();
    expect(screen.queryByText(/Photos wait since/)).toBeNull();
    cleanup();
    const waiting = { reason: "The photo worker cannot be reached.", since: "2026-12-24T10:00:00Z" };
    openAt(PATH, routes(() => model({ workers: true, model: "b", switch: { model: "b", identity: "b-1", why: "chosen", progress, waiting } })));
    expect(await screen.findByText("The photo worker cannot be reached.")).toBeTruthy();
    expect(screen.getByText(/Photos wait since/)).toBeTruthy();
  });

  it("says why search cannot be used, in the server's words", async () => {
    openAt(PATH, routes(() => model({ ready: false, reason: "The search helper on another computer cannot be reached." })));
    expect(await screen.findByText("The search helper on another computer cannot be reached.")).toBeTruthy();
  });

  it("switches to another model once asked whether to", async () => {
    const { sent } = openAt(PATH, { ...routes(), "POST /api/admin/search/model": { body: model({ model: "b" }) } });
    await screen.findByText("Search is ready");
    fireEvent.click(within(pack("Other model")).getByRole("button", { name: "Use Other model" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/Switch to Other model\? Search goes on with EmbeddingGemma 2/)).toBeTruthy();
    expect(within(dialog).queryByText(/is fetched from the storage/)).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Switch" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/search/model", method: "POST", body: { model: "b" } }]));
  });

  it("says before a switch how much it fetches from the storage of the originals", async () => {
    openAt(PATH, routes(() => model({ fetch_bytes: 1_200_000_000 })));
    await screen.findByText("Search is ready");
    fireEvent.click(within(pack("Other model")).getByRole("button", { name: "Use Other model" }));
    expect(within(await screen.findByRole("dialog")).getByText("For this, about 1.2 GB of photos is fetched from the storage of the originals.")).toBeTruthy();
  });

  it("deletes a model not in use only once asked, saying how it is had again", async () => {
    const { sent } = openAt(PATH, { ...routes(), "POST /api/admin/search/packs/remove": { body: model({ packs: [eg2, { ...other, installed: false, removable: false }] }) } });
    await screen.findByText("Search is ready");
    fireEvent.click(within(pack("Other model")).getByRole("button", { name: "Delete Other model" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/To use it again, install it again/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(sent).toEqual([]);
    fireEvent.click(within(pack("Other model")).getByRole("button", { name: "Delete Other model" }));
    fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/search/packs/remove", method: "POST", body: { model: "b" } }]));
    expect(await within(pack("Other model")).findByText("Not installed")).toBeTruthy();
    expect(screen.getByText(/fotela search install/)).toBeTruthy();
  });

  it("downloads a model not installed once asked, shows how far it has come, and cancels it", async () => {
    const missing = { ...other, installed: false, removable: false };
    let now = model({ packs: [eg2, missing] });
    const { sent } = openAt(PATH, {
      ...routes(() => now),
      "POST /api/admin/search/model": () => {
        now = model({ packs: [eg2, missing], download: { model: "b", done: 200_000_000, total: 800_000_000 } });
        return { status: 202, body: now };
      },
      "POST /api/admin/search/download/cancel": () => {
        now = model({ packs: [eg2, missing], download_failed: { model: "b", reason: "The download was cancelled." } });
        return { body: now };
      },
    });
    await screen.findByText("Search is ready");
    const card = pack("Other model");
    expect(screen.getByText(/Without a connection, run “fotela search install”/)).toBeTruthy();
    fireEvent.click(within(card).getByRole("button", { name: "Download and use Other model (800 MB)" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/Download Other model \(800 MB\) from the fotela project's release on GitHub/)).toBeTruthy();
    expect(within(dialog).getByText(/it goes on with EmbeddingGemma 2 until Other model has looked at every photo/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Download" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/search/model", method: "POST", body: { model: "b" } }]));
    expect(await within(pack("Other model")).findByRole("progressbar", { name: "Other model: Downloading: 25%" })).toBeTruthy();
    expect(within(pack("Other model")).queryByRole("button", { name: /Download and use/ })).toBeNull();
    fireEvent.click(within(pack("Other model")).getByRole("button", { name: "Cancel the download" }));
    await waitFor(() => expect(sent.at(-1)).toEqual({ url: "/api/admin/search/download/cancel", method: "POST", body: {} }));
    expect(await within(pack("Other model")).findByText("The download was cancelled.")).toBeTruthy();
    expect(within(pack("Other model")).getByRole("button", { name: /Download and use/ })).toBeTruthy();
  });

  it("on a server where search was never set up, offers the chosen model's download first, and says search comes once it is installed", async () => {
    const reason = "The search model is not installed.";
    openAt(PATH, routes(() => model({ ready: false, reason, identity: undefined, serving: undefined, packs: [{ ...eg2, installed: false }] })));
    const card = await waitFor(() => pack("EmbeddingGemma 2"));
    expect(within(card).getByText("Not installed")).toBeTruthy();
    expect(within(card).queryByText("In use")).toBeNull();
    // Offered once, in the state at the top, and not again beside the model.
    expect(within(card).queryByRole("button", { name: /Download and use/ })).toBeNull();
    const state = screen.getByRole("heading", { name: "Search is not set up" }).closest("section")!;
    expect(within(state).getByText(/^Find photos by describing them/)).toBeTruthy();
    const button = within(state).getByRole("button", { name: /Download and use EmbeddingGemma 2/ }) as HTMLButtonElement;
    expect(button.disabled).toBe(false);
    fireEvent.click(button);
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/Search can be used once it is installed and has looked at the photos/)).toBeTruthy();
  });

  it("reads again while the model is being checked, and shows search ready once it is", async () => {
    let asked = 0;
    openAt(PATH, routes(() => (++asked < 2 ? model({ ready: false, reason: "The search model is not installed.", checking: true, serving: undefined }) : model())));
    await screen.findByText(/The search model is not installed/);
    expect(await screen.findByText("Search is ready", undefined, { timeout: 6000 })).toBeTruthy();
  }, 10000);

  it("offers no download to a computer with less memory than the model needs", async () => {
    openAt(PATH, routes(() => model({ packs: [{ ...eg2, installed: false, memory: { ...eg2.memory, short: true } }, other], model: "b", serving: "b", helper: { where: "this", memory: 2 * GB } })));
    const card = await waitFor(() => pack("EmbeddingGemma 2"));
    const button = within(card).getByRole("button", { name: /Download and use EmbeddingGemma 2/ }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    expect(within(card).getByText(/It is not downloaded: the computer search runs on has less memory than it needs/)).toBeTruthy();
  });

  it("of a helper several households share offers no download, no deletion and no speed, and says new photos wait for a worker", async () => {
    const missing = { ...other, id: "c", name: "Third model", installed: false, removable: false };
    const shared = model({
      packs: [eg2, { ...other, removable: false }, missing],
      helper: { where: "remote", address: "search:8471", shared: true, operator: true, version: "0.0.1", outdated: false },
    });
    expect(mismatch(searchModel, shared)).toBeNull();
    openAt(PATH, {
      ...routes(() => shared),
      "GET /api/v1/libraries/family/search/state": () => ({
        body: { ready: true, model: "eg2", speed: "paused", max_characters: 100, progress: { done: 4, total: 6, passed_over: 0, running: false } },
      }),
    });
    expect(await screen.findByText("Search is ready")).toBeTruthy();
    expect(await screen.findByText("2 photos wait.")).toBeTruthy();
    expect(screen.getByText(/New photos wait for a worker/)).toBeTruthy();
    expect(screen.getByText(/shared by several households/)).toBeTruthy();
    const main = within(screen.getByRole("main"));
    expect(main.queryByRole("button", { name: /Download|Delete/ })).toBeNull();
    expect(main.queryByText("No internet on the server?")).toBeNull();
    expect(main.queryByRole("radio")).toBeNull();
    // Where it runs is told, not chosen.
    expect(screen.getByText(/search:8471/).textContent).toContain("config.toml");
    expect(main.queryByRole("button", { name: "Pair" })).toBeNull();
  });

  it("with photo workers says who looks at the photos and why they wait, and offers only to pause", async () => {
    const working = model({ workers: true, helper: { where: "remote", address: "search:8471", shared: true, operator: true, version: "0.0.1", outdated: false } });
    expect(mismatch(searchModel, working)).toBeNull();
    const waiting = { reason: "The photo worker cannot be reached.", since: "2026-12-24T10:00:00Z" };
    const { sent } = openAt(PATH, {
      ...routes(() => working),
      "GET /api/v1/libraries/family/search/state": () => ({
        body: { ready: true, model: "eg2", speed: "low", progress: { done: 4, total: 6, passed_over: 0, running: true }, waiting },
      }),
      "POST /api/admin/search/indexing": { body: model({ workers: true, speed: "paused" }) },
    });
    expect(await screen.findByText("The photo worker cannot be reached.")).toBeTruthy();
    expect(screen.getByText(/Photos wait since/)).toBeTruthy();
    expect(screen.getByText(/Photo workers look at each new photo/)).toBeTruthy();
    expect(screen.queryByText(/New photos wait for a worker/)).toBeNull();
    const speed = screen.getByRole("radiogroup", { name: "Speed of looking at photos" });
    expect(within(speed).getAllByRole("radio")).toHaveLength(2);
    expect((within(speed).getByRole("radio", { name: "On" }) as HTMLInputElement).checked).toBe(true);
    fireEvent.click(within(speed).getByRole("radio", { name: "Paused" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/search/indexing", method: "POST", body: { speed: "paused" } }]));
    await waitFor(() => expect(screen.queryByText("The photo worker cannot be reached.")).toBeNull());
  });

  it("does not offer a model that another took the place of, unless it is installed", async () => {
    const q8 = { ...eg2, id: "eg2q8", name: "EmbeddingGemma 2 (8-bit)" };
    const before = { ...eg2, replaced_by: "eg2q8" };
    const with_ = (installed: boolean) => model({ model: "eg2q8", serving: "eg2q8", packs: [q8, { ...before, installed, removable: installed }] });
    expect(mismatch(searchModel, with_(false))).toBeNull();
    openAt(PATH, routes(() => with_(false)));
    await screen.findByText("Search is ready");
    expect(pack("EmbeddingGemma 2 (8-bit)")).toBeTruthy();
    expect(within(screen.getByRole("main")).queryByText("EmbeddingGemma 2", { selector: "span" })).toBeNull();
    cleanup();
    openAt(PATH, routes(() => with_(true)));
    await screen.findByText("Search is ready");
    expect(within(pack("EmbeddingGemma 2")).getByRole("button", { name: "Delete EmbeddingGemma 2" })).toBeTruthy();
  });

  it("sets the speed", async () => {
    const { sent } = openAt(PATH, { ...routes(), "POST /api/admin/search/indexing": { body: model({ speed: "full" }) } });
    const speed = await screen.findByRole("radiogroup", { name: "Speed of looking at photos" });
    expect((within(speed).getByRole("radio", { name: "Low" }) as HTMLInputElement).checked).toBe(true);
    expect(screen.getByText(/Two cores, half of the time/)).toBeTruthy();
    fireEvent.click(within(speed).getByRole("radio", { name: "Full" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/search/indexing", method: "POST", body: { speed: "full" } }]));
    await waitFor(() => expect((screen.getByRole("radio", { name: "Full" }) as HTMLInputElement).checked).toBe(true));
    expect(screen.getByText(/Every core, at normal priority/)).toBeTruthy();
  });

  it("warns when the computer search runs on has less memory than the model needs", async () => {
    openAt(PATH, routes(() => model({ packs: [{ ...eg2, memory: { ...eg2.memory, short: true } }, other], helper: { where: "this", version: "0.0.1", outdated: false, memory: 2 * GB } })));
    expect(await within(await waitFor(() => pack("EmbeddingGemma 2"))).findByText(/That is less than this model needs/)).toBeTruthy();
    cleanup();
    // Sold with 4 GB, it says a little less: the server judges it, and does not call that short.
    openAt(PATH, routes(() => model({ helper: { where: "this", version: "0.0.1", outdated: false, memory: 3.7 * GB } })));
    await screen.findByText("Search is ready");
    expect(screen.queryByText(/That is less than this model needs/)).toBeNull();
  });

  it("warns of a slow processor before the first download, and lets the administrator go on", async () => {
    const old = model({ ready: false, reason: "The search model is not installed.", serving: undefined, identity: undefined, packs: [{ ...eg2, installed: false }], helper: { where: "this", version: "0.0.1", outdated: false, memory: 16 * GB, slow_cpu: true } });
    expect(mismatch(searchModel, old)).toBeNull();
    const { sent } = openAt(PATH, { ...routes(() => old), "POST /api/admin/search/model": { body: old } });
    expect(await screen.findByText(/an older kind that this model runs slowly on/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Download and use EmbeddingGemma 2/ }));
    const asked = await screen.findByRole("dialog");
    expect(within(asked).getByText(/Search can run on another computer instead/)).toBeTruthy();
    fireEvent.click(within(asked).getByRole("button", { name: "Download" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/search/model", method: "POST", body: { model: "eg2" } }]));
  });

  it("warns of a slow processor before another model is used, not of the one in use, and not when nothing is said of it", async () => {
    openAt(PATH, routes(() => model({ helper: { where: "this", version: "0.0.1", outdated: false, slow_cpu: true } })));
    await screen.findByText("Search is ready");
    expect(within(pack("Other model")).getByText(/runs slowly on/)).toBeTruthy();
    expect(within(pack("EmbeddingGemma 2")).queryByText(/runs slowly on/)).toBeNull();
    fireEvent.click(within(pack("Other model")).getByRole("button", { name: "Use Other model" }));
    expect(within(await screen.findByRole("dialog")).getByText(/runs slowly on/)).toBeTruthy();
    cleanup();
    // Where config.toml says where search runs, another computer is not offered.
    openAt(PATH, routes(() => model({ helper: { where: "remote", address: "search:8471", operator: true, version: "0.0.1", outdated: false, slow_cpu: true } })));
    await screen.findByText("Search is ready");
    expect(within(pack("Other model")).getByText(/runs slowly on/).textContent).not.toContain("another computer");
    cleanup();
    openAt(PATH, routes());
    await screen.findByText("Search is ready");
    expect(screen.queryByText(/runs slowly on/)).toBeNull();
  });

  it("says a long wait in days, and what would shorten it where the administrator can change that", async () => {
    const DAY = 86_400;
    const at = (seconds: number, more: Record<string, unknown> = {}) =>
      openAt(PATH, {
        ...routes(() => model(more)),
        "GET /api/v1/libraries/family/search/state": () => ({
          body: { ready: true, model: "eg2", speed: "low", progress: { done: 1, total: 90_000, passed_over: 0, running: true, seconds_left: seconds } },
        }),
      });
    at(3 * DAY);
    expect(await screen.findByText("About 3 days left.")).toBeTruthy();
    expect(screen.getByText(/A higher speed, or running search on a faster computer/)).toBeTruthy();
    cleanup();
    at(30 * 3600, { speed: "full" });
    expect(await screen.findByText("About 30 hours left.")).toBeTruthy();
    expect(screen.getByText(/^Running search on a faster computer shortens this/)).toBeTruthy();
    cleanup();
    at(20 * 3600);
    expect(await screen.findByText("About 20 hours left.")).toBeTruthy();
    expect(screen.queryByText(/shortens this/)).toBeNull();
    cleanup();
    at(3 * DAY, { workers: true });
    expect(await screen.findByText("About 3 days left.")).toBeTruthy();
    expect(screen.queryByText(/shortens this/)).toBeNull();
  });

  it("pairs another computer with its address, its code and the password, and says a helper there is out of date", async () => {
    let now = model();
    const { sent } = openAt(PATH, {
      ...routes(() => now),
      "POST /api/admin/search/helper": (body) => {
        if ((body as { password: string }).password !== "right") return refusal(403, "The password is wrong.");
        now = model({ helper: { where: "remote", address: "nas.local:8471", version: "0.0.0", outdated: true, memory: 32 * GB } });
        return { body: now };
      },
    });
    await screen.findByText("Search is ready");
    const main = screen.getByRole("main");
    fireEvent.click(within(within(main).getByRole("radiogroup", { name: "Search runs on" })).getByRole("radio", { name: "Another computer" }));
    fireEvent.click(within(main).getByRole("button", { name: "Pair" }));
    expect(await within(main).findByText("Type the address.")).toBeTruthy();
    expect(within(main).getByText("Type the pairing code.")).toBeTruthy();
    expect(sent).toEqual([]);
    fill(main, "Address", "nas.local:8471");
    fill(main, "Pairing code", "fs1.token.print");
    fill(main, "Your password", "wrong");
    fireEvent.click(within(main).getByRole("button", { name: "Pair" }));
    await waitFor(() => expect((within(main).getByLabelText("Your password") as HTMLInputElement).value).toBe(""));
    fill(main, "Your password", "right");
    fireEvent.click(within(main).getByRole("button", { name: "Pair" }));
    await waitFor(() => expect(sent.at(-1)).toEqual({ url: "/api/admin/search/helper", method: "POST", body: { password: "right", address: "nas.local:8471", code: "fs1.token.print" } }));
    expect(await within(main).findByText("Search runs on nas.local:8471.")).toBeTruthy();
    expect(within(main).getByText(/fotela-search there is version 0\.0\.0, not this fotela's: upgrade it/)).toBeTruthy();
  });

  it("goes back to this computer with the password", async () => {
    const { sent } = openAt(PATH, {
      ...routes(() => model({ helper: { where: "remote", address: "nas.local:8471", version: "0.0.1", outdated: false } })),
      "POST /api/admin/search/helper": { body: model() },
    });
    await screen.findByText("Search runs on nas.local:8471.");
    const main = screen.getByRole("main");
    fireEvent.click(within(within(main).getByRole("radiogroup", { name: "Search runs on" })).getByRole("radio", { name: "This computer" }));
    fill(main, "Your password", "right");
    fireEvent.click(within(main).getByRole("button", { name: "Use this computer" }));
    await waitFor(() => expect(sent).toEqual([{ url: "/api/admin/search/helper", method: "POST", body: { password: "right", where: "this" } }]));
  });

  it("asks no password and offers no pairing under --no-login", async () => {
    openAt(PATH, routes(), { noLogin: true });
    await screen.findByText("Search is ready");
    expect(screen.queryByRole("button", { name: "Pair" })).toBeNull();
    expect(screen.getByText(/password/i)).toBeTruthy();
  });

  it("is not shown to a member", async () => {
    const { reads } = openAt(PATH, routes(), { account: { account_id: "A2", login: "rita", name: "Rita", role: "member" } });
    await waitFor(() => expect(screen.queryByText("Search is ready")).toBeNull());
    expect(reads["/api/admin/search/model"]).toBeUndefined();
  });
});

// What whoever runs the server has fixed: the screen shows it and says so, and offers no way to change it.
describe("with every setting fixed", () => {
  const NOTE = "Set by whoever runs this server.";
  const NAMES = ["listen", "backup", "search", "folders", "libraries"];
  const world = (more: Record<string, Route> = {}, fixed = NAMES): Record<string, Route> => ({ "GET /api/admin/server": { body: serverState({ fixed }) }, ...more });
  const pack = (id: string, more: Record<string, unknown>) => ({ id, name: `Model ${id}`, family: "siglip2", dim: 768, licence: "Apache-2.0", size: 400_000_000, installed: false, removable: false, ...more });
  const search: Route = {
    body: {
      ready: true, model: "one", speed: "low", speeds: ["paused", "low"], helper: { where: "this" },
      packs: [pack("one", { installed: true }), pack("two", { installed: true, removable: true }), pack("three", {})],
    },
  };
  /** The buttons whose names say they change something fixed. */
  const buttons = (names: RegExp) => screen.queryAllByRole("button", { name: names });

  test("the search models and where search runs are shown, and how fast photos are looked at can still be chosen", async () => {
    openAt("/admin/search", world({ "GET /api/admin/search/model": search }));
    expect(await screen.findByText("Model three")).toBeTruthy();
    expect((await screen.findAllByText(NOTE)).length).toBeGreaterThan(0);
    expect(buttons(/download|delete|use/i)).toEqual([]);
    expect(screen.getAllByRole("radio").length).toBe(2);
  });
});
