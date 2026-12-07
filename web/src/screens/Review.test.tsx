import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { selection } from "../organise/selection";
import { face, facesOn, held, makeWorld, openAt, queueOf, type World } from "../faces/world.test-helper";

const ULID = /^[0-9A-HJKMNP-TV-Z]{26}$/;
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

/** The photo of the face asked about now: its crop is the one 224 px wide. */
const asked = () => {
  const crop = Array.from(document.querySelectorAll<HTMLImageElement>("main section img")).find((img) => img.style.width === "224px");
  return crop?.getAttribute("src")?.match(/^\/t\/([^/]+)\/face/)?.[1];
};
const press = (key: string, target: Element = document.body) => fireEvent.keyDown(target, { key });

async function openSuggestions() {
  openAt(world, "/faces/family");
  await screen.findByRole("heading", { name: "Is this Mum?" });
  await waitFor(() => expect(asked()).toBe("A1"));
}

describe("the review of faces, by keyboard", () => {
  it("records Y, N and X for the face asked about and shows the next one at once, before the server answers", async () => {
    const slow = held();
    world.answers = [slow.promise];
    await openSuggestions();
    press("y");
    // The server has not answered the first; the second question is already there.
    expect(asked()).toBe("A2");
    press("n");
    expect(asked()).toBe("A3");
    press("x");
    slow.release();
    await waitFor(() => expect(world.ops).toHaveLength(3));
    expect(world.ops.map((one) => [one.op, one.args])).toEqual([
      ["face.assign", { person_id: "P1", faces: [face(1)] }],
      ["face.reject", { person_id: "P1", faces: [face(2)] }],
      ["face.ignore", { faces: [face(3)], value: true }],
    ]);
    for (const one of world.ops) expect(one.op_id).toMatch(ULID);
    expect(new Set(world.ops.map((one) => one.op_id)).size).toBe(3);
  });

  it("skips with S, saving it, and moves with J and K", async () => {
    await openSuggestions();
    press("j");
    expect(asked()).toBe("A2");
    press("k");
    expect(asked()).toBe("A1");
    press("s");
    expect(asked()).toBe("A2");
    await waitFor(() => expect(world.ops.map((one) => [one.op, one.args])).toEqual([["face.skip", { faces: [face(1)], value: true }]]));
  });

  it("does not bring back a face it answered when the queue, read again, still has it", async () => {
    await openSuggestions();
    press("y");
    // The answer went through, and the queue was read again: the server still proposes A1.
    await waitFor(() => expect(world.ops).toHaveLength(1));
    await waitFor(() => expect(world.reads.filter((read) => read.startsWith("/api/v1/libraries/family/faces/queue")).length).toBeGreaterThan(1));
    expect(asked()).toBe("A2");
  });

  it("undoes the last answer with Z: the decision is cleared and the face is asked again", async () => {
    await openSuggestions();
    press("y");
    expect(asked()).toBe("A2");
    press("z");
    expect(asked()).toBe("A1");
    await waitFor(() => expect(world.ops).toHaveLength(2));
    expect(world.ops.map((one) => [one.op, one.args])).toEqual([
      ["face.assign", { person_id: "P1", faces: [face(1)] }],
      ["face.clear", { person_id: "P1", faces: [face(1)] }],
    ]);
  });

  it("asks again a face taken back with Z after the server had the answer and the queue, read again, no longer lists it", async () => {
    await openSuggestions();
    const queueReads = () => world.reads.filter((one) => one.startsWith("/api/v1/libraries/family/faces/queue")).length;
    const before = queueReads();
    press("y");
    await waitFor(() => expect(queueReads()).toBeGreaterThan(before));
    expect(world.queue.suggestions[0]!.faces.map((one) => one.asset)).toEqual(["A2", "A3"]);
    press("z");
    await waitFor(() => expect(asked()).toBe("A1"));
    await waitFor(() => expect(world.ops.map((one) => one.op)).toEqual(["face.assign", "face.clear"]));
    expect(asked()).toBe("A1");
    press("n");
    expect(asked()).toBe("A2");
    await waitFor(() => expect(world.ops.map((one) => one.op)).toEqual(["face.assign", "face.clear", "face.reject"]));
  });

  it("ignores keys held down, with a modifier, or typed into a field", async () => {
    await openSuggestions();
    fireEvent.keyDown(document.body, { key: "y", repeat: true });
    fireEvent.keyDown(document.body, { key: "y", metaKey: true });
    fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });
    expect(asked()).toBe("A1");
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(world.posts).toEqual([]);
  });

  it("answers with the buttons too: Yes and No", async () => {
    await openSuggestions();
    fireEvent.click(screen.getByRole("button", { name: "Yes" }));
    expect(asked()).toBe("A2");
    fireEvent.click(screen.getByRole("button", { name: "No" }));
    await waitFor(() => expect(world.ops.map((one) => one.op)).toEqual(["face.assign", "face.reject"]));
  });
});

describe("faces alike the one asked about", () => {
  const mumAsked = (faces: { n: number; similarity: number; alike?: number[] }[]) =>
    queueOf({
      suggestions: [{ person_id: "P1", name: "Mum", faces: faces.map((one) => ({ ...face(one.n), similarity: one.similarity, alike: (one.alike ?? []).map(face) })) }],
    });

  it("are shown with it, ticked, and the answer answers them too, but not one unticked; undo takes it all back", async () => {
    world.queue = mumAsked([
      { n: 1, similarity: 0.8, alike: [4, 5, 6] },
      { n: 2, similarity: 0.7 },
    ]);
    await openSuggestions();
    expect(screen.getByText("And 3 more like it. Your answer goes for each one ticked.")).toBeTruthy();
    fireEvent.click(screen.getByRole("checkbox", { name: "Face 2" }));
    press("y");
    expect(asked()).toBe("A2");
    await waitFor(() => expect(world.ops).toHaveLength(1));
    expect(world.ops[0]).toMatchObject({ op: "face.assign", args: { person_id: "P1", faces: [face(1), face(4), face(6)] } });
    // The face left out is asked about on its own, later: the question on screen stays.
    expect(world.queue.suggestions[0]!.faces.map((one) => one.asset)).toEqual(["A5", "A2"]);
    press("z");
    expect(asked()).toBe("A1");
    await waitFor(() => expect(world.ops).toHaveLength(2));
    expect(world.ops[1]).toMatchObject({ op: "face.clear", args: { person_id: "P1", faces: [face(1), face(4), face(6)] } });
  });

  it("are not answered by N when unticked, and X marks the face and those ticked as not a face", async () => {
    world.queue = mumAsked([
      { n: 1, similarity: 0.8, alike: [4] },
      { n: 2, similarity: 0.7, alike: [5] },
    ]);
    await openSuggestions();
    fireEvent.click(screen.getByRole("checkbox", { name: "Face 1" }));
    press("n");
    expect(asked()).toBe("A2");
    press("x");
    await waitFor(() => expect(world.ops).toHaveLength(2));
    expect(world.ops.map((one) => [one.op, one.args])).toEqual([
      ["face.reject", { person_id: "P1", faces: [face(1)] }],
      ["face.ignore", { faces: [face(2), face(5)], value: true }],
    ]);
  });
});

describe("while the server makes its questions again from the latest answers", () => {
  it("the queue is read again until it has, and the question on screen does not change", async () => {
    world.queue = { ...queueOf(), current: false };
    await openSuggestions();
    const queueReads = () => world.reads.filter((one) => one.startsWith("/api/v1/libraries/family/faces/queue")).length;
    const before = queueReads();
    // Proposed again: the face on screen is no longer asked, and another comes first.
    world.queue = queueOf({
      suggestions: [{ person_id: "P1", name: "Mum", faces: [9, 2, 3].map((n) => ({ ...face(n), similarity: 0.9 - n / 100, alike: [] })) }],
    });
    await waitFor(() => expect(queueReads()).toBeGreaterThan(before), { timeout: 2000 });
    expect(asked()).toBe("A1");
    // Moved from, to the first question listed.
    press("j");
    expect(asked()).toBe("A9");
  });
});

describe("answers on their way", () => {
  it("are resent with the same op_id when the answer is lost, and recorded once", async () => {
    world.answers = ["network", 503];
    await openSuggestions();
    press("y");
    await waitFor(() => expect(world.ops).toHaveLength(1));
    expect(world.posts).toHaveLength(3);
    expect(new Set(world.posts.map((one) => one.op_id))).toEqual(new Set([world.ops[0]!.op_id]));
  });

  it("say when they could not be sent, and Try again sends them with their same op_ids", async () => {
    world.answers = ["network", "network", "network", "network"];
    await openSuggestions();
    press("y");
    press("n");
    expect(await screen.findByText("2 answers are not saved yet.")).toBeTruthy();
    expect(world.ops).toEqual([]);
    const lost = world.posts[0]!.op_id;
    // The frame says the server cannot be reached and has its own Try again; this one is the answers'.
    fireEvent.click(within(screen.getByText("2 answers are not saved yet.").closest("output")!).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(world.ops).toHaveLength(2));
    expect(world.ops[0]!.op_id).toBe(lost);
    expect(world.ops.map((one) => one.op)).toEqual(["face.assign", "face.reject"]);
    await waitFor(() => expect(screen.queryByText(/not saved yet/)).toBeNull());
  });

  it("say what the server refused, and the next answers still go", async () => {
    world.answers = [400];
    await openSuggestions();
    press("y");
    press("n");
    expect(await screen.findByText("refused with 400")).toBeTruthy();
    await waitFor(() => expect(world.ops.map((one) => one.op)).toEqual(["face.reject"]));
  });
});

describe("naming a group", () => {
  beforeEach(() => {
    world.queue = queueOf({ suggestions: [] });
    world.faces = facesOn({ counts: { people: 2, suggestions: 0, groups: 1, few: 0, skipped: 0, unmatched: 0 } });
  });

  it("makes a new person and gives them the ticked faces as one record, the unticked ones getting nothing", async () => {
    openAt(world, "/faces/family");
    expect(await screen.findByRole("heading", { name: "Who is this?" })).toBeTruthy();
    fireEvent.click(await screen.findByRole("checkbox", { name: "Face 2" }));
    const name = screen.getByLabelText("Name");
    fireEvent.change(name, { target: { value: "  Ann  " } });
    expect(screen.getByRole("button", { name: "New person: Ann" })).toBeTruthy();
    fireEvent.keyDown(name, { key: "Enter" });
    await waitFor(() => expect(world.ops).toHaveLength(2));
    const [create, assign] = world.ops;
    expect(create).toMatchObject({ op: "person.create", args: { name: "Ann" } });
    const id = (create!.args as { person_id: string }).person_id;
    expect(id).toMatch(ULID);
    expect(assign).toMatchObject({ op: "face.assign", args: { person_id: id, faces: [face(10), face(12)] } });
    expect(create!.op_id).not.toBe(assign!.op_id);
    expect(await screen.findByText("No more questions here.")).toBeTruthy();
  });

  it("gives the faces to the person who already has the typed name, making no second one", async () => {
    openAt(world, "/faces/family");
    const name = await screen.findByLabelText("Name");
    fireEvent.change(name, { target: { value: "mum" } });
    expect(screen.queryByRole("button", { name: /New person/ })).toBeNull();
    fireEvent.keyDown(name, { key: "Enter" });
    await waitFor(() => expect(world.ops).toHaveLength(1));
    expect(world.ops[0]).toMatchObject({ op: "face.assign", args: { person_id: "P1", faces: [face(10), face(11), face(12)] } });
  });

  it("takes the letters typed in the name as a name, not as answers", async () => {
    openAt(world, "/faces/family");
    const name = await screen.findByLabelText("Name");
    for (const key of ["y", "n", "x", "s", "z"]) press(key, name);
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(world.posts).toEqual([]);
    expect(screen.getByRole("heading", { name: "Who is this?" })).toBeTruthy();
  });

  it("marks the ticked faces as not a face or no one known", async () => {
    openAt(world, "/faces/family");
    fireEvent.click(await screen.findByRole("checkbox", { name: "Face 1" }));
    fireEvent.click(screen.getByRole("button", { name: "Not a face / don't know them" }));
    await waitFor(() => expect(world.ops).toHaveLength(1));
    expect(world.ops[0]).toMatchObject({ op: "face.ignore", args: { faces: [face(11), face(12)], value: true } });
  });

  it("undoes the naming of a new person: the faces cleared and the person removed", async () => {
    openAt(world, "/faces/family");
    const name = await screen.findByLabelText("Name");
    fireEvent.change(name, { target: { value: "Ann" } });
    fireEvent.keyDown(name, { key: "Enter" });
    await screen.findByText("No more questions here.");
    press("z");
    expect(await screen.findByRole("heading", { name: "Who is this?" })).toBeTruthy();
    await waitFor(() => expect(world.ops.map((one) => one.op)).toEqual(["person.create", "face.assign", "face.clear", "person.delete"]));
    const id = (world.ops[0]!.args as { person_id: string }).person_id;
    expect(world.ops[3]!.args).toEqual({ person_id: id });
  });

  it("says that only the faces shown are named when the group has more", async () => {
    world.queue = queueOf({ suggestions: [], groups: [{ group_id: "g", faces: [face(10), face(11)], size: 140 }] });
    openAt(world, "/faces/family");
    expect(await screen.findByText(/2 of 140 faces shown: naming them names these\./)).toBeTruthy();
  });
});

describe("groups of a few photos", () => {
  it("are asked apart, in a tab of their own after Who is this?, as a group is", async () => {
    world.queue = queueOf({ few: [{ group_id: "A20:2000,800,900,1100", faces: [20, 21].map(face), size: 2 }] });
    world.faces = facesOn({ counts: { people: 2, suggestions: 3, groups: 1, few: 1, skipped: 0, unmatched: 0 } });
    openAt(world, "/faces/family");
    await screen.findByRole("heading", { name: "Is this Mum?" });
    const tabs = screen.getAllByRole("button", { pressed: false }).concat(screen.getAllByRole("button", { pressed: true }));
    const names = tabs.map((tab) => tab.textContent).filter((text) => /^(Is this|Who is this|In a few photos)/.test(text ?? ""));
    expect(names.sort()).toEqual(["In a few photos1", "Is this…?3", "Who is this?1"]);
    fireEvent.click(screen.getByRole("button", { name: /^In a few photos/ }));
    expect(await screen.findByRole("heading", { name: "Who is this?" })).toBeTruthy();
    expect(screen.getAllByRole("checkbox").map((box) => box.getAttribute("aria-label"))).toEqual(["Face 1", "Face 2"]);
    fireEvent.click(screen.getByRole("button", { name: "Not a face / don't know them" }));
    await waitFor(() => expect(world.ops).toHaveLength(1));
    expect(world.ops[0]).toMatchObject({ op: "face.ignore", args: { faces: [face(20), face(21)], value: true } });
    // The group of many photos is still where it was.
    fireEvent.click(screen.getByRole("button", { name: /^Who is this\?/ }));
    expect(screen.getAllByRole("checkbox")).toHaveLength(3);
  });

  it("are asked first when nothing else is", async () => {
    world.queue = queueOf({ suggestions: [], groups: [], few: [{ group_id: "A20:2000,800,900,1100", faces: [20, 21].map(face), size: 2 }] });
    world.faces = facesOn({ counts: { people: 2, suggestions: 0, groups: 0, few: 1, skipped: 0, unmatched: 0 } });
    openAt(world, "/faces/family");
    expect(await screen.findByRole("heading", { name: "Who is this?" })).toBeTruthy();
    expect(screen.getByRole("button", { name: /^In a few photos/ }).getAttribute("aria-pressed")).toBe("true");
  });
});

describe("the counts on the tabs", () => {
  /** Each tab's name and the number on it, in order. */
  const tabs = () =>
    screen
      .getAllByRole("button")
      .map((one) => one.textContent ?? "")
      .filter((text) => /^(Is this…\?|Who is this\?|In a few photos|To look at)\d/.test(text));
  const queueReads = () => world.reads.filter((one) => one.startsWith("/api/v1/libraries/family/faces/queue")).length;

  it("every tab reads 0 once its questions are answered, before the server answers and after", async () => {
    const slow = held();
    world.answers = [slow.promise];
    world.queue = queueOf({ few: [{ group_id: "A20:2000,800,900,1100", faces: [20, 21].map(face), size: 2 }] });
    await openSuggestions();
    expect(tabs()).toEqual(["Is this…?3", "Who is this?1", "In a few photos1"]);
    press("y");
    expect(tabs()).toEqual(["Is this…?2", "Who is this?1", "In a few photos1"]);
    press("n");
    press("x");
    expect(tabs()).toEqual(["Is this…?0", "Who is this?1", "In a few photos1"]);
    fireEvent.click(screen.getByRole("button", { name: /^Who is this\?/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Not a face / don't know them" }));
    fireEvent.click(screen.getByRole("button", { name: /^In a few photos/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Not a face / don't know them" }));
    expect(tabs()).toEqual(["Is this…?0", "Who is this?0", "In a few photos0"]);
    // The server has every answer, and the queue is read again: still 0.
    const before = queueReads();
    slow.release();
    await waitFor(() => expect(world.ops).toHaveLength(5));
    await waitFor(() => expect(queueReads()).toBeGreaterThan(before));
    expect(world.queue.counts).toMatchObject({ suggestions: 0, groups: 0, few: 0 });
    expect(tabs()).toEqual(["Is this…?0", "Who is this?0", "In a few photos0"]);
  });

  it("a tab counts the questions beyond those listed, and drops by one with each answer", async () => {
    const slow = held();
    world.answers = [slow.promise];
    world.queue = queueOf({ more: true, counts: { people: 2, suggestions: 120, groups: 1, few: 0, skipped: 0, unmatched: 0 } });
    await openSuggestions();
    expect(tabs()).toEqual(["Is this…?120", "Who is this?1", "In a few photos0"]);
    press("y");
    expect(tabs()).toEqual(["Is this…?119", "Who is this?1", "In a few photos0"]);
    slow.release();
  });
});

describe("the status when a list has nothing to ask", () => {
  /** The status, and whether it says it is busy. */
  const status = () => {
    const shown = document.querySelector("main output[aria-busy]");
    return { text: shown?.textContent ?? "", busy: shown?.getAttribute("aria-busy") === "true", turning: shown?.querySelector("[data-busy]") ?? null };
  };

  it("says faces are being found while they are, with a mark that turns except under reduced motion, and asks again once they are found", async () => {
    world.faces = facesOn({ progress: { done: 412, total: 917, running: true } });
    world.queue = queueOf({ suggestions: [], groups: [] });
    openAt(world, "/faces/family");
    await waitFor(() => expect(status().text).toContain("Finding faces: 412 of 917 photos"));
    expect(status().busy).toBe(true);
    expect(status().turning?.className).toContain("animate-spin");
    expect(status().turning?.className).toContain("motion-reduce:animate-none");
    // The progress is said once, in the status.
    expect(screen.getAllByText("Finding faces: 412 of 917 photos")).toHaveLength(1);
    // Finding ends with a face found: the queue is read again, and its question is asked.
    world.faces = facesOn({ progress: { done: 917, total: 917, running: false } });
    world.queue = queueOf({ groups: [] });
    expect(await screen.findByRole("heading", { name: "Is this Mum?" }, { timeout: 5000 })).toBeTruthy();
  }, 10000);

  it("says it is updating while answers are on their way and until the server has asked again from them, then that it is finished", async () => {
    const slow = held();
    world.answers = [slow.promise];
    world.queue = queueOf({ suggestions: [{ person_id: "P1", name: "Mum", faces: [{ ...face(1), similarity: 0.8, alike: [] }] }], groups: [] });
    await openSuggestions();
    press("y");
    expect(status()).toMatchObject({ text: "Updating the questions…", busy: true });
    // Recorded; the server has not yet asked again from it.
    world.queue = { ...world.queue, current: false };
    slow.release();
    await waitFor(() => expect(world.ops).toHaveLength(1));
    await new Promise((resolve) => setTimeout(resolve, 500));
    expect(status()).toMatchObject({ text: "Updating the questions…", busy: true });
    world.queue = { ...world.queue, current: true };
    await waitFor(() => expect(status().text).toBe("No more questions here.All 5,300 photos checked."), { timeout: 2000 });
    expect(status().busy).toBe(false);
    expect(status().turning).toBeNull();
  });

  it("says it is finished when nothing is running, and points to another list with questions left", async () => {
    world.queue = queueOf({ suggestions: [] });
    openAt(world, "/faces/family");
    expect(await screen.findByRole("heading", { name: "Who is this?" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /^Is this…\?/ }));
    await waitFor(() => expect(status()).toMatchObject({ text: "No more questions here.All 5,300 photos checked.", busy: false }));
    expect(screen.getByText("Questions are left in another list:")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Go to Who is this? 1" }));
    expect(await screen.findByRole("heading", { name: "Who is this?" })).toBeTruthy();
  });
});

describe("skipped questions", () => {
  /** Each tab's name and the number on it, in order. */
  const tabs = () =>
    screen
      .getAllByRole("button")
      .map((one) => one.textContent ?? "")
      .filter((text) => /^(Is this…\?|Who is this\?|In a few photos|To look at|Skipped)\d/.test(text));
  const skippedTab = () => screen.queryByRole("button", { name: /^Skipped/ });

  it("are saved, and asked in a Skipped tab after the others, the face and those alike still ticked together", async () => {
    world.queue = queueOf({ suggestions: [{ person_id: "P1", name: "Mum", faces: [{ ...face(1), similarity: 0.8, alike: [face(4), face(5)] }, { ...face(2), similarity: 0.7, alike: [] }] }] });
    await openSuggestions();
    expect(skippedTab()).toBeNull();
    fireEvent.click(await screen.findByRole("checkbox", { name: "Face 2" }));
    press("s");
    expect(asked()).toBe("A2");
    await waitFor(() => expect(world.ops.map((one) => [one.op, one.args])).toEqual([["face.skip", { faces: [face(1), face(4)], value: true }]]));
    await waitFor(() => expect(tabs()).toEqual(["Is this…?1", "Who is this?1", "In a few photos0", "Skipped1"]));
    fireEvent.click(skippedTab()!);
    expect(await screen.findByRole("heading", { name: "Is this Mum?" })).toBeTruthy();
    expect(asked()).toBe("A1");
    // Asked again, the faces alike are with it, ticked, as the server lists them.
    expect(screen.getAllByRole("checkbox").map((box) => (box as HTMLInputElement).checked)).toEqual([true, true]);
  });

  it("are never the first list shown, and a group's ticked faces are skipped, those unticked left open as a name leaves them", async () => {
    world.queue = queueOf({ suggestions: [], skipped: { suggestions: [{ person_id: "P1", name: "Mum", faces: [{ ...face(7), similarity: 0.8, alike: [] }] }], groups: [] } });
    openAt(world, "/faces/family");
    expect(await screen.findByRole("heading", { name: "Who is this?" })).toBeTruthy();
    fireEvent.click(await screen.findByRole("checkbox", { name: "Face 3" }));
    press("s");
    await waitFor(() => expect(world.ops.map((one) => [one.op, one.args])).toEqual([["face.skip", { faces: [face(10), face(11)], value: true }]]));
    await waitFor(() => expect(tabs()).toEqual(["Is this…?0", "Who is this?0", "In a few photos0", "Skipped2"]));
    // The face left unticked is the server's to ask again, at the next visit.
    expect(world.queue.groups.map((group) => group.faces)).toEqual([[face(12)]]);
    fireEvent.click(skippedTab()!);
    expect(await screen.findByRole("heading", { name: "Is this Mum?" })).toBeTruthy();
    press("s");
    expect(await screen.findByRole("heading", { name: "Who is this?" })).toBeTruthy();
    expect(within(document.querySelector("main section")!).getAllByRole("checkbox")).toHaveLength(2);
  });

  it("answered in the Skipped tab are ordinary decisions, S there moves on recording nothing, and Z skips the face again", async () => {
    const skipped = [7, 8].map((n) => ({ ...face(n), similarity: 0.8 - n / 100, alike: [] }));
    world.queue = queueOf({ skipped: { suggestions: [{ person_id: "P1", name: "Mum", faces: skipped }], groups: [] } });
    await openSuggestions();
    expect(tabs()).toEqual(["Is this…?3", "Who is this?1", "In a few photos0", "Skipped2"]);
    fireEvent.click(skippedTab()!);
    await waitFor(() => expect(asked()).toBe("A7"));
    press("s");
    expect(asked()).toBe("A8");
    press("s");
    expect(asked()).toBe("A7");
    press("y");
    expect(asked()).toBe("A8");
    expect(tabs()).toEqual(["Is this…?3", "Who is this?1", "In a few photos0", "Skipped1"]);
    await waitFor(() => expect(world.ops.map((one) => one.op)).toEqual(["face.assign"]));
    press("z");
    expect(asked()).toBe("A7");
    await waitFor(() =>
      expect(world.ops.map((one) => [one.op, one.args])).toEqual([
        ["face.assign", { person_id: "P1", faces: [face(7)] }],
        ["face.clear", { person_id: "P1", faces: [face(7)] }],
        ["face.skip", { faces: [face(7)], value: true }],
      ]),
    );
  });

  it("are taken back with Z: the question is asked where it was, and the Skipped tab goes", async () => {
    await openSuggestions();
    press("s");
    await waitFor(() => expect(tabs()).toContain("Skipped1"));
    press("z");
    expect(asked()).toBe("A1");
    await waitFor(() => expect(world.ops.map((one) => [one.op, one.args.value])).toEqual([["face.skip", true], ["face.skip", false]]));
    expect(tabs()).toEqual(["Is this…?3", "Who is this?1", "In a few photos0"]);
    await waitFor(() => expect(world.queue.counts.skipped).toBe(0));
    expect(tabs()).toEqual(["Is this…?3", "Who is this?1", "In a few photos0"]);
  });
});

describe("decisions that match no face", () => {
  it("are listed with the photo to open, and Forget clears the decision", async () => {
    world.queue = queueOf({ suggestions: [], groups: [], unmatched: [{ person_id: "P1", verdict: "assign", asset: "A7", box: face(7).box }] });
    world.faces = facesOn({ counts: { people: 2, suggestions: 0, groups: 0, few: 0, skipped: 0, unmatched: 1 } });
    openAt(world, "/faces/family");
    const entry = (await screen.findByText("Named Mum")).closest("li")!;
    expect(within(entry).getByRole("link", { name: "Open photo" }).getAttribute("href")).toBe("/photos/family/A7");
    fireEvent.click(within(entry).getByRole("button", { name: "Forget" }));
    await waitFor(() => expect(world.ops).toHaveLength(1));
    expect(world.ops[0]).toMatchObject({ op: "face.clear", args: { person_id: "P1", faces: [face(7)] } });
    await waitFor(() => expect(screen.queryByText("Named Mum")).toBeNull());
  });
});

describe("who may review", () => {
  it("a reader may not: the address is not found and nothing is read", async () => {
    world.level = "reader";
    openAt(world, "/faces/family");
    expect(await screen.findByText("There is nothing at this address.")).toBeTruthy();
    expect(world.reads.some((read) => read.includes("/faces/queue"))).toBe(false);
  });
});
