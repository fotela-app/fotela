import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render as plainRender } from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { Avatar } from "./Avatar";

afterEach(cleanup);

/** Rendered with a query client that has read no family yet, so the picture's address carries no version. */
const render = (ui: ReactElement) => plainRender(<QueryClientProvider client={new QueryClient()}>{ui}</QueryClientProvider>);

describe("Avatar", () => {
  it("shows initials, or the member's picture when there is one", () => {
    const plain = render(<Avatar name="anna lee smith" />);
    expect(plain.container.textContent).toBe("AL");
    expect(plain.container.querySelector("img")).toBeNull();
    plain.unmount();

    const withPicture = render(<Avatar name="Anna Lee" memberId="M 1" picture size={56} />);
    const image = withPicture.container.querySelector("img")!;
    expect(image.getAttribute("src")).toBe("/api/v1/members/M%201/picture?size=112");
    expect(image.getAttribute("width")).toBe("56");
    withPicture.unmount();

    const without = render(<Avatar name="Anna Lee" memberId="M1" picture={false} />);
    expect(without.container.querySelector("img")).toBeNull();
    expect(without.container.textContent).toBe("AL");
  });

  it("falls back to initials when the picture does not load", () => {
    const { container } = render(<Avatar name="Anna Lee" memberId="M1" picture />);
    fireEvent.error(container.querySelector("img")!);
    expect(container.querySelector("img")).toBeNull();
    expect(container.textContent).toBe("AL");
  });
});
