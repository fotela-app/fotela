import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { encode } from "uqr";
import { QrCode, qrModules } from "./QrCode";

/** The x,y of every module in a path made by QrCode: one `M{x} {y}h1v1h-1z` per dark module. */
function modulesOf(d: string): Set<string> {
  const found = new Set<string>();
  for (const match of d.matchAll(/M(\d+) (\d+)h1v1h-1z/g)) found.add(`${match[1]},${match[2]}`);
  return found;
}

describe("QrCode", () => {
  it("draws exactly the modules uqr gives, inside a quiet zone of four", () => {
    const text = "https://photos.example/join#fi1_" + "ab01".repeat(16);
    const { container } = render(<QrCode text={text} label="QR code of the invitation" />);
    const svg = container.querySelector("svg");
    const paths = container.querySelectorAll("path");
    const code = encode(text, { ecc: "M", border: 0 });
    const n = code.size;

    expect(paths.length).toBe(1);
    expect(svg?.getAttribute("viewBox")).toBe(`0 0 ${n + 8} ${n + 8}`);

    const expected = new Set<string>();
    code.data.forEach((row, y) =>
      row.forEach((dark, x) => {
        if (dark) expected.add(`${x + 4},${y + 4}`);
      }),
    );
    expect(modulesOf(paths[0]?.getAttribute("d") ?? "")).toEqual(expected);
  });

  it("names the code for a screen reader", () => {
    render(<QrCode text="https://photos.example/join#fi1_abc" label="QR code of the invitation" />);
    expect(screen.getByRole("img", { name: "QR code of the invitation" })).toBeTruthy();
  });

  it("gives no code for a text too long to scan easily", () => {
    const text = "a".repeat(400);
    const { container } = render(<QrCode text={text} label="QR code of the invitation" />);
    expect(container.firstChild).toBeNull();
    expect(qrModules(text)).toBeNull();
  });

  it("holds the longest link the page makes", () => {
    // An origin of 100 characters, `/join#`, and a token that fills the rest to 200 characters.
    const text = "https://" + "p".repeat(100 - 8) + "/join#" + "t".repeat(200 - 100 - 6);
    expect(text.length).toBe(200);
    expect(qrModules(text)).not.toBeNull();
  });
});
