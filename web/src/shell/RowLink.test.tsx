import { createMemoryHistory, createRootRoute, createRoute, createRouter, RouterProvider } from "@tanstack/react-router";
import { cleanup, render, screen } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { BackLink, RowLink } from "./RowLink";

afterEach(cleanup);

/** `part` on a page of a router that has the section it leads to. */
function show(part: ReactNode) {
  const root = createRootRoute();
  const page = createRoute({ getParentRoute: () => root, path: "/", component: () => <>{part}</> });
  const section = createRoute({ getParentRoute: () => root, path: "/settings/$section" });
  const router = createRouter({ routeTree: root.addChildren([page, section]), history: createMemoryHistory({ initialEntries: ["/"] }) });
  // The router of this test is not the app's, whose addresses the provider's type expects.
  render(<RouterProvider router={router as never} />);
}

const devices = { to: "/settings/$section", params: { section: "devices" }, search: { library: "family" } } as const;

describe("RowLink", () => {
  it("is one link to its page, whose name has its label", async () => {
    show(
      <RowLink link={devices} icon={<svg aria-hidden="true" />} label="Devices" hint="Phones and browsers" tone="attention" description="One is new">
        2 devices
      </RowLink>,
    );
    const link = await screen.findByRole("link", { name: /Devices/ });
    expect(screen.getAllByRole("link")).toHaveLength(1);
    expect(link.getAttribute("href")).toBe("/settings/devices?library=family");
    expect(link.getAttribute("aria-description")).toBe("One is new");
    expect(link.textContent).toBe("DevicesPhones and browsers2 devices");
    expect(link.querySelector("svg")?.parentElement?.className).toContain("text-attention");
  });
});

describe("BackLink", () => {
  it("is a link that has its label as name and tooltip", async () => {
    show(<BackLink link={devices} label="Devices" />);
    const link = await screen.findByRole("link", { name: "Devices" });
    expect(link.getAttribute("title")).toBe("Devices");
    expect(link.getAttribute("href")).toBe("/settings/devices?library=family");
  });
});
