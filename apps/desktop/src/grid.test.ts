/**
 * @vitest-environment happy-dom
 *
 * DOM-lifecycle regression tests for the multi-pane `Grid`. These cover
 * "listener/observer cleanup when panes are destroyed", which previously had
 * no automated coverage:
 *
 *   1. A grid shrink disposes every dropped pane and leaves no orphaned
 *      `.grid-cell` DOM nodes.
 *   2. `Grid.dispose()` disposes every pane and clears the grid.
 *   3. Overlapping `setPreset` calls (a rapid double-click) must NOT orphan
 *      cells — the re-entrancy guard keeps `this.cells` and the DOM in agreement.
 *      This test FAILS if the guard in `setPreset` is removed.
 *
 * Uses the same happy-dom + `vi.mock("./ipc", ...)` pattern as `pane.test.ts`.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";

vi.mock("./ipc", async () => (await import("./grid.mocks.testing")).ipcMock);

// Imported after the mock is registered so the module graph uses it.
import { Grid } from "./grid";
import { onSessionStatus } from "./ipc";
import { DeviceCatalog } from "./devices/deviceCatalog";
import { ipcDevicesPort } from "./devices/devicesPort";
import type { TerminalPane } from "./terminal/pane";
import { domCellCount, flush, internals, type GridInternals } from "./grid.testing";

/** The device list every grid under test reads (over the mocked `listDevices`). */
let catalog: DeviceCatalog;

beforeEach(async () => {
  catalog = new DeviceCatalog(ipcDevicesPort);
  await catalog.refresh();
});

function makeGrid(): Grid {
  const root = document.querySelector<HTMLElement>("#pane-root");
  if (!root) throw new Error("test: #pane-root not found");
  return new Grid(root, { catalog });
}

describe("Grid pane teardown", () => {
  beforeEach(() => {
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  /** The unsubscribe of each pane built from now on, in build order. */
  function trackUnsubscribes(): Array<ReturnType<typeof vi.fn>> {
    const unsubscribes: Array<ReturnType<typeof vi.fn>> = [];
    const subscribe = catalog.subscribe.bind(catalog);
    vi.spyOn(catalog, "subscribe").mockImplementation((listener) => {
      const unsubscribe = vi.fn(subscribe(listener));
      unsubscribes.push(unsubscribe);
      return unsubscribe;
    });
    return unsubscribes;
  }

  it("disposes the cells already built when a later one fails, and keeps its own", async () => {
    const grid = makeGrid();
    await grid.init();
    const unsubscribes = trackUnsubscribes();
    vi.mocked(onSessionStatus)
      .mockResolvedValueOnce(() => {})
      .mockResolvedValueOnce(() => {})
      .mockRejectedValueOnce(new Error("no listener"));

    await expect(internals(grid).setPreset("2x2")).rejects.toThrow("no listener");

    expect(unsubscribes.map((unsubscribe) => unsubscribe.mock.calls.length)).toEqual([1, 1, 1]);
    expect(internals(grid).cells).toHaveLength(1);
    expect(domCellCount()).toBe(1);
  });

  it("disposes a pane whose init fails, so it stops following the catalog", async () => {
    const unsubscribes = trackUnsubscribes();
    vi.mocked(onSessionStatus).mockRejectedValueOnce(new Error("no listener"));

    await expect(makeGrid().init()).rejects.toThrow("no listener");

    expect(unsubscribes).toHaveLength(1);
    expect(unsubscribes[0]).toHaveBeenCalledTimes(1);
  });

  it("disposes every dropped pane and leaves no orphaned cells on a shrink", async () => {
    const grid = makeGrid();
    await grid.init();

    await internals(grid).setPreset("2x2");
    expect(internals(grid).cells.length).toBe(4);
    expect(domCellCount()).toBe(4);

    // Spy on the three panes that a 2x2 → 1x1 shrink must drop.
    const dropped = internals(grid).cells.slice(1);
    const spies = dropped.map((c) => vi.spyOn(c.pane, "dispose"));

    await internals(grid).setPreset("1x1");

    for (const spy of spies) expect(spy).toHaveBeenCalledTimes(1);
    expect(internals(grid).cells.length).toBe(1);
    expect(domCellCount()).toBe(1);
  });

  it("Grid.dispose() disposes all panes and clears the grid", async () => {
    const grid = makeGrid();
    await grid.init();
    await internals(grid).setPreset("2x2");

    const spies = internals(grid).cells.map((c) =>
      vi.spyOn(c.pane, "dispose"),
    );
    grid.dispose();

    for (const spy of spies) expect(spy).toHaveBeenCalledTimes(1);
    expect(internals(grid).cells.length).toBe(0);
    expect(domCellCount()).toBe(0);
  });

  it("ignores a re-entrant setPreset so no cells are orphaned (guard)", async () => {
    const grid = makeGrid();
    await grid.init();

    // Two overlapping transitions (a rapid double / double-preset click): fire
    // the second WITHOUT awaiting the first. The guard must make the second a
    // no-op; without it, the later-finishing call overwrites `this.cells` and
    // orphans DOM cells the other appended. The model count and DOM count must
    // stay in agreement.
    const p1 = internals(grid).setPreset("2x2");
    const p2 = internals(grid).setPreset("3x2");
    await Promise.all([p1, p2]);
    await flush();

    expect(internals(grid).cells.length).toBe(domCellCount());
  });
});

describe("Grid broadcast mode", () => {
  beforeEach(() => {
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  it("fans locally-typed input to the other panes only, and only when on", async () => {
    const grid = makeGrid();
    await grid.init();
    await internals(grid).setPreset("1x2"); // two panes
    await flush();

    const gi = internals(grid);
    expect(gi.cells.length).toBe(2);
    const paneA = gi.cells[0]!.pane;
    const paneB = gi.cells[1]!.pane;

    // Stub each pane's PTY-write and its connected-state so we can assert the
    // fan-out without a live session. Both start "connected".
    const sendA = vi.fn();
    const sendB = vi.fn();
    paneA.sendInput = sendA;
    paneB.sendInput = sendB;
    paneA.isConnected = () => true;
    paneB.isConnected = () => true;

    // Broadcast OFF: a keystroke in pane A goes nowhere else.
    gi.onPaneInput(paneA, "x");
    expect(sendA).not.toHaveBeenCalled();
    expect(sendB).not.toHaveBeenCalled();

    // Broadcast ON: pane A's input reaches pane B, but not pane A itself
    // (the source already wrote it to its own PTY in its onData handler).
    gi.toggleBroadcast();
    expect(gi.broadcast).toBe(true);
    gi.onPaneInput(paneA, "ls\r");
    expect(sendB).toHaveBeenCalledWith("ls\r");
    expect(sendA).not.toHaveBeenCalled();

    // A DISCONNECTED pane is skipped even while broadcasting.
    sendB.mockClear();
    paneB.isConnected = () => false;
    gi.onPaneInput(paneA, "z");
    expect(sendB).not.toHaveBeenCalled();
    paneB.isConnected = () => true;

    // Toggling off stops the fan-out again.
    gi.toggleBroadcast();
    sendB.mockClear();
    gi.onPaneInput(paneA, "y");
    expect(sendB).not.toHaveBeenCalled();
  });

  it("keeps the broadcast state across a language re-render (retranslate)", async () => {
    const grid = makeGrid();
    await grid.init();
    const gi = internals(grid);
    gi.toggleBroadcast();
    expect(gi.broadcast).toBe(true);

    grid.retranslate();

    // The rebuilt toolbar button reflects the still-on state.
    const btn = document.querySelector<HTMLButtonElement>(".grid-broadcast-btn");
    expect(btn?.classList.contains("grid-broadcast-active")).toBe(true);
    expect(btn?.getAttribute("aria-pressed")).toBe("true");
    expect(document.querySelector(".grid-container")?.classList.contains("grid-broadcasting")).toBe(true);
  });
});

describe("Grid command targets", () => {
  beforeEach(() => {
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  async function twoPaneGrid(): Promise<{ gi: GridInternals; grid: Grid; panes: TerminalPane[] }> {
    const grid = makeGrid();
    await grid.init();
    await internals(grid).setPreset("1x2");
    await flush();
    const gi = internals(grid);
    return { gi, grid, panes: gi.cells.map((c) => c.pane) };
  }

  it("targets the focused pane while not broadcasting, if it is connected", async () => {
    const { gi, grid, panes } = await twoPaneGrid();
    const [paneA, paneB] = panes as [TerminalPane, TerminalPane];
    paneA.isConnected = () => true;
    paneB.isConnected = () => true;
    gi.focusRing.set(1, false);
    expect(grid.commandTargets()).toEqual([paneB]);
    paneB.isConnected = () => false;
    expect(grid.commandTargets()).toEqual([]);
  });

  it("targets every connected pane while broadcasting", async () => {
    const { gi, grid, panes } = await twoPaneGrid();
    const [paneA, paneB] = panes as [TerminalPane, TerminalPane];
    paneA.isConnected = () => true;
    paneB.isConnected = () => false;
    gi.toggleBroadcast();
    expect(grid.commandTargets()).toEqual([paneA]);
    paneB.isConnected = () => true;
    expect(grid.commandTargets()).toEqual([paneA, paneB]);
  });
});

describe("Grid splitter drag DOM churn", () => {
  beforeEach(() => {
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  /** Narrow view into the private drag state / callback exercised by a drag tick. */
  interface DragInternals {
    drag: { axis: "col" | "row"; boundary: number } | null;
    dragPointer: { x: number; y: number };
    applyDrag: () => void;
  }

  function dragInternals(grid: Grid): DragInternals {
    return (grid as unknown as { splitterDragger: DragInternals }).splitterDragger;
  }

  // `applyDrag` (the rAF drag callback) used to call `applyLayout()`,
  // which removed and recreated every `.grid-splitter` node — including the one
  // being dragged — on every frame. FAILS (splitter identities change) if a
  // drag tick with an unchanged track count goes back to a full rebuild instead
  // of repositioning the existing nodes in place.
  it("repositions existing splitters during a drag tick instead of recreating them", async () => {
    const grid = makeGrid();
    await grid.init();
    await internals(grid).setPreset("2x2"); // 1 col splitter + 1 row splitter

    const before = Array.from(
      document.querySelectorAll<HTMLElement>(".grid-splitter"),
    );
    expect(before.length).toBe(2);

    const drag = dragInternals(grid);
    drag.drag = { axis: "col", boundary: 0 };
    drag.dragPointer = { x: 100, y: 100 };
    drag.applyDrag();

    const after = Array.from(
      document.querySelectorAll<HTMLElement>(".grid-splitter"),
    );
    expect(after.length).toBe(2);
    // Same DOM node identities — not torn down and recreated.
    expect(after[0]).toBe(before[0]);
    expect(after[1]).toBe(before[1]);
  });

  it("ends the drag chrome when disposed mid-drag", async () => {
    const grid = makeGrid();
    await grid.init();
    await internals(grid).setPreset("2x2");
    document.querySelector(".grid-splitter-col")?.dispatchEvent(new MouseEvent("mousedown"));
    expect(document.body.classList.contains("grid-dragging-col")).toBe(true);

    grid.dispose();

    expect(document.body.classList.contains("grid-dragging-col")).toBe(false);
    expect(dragInternals(grid).drag).toBeNull();
  });

  // A shape change (different splitter count per axis) must still fully rebuild.
  it("still rebuilds splitters when the track count changes (preset switch)", async () => {
    const grid = makeGrid();
    await grid.init(); // 1x1 → 0 splitters
    expect(document.querySelectorAll(".grid-splitter").length).toBe(0);

    await internals(grid).setPreset("2x2");
    expect(document.querySelectorAll(".grid-splitter-col").length).toBe(1);
    expect(document.querySelectorAll(".grid-splitter-row").length).toBe(1);
  });
});
