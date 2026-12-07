import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { selection } from "../organise/selection";
import { box, held, makeWorld, openAt, type World } from "../faces/world.test-helper";

const ULID = /^[0-9A-HJKMNP-TV-Z]{26}$/;
let world: World;

beforeEach(() => {
  world = makeWorld();
  world.assetFaces["A1"] = [
    { box: box(5), state: "assigned", person_id: "P1", name: "Mum" },
    { box: box(30), state: "suggested", person_id: "P2", name: "Dad" },
    { box: box(60), state: "unknown" },
  ];
});
afterEach(() => {
  cleanup();
  selection.setScope(null);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const row = async () => screen.findByRole("region", { name: "People", hidden: true });

describe("faces in the viewer", () => {
  it("shows the named faces, linked to their person, and the questions under the photo", async () => {
    openAt(world, "/people/family/P1/A1");
    const people = await row();
    expect(within(people).getByRole("link", { name: /Mum/, hidden: true }).getAttribute("href")).toBe("/people/family/P1");
    expect(within(people).getByText("Dad?")).toBeTruthy();
    expect(within(people).getByRole("button", { name: "Yes, Dad", hidden: true })).toBeTruthy();
    expect(within(people).getByRole("button", { name: /Unknown/, hidden: true })).toBeTruthy();
  });

  it("shows a reader only the named faces, and no question", async () => {
    world.level = "reader";
    openAt(world, "/people/family/P1/A1");
    const people = await row();
    expect(within(people).getByRole("link", { name: /Mum/, hidden: true })).toBeTruthy();
    expect(within(people).queryByText("Dad?")).toBeNull();
    expect(within(people).queryByRole("button", { hidden: true })).toBeNull();
  });

  it("records yes on a suggestion and shows the face as named at once, before the server answers", async () => {
    const slow = held();
    world.answers = [slow.promise];
    openAt(world, "/people/family/P1/A1");
    fireEvent.click(within(await row()).getByRole("button", { name: "Yes, Dad", hidden: true }));
    expect(within(await row()).getByRole("link", { name: /Dad/, hidden: true }).getAttribute("href")).toBe("/people/family/P2");
    expect(world.ops).toHaveLength(0);
    slow.release();
    await waitFor(() => expect(world.ops).toHaveLength(1));
    expect(world.ops[0]).toMatchObject({ op: "face.assign", args: { person_id: "P2", faces: [{ asset: "A1", box: box(30) }] } });
  });

  it("asks who an unknown face is, and a new name makes the person and gives them the face", async () => {
    openAt(world, "/people/family/P1/A1");
    fireEvent.click(within(await row()).getByRole("button", { name: /Unknown/, hidden: true }));
    const dialog = await screen.findByRole("dialog", { name: "Who is this?", hidden: true });
    const name = within(dialog).getByLabelText("Name");
    fireEvent.change(name, { target: { value: "Gran" } });
    fireEvent.keyDown(name, { key: "Enter" });
    await waitFor(() => expect(world.ops).toHaveLength(2));
    const [create, assign] = world.ops;
    expect(create).toMatchObject({ op: "person.create", args: { name: "Gran" } });
    const id = (create!.args as { person_id: string }).person_id;
    expect(id).toMatch(ULID);
    expect(assign).toMatchObject({ op: "face.assign", args: { person_id: id, faces: [{ asset: "A1", box: box(60) }] } });
    expect(within(await row()).getByRole("link", { name: /Gran/, hidden: true })).toBeTruthy();
  });

  it("draws a box over each face where it is in the photo, and a suggestion's box asks yes or no", async () => {
    openAt(world, "/people/family/P1/A1");
    await row();
    expect(document.querySelectorAll("[data-face]")).toHaveLength(0);
    fireEvent.click(screen.getByRole("button", { name: "Show faces", hidden: true }));
    await waitFor(() => expect(document.querySelectorAll("[data-face]")).toHaveLength(3));
    const suggested = document.querySelector<HTMLElement>('[data-face="suggested"]')!;
    const [x, y, w, h] = box(30);
    expect([suggested.style.left, suggested.style.top, suggested.style.width, suggested.style.height]).toEqual([`${x! / 100}%`, `${y! / 100}%`, `${w! / 100}%`, `${h! / 100}%`]);
    fireEvent.click(suggested);
    const dialog = await screen.findByRole("dialog", { name: "Is this Dad?", hidden: true });
    fireEvent.click(within(dialog).getByRole("button", { name: "No", hidden: true }));
    await waitFor(() => expect(world.ops).toHaveLength(1));
    expect(world.ops[0]).toMatchObject({ op: "face.reject", args: { person_id: "P2", faces: [{ asset: "A1", box: box(30) }] } });
  });

  it("shows nothing of faces when the library has them off for this account", async () => {
    world.faces = 404;
    openAt(world, "/favorites/family/A1");
    await screen.findByRole("dialog", { name: "Photo", hidden: true });
    await waitFor(() => expect(world.reads).toContain("/api/v1/libraries/family/faces"));
    expect(screen.queryByRole("region", { name: "People", hidden: true })).toBeNull();
    expect(screen.queryByRole("button", { name: "Show faces", hidden: true })).toBeNull();
  });
});
