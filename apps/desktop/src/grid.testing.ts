/** Helpers shared by the `Grid` tests. */

import type { Grid } from "./grid";
import type { TerminalPane } from "./terminal/pane";

/** Narrow, test-only view of `Grid`'s private surface (mirrors pane.test.ts). */
export interface GridInternals {
  cells: Array<{ wrapper: HTMLElement; pane: TerminalPane }>;
  model: { rows: number; cols: number };
  setPreset(id: string): Promise<void>;
  broadcast: boolean;
  toggleBroadcast(): void;
  onPaneInput(source: TerminalPane, data: string): void;
  focusRing: Grid["focusRing"];
}

export function internals(grid: Grid): GridInternals {
  return grid as unknown as GridInternals;
}

export function domCellCount(): number {
  return document.querySelectorAll(".grid-cell").length;
}

/** Let queued microtasks (the awaited createCell chains) settle. */
export async function flush(): Promise<void> {
  for (let i = 0; i < 5; i++) await Promise.resolve();
}
