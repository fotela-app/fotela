// A sign-in service to stand in for the one of `[sign_in]` in `config.toml`: OpenID Connect's answer as a form, and nothing more.
import { generateKeyPairSync, sign } from "node:crypto";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";

export type Service = {
  /** Where a browser finds it: a name other than the fotela server's, so that it is another site. */
  url: string;
  /** The `[sign_in]` table for this service. */
  table: string;
  /** Who is signed in at the service: the id it names. `null`: it says the person did not sign in. */
  who: string | null;
  /** Whether its page sends the answer by itself, as one does for a person already signed in there. */
  asksFirst: boolean;
  /** The questions asked so far, oldest first. */
  asked: URLSearchParams[];
  stop(): Promise<void>;
};

const b64 = (text: string) => Buffer.from(text).toString("base64url");

/** Characters that mean something in a page, as text. */
const text = (raw: string) => raw.replace(/[&<>"']/g, (found) => `&#${found.charCodeAt(0)};`);

/** Starts it on a free port of this computer. `url`: where a browser reaches it, when that is not straight at that port. */
export async function startService(name: string, url?: string, port = 0): Promise<Service> {
  const { publicKey, privateKey } = generateKeyPairSync("ec", { namedCurve: "P-256" });
  const jwks = JSON.stringify({ keys: [{ ...publicKey.export({ format: "jwk" }), kid: "walk", use: "sig", alg: "ES256" }] });

  const server: Server = createServer((request, response) => {
    const address = new URL(request.url ?? "/", service.url);
    if (address.pathname !== "/authorize") {
      // A browser asks for its icon.
      response.writeHead(204).end();
      return;
    }
    const asked = address.searchParams;
    service.asked.push(asked);
    const back = asked.get("redirect_uri") ?? "";
    const now = Math.floor(Date.now() / 1000);
    const claims = {
      iss: service.url,
      sub: service.who,
      aud: asked.get("client_id"),
      nonce: asked.get("nonce"),
      iat: now,
      exp: now + 300,
      auth_time: now,
    };
    const signed = `${b64(JSON.stringify({ alg: "ES256", kid: "walk", typ: "JWT" }))}.${b64(JSON.stringify(claims))}`;
    const signature = sign("sha256", Buffer.from(signed), { key: privateKey, dsaEncoding: "ieee-p1363" }).toString("base64url");
    const answer = service.who === null ? { error: "access_denied" } : { id_token: `${signed}.${signature}` };
    const fields = Object.entries({ ...answer, state: asked.get("state") ?? "" });
    const inputs = fields.map(([field, value]) => `<input type="hidden" name="${field}" value="${text(value)}">`).join("");
    const itself = service.asksFirst ? "" : "<script>document.forms[0].submit()</script>";
    response.writeHead(200, { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" });
    response.end(
      `<!doctype html><html lang="en"><title>${text(name)}</title><h1>${text(name)}</h1>` +
        `<form method="post" action="${text(back)}">${inputs}<button>Continue</button></form>${itself}</html>`,
    );
  });
  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(port, "127.0.0.1", resolve);
  });
  const service: Service = {
    // The server walked is at 127.0.0.1: `localhost` is another site to a browser.
    url: url ?? `http://localhost:${(server.address() as AddressInfo).port}`,
    table: "",
    who: null,
    asksFirst: false,
    asked: [],
    stop: () =>
      new Promise((resolve) => {
        server.close(() => resolve());
        server.closeAllConnections();
      }),
  };
  service.table = `[sign_in]\nname = ${JSON.stringify(name)}\nissuer = "${service.url}"\nauthorize = "${service.url}/authorize"\njwks = '''${jwks}'''\n`;
  return service;
}
