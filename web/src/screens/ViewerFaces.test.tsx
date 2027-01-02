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

/** Opens the information card, unless it is open: the choice is kept for the session. */
async function openCard() {
  const toggle = await screen.findByRole("button", { name: "Info", hidden: true });
  if (toggle.getAttribute("aria-pressed") !== "true") fireEvent.click(toggle);
  return screen.findByRole("complementary", { name: "Info", hidden: true });
}

/** The card's list of the people named in the photo. */
const row = async () => {
  await openCard();
  return screen.findByRole("region", { name: "People", hidden: true });
};

/** Draws the boxes over the faces, or takes them away, from the menu of more actions: the choice is kept for the session, so it may be made already. */
async function boxesOn(on: boolean) {
  fireEvent.click(await screen.findByRole("button", { name: "More actions", hidden: true }));
  const choice = await screen.findByRole("menuitemcheckbox", { name: "Show faces", hidden: true });
  if ((choice.getAttribute("aria-checked") === "true") !== on) fireEvent.click(choice);
  else fireEvent.keyDown(choice, { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("menu", { hidden: true })).toBeNull());
}

describe("faces in the viewer", () => {
  it("lists in the information card only the named faces, linked to their person, and asks nothing there", async () => {
    openAt(world, "/people/family/P1/A1");
    const people = await row();
    expect(within(people).getByRole("link", { name: /Mum/, hidden: true }).getAttribute("href")).toBe("/people/family/P1");
    expect(within(people).getAllByRole("link", { hidden: true })).toHaveLength(1);
    expect(within(people).queryByText(/Dad/)).toBeNull();
    expect(within(people).queryByText("Unknown")).toBeNull();
    expect(within(people).queryByRole("button", { hidden: true })).toBeNull();
  });

  it("shows a reader the same named faces", async () => {
    world.level = "reader";
    openAt(world, "/people/family/P1/A1");
    const people = await row();
    expect(within(people).getByRole("link", { name: /Mum/, hidden: true })).toBeTruthy();
    expect(within(people).queryByText(/Dad/)).toBeNull();
  });

  it("has no People list when no face is named yet, and the boxes still ask who is there", async () => {
    world.assetFaces["A1"] = [
      { box: box(30), state: "suggested", person_id: "P2", name: "Dad" },
      { box: box(60), state: "unknown" },
    ];
    openAt(world, "/people/family/P1/A1");
    const card = await openCard();
    await within(card).findByText("Family");
    await boxesOn(true);
    await waitFor(() => expect(document.querySelectorAll("[data-face]")).toHaveLength(2));
    expect(screen.queryByRole("region", { name: "People", hidden: true })).toBeNull();
    fireEvent.click(document.querySelector<HTMLElement>('[data-face="unknown"]')!);
    expect(await screen.findByRole("dialog", { name: "Who is this?", hidden: true })).toBeTruthy();
  });

  it("records yes on a suggestion's box and lists the face as named at once, before the server answers", async () => {
    const slow = held();
    world.answers = [slow.promise];
    openAt(world, "/people/family/P1/A1");
    await row();
    await boxesOn(true);
    fireEvent.click(await screen.findByRole("button", { name: "Is this Dad?", hidden: true }));
    const dialog = await screen.findByRole("dialog", { name: "Is this Dad?", hidden: true });
    fireEvent.click(within(dialog).getByRole("button", { name: "Yes", hidden: true }));
    expect(within(await row()).getByRole("link", { name: /Dad/, hidden: true }).getAttribute("href")).toBe("/people/family/P2");
    expect(world.ops).toHaveLength(0);
    slow.release();
    await waitFor(() => expect(world.ops).toHaveLength(1));
    expect(world.ops[0]).toMatchObject({ op: "face.assign", args: { person_id: "P2", faces: [{ asset: "A1", box: box(30) }] } });
  });

  it("asks who an unknown face is from its box, and a new name makes the person and lists them", async () => {
    openAt(world, "/people/family/P1/A1");
    await row();
    await boxesOn(true);
    fireEvent.click(await screen.findByRole("button", { name: "Name this face", hidden: true }));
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

  it("shows a matched face as named, to a reader too, and a writer says it is not them from its box, which can be undone", async () => {
    world.assetFaces["A1"] = [{ box: box(5), state: "suggested", person_id: "P1", name: "Mum", matched: true }];
    world.level = "reader";
    openAt(world, "/people/family/P1/A1");
    expect(within(await row()).getByRole("link", { name: /Mum/, hidden: true })).toBeTruthy();
    await boxesOn(true);
    await waitFor(() => expect(document.querySelectorAll("[data-face]")).toHaveLength(1));
    expect(document.querySelector("button[data-face]")).toBeNull();
    cleanup();

    world.level = "owner";
    openAt(world, "/favorites/family/A1");
    await row();
    await boxesOn(true);
    fireEvent.click(await screen.findByRole("button", { name: "Mum", hidden: true }));
    fireEvent.click(within(await screen.findByRole("dialog", { name: "Mum", hidden: true })).getByRole("button", { name: "Not Mum", hidden: true }));
    await waitFor(() => expect(document.querySelector('[data-face="unknown"]')).toBeTruthy());
    await waitFor(() => expect(world.ops).toHaveLength(1));
    expect(world.ops[0]).toMatchObject({ op: "face.reject", args: { person_id: "P1", faces: [{ asset: "A1", box: box(5) }] } });
    fireEvent.click(within(screen.getByText("1 photo is no longer Mum's.").closest("output")!).getByRole("button", { name: "Undo", hidden: true }));
    await waitFor(() => expect(world.ops).toHaveLength(2));
    expect(world.ops[1]).toMatchObject({ op: "face.clear", args: { person_id: "P1", faces: [{ asset: "A1", box: box(5) }] } });
  });

  it("takes a wrong name off a named face from its box", async () => {
    openAt(world, "/people/family/P1/A1");
    await row();
    await boxesOn(true);
    fireEvent.click(await screen.findByRole("button", { name: "Mum", hidden: true }));
    fireEvent.click(within(await screen.findByRole("dialog", { name: "Mum", hidden: true })).getByRole("button", { name: "Not Mum", hidden: true }));
    await waitFor(() => expect(world.ops.map((one) => one.op)).toEqual(["face.reject"]));
  });

  it("draws a box over each face where it is in the photo, and a suggestion's box asks yes or no", async () => {
    openAt(world, "/people/family/P1/A1");
    await row();
    await boxesOn(false);
    expect(document.querySelectorAll("[data-face]")).toHaveLength(0);
    await boxesOn(true);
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
    const card = await openCard();
    await within(card).findByText("Family");
    expect(screen.queryByRole("region", { name: "People", hidden: true })).toBeNull();
    const more = screen.queryByRole("button", { name: "More actions", hidden: true });
    if (more !== null) fireEvent.click(more);
    expect(screen.queryByRole("menuitemcheckbox", { name: "Show faces", hidden: true })).toBeNull();
  });
});
