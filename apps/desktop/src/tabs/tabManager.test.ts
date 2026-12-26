/**
 * @vitest-environment happy-dom
 *
 * Unit tests for `TabManager`. The `Grid` collaborator
 * is mocked with a lightweight fake that records the calls the tab lifecycle
 * depends on (`init`/`refit`/`focus`/`dispose`/`liveSessionCount`), so these
 * tests exercise tab creation, activation (show/hide + refit), closing (with the
 * live-session confirm), and the "never leave zero tabs" rule — without a real
 * grid or backend.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
vi.mock("../grid", async () => ({
  Grid: (await import("./tabManager.mocks.testing")).FakeGridClass,
}));
vi.mock("../ui/confirm", async () => ({
  confirm: (await import("./tabManager.mocks.testing")).confirmMock,
}));

import { gridInstances, initGate, confirmMock } from "./tabManager.mocks.testing";
import { makeManager, tabNames, tabButtons, panels } from "./tabManager.testing";

beforeEach(() => {
  document.body.innerHTML = "";
  gridInstances.length = 0;
  initGate.promise = null;
  confirmMock.mockClear();
  confirmMock.mockResolvedValue(true);
});

describe("TabManager.init", () => {
  it("opens exactly one blank tab and activates it", async () => {
    const tm = makeManager();
    await tm.init();

    expect(gridInstances).toHaveLength(1);
    expect(gridInstances[0]?.init).toHaveBeenCalledOnce();
    expect(tabButtons()).toHaveLength(1);
    expect(tabButtons()[0]?.classList.contains("tab-active")).toBe(true);
    expect(panels()[0]?.classList.contains("tab-hidden")).toBe(false);
    // Activation refits + focuses the now-visible grid.
    expect(gridInstances[0]?.refit).toHaveBeenCalled();
    expect(gridInstances[0]?.focus).toHaveBeenCalled();
  });
});

describe("TabManager.newTab", () => {
  it("adds a tab, activates it, and hides the previous one", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();

    expect(gridInstances).toHaveLength(2);
    expect(tabButtons()).toHaveLength(2);
    // Only the second tab is active/visible now.
    expect(panels()[0]?.classList.contains("tab-hidden")).toBe(true);
    expect(panels()[1]?.classList.contains("tab-hidden")).toBe(false);
    expect(tm.activeGrid()).toBe(gridInstances[1]);
  });
});

describe("TabManager.duplicateTab", () => {
  const SOURCE = {
    grid: { rows: 1, cols: 2, rowSizes: [1], colSizes: [0.3, 0.7] },
    panes: ["dev-a", "dev-b"],
  };

  it("opens a copy right after the source, active, rebuilt from its snapshot", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    gridInstances[0]?.snapshot.mockReturnValue(SOURCE);

    await tm.duplicateTab(0);

    expect(tabNames()).toEqual(["Tab 1", "Tab 1 (copy)", "Tab 2"]);
    expect(tm.activeGrid()).toBe(gridInstances[2]);
    expect(gridInstances[2]?.applySnapshot).toHaveBeenCalledWith(SOURCE, {
      confirmTeardown: false,
    });
  });

  it("joins the source tab's profile", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.openTabs(["Web"], "p1"); // after the blank "Tab 1"

    await tm.duplicateTab(1);

    expect(tm.activeLinkedProfileId()).toBe("p1");
    expect(tm.groupGrids("p1")).toHaveLength(2);
  });

  it("appends the copy when the source closes while the copy is being created", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    let release: () => void = () => {};
    initGate.promise = new Promise<void>((resolve) => (release = resolve));

    const duplicating = tm.duplicateTab(0);
    await tm.closeTab(0);
    release();
    await duplicating;

    expect(tabNames()).toEqual(["Tab 2", "Tab 1 (copy)"]);
  });

  it("does not copy a tab whose load is still building its panes", async () => {
    const tm = makeManager();
    await tm.init();
    gridInstances[0]?.isSnapshotComplete.mockReturnValue(false);

    await tm.duplicateTab(0);

    expect(tabButtons()).toHaveLength(1);
  });

  it("leaves the copy unlinked when its profile is deleted while the copy is being created", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.openTabs(["Web"], "p1");
    let release: () => void = () => {};
    initGate.promise = new Promise<void>((resolve) => (release = resolve));

    const duplicating = tm.duplicateTab(1);
    tm.clearProfileLink("p1");
    release();
    await duplicating;

    expect(tm.linkedProfileIds()).toEqual([]);
  });

  it("is a no-op for a tab index that does not exist", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.duplicateTab(3);
    expect(tabButtons()).toHaveLength(1);
  });
});

describe("TabManager.activate", () => {
  it("shows the target, hides the rest, and refits the shown grid", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab(); // now on tab 1
    gridInstances[0]?.refit.mockClear();

    tm.activate(0);

    expect(panels()[0]?.classList.contains("tab-hidden")).toBe(false);
    expect(panels()[1]?.classList.contains("tab-hidden")).toBe(true);
    expect(gridInstances[0]?.refit).toHaveBeenCalled();
    expect(tm.activeGrid()).toBe(gridInstances[0]);
  });
});

describe("TabManager.closeTab", () => {
  it("disposes the grid and removes its DOM", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();

    const doomed = gridInstances[1];
    await tm.closeTab(1);

    expect(doomed?.dispose).toHaveBeenCalledOnce();
    expect(tabButtons()).toHaveLength(1);
    expect(panels()).toHaveLength(1);
  });

  it("confirms before closing a tab with live sessions and aborts on cancel", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    if (gridInstances[1]) gridInstances[1].live = 2;
    confirmMock.mockResolvedValueOnce(false);

    await tm.closeTab(1);

    expect(confirmMock).toHaveBeenCalledOnce();
    expect(gridInstances[1]?.dispose).not.toHaveBeenCalled();
    expect(tabButtons()).toHaveLength(2);
  });

  it("a second close of a tab awaiting its confirm never closes another tab", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    tm.activate(0);
    if (gridInstances[0]) gridInstances[0].live = 1;
    let accept: (ok: boolean) => void = () => {};
    confirmMock.mockImplementation(() => new Promise<boolean>((resolve) => (accept = resolve)));

    const first = tm.closeTab(0);
    const second = tm.closeTab(0); // e.g. the shortcut pressed twice
    accept(true);
    await Promise.all([first, second]);

    expect(confirmMock).toHaveBeenCalledOnce();
    expect(gridInstances[1]?.dispose).not.toHaveBeenCalled();
    expect(tabButtons()).toHaveLength(1);
    expect(tm.activeGrid()).toBe(gridInstances[1]);
  });

  it("closes the confirmed tab even if the tabs shifted during the confirm", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    await tm.newTab(); // tabs [0, 1, 2]
    if (gridInstances[2]) gridInstances[2].live = 1;
    let accept: (ok: boolean) => void = () => {};
    confirmMock.mockImplementationOnce(() => new Promise<boolean>((resolve) => (accept = resolve)));

    const closing = tm.closeTab(2);
    await tm.closeTab(0); // tab 2 shifts to index 1 meanwhile
    accept(true);
    await closing;

    expect(gridInstances[2]?.dispose).toHaveBeenCalledOnce();
    expect(gridInstances[1]?.dispose).not.toHaveBeenCalled();
    expect(tm.activeGrid()).toBe(gridInstances[1]);
  });

  it("closing a background tab keeps the active tab active", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    await tm.newTab(); // tab 2 active

    await tm.closeTab(0);

    expect(tm.activeGrid()).toBe(gridInstances[2]);
    expect(tm.serialize().activeIndex).toBe(1);
  });

  it("never leaves zero tabs — closing the last opens a fresh blank one", async () => {
    const tm = makeManager();
    await tm.init();

    await tm.closeTab(0);

    expect(gridInstances[0]?.dispose).toHaveBeenCalledOnce();
    expect(tabButtons()).toHaveLength(1);
    expect(gridInstances).toHaveLength(2); // the replacement blank tab
  });
});

describe("TabManager listeners", () => {
  it("passes every grid's edits and connection changes to the registered listeners", async () => {
    const onChange = vi.fn();
    const onConnection = vi.fn();
    const tm = makeManager();
    tm.onWorkspaceChange(onChange);
    tm.onConnectionChange(onConnection);
    await tm.init();
    await tm.newTab();

    gridInstances.at(-1)?.options.onChange?.();
    gridInstances.at(-1)?.options.onConnectionChange?.();

    expect(onChange).toHaveBeenCalledOnce();
    expect(onConnection).toHaveBeenCalledOnce();
  });

  it("notifies every listener registered for an event", async () => {
    const first = vi.fn();
    const second = vi.fn();
    const tm = makeManager();
    tm.onActiveTabChange(first);
    tm.onActiveTabChange(second);
    await tm.init();
    await tm.newTab();
    first.mockClear();
    second.mockClear();

    tm.activate(0);

    expect(first).toHaveBeenCalledOnce();
    expect(second).toHaveBeenCalledOnce();
  });
});

describe("TabManager.refitActive", () => {
  it("refits the active grid only, and is safe before any tab exists", async () => {
    const tm = makeManager();
    expect(() => tm.refitActive()).not.toThrow();
    await tm.init();
    await tm.newTab();
    gridInstances[0]?.refit.mockClear();
    gridInstances[1]?.refit.mockClear();

    tm.refitActive();

    expect(gridInstances[1]?.refit).toHaveBeenCalledOnce();
    expect(gridInstances[0]?.refit).not.toHaveBeenCalled();
  });
});

describe("TabManager.connectedDeviceCount", () => {
  it("counts each connected device once across every tab", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    gridInstances[0]?.connectedDeviceIds.mockReturnValue(["a", "b"]);
    gridInstances[1]?.connectedDeviceIds.mockReturnValue(["b", "c"]);

    expect(tm.connectedDeviceCount()).toBe(3);
  });
});

describe("TabManager.forEachGrid", () => {
  it("fans an action across every tab's grid", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();

    tm.forEachGrid((g) => g.retranslate());

    expect(gridInstances[0]?.retranslate).toHaveBeenCalledOnce();
    expect(gridInstances[1]?.retranslate).toHaveBeenCalledOnce();
  });
});
