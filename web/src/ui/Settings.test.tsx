import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { RadioRow, Row, Rows, SettingsPage, StatusCard } from "./index";

afterEach(cleanup);

describe("StatusCard", () => {
  it("draws a title without an icon with nothing before it", () => {
    render(<StatusCard tone="ok" title="All is well" />);
    const title = screen.getByRole("heading", { name: "All is well" });
    expect(title.parentElement?.previousElementSibling).toBeNull();
  });

  it("colours its icon by its tone", () => {
    render(<StatusCard tone="attention" icon={<svg data-testid="icon" />} title="Not backed up" />);
    expect(screen.getByTestId("icon").parentElement?.className).toContain("text-attention");
  });
});

describe("Row", () => {
  it.each([
    ["ok", "text-good"],
    ["attention", "text-attention"],
    ["bad", "text-danger"],
  ] as const)("with the tone %s colours its icon and not its ground", (tone, colour) => {
    const { container } = render(<Row tone={tone} icon={<svg data-testid="icon" />} label="Backup" hint="A line" />);
    expect(screen.getByTestId("icon").parentElement?.className).toContain(colour);
    expect((container.firstElementChild as HTMLElement).className).not.toMatch(/bg-|text-(good|attention|danger|warn)/);
    expect(screen.getByText("A line").className).toContain("text-muted");
  });

  it("without a tone leaves its icon muted", () => {
    render(<Row icon={<svg data-testid="icon" />} label="Backup" />);
    expect(screen.getByTestId("icon").parentElement?.className).toContain("text-muted");
  });
});

describe("RadioRow", () => {
  it("is found by its label alone and described by its hint", () => {
    const change = vi.fn();
    render(
      <div role="radiogroup" aria-label="Model">
        <Rows>
          <RadioRow name="model" value="small" checked={false} onChange={change} label="Small" hint="Needs less memory" end="200 MB" />
          <RadioRow name="model" value="large" checked onChange={() => {}} label="Large" />
        </Rows>
      </div>,
    );
    const small = screen.getByRole("radio", { name: "Small" });
    expect(document.getElementById(small.getAttribute("aria-describedby") ?? "")?.textContent).toBe("Needs less memory");
    expect(screen.getByRole("radio", { name: "Large" }).hasAttribute("aria-describedby")).toBe(false);
    fireEvent.click(screen.getByText("200 MB"));
    expect(change).toHaveBeenCalledOnce();
  });
});

describe("SettingsPage", () => {
  it("has its actions and its way back in the toolbar", () => {
    const { container } = render(
      <SettingsPage title="Family" actions={<button type="button">Scan</button>} back={<a href="/libraries">Libraries</a>}>
        <p>Body</p>
      </SettingsPage>,
    );
    const toolbar = within(container.querySelector<HTMLElement>("[data-toolbar]")!);
    expect(toolbar.getByRole("button", { name: "Scan" })).toBeTruthy();
    expect(toolbar.getByRole("link", { name: "Libraries" })).toBeTruthy();
  });
});
