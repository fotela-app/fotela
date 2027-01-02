// The examples of the face routes' contract (openspec/changes/face-clustering/api.md, 2026-12-05), with each "…"
// filled in, held to the page's shapes, by which the screens' mocked answers (faces/world.test-helper.tsx) are typed.
import { describe, expect, it } from "vitest";
import { asset, facesState, faceQueue, mismatch, namedPeople, personPage } from "./shapes.ts";

const ID = "01JDXK3M8Q4T7W2N5R9B6C0FHZ";
const PERSON = "01JDXR00000000000000000001";

const contractExamples = {
  facesState: {
    enabled: true,
    model: "sface",
    models: [
      { name: "sface", available: true },
      { name: "edgeface", available: false, personal_use_only: true },
    ],
    progress: { done: 1200, total: 5300, running: true },
    counts: { people: 12, suggestions: 340, groups: 27, few: 15, skipped: 4, unmatched: 0 },
  },
  people: { people: [{ person_id: PERSON, name: "Mum", faces: 412, cover: { asset: ID, box: [1200, 800, 900, 1100] } }], more: false },
  queue: {
    suggestions: [
      {
        person_id: PERSON,
        name: "Mum",
        faces: [{ asset: ID, box: [1200, 800, 900, 1100], similarity: 0.71, alike: [{ asset: ID, box: [3000, 800, 900, 1100] }] }],
      },
    ],
    groups: [{ group_id: `${ID}:1200,800,900,1100`, faces: [{ asset: ID, box: [1200, 800, 900, 1100] }], size: 14 }],
    few: [{ group_id: `${ID}:5000,800,900,1100`, faces: [{ asset: ID, box: [5000, 800, 900, 1100] }], size: 3 }],
    skipped: {
      suggestions: [{ person_id: PERSON, name: "Mum", faces: [{ asset: ID, box: [7000, 800, 900, 1100], similarity: 0.64, alike: [] }] }],
      groups: [{ group_id: `${ID}:1200,800,900,1100`, faces: [{ asset: ID, box: [9000, 800, 900, 1100] }], size: 1 }],
    },
    unmatched: [{ person_id: PERSON, verdict: "assign", asset: ID, box: [1200, 800, 900, 1100] }],
    counts: { people: 12, suggestions: 1, groups: 1, few: 1, skipped: 2, unmatched: 1 },
    more: false,
    current: true,
  },
  assetFaces: [
    { box: [1200, 800, 900, 1100], person_id: PERSON, name: "Mum", state: "assigned" },
    { box: [5000, 800, 900, 1100], state: "suggested", person_id: PERSON, name: "Dad" },
    { box: [6000, 800, 900, 1100], state: "suggested", matched: true, person_id: PERSON, name: "Mum" },
    { box: [7000, 800, 900, 1100], state: "unknown" },
  ],
};

describe("the face routes' contract examples", () => {
  it("fit the face state, the people, the queue and an asset with faces", () => {
    expect(mismatch(facesState, contractExamples.facesState)).toBeNull();
    expect(mismatch(namedPeople, contractExamples.people)).toBeNull();
    expect(mismatch(faceQueue, contractExamples.queue)).toBeNull();
    const detail = {
      id: ID,
      mime: "image/jpeg",
      version: "v1",
      thumb: true,
      sort_ts: 1,
      imported_at: "2026-12-05T10:00:00Z",
      favorite: false,
      tags: [],
      albums: [],
      files: [],
      faces: contractExamples.assetFaces,
    };
    expect(mismatch(asset, detail)).toBeNull();
  });

  it("say on a person's photos which faces are theirs", () => {
    const photo = { id: ID, mime: "image/jpeg", version: "v1", thumb: true, person_faces: [{ box: [1200, 800, 900, 1100], named: false }] };
    expect(mismatch(personPage, { items: [photo], more: false })).toBeNull();
  });

  it("allow a person without a cover and an asset without faces, as the contract says", () => {
    expect(mismatch(namedPeople, { people: [{ person_id: PERSON, name: "Mum", faces: 0 }], more: false })).toBeNull();
    expect(mismatch(facesState, { ...contractExamples.facesState, models: [{ name: "sface", available: true }] })).toBeNull();
  });
});
