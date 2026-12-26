/**
 * English messages — the SINGLE source of truth for the app's UI copy and, via
 * `keyof typeof en`, for the set of valid message keys. Every other locale
 * (see `fr.ts`) is typed as `Messages`, so adding a key here without translating
 * it there is a compile error, reported in that locale's part itself: the type
 * system guarantees translation completeness.
 *
 * The strings live in three parts, chosen by the text before the first dot of a
 * key: `en/files.ts` holds `sftp`; `en/sidebar.ts` holds `devices`,
 * `validation`, `forwards`, `profiles`, `commands` and `tunnels`;
 * `en/app.ts` holds all the others.
 *
 * Keys are flat, dotted, and grouped by UI area. A message may contain
 * `{placeholder}` tokens interpolated by `t(key, params)`. Countable messages
 * come in `.one` / `.other` pairs selected by `tp(base, count, params)` — the
 * count is available inside them as `{count}`.
 *
 * Default locale: English is what `t()` returns until `setLocale` is called, so
 * unit tests (which never switch locale) assert against these strings.
 */

import { app } from "./en/app";
import { sidebar } from "./en/sidebar";
import { files } from "./en/files";

export const en = { ...app, ...sidebar, ...files } as const;

/** The set of valid message keys, derived from the English source. */
export type MessageKey = keyof typeof en;

/** A complete message table for one locale (every key present). */
export type Messages = Record<MessageKey, string>;
