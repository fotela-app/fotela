import { cleanup, render } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it } from "vitest";
import type { Backup, SearchModel, ServerState, WatchedFolder } from "../api/shapes";
import { formatInstant } from "../i18n";
import { serverState } from "../screens/console/world.test-helper";
import { neverSetUp, troublesOf, worstOf, type Reads } from "./standing";

afterEach(cleanup);

const AT = "2026-12-01T10:00:00Z";
const backup = (more: Partial<Backup> = {}): Backup => ({ supported: true, settable: true, external_libraries: [], dir: "/backups", last: { backup_id: "b1", time: AT, complete: true }, ...more });
/** No folder is set up. */
const bare = (more: Partial<Backup> = {}): Backup => ({ supported: true, settable: true, external_libraries: [], ...more });
const running = { started: AT, step: "originals", files_done: 1, files_total: 2, bytes_done: 1, bytes_total: 2 };
const failed = { time: AT, message: "disk full" };

const originals = (more: Partial<NonNullable<ServerState["originals"]>> = {}): ServerState =>
  serverState({ originals: { waiting: 0, waiting_bytes: 0, late: false, to_delete: 0, away: false, damaged: 0, ...more } }) as unknown as ServerState;

const folder = (dir: string, more: Partial<WatchedFolder> = {}): WatchedFolder => ({
  dir, library: "family", delete_after_import: false, reachable: true, problem: null, imported: 0, duplicates: 0, skipped: [], failed: [], waiting: 0, notifications: null, last_scan: null, ...more,
});

const pack = { id: "eg2", name: "EmbeddingGemma 2", family: "eg2", dim: 768, licence: "Apache-2.0", size: 1, installed: true, removable: false };
const search = (more: Partial<SearchModel> = {}): SearchModel => ({ ready: false, reason: "the helper stopped", model: "eg2", speed: "low", serving: "eg2", packs: [pack], speeds: [], helper: { where: "this" }, ...more });
const neverHere = () => {
  const { serving: _, ...rest } = search({ packs: [{ ...pack, installed: false }] });
  return rest;
};

const said = (reads: Reads) => troublesOf(reads).map(({ section, tone, title, short }) => [section, tone, title, short]);
const text = (detail: ReactNode) => render(<p>{detail}</p>).container.textContent;

describe("what is wrong with the server", () => {
  it.each<[string, Reads, string[]]>([
    ["an attempt that failed", { backup: backup({ failed }) }, ["backup", "bad", "The last backup failed", "Last backup failed"]],
    ["a failure with no folder known", { backup: bare({ failed }) }, ["backup", "bad", "The last backup failed", "Last backup failed"]],
    ["an incomplete backup", { backup: backup({ last: { backup_id: "b1", time: AT, complete: false } }) }, ["backup", "bad", "The last backup is not complete", "Last backup not complete"]],
    ["no backup folder", { backup: bare() }, ["backup", "attention", "Nothing is backed up", "Not backed up"]],
    ["no backup made yet", { backup: bare({ dir: "/backups" }) }, ["backup", "attention", "No backup has been made yet", "Not backed up yet"]],
    ["damaged originals", { server: originals({ damaged: 2 }) }, ["system", "bad", "2 originals are damaged both here and there. A backup may have them whole.", "Some originals are damaged"]],
    ["a storage that is away", { server: originals({ away: true, trouble: "key", late: true }) }, ["system", "bad", "The storage of the originals is not available", "Storage not available"]],
    ["a storage with a problem", { server: originals({ trouble: "full", late: true }) }, ["system", "attention", "The storage of the originals has a problem", "Storage has a problem"]],
    ["a storage that is behind", { server: originals({ late: true }) }, ["system", "attention", "Originals are waiting to be moved to their storage", "Storage is behind"]],
    ["watched folders that are not followed", { watch: { folders: [], problem: "bad json" } }, ["imports", "attention", "The watched folders are not followed", "Watched folders not followed"]],
    ["one folder that cannot be reached", { watch: { folders: [folder("/mnt/a", { reachable: false }), folder("/mnt/b")] } }, ["imports", "attention", "A watched folder needs a look", "A watched folder needs a look"]],
    ["several folders with problems", { watch: { folders: [folder("/mnt/a", { reachable: false }), folder("/mnt/b", { problem: "denied" })] } }, ["imports", "attention", "2 watched folders need a look", "2 watched folders need a look"]],
    ["a search that cannot be used", { search: search() }, ["search", "attention", "Search cannot be used", "Search cannot be used"]],
  ])("names %s", (_, reads, trouble) => {
    expect(said(reads)).toEqual([trouble]);
  });

  it("says more where there is more to say: the files not copied, what to do, since when, which folder and why", () => {
    const detail = (reads: Reads) => text(troublesOf(reads)[0]!.detail);
    expect(detail({ backup: backup({ last: { backup_id: "b1", time: AT, complete: false, problem_count: 3 } }) })).toBe("3 files could not be copied");
    expect(detail({ backup: bare() })).toBe("Choose a folder on another drive");
    expect(detail({ server: originals({ away: true, trouble_since: AT }) })).toBe(`Since ${formatInstant(AT)}.`);
    expect(detail({ watch: { folders: [folder("/mnt/a", { reachable: false })] } })).toBe("/mnt/a");
    expect(detail({ search: search() })).toBe("the helper stopped");
    expect(troublesOf({ backup: backup({ last: { backup_id: "b1", time: AT, complete: false, problem_count: 0 } }) })[0]!.detail).toBeUndefined();
    expect(troublesOf({ backup: bare({ settable: false }) })[0]!.detail).toBeUndefined();
  });

  it("says nothing of a missing backup while one runs", () => {
    expect(said({ backup: bare({ running }) })).toEqual([]);
    expect(said({ backup: bare({ dir: "/backups", running }) })).toEqual([]);
  });

  it("says nothing when the backup is complete and nothing else is wrong", () => {
    const reads: Reads = { backup: backup(), server: originals(), watch: { folders: [folder("/mnt/a")] }, search: search({ ready: true }) };
    expect(troublesOf(reads)).toEqual([]);
    expect(troublesOf({ server: serverState() as unknown as ServerState })).toEqual([]);
    expect(troublesOf({})).toEqual([]);
  });

  it("does not count a search that was never set up, one that is being downloaded, or one not checked yet", () => {
    const never = neverHere();
    expect(neverSetUp(never)).toBe(true);
    expect(troublesOf({ search: never })).toEqual([]);
    expect(troublesOf({ search: search({ download: { model: "eg2", done: 1, total: 2 } }) })).toEqual([]);
    const { reason: _, ...checking } = search();
    expect(troublesOf({ search: checking })).toEqual([]);
    // A shared helper's models are not this server's to set up, and a model that is here was set up.
    expect(neverSetUp({ ...never, helper: { where: "remote", shared: true } })).toBe(false);
    expect(neverSetUp({ ...never, packs: [pack] })).toBe(false);
    expect(neverSetUp(search({ packs: [{ ...pack, installed: false }] }))).toBe(false);
  });

  it("says them in one order, the worst of them bad", () => {
    const all = troublesOf({ search: search(), watch: { folders: [], problem: "x" }, server: originals({ damaged: 1, away: true }), backup: bare() });
    expect(all.map((one) => one.section)).toEqual(["backup", "system", "system", "imports", "search"]);
    expect(worstOf(all)).toBe("bad");
    expect(worstOf(all.filter((one) => one.tone === "attention"))).toBe("attention");
    expect(worstOf([])).toBeUndefined();
  });
});
