import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { selection } from "../organise/selection";
import { face, facesOn, makeWorld, openAt, type World } from "../faces/world.test-helper";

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

describe("People in the navigation", () => {
  it("is there when the library finds faces", async () => {
    openAt(world, "/albums/family");
    await screen.findByRole("heading", { name: "Albums" });
    await waitFor(() => expect(peopleLink()?.getAttribute("href")).toBe("/people/family"));
  });

  it("is not there when the faces route answers 404, which means faces are not for this account", async () => {
    world.faces = 404;
    openAt(world, "/albums/family");
    await screen.findByRole("heading", { name: "Albums" });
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
    expect(within(review).getByLabelText("384 questions").textContent).toBe("384");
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
    fireEvent.click(await screen.findByRole("button", { name: "Rename" }));
    const dialog = await screen.findByRole("dialog", { hidden: true });
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "  Mother  " } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Rename" }));
    await waitFor(() => expect(world.ops).toHaveLength(1));
    expect(world.ops[0]).toMatchObject({ op: "person.rename", args: { person_id: "P1", name: "Mother" } });
    expect((await screen.findByRole("heading", { level: 1, name: "Mother" })).textContent).toBe("Mother");
  });

  it("merges the person into another, chosen by typing a name, and goes on to that person", async () => {
    const { router } = openAt(world, "/people/family/P2");
    fireEvent.click(await screen.findByRole("button", { name: "Merge" }));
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
    fireEvent.click(await screen.findByRole("button", { name: "Remove" }));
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
    for (const name of ["Rename", "Merge", "Remove"]) expect(screen.queryByRole("button", { name })).toBeNull();
    expect(screen.queryByRole("checkbox")).toBeNull();
  });

  it("is not found for someone the library does not have", async () => {
    openAt(world, "/people/family/P9");
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
  });
});
