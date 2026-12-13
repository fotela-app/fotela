import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

// Dates follow the reader's locale (`dateLanguage` in `i18n/index.ts`): the tests read as a British reader would.
Object.defineProperty(globalThis.navigator, "languages", { value: ["en-GB", "en"], configurable: true });

afterEach(() => cleanup());
