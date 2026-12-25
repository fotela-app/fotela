import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vitest/config";

const here = (path: string) => fileURLToPath(new URL(path, import.meta.url));

// The running `fotela serve` a development page talks to. It has to be told
// about the page: `fotela serve --listen 127.0.0.1:8470 --origin http://localhost:5173`.
const server = process.env["FOTELA_SERVER"] ?? "http://127.0.0.1:8470";
// The host is passed on as the browser sent it, since that is what the server
// compares with the origins it was given.
const passOn = { target: server, changeOrigin: false };

export default defineConfig(({ mode }) => ({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: {
      // The made-up language (`vite build --mode pseudo`) is for the walk only
      // and never goes into the executable.
      "#catalogue": here(mode === "pseudo" ? "./src/i18n/pseudo.ts" : "./src/i18n/en/index.ts"),
    },
  },
  // The guests' page (`vite build --mode guest`) is a document of its own, served under /c: the
  // share address serves nothing outside it.
  base: mode === "guest" ? "/c/" : "/",
  build: {
    outDir: mode === "pseudo" ? "dist/pseudo" : mode === "guest" ? "dist/guest" : "dist/page",
    emptyOutDir: true,
    rollupOptions: mode === "guest" ? { input: here("./guest.html") } : {},
    // The server's policy allows neither inline script nor `data:`.
    assetsInlineLimit: 0,
    sourcemap: false,
    target: "es2022",
  },
  server: { port: 5173, strictPort: true, proxy: { "/api": passOn, "/t": passOn, "/o": passOn, "/sign-in": passOn } },
  test: {
    environment: "happy-dom",
    include: ["src/**/*.test.{ts,tsx}", "walk/**/*.test.ts", "scripts/**/*.test.mjs"],
    setupFiles: ["src/test-setup.ts"],
    restoreMocks: true,
    unstubGlobals: true,
  },
}));
