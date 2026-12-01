import { common } from "./common";
import { shell } from "./shell";
import { login } from "./login";
import { account } from "./account";
import { devices } from "./devices";
import { accounts } from "./accounts";
import { zones } from "./zones";
import { timeline } from "./timeline";
import { viewer } from "./viewer";
import { trash } from "./trash";
import { backup } from "./backup";

export const catalogue = { language: "en-GB", messages: { common, shell, login, account, devices, accounts, zones, timeline, viewer, trash, backup } } as const;
export type Messages = typeof catalogue.messages;
