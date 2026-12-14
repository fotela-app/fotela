// The guests' page: a document of its own, without the router, the query cache or any screen of the page.
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "../theme.css";
import { GuestApp } from "./GuestApp";

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <GuestApp />
    </StrictMode>,
  );
}
