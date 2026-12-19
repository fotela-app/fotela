import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { dropped, EXTENSIONS, sort, type Found } from "./files";
import { SAID } from "./UploadPanel";

const crates = resolve(import.meta.dirname, "..", "..", "..", "crates");
const found = (name: string, folder = ""): Found => ({ file: new File(["x"], name), folder });
const names = (units: File[][]) => units.map((unit) => unit.map((file) => file.name));

describe("which files are sent", () => {
  it("knows the same extensions as the server", () => {
    const source = readFileSync(resolve(crates, "fotela/src/upload.rs"), "utf8");
    const list = /const GUEST_EXTENSIONS: \[&str; \d+\] = \[([^\]]*)\]/.exec(source)?.[1] ?? "";
    expect([...EXTENSIONS].sort()).toEqual([...list.matchAll(/"(\w+)"/g)].map((one) => one[1]).sort());
  });

  it("knows the importer's sentences it says in its own words", () => {
    const source = readFileSync(resolve(crates, "fotela-core/src/import.rs"), "utf8");
    for (const sentence of Object.keys(SAID)) expect(source).toContain(`"${sentence}"`);
  });

  it("makes one Live Photo of a picture and a video of one name in one folder, the picture first", () => {
    expect(names(sort([found("IMG_1.MOV"), found("IMG_1.heic"), found("IMG_2.jpg")]).units)).toEqual([["IMG_1.heic", "IMG_1.MOV"], ["IMG_2.jpg"]]);
  });

  it("keeps files of one name in two folders apart", () => {
    expect(names(sort([found("IMG_1.HEIC", "/a"), found("IMG_1.MOV", "/b")]).units)).toEqual([["IMG_1.HEIC"], ["IMG_1.MOV"]]);
  });

  it("keeps apart what is more than a picture and a video of one name", () => {
    expect(names(sort([found("a.dng"), found("a.jpg"), found("a.mov")]).units)).toEqual([["a.dng"], ["a.jpg"], ["a.mov"]]);
  });

  it("turns away what is no photo, and says nothing of hidden files", () => {
    const { units, refused } = sort([found("notes.txt"), found(".DS_Store"), found("._IMG_1.JPG"), found("jpg"), found("IMG_1.JPG")]);
    expect(names(units)).toEqual([["IMG_1.JPG"]]);
    expect(refused.map((file) => file.name)).toEqual(["notes.txt", "jpg"]);
  });

  it("reads a dropped folder to its end, the folders in it included", async () => {
    const file = (name: string) => ({ isFile: true, name, file: (give: (file: File) => void) => give(new File(["x"], name)) });
    const folder = (fullPath: string, pieces: unknown[][]) => ({
      isFile: false,
      name: fullPath.split("/").at(-1),
      fullPath,
      createReader: () => ({ readEntries: (give: (some: unknown[]) => void) => give(pieces.shift() ?? []) }),
    });
    const trip = folder("/trip", [[file("a.jpg")], [file("b.jpg"), folder("/trip/day", [[file("a.mov")]]), folder("/trip/.hidden", [[file("c.jpg")]])]]);
    const data = { items: [{ kind: "file", webkitGetAsEntry: () => trip }, { kind: "string" }] } as unknown as DataTransfer;
    expect((await dropped(data)).map((one) => `${one.folder}/${one.file.name}`)).toEqual(["/trip/a.jpg", "/trip/b.jpg", "/trip/day/a.mov"]);
  });
});
