import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { selection } from "../organise/selection";
import { face, facesOn, held, makeWorld, mum, openAt, type World } from "../faces/world.test-helper";

let world: World;

beforeEach(() => {
  world = makeWorld();
});
afterEach(() => {
  cleanup();
  selection.setScope(null);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const peopleLink = () => screen.queryByRole("link", { name: "People" });

/** The photos in the grid, in order. */
const shown = () => Array.from(document.querySelectorAll<HTMLElement>("main [data-asset]")).map((one) => one.dataset["asset"]);

/** Opens the person's menu and chooses `name` in it. */
async function chooseFromMenu(name: string) {
  fireEvent.click(await screen.findByRole("button", { name: "Person actions" }));
  fireEvent.click(await screen.findByRole("menuitem", { name }));
}

describe("People in the navigation", () => {
  it("is there when the library finds faces", async () => {
    openAt(world, "/albums/family");
    await screen.findByRole("heading", { level: 1, name: "Albums" });
    await waitFor(() => expect(peopleLink()?.getAttribute("href")).toBe("/people/family"));
  });

  it("is not there when the faces route answers 404, which means faces are not for this account", async () => {
    world.faces = 404;
    openAt(world, "/albums/family");
    await screen.findByRole("heading", { level: 1, name: "Albums" });
    await waitFor(() => expect(world.reads).toContain("/api/v1/libraries/family/faces"));
    expect(peopleLink()).toBeNull();
  });

  it("is not there when the library has faces off, and its address is not found", async () => {
    world.faces = facesOn({ enabled: false });
    openAt(world, "/people/family");
    await screen.findByText("There is nothing at this address.");
    expect(peopleLink()).toBeNull();
    expect(world.reads).not.toContain("/api/v1/libraries/family/people");
  });
});

describe("the People screen", () => {
  it("shows each person as a round face crop with their name and photo count, most photos first", async () => {
    openAt(world, "/people/family");
    const first = await screen.findByRole("link", { name: /Mum/ });
    expect(first.getAttribute("href")).toBe("/people/family/P1");
    expect(within(first).getByText("412 photos")).toBeTruthy();
    expect(first.querySelector("img")?.getAttribute("src")).toBe(`/t/A90/face?box=${face(90).box.join(",")}&size=240`);
    const names = screen.getAllByRole("link").filter((link) => link.getAttribute("href")?.startsWith("/people/family/")).map((link) => link.textContent);
    expect(names).toEqual(["Mum412 photos", "Dad37 photos"]);
  });

  it("says how far finding faces has got while it runs, and offers the review with the count of open questions", async () => {
    world.faces = facesOn({ progress: { done: 1200, total: 5300, running: true }, counts: { people: 2, suggestions: 340, groups: 27, few: 15, skipped: 4, unmatched: 2 } });
    openAt(world, "/people/family");
    expect(await screen.findByText("Finding faces: 1,200 of 5,300 photos")).toBeTruthy();
    const review = screen.getByRole("link", { name: /Review faces/ });
    expect(review.getAttribute("href")).toBe("/faces/family");
    expect(within(review).getByLabelText("44 questions").textContent).toBe("44");
  });

  it("offers the review while only skipped questions are left, without counting them", async () => {
    world.faces = facesOn({ counts: { people: 2, suggestions: 0, groups: 0, few: 0, skipped: 3, unmatched: 0 } });
    openAt(world, "/people/family");
    const review = await screen.findByRole("link", { name: /Review faces/ });
    expect(review.textContent).toBe("Review faces");
  });

  it("offers a reader the people but not the review", async () => {
    world.level = "reader";
    openAt(world, "/people/family");
    await screen.findByRole("link", { name: /Mum/ });
    expect(screen.queryByRole("link", { name: /Review faces/ })).toBeNull();
  });

  it("says no one is named yet, and how to name them", async () => {
    world.people = [];
    openAt(world, "/people/family");
    expect(await screen.findByText("No one is named yet.")).toBeTruthy();
    expect(screen.getByText("Review faces to name the people in your photos.")).toBeTruthy();
  });
});

describe("a person's page", () => {
  it("shows their photos, read with ?person=, in the grid the albums use", async () => {
    openAt(world, "/people/family/P1");
    expect(await screen.findByRole("heading", { level: 1, name: "Mum" })).toBeTruthy();
    await waitFor(() => expect(document.querySelectorAll("[data-asset]").length).toBe(2));
    expect(world.reads.some((read) => read.startsWith("/api/v1/libraries/family/assets?person=P1&"))).toBe(true);
    expect(document.querySelector('[data-asset="A1"]')?.getAttribute("href")).toBe("/people/family/P1/A1");
  });

  it("renames the person with one operation", async () => {
    openAt(world, "/people/family/P1");
    await chooseFromMenu("Rename");
    const dialog = await screen.findByRole("dialog", { hidden: true });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "  Mother  " } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Rename" }));
    await waitFor(() => expect(world.ops).toHaveLength(1));
    expect(world.ops[0]).toMatchObject({ op: "person.rename", args: { person_id: "P1", name: "Mother" } });
    expect((await screen.findByRole("heading", { level: 1, name: "Mother" })).textContent).toBe("Mother");
  });

  it("merges the person into another, chosen by typing a name, and goes on to that person", async () => {
    const { router } = openAt(world, "/people/family/P2");
    await chooseFromMenu("Merge");
    const dialog = await screen.findByRole("dialog", { hidden: true });
    fireEvent.change(within(dialog).getByLabelText("Merge into"), { target: { value: "mu" } });
    fireEvent.keyDown(within(dialog).getByLabelText("Merge into"), { key: "Enter" });
    expect(within(dialog).getByText("Merge Dad into Mum? Every face of Dad becomes Mum's.")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Merge" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/people/family/P1"));
    expect(world.ops).toEqual([expect.objectContaining({ op: "person.merge", args: { person_id: "P2", into: "P1" } })]);
  });

  it("removes the person after asking, and goes back to People", async () => {
    const { router } = openAt(world, "/people/family/P2");
    await chooseFromMenu("Remove");
    const dialog = await screen.findByRole("dialog", { hidden: true });
    expect(within(dialog).getByText("Remove Dad? Their photos stay in the library; their faces are no longer named.")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/people/family"));
    expect(world.ops).toEqual([expect.objectContaining({ op: "person.delete", args: { person_id: "P2" } })]);
    expect(await screen.findByRole("link", { name: /Mum/ })).toBeTruthy();
    expect(screen.queryByRole("link", { name: /Dad/ })).toBeNull();
  });

  it("offers a reader no rename, merge or remove, and no selection", async () => {
    world.level = "reader";
    openAt(world, "/people/family/P1");
    await screen.findByRole("heading", { level: 1, name: "Mum" });
    await waitFor(() => expect(document.querySelectorAll("[data-asset]").length).toBe(2));
    expect(screen.queryByRole("button", { name: "Person actions" })).toBeNull();
    expect(screen.queryByRole("checkbox")).toBeNull();
  });

  it("takes the selected photos out at once as not hers, and puts each back as it was, named or matched", async () => {
    const slow = held();
    world.answers = [slow.promise];
    openAt(world, "/people/family/P1");
    await waitFor(() => expect(shown()).toEqual(["A1", "A2"]));
    act(() => selection.select(["A1", "A2"], world.photos["P1"]!));
    fireEvent.click(await screen.findByRole("button", { name: "Not Mum" }));
    // Before the server answers.
    expect(shown()).toEqual([]);
    expect(selection.count()).toBe(0);
    expect(screen.getByText("2 photos are no longer Mum's.")).toBeTruthy();
    slow.release();
    await waitFor(() => expect(world.ops).toHaveLength(1));
    expect(world.ops[0]).toMatchObject({ op: "face.reject", args: { person_id: "P1", faces: [face(1), face(2)] } });
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(shown()).toEqual(["A1", "A2"]));
    expect(world.ops.slice(1).map((one) => [one.op, one.args])).toEqual([
      ["face.assign", { person_id: "P1", faces: [face(1)] }],
      ["face.clear", { person_id: "P1", faces: [face(2)] }],
    ]);
    expect(screen.queryByText(/no longer Mum's/)).toBeNull();
  });

  it("reads the photos again once the faces are compared again: what was matched from one taken out leaves too", async () => {
    openAt(world, "/people/family/P1");
    await waitFor(() => expect(shown()).toEqual(["A1", "A2"]));
    world.queue = { ...world.queue, current: false };
    act(() => selection.select(["A1"], world.photos["P1"]!.slice(0, 1)));
    fireEvent.click(await screen.findByRole("button", { name: "Not Mum" }));
    await waitFor(() => expect(world.reads.some((one) => one.includes("/faces/queue"))).toBe(true));
    await waitFor(() => expect(shown()).toEqual(["A2"]));
    expect(screen.queryByText(/from it left too/)).toBeNull();
    const like = world.photos["P1"]!;
    world.photos["P1"] = [];
    world.people = world.people.map((one) => (one.person_id === "P1" ? { ...one, faces: one.faces - 249 } : one));
    world.queue = { ...world.queue, current: true };
    await waitFor(() => expect(shown()).toEqual([]), { timeout: 3000 });
    expect(await screen.findByText(/^1 photo is no longer Mum's\. 248 more matched from it left too\.$/)).toBeTruthy();
    // Undone, they come back once the faces are compared again, though the line is gone.
    world.queue = { ...world.queue, current: false };
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(shown()).toEqual(["A1"]));
    world.photos["P1"] = [...world.photos["P1"]!, ...like];
    world.queue = { ...world.queue, current: true };
    await waitFor(() => expect(shown()).toEqual(["A1", "A2"]), { timeout: 3000 });
  });

  it("shows the least sure first when chosen, under no dates, in the address, and in the photo opened from it", async () => {
    const { router } = openAt(world, "/people/family/P1");
    await waitFor(() => expect(shown()).toEqual(["A1", "A2"]));
    expect(document.querySelectorAll("main time").length).toBeGreaterThan(0);
    fireEvent.click(await screen.findByRole("button", { name: "Person actions" }));
    fireEvent.click(await screen.findByRole("menuitemcheckbox", { name: "Least sure first" }));
    await waitFor(() => expect(router.state.location.search).toEqual({ order: "unsure" }));
    await waitFor(() => expect(world.reads.some((read) => read.startsWith("/api/v1/libraries/family/assets?person=P1&order=unsure&"))).toBe(true));
    await waitFor(() => expect(shown()).toEqual(["A1", "A2"]));
    expect(document.querySelectorAll("main time")).toHaveLength(0);
    expect(document.querySelector('[data-asset="A2"]')?.getAttribute("href")).toBe("/people/family/P1/A2?order=unsure");
  });

  it("is not found for someone the library does not have", async () => {
    openAt(world, "/people/family/P9");
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
  });
});

const FAMILY = {
  members: [
    { member_id: "M1", name: "Anna Lin", has_account: true, account_id: "A2", gender: "female", memorial: false, relation: "parent", rename_self: false, has_picture: false },
    { member_id: "M2", name: "Uncle Bo", has_account: false, gender: "male", memorial: true, relation: "aunt_uncle", rename_self: false, has_picture: false },
  ],
  relations: [],
};
const LINKED_TO_ANNA = { member_id: "M1", name: "Anna Lin", has_account: true, relation: "parent", gender: "female" };

/** The page at `at` with the family answered. */
function openWithFamily(at: string) {
  world.family = FAMILY;
  return openAt(world, at);
}

/** What the page says about the person under its heading, fact by fact. */
async function facts(): Promise<string[]> {
  const line = await waitFor(() => {
    const found = document.querySelector("[data-facts]");
    if (found === null) throw new Error("no facts yet");
    return found;
  });
  return Array.from(line.children).map((one) => one.textContent ?? "");
}

describe("who a person in photos is", () => {
  it("shows a linked person's relation to the viewer", async () => {
    world.people = [{ ...mum, member: LINKED_TO_ANNA }, { ...world.people[1]! }];
    openAt(world, "/people/family");
    const link = await screen.findByRole("link", { name: /Mum/ });
    expect(within(link).getByText("Mother")).toBeTruthy();
    expect(within(screen.getByRole("link", { name: /Dad/ })).queryByText("Mother")).toBeNull();
  });

  it("shows who a person is, and lets a writer link, change and unlink it", async () => {
    world.people = [{ ...mum, member: { member_id: "M2", name: "Uncle Bo", has_account: false, relation: "aunt_uncle", gender: "male" } }, world.people[1]!];
    openWithFamily("/people/family/P1");
    await waitFor(async () => expect(await facts()).toEqual(["412 photos", "Uncle Bo", "No account", "Uncle", "In memory"]));

    await chooseFromMenu("Link to someone else");
    const dialog = await screen.findByRole("dialog", { hidden: true });
    expect(within(dialog).getByRole("button", { name: /Uncle Bo/ }).getAttribute("aria-current")).toBe("true");
    fireEvent.click(await within(dialog).findByRole("button", { name: /Anna Lin/ }));
    await waitFor(() => expect(world.ops).toHaveLength(1));
    expect(world.ops[0]).toMatchObject({ op: "person.link", args: { person_id: "P1", member_id: "M1" } });

    await chooseFromMenu("Unlink");
    await waitFor(() => expect(world.ops).toHaveLength(2));
    expect(world.ops[1]).toMatchObject({ op: "person.unlink", args: { person_id: "P1" } });
  });

  it("offers a writer to link a person who is linked to no one, and a reader nothing", async () => {
    openWithFamily("/people/family/P2");
    expect(await screen.findByText("Not linked to anyone in Family & friends.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Link to someone" }));
    expect((await screen.findByRole("dialog", { hidden: true })).getAttribute("aria-label")).toBe("Who is Dad?");
    cleanup();

    world.level = "reader";
    openWithFamily("/people/family/P2");
    await screen.findByRole("heading", { level: 1, name: "Dad" });
    expect(screen.queryByText("Not linked to anyone in Family & friends.")).toBeNull();
    expect(screen.queryByRole("button", { name: "Link to someone" })).toBeNull();
  });

  it("shows a reader the link and no button", async () => {
    world.level = "reader";
    world.people = [{ ...mum, member: LINKED_TO_ANNA }, world.people[1]!];
    openWithFamily("/people/family/P1");
    await waitFor(async () => expect(await facts()).toEqual(["412 photos", "Anna Lin's account", "Mother"]));
    expect(screen.queryByRole("button", { name: "Person actions" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Link to someone" })).toBeNull();
  });

  it("shows why a rename was refused", async () => {
    world.answers.push({ status: 409, error: "Mum keeps their name to themselves." });
    openWithFamily("/people/family/P1");
    await chooseFromMenu("Rename");
    const dialog = await screen.findByRole("dialog", { hidden: true });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Mother" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Rename" }));
    expect(await within(dialog).findByText("Mum keeps their name to themselves.")).toBeTruthy();
    expect(world.ops).toHaveLength(0);
  });
});
