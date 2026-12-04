import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { fill, openAt, refusal, type Route, serverState } from "./world.test-helper";

const leaveFor = vi.hoisted(() => vi.fn());
vi.mock("../../api/client", async (importOriginal) => ({ ...(await importOriginal<typeof import("../../api/client")>()), leaveFor }));
vi.mock("../Login", () => ({ Login: () => <main>login form</main> }));
vi.mock("../Timeline", () => ({ Timeline: ({ slug }: { slug: string }) => <main>timeline {slug}</main> }));

afterEach(() => {
  cleanup();
  leaveFor.mockReset();
  vi.unstubAllGlobals();
});

const PATH = "/settings/server?library=family";
const ORIGINS = "Names people use to reach it, one per line";
const PROXIES = "Trusted proxies, one per line";
const saved = serverState({ origins: { value: ["http://nas.local:8470"], from: "saved" }, trust_proxy: { value: [], from: "default" } });

async function openDialog(routes: Record<string, Route> = {}) {
  const opened = openAt(PATH, { "GET /api/admin/server": { body: saved }, ...routes });
  fireEvent.click(await screen.findByRole("button", { name: "Change where it listens" }));
  return { ...opened, dialog: await screen.findByRole("dialog", { name: "Where the server listens" }) };
}

describe("changing where the server listens", () => {
  it("starts from the current values, sends one value per line, and on 200 goes at once to where the server now answers", async () => {
    const moved = { origin: "http://nas.local:8471", listen: "0.0.0.0:8471", origins: ["http://nas.local:8471"], trust_proxy: ["127.0.0.1"], keep_within_s: 120 };
    const { dialog, sent, reads } = await openDialog({ "POST /api/admin/listen": { body: moved } });
    const listen = within(dialog).getByLabelText("Address and port") as HTMLInputElement;
    expect(listen.value).toBe("127.0.0.1:8470");
    expect((within(dialog).getByLabelText(ORIGINS) as HTMLTextAreaElement).value).toBe("http://nas.local:8470");
    fill(dialog, "Address and port", " 0.0.0.0:8471 ");
    fill(dialog, ORIGINS, "http://nas.local:8471\n\n  http://192.168.1.5:8471 \n");
    fill(dialog, PROXIES, "127.0.0.1");
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save and move there" }));
    await waitFor(() => expect(leaveFor).toHaveBeenCalledWith("http://nas.local:8471/settings/server"));
    expect(sent).toEqual([
      {
        url: "/api/admin/listen",
        method: "POST",
        body: { listen: "0.0.0.0:8471", origins: ["http://nas.local:8471", "http://192.168.1.5:8471"], trust_proxy: ["127.0.0.1"], password: "pw" },
      },
    ]);
    // Nothing is read again from where the server was.
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(reads["/api/admin/server"]).toBe(1);
    expect((within(dialog).getByRole("button", { name: "Save and move there" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("says before saving how a setting that cannot be reached is undone, and that a new port means logging in again", async () => {
    const { dialog } = await openDialog();
    expect(within(dialog).getByText(/^The page then goes to the new address, where you keep the setting\..* within two minutes, it goes back/)).toBeTruthy();
    expect(within(dialog).getByText(/^If the server cannot be reached there .* start it once with --listen/)).toBeTruthy();
    expect(within(dialog).queryByText("When the port changes, you log in again at the new address.")).toBeNull();
    fill(dialog, "Address and port", "127.0.0.1:8471");
    expect(within(dialog).getByText("When the port changes, you log in again at the new address.")).toBeTruthy();
  });

  it("asks for an address and the password before sending anything", async () => {
    const { dialog, sent } = await openDialog();
    fill(dialog, "Address and port", "");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save and move there" }));
    expect(await within(dialog).findByText("Type an address and port.")).toBeTruthy();
    fill(dialog, "Address and port", "127.0.0.1:8471");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save and move there" }));
    expect(await within(dialog).findByText("Type your own password.")).toBeTruthy();
    expect(sent).toHaveLength(0);
  });

  it("empties and focuses a wrong password, and keeps the rest", async () => {
    const { dialog } = await openDialog({ "POST /api/admin/listen": refusal(403, "the password is wrong") });
    fill(dialog, "Address and port", "127.0.0.1:8471");
    fill(dialog, ORIGINS, "http://nas.local:8471");
    fill(dialog, "Your password", "wrong");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save and move there" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("the password is wrong");
    const own = within(dialog).getByLabelText("Your password") as HTMLInputElement;
    await waitFor(() => expect(own.value).toBe(""));
    expect(document.activeElement).toBe(own);
    expect((within(dialog).getByLabelText("Address and port") as HTMLInputElement).value).toBe("127.0.0.1:8471");
    expect((within(dialog).getByLabelText(ORIGINS) as HTMLTextAreaElement).value).toBe("http://nas.local:8471");
    expect(leaveFor).not.toHaveBeenCalled();
  });

  it("shows the sentence of a refusal and keeps everything typed, the password too", async () => {
    const { dialog, world } = await openDialog({ "POST /api/admin/listen": refusal(409, "a backup is running") });
    fill(dialog, "Address and port", "0.0.0.0:8471");
    fill(dialog, "Your password", "pw");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save and move there" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe("a backup is running");
    world.routes["POST /api/admin/listen"] = refusal(400, "cannot listen on 0.0.0.0:8471: Address already in use");
    fireEvent.click(within(dialog).getByRole("button", { name: "Save and move there" }));
    await waitFor(() => expect(within(dialog).getByRole("alert").textContent).toBe("cannot listen on 0.0.0.0:8471: Address already in use"));
    expect((within(dialog).getByLabelText("Address and port") as HTMLInputElement).value).toBe("0.0.0.0:8471");
    expect((within(dialog).getByLabelText("Your password") as HTMLInputElement).value).toBe("pw");
    expect(leaveFor).not.toHaveBeenCalled();
  });

  it("offers no change when login is off, and says why", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: saved } }, { noLogin: true });
    await screen.findByRole("heading", { name: "Where the server listens" });
    expect(screen.queryByRole("button", { name: "Change where it listens" })).toBeNull();
    expect(screen.getByText(/login is off \(--no-login\)/)).toBeTruthy();
  });
});

describe("a change that waits to be kept", () => {
  const pending = { listen: "0.0.0.0:8471", origins: ["http://nas.local:8471"], trust_proxy: [], seconds_left: 95 };

  it("is kept from the new address with one press, and the state read again", async () => {
    const kept = serverState({ listen: { value: "0.0.0.0:8471", from: "saved" }, origins: { value: ["http://nas.local:8471"], from: "saved" } });
    let keptYet = false;
    const { sent, reads } = openAt(PATH, {
      "GET /api/admin/server": () => ({ body: keptYet ? kept : { ...saved, pending: { ...pending, here: true } } }),
      "POST /api/admin/listen/confirm": () => {
        keptYet = true;
        return { status: 204 };
      },
    });
    const box = await screen.findByRole("region", { name: "Keep this setting?" });
    expect(within(box).getByText("0.0.0.0:8471")).toBeTruthy();
    expect(within(box).getByText("http://nas.local:8471")).toBeTruthy();
    expect(within(box).getByText(/^The server listens here and where it did before\. Keep this setting, or in 95 s it goes back/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Change where it listens" })).toBeNull();
    fireEvent.click(within(box).getByRole("button", { name: "Keep this setting" }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Keep this setting?" })).toBeNull());
    expect(sent).toEqual([{ url: "/api/admin/listen/confirm", method: "POST", body: {} }]);
    expect(reads["/api/admin/server"]).toBe(2);
    expect(await screen.findByRole("button", { name: "Change where it listens" })).toBeTruthy();
  });

  it("is not offered to be kept from elsewhere, and says where it is tried", async () => {
    openAt(PATH, { "GET /api/admin/server": { body: { ...saved, pending: { ...pending, here: false } } } });
    const box = await screen.findByRole("region", { name: "Keep this setting?" });
    expect(within(box).getByText(/^The server is trying 0\.0\.0\.0:8471\. The setting is kept only from a page at the new address; unless it is, in 95 s/)).toBeTruthy();
    expect(within(box).queryByRole("button", { name: "Keep this setting" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Change where it listens" })).toBeNull();
  });

  it("shows the sentence of a refused keeping", async () => {
    const refused = "keep this setting from a page that reaches the server where it now listens, 0.0.0.0:8471, by a name it answers to (http://nas.local:8471); this one came to 127.0.0.1:8470";
    openAt(PATH, { "GET /api/admin/server": { body: { ...saved, pending: { ...pending, here: true } } }, "POST /api/admin/listen/confirm": refusal(409, refused) });
    const box = await screen.findByRole("region", { name: "Keep this setting?" });
    fireEvent.click(within(box).getByRole("button", { name: "Keep this setting" }));
    expect((await within(box).findByRole("alert")).textContent).toBe(refused);
  });

  it("says when the time is up that the server went back, and reads its state again", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      let back = false;
      const { reads } = openAt(PATH, { "GET /api/admin/server": () => ({ body: back ? saved : { ...saved, pending: { ...pending, seconds_left: 2, here: true } } }) });
      const box = await screen.findByRole("region", { name: "Keep this setting?" });
      back = true;
      await vi.advanceTimersByTimeAsync(2500);
      expect(within(box).getByText("It was not kept in time: the server has gone back to the setting above.")).toBeTruthy();
      expect(within(box).queryByRole("button", { name: "Keep this setting" })).toBeNull();
      await vi.advanceTimersByTimeAsync(1500);
      await waitFor(() => expect(reads["/api/admin/server"]).toBe(2));
      expect(await screen.findByRole("button", { name: "Change where it listens" })).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });
});
