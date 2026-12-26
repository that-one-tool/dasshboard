/**
 * German messages. Each part is typed after its English part, so a
 * missing translation is a `tsc` error in the part itself. Placeholders
 * (`{name}`, `{count}`, …) and the `.one` / `.other` plural pairs mirror the
 * English keys; German treats only 1 as singular (see `pluralCategory`).
 *
 * The strings live in three parts, chosen by the text before the first dot of a
 * key: `de/files.ts` holds `sftp`; `de/sidebar.ts` holds `devices`,
 * `validation`, `forwards`, `profiles`, `commands` and `tunnels`;
 * `de/app.ts` holds all the others.
 */

import type { Messages } from "./en";
import { app } from "./de/app";
import { sidebar } from "./de/sidebar";
import { files } from "./de/files";

export const de: Messages = { ...app, ...sidebar, ...files };
