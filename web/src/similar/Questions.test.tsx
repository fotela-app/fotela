import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../api/queries";
import { t } from "../i18n";
import { serverState } from "../screens/console/world.test-helper";
import { Questions } from "./Questions";

type World = { before?: { speed: string; external: boolean }; hasExternal?: boolean; fixed?: string[]; refusal?: string };

function open(where: "wizard" | "page", { before, hasExternal = false, fixed = [], refusal }: World = {}) {
  const sent: unknown[] = [];
  const calls: string[] = [];
  const answered = vi.fn();
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      calls.push(url);
      const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
      const settings = { asked: before !== undefined, on: false, speed: "low", external: false, ...before, has_external: hasExternal, libraries: [] };
      if (url === "/api/v1/session") return json({ setup: false, no_login: false, account: { account_id: "A1", login: "anna", name: "Anna", role: "administrator" } });
      if (url === "/api/admin/server") return json(serverState({ fixed }));
      if (url === "/api/admin/similar") {
        if (init?.method !== "POST") return json(settings);
        sent.push(JSON.parse(init.body as string));
        return refusal === undefined ? json({ ...settings, asked: true }) : json({ error: refusal }, 409);
      }
      return json({ error: "unknown" }, 404);
    }),
  );
  render(
    <QueryClientProvider client={createQueryClient()}>
      <Questions where={where} onAnswered={answered} />
    </QueryClientProvider>,
  );
  return { sent, calls, answered };
}

const radio = (name: string) => screen.getByRole("radio", { name }) as HTMLInputElement;
const choose = (name: string) => fireEvent.click(radio(name));
const press = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const externalSwitch = () => screen.queryByRole("switch", { name: t("similar.external") });
/** What is fixed has been read, and what follows from it is drawn. */
const settled = async (calls: string[]) => {
  await waitFor(() => expect(calls).toContain("/api/admin/server"));
  await new Promise((done) => setTimeout(done, 20));
};

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("the questions about duplicates", () => {
  it.each([
    ["nothing changed", () => {}, { on: true, speed: "low", external: false }],
    ["Normal", () => choose(t("similar.speedNormal")), { on: true, speed: "normal", external: false }],
    [
      "Full with the external libraries",
      () => {
        choose(t("similar.speedFull"));
        fireEvent.click(externalSwitch() as HTMLElement);
      },
      { on: true, speed: "full", external: true },
    ],
    ["Not now", () => choose(t("similar.notNow")), { on: false }],
  ])("each answer is sent as it was chosen: %s", async (_, chooses, body) => {
    const { sent, answered } = open("wizard");
    expect(radio(t("similar.yes")).checked).toBe(true);
    expect(radio(t("similar.speedLow")).checked).toBe(true);
    expect(screen.queryByRole("radio", { name: t("similar.speedPaused") })).toBeNull();
    chooses();
    press(t("similar.proceed"));
    await waitFor(() => expect(answered).toHaveBeenCalledOnce());
    expect(sent).toEqual([body]);
  });

  it.each([
    ["normal", "normal"],
    ["paused", "low"],
  ])("turned on again it begins with what was chosen before: %s", async (was, speed) => {
    const { sent, answered } = open("page", { before: { speed: was, external: true }, hasExternal: true });
    await waitFor(() => expect((externalSwitch() as HTMLInputElement | null)?.checked).toBe(true));
    press(t("similar.turnOn"));
    await waitFor(() => expect(answered).toHaveBeenCalledOnce());
    expect(sent).toEqual([{ on: true, speed, external: true }]);
  });

  it("asks nothing about speed or libraries once Not now is chosen", () => {
    open("wizard");
    screen.getByText(`${t("similar.beginsLater")} ${t("similar.needsSearch")}`);
    choose(t("similar.notNow"));
    expect(screen.queryByRole("radio", { name: t("similar.speedLow") })).toBeNull();
    expect(externalSwitch()).toBeNull();
    screen.getByText(t("similar.notNowHint"));
  });

  it("says a refusal and loses nothing that was chosen", async () => {
    const { answered } = open("wizard", { refusal: "It is fixed." });
    choose(t("similar.speedFull"));
    press(t("similar.proceed"));
    expect((await screen.findByRole("alert")).textContent).toBe("It is fixed.");
    expect(radio(t("similar.speedFull")).checked).toBe(true);
    expect(answered).not.toHaveBeenCalled();
  });

  it("the switch for external libraries is not there where the folders are fixed", async () => {
    const { sent, calls } = open("wizard", { fixed: ["folders"] });
    await settled(calls);
    await waitFor(() => expect(externalSwitch()).toBeNull());
    press(t("similar.proceed"));
    await waitFor(() => expect(sent).toEqual([{ on: true, speed: "low", external: false }]));
  });

  it("keeps the switch where there are external libraries, also with the folders fixed", async () => {
    const { calls } = open("wizard", { fixed: ["folders"], hasExternal: true });
    await settled(calls);
    await waitFor(() => expect(externalSwitch()).not.toBeNull());
  });

  it("on the page the same questions turn it on", async () => {
    const { sent, calls, answered } = open("page", { hasExternal: true });
    screen.getByRole("heading", { level: 2, name: t("similar.askTitle") });
    expect(screen.queryByRole("radio", { name: t("similar.notNow") })).toBeNull();
    expect(screen.queryByRole("radio", { name: t("similar.yes") })).toBeNull();
    screen.getByText(t("similar.needsSearch"));
    await waitFor(() => expect(externalSwitch()).not.toBeNull());
    await settled(calls);
    choose(t("similar.speedNormal"));
    fireEvent.click(externalSwitch() as HTMLElement);
    press(t("similar.turnOn"));
    await waitFor(() => expect(answered).toHaveBeenCalledOnce());
    expect(sent).toEqual([{ on: true, speed: "normal", external: true }]);
  });

  it("offers no switch on the page where there is no external library", async () => {
    const { calls } = open("page");
    await settled(calls);
    expect(externalSwitch()).toBeNull();
  });
});
