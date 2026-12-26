/**
 * Italian messages. Each part is typed after its English part, so a
 * missing translation is a `tsc` error in the part itself. Placeholders
 * (`{name}`, `{count}`, …) and the `.one` / `.other` plural pairs mirror the
 * English keys; Italian treats only 1 as singular (see `pluralCategory`).
 *
 * The strings live in three parts, chosen by the text before the first dot of a
 * key: `it/files.ts` holds `sftp`; `it/sidebar.ts` holds `devices`,
 * `validation`, `forwards`, `profiles`, `commands` and `tunnels`;
 * `it/app.ts` holds all the others.
 */

import type { Messages } from "./en";
import { app } from "./it/app";
import { sidebar } from "./it/sidebar";
import { files } from "./it/files";

export const it: Messages = { ...app, ...sidebar, ...files };
