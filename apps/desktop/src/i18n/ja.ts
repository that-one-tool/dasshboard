/**
 * Japanese messages. Each part is typed after its English part, so a
 * missing translation is a `tsc` error in the part itself. Placeholders
 * (`{name}`, `{count}`, …) mirror the English keys. Japanese has no plural
 * distinction, so `pluralCategory` always selects the `.other` form; the `.one`
 * forms are kept only to satisfy the shared key set.
 *
 * The strings live in three parts, chosen by the text before the first dot of a
 * key: `ja/files.ts` holds `sftp`; `ja/sidebar.ts` holds `devices`,
 * `validation`, `forwards`, `profiles`, `commands` and `tunnels`;
 * `ja/app.ts` holds all the others.
 */

import type { Messages } from "./en";
import { app } from "./ja/app";
import { sidebar } from "./ja/sidebar";
import { files } from "./ja/files";

export const ja: Messages = { ...app, ...sidebar, ...files };
