/**
 * @vitest-environment happy-dom
 */

import { describe, it, expect, beforeEach } from "vitest";
import { createLiveCells, destroyCell, type Cell } from "./gridCells";
import type { TerminalPane } from "../terminal/pane";

describe("grid cells", () => {
  let log: string[];
  let built: number;

  beforeEach(() => {
    document.body.innerHTML = "";
    log = [];
    built = 0;
  });

  /** A cell whose pane logs its life; `failing` makes that build's start reject. */
  function buildWith(failing = -1): () => Cell {
    return () => {
      const index = built++;
      log.push(`build ${index}`);
      const pane = {
        init: async () => {
          if (index === failing) throw new Error("no listener");
          log.push(`started ${index}`);
        },
        dispose: () => log.push(`dispose ${index}`),
      };
      return { wrapper: document.createElement("div"), pane: pane as unknown as TerminalPane };
    };
  }

  it("starts each pane before building the next one", async () => {
    const cells = await createLiveCells(2, buildWith(), () => false);
    expect(cells).toHaveLength(2);
    expect(log).toEqual(["build 0", "started 0", "build 1", "started 1"]);
  });

  it("disposes each cell and gives null when disposed midway", async () => {
    const cells = await createLiveCells(3, buildWith(), () => built === 2);
    expect(cells).toBeNull();
    expect(log.filter((line) => line.startsWith("dispose"))).toEqual(["dispose 0", "dispose 1"]);
    expect(built).toBe(2);
  });

  it("disposes the failing pane and those before it, then rethrows", async () => {
    await expect(createLiveCells(3, buildWith(1), () => false)).rejects.toThrow("no listener");
    expect(log.filter((line) => line.startsWith("dispose"))).toEqual(["dispose 1", "dispose 0"]);
  });

  it("destroys a cell: disposes its pane and removes its wrapper", () => {
    const cell = buildWith()();
    document.body.append(cell.wrapper);
    destroyCell(cell);
    expect(log).toContain("dispose 0");
    expect(cell.wrapper.isConnected).toBe(false);
  });
});
