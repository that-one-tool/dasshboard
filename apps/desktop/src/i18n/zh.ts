/**
 * Simplified Chinese messages. Each part is typed after its English part, so a
 * missing translation is a `tsc` error in the part itself.
 * Placeholders (`{name}`, `{count}`, …) mirror the English keys. Chinese has no
 * plural distinction, so `pluralCategory` always selects the `.other` form; the
 * `.one` forms are kept only to satisfy the shared key set.
 *
 * The strings live in three parts, chosen by the text before the first dot of a
 * key: `zh/files.ts` holds `sftp`; `zh/sidebar.ts` holds `devices`,
 * `validation`, `forwards`, `profiles`, `commands` and `tunnels`;
 * `zh/app.ts` holds all the others.
 */

import type { Messages } from "./en";
import { app } from "./zh/app";
import { sidebar } from "./zh/sidebar";
import { files } from "./zh/files";

export const zh: Messages = { ...app, ...sidebar, ...files };
