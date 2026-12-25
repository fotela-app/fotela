import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider } from "@tanstack/react-router";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { createQueryClient, listenForFocus } from "./api/queries";
import { createAppRouter } from "./router";
import { takeOutcome } from "./shell/outside";
import "./theme.css";

listenForFocus();
const client = createQueryClient();
// Out of the address before the router reads it.
takeOutcome();
const router = createAppRouter();

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={client}>
        <RouterProvider router={router} />
      </QueryClientProvider>
    </StrictMode>,
  );
}
