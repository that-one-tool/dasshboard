/**
 * French messages. Each part is typed after its English part, so a
 * missing translation is a `tsc` error in the part itself. Placeholders
 * (`{name}`, `{count}`, …) and the `.one` / `.other` plural pairs mirror the
 * English keys; French treats 0 and 1 as singular (see `pluralCategory`).
 *
 * The strings live in three parts, chosen by the text before the first dot of a
 * key: `fr/files.ts` holds `sftp`; `fr/sidebar.ts` holds `devices`,
 * `validation`, `forwards`, `profiles`, `commands` and `tunnels`;
 * `fr/app.ts` holds all the others.
 */

import type { Messages } from "./en";
import { app } from "./fr/app";
import { sidebar } from "./fr/sidebar";
import { files } from "./fr/files";

export const fr: Messages = { ...app, ...sidebar, ...files };
