/**
 * Spanish messages. Each part is typed after its English part, so a
 * missing translation is a `tsc` error in the part itself. Placeholders
 * (`{name}`, `{count}`, …) and the `.one` / `.other` plural pairs mirror the
 * English keys; Spanish treats only 1 as singular (see `pluralCategory`).
 *
 * The strings live in three parts, chosen by the text before the first dot of a
 * key: `es/files.ts` holds `sftp`; `es/sidebar.ts` holds `devices`,
 * `validation`, `forwards`, `profiles`, `commands` and `tunnels`;
 * `es/app.ts` holds all the others.
 */

import type { Messages } from "./en";
import { app } from "./es/app";
import { sidebar } from "./es/sidebar";
import { files } from "./es/files";

export const es: Messages = { ...app, ...sidebar, ...files };
