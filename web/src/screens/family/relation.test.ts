import { describe, expect, it } from "vitest";
import { RELATIONS, relationWord } from "./relation";

describe("relationWord", () => {
  it("has a word for every relation the server can answer, for each gender", () => {
    for (const relation of RELATIONS) {
      for (const gender of ["female", "male", undefined]) {
        const word = relationWord(relation, gender);
        expect(word, `${relation} ${String(gender)}`).toBeTruthy();
      }
    }
  });

  it("chooses the word by gender", () => {
    expect(relationWord("parent", "female")).toBe("Mother");
    expect(relationWord("parent", undefined)).toBe("Parent");
    expect(relationWord("cousin", "male")).toBe("Cousin");
  });

  it("gives null for no relation and for a key it does not know", () => {
    expect(relationWord(undefined, "female")).toBeNull();
    expect(relationWord("stranger", "male")).toBeNull();
    expect(relationWord("toString", undefined)).toBeNull();
  });
});
