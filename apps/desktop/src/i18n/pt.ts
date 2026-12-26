/**
 * Portuguese messages. Each part is typed after its English part, so a
 * missing translation is a `tsc` error in the part itself. Placeholders
 * (`{name}`, `{count}`, …) and the `.one` / `.other` plural pairs mirror the
 * English keys; Portuguese treats only 1 as singular (see `pluralCategory`).
 *
 * The strings live in three parts, chosen by the text before the first dot of a
 * key: `pt/files.ts` holds `sftp`; `pt/sidebar.ts` holds `devices`,
 * `validation`, `forwards`, `profiles`, `commands` and `tunnels`;
 * `pt/app.ts` holds all the others.
 */

import type { Messages } from "./en";
import { app } from "./pt/app";
import { sidebar } from "./pt/sidebar";
import { files } from "./pt/files";

export const pt: Messages = { ...app, ...sidebar, ...files };
