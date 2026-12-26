/** The life of the grid's cells: starting them and tearing them down. */

import type { TerminalPane } from "../terminal/pane";

/** One grid cell: the wrapper element (grid item) and its `TerminalPane`. */
export interface Cell {
  wrapper: HTMLElement;
  pane: TerminalPane;
}

/** Creates `count` cells, or `null` when the grid is disposed meanwhile:
 * those cells were never adopted, so the grid's `dispose()` missed them and
 * they are disposed here instead. Likewise when a later cell fails to start. */
export async function createLiveCells(
  count: number,
  build: () => Cell,
  isDisposed: () => boolean,
): Promise<Cell[] | null> {
  const cells: Cell[] = [];
  try {
    return await fillLiveCells(cells, count, build, isDisposed);
  } catch (error) {
    disposeAbandoned(cells);
    throw error;
  }
}

export function destroyCell(cell: Cell): void {
  cell.pane.dispose();
  cell.wrapper.remove();
}

async function fillLiveCells(
  cells: Cell[],
  count: number,
  build: () => Cell,
  isDisposed: () => boolean,
): Promise<Cell[] | null> {
  for (let started = 0; started < count; started++) {
    const cell = build();
    await initOrDispose(cell.pane);
    cells.push(cell);
    if (isDisposed()) return disposeAbandoned(cells);
  }
  return cells;
}

/** Disposes cells the grid never adopted; always `null`. */
function disposeAbandoned(cells: Cell[]): null {
  for (const cell of cells) cell.pane.dispose();
  return null;
}

/** A pane that failed to start is never adopted, so nothing else would end
 * its catalog subscription. */
async function initOrDispose(pane: TerminalPane): Promise<void> {
  try {
    await pane.init();
  } catch (error) {
    pane.dispose();
    throw error;
  }
}
