/**
 * @vitest-environment happy-dom
 *
 * `TabManager` persistence, profile unlinking, save flush, retranslation and
 * profile groups.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
vi.mock("../grid", async () => ({
  Grid: (await import("./tabManager.mocks.testing")).FakeGridClass,
}));
vi.mock("../ui/confirm", async () => ({
  confirm: (await import("./tabManager.mocks.testing")).confirmMock,
}));

import { gridInstances, initGate, confirmMock } from "./tabManager.mocks.testing";
import { makeManager, asGrid, tabNames, tabButtons, panels } from "./tabManager.testing";
import type { TabManager } from "./tabManager";
import type { WorkspaceState } from "../ipc";
import { setLocale } from "../i18n";

beforeEach(() => {
  document.body.innerHTML = "";
  gridInstances.length = 0;
  initGate.promise = null;
  confirmMock.mockClear();
  confirmMock.mockResolvedValue(true);
});

describe("TabManager persistence", () => {
  const savedGrid = { rows: 1, cols: 1, rowSizes: [1], colSizes: [1] };

  function state(): WorkspaceState {
    return {
      tabs: [
        { name: "web", grid: savedGrid, panes: [{ deviceId: "d1" }], linkedProfileId: "p1" },
        { name: "db", grid: savedGrid, panes: [{ deviceId: null }], linkedProfileId: null },
      ],
      activeIndex: 1,
    };
  }

  it("restores saved tabs, applies their snapshots, and activates the saved index", async () => {
    const tm = makeManager();
    await tm.init(state());

    expect(gridInstances).toHaveLength(2);
    expect(tabButtons().map((b) => b.querySelector(".tab-name")?.textContent)).toEqual([
      "web",
      "db",
    ]);
    // Each grid had its saved snapshot applied (device ids row-major, no confirm).
    expect(gridInstances[0]?.applySnapshot).toHaveBeenCalledWith(
      { grid: savedGrid, panes: ["d1"] },
      { confirmTeardown: false },
    );
    // Saved active index wins.
    expect(panels()[1]?.classList.contains("tab-hidden")).toBe(false);
    expect(tm.activeLinkedProfileId()).toBeNull(); // "db" tab, unlinked
  });

  it("falls back to one blank tab when the saved state is empty", async () => {
    const tm = makeManager();
    await tm.init({ tabs: [], activeIndex: 0 });
    expect(gridInstances).toHaveLength(1);
    expect(tabButtons()).toHaveLength(1);
  });

  it("serialize() captures name, panes, link, and active index", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    tm.setLinkedProfileId(tm.activeGrid(), "p9");

    const s = tm.serialize();
    expect(s.tabs).toHaveLength(2);
    expect(s.activeIndex).toBe(1);
    expect(s.tabs[1]?.linkedProfileId).toBe("p9");
    expect(s.tabs[1]?.panes).toEqual([{ deviceId: null }]); // from the fake snapshot
  });

  it("serialize() merges in what each state contributor returns, read at save time", async () => {
    const tm = makeManager();
    let width: number | undefined = 360;
    tm.addStateContributor(() => ({ sidebarWidth: width }));
    tm.addStateContributor(() => ({ tunnels: { "dev-1": false }, collapsedDeviceGroups: ["", "web"] }));
    await tm.init();
    expect(tm.serialize()).toMatchObject({
      sidebarWidth: 360,
      tunnels: { "dev-1": false },
      collapsedDeviceGroups: ["", "web"],
    });

    width = undefined;
    expect(tm.serialize().sidebarWidth).toBeUndefined();
  });

  it("a contributor can't overwrite the tabs", async () => {
    const tm = makeManager();
    const sneaky = { sidebarCollapsed: true, tabs: [], activeIndex: 7 };
    tm.addStateContributor(() => sneaky);
    await tm.init();
    expect(tm.serialize().tabs).toHaveLength(1);
    expect(tm.serialize().activeIndex).toBe(0);
    expect(tm.serialize().sidebarCollapsed).toBe(true);
  });

  it("does not persist during init/restore, then persists (debounced) on a change", async () => {
    vi.useFakeTimers();
    try {
      const persist = vi.fn();
      const tm = makeManager({ persist });
      await tm.init(state());
      // Nothing scheduled during restore.
      vi.advanceTimersByTime(1000);
      expect(persist).not.toHaveBeenCalled();

      tm.setLinkedProfileId(tm.activeGrid(), "p2"); // a real change → schedules a save
      expect(persist).not.toHaveBeenCalled(); // still debounced
      vi.advanceTimersByTime(600);
      expect(persist).toHaveBeenCalledTimes(1);
      expect(persist.mock.calls[0]?.[0].tabs).toHaveLength(2);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("TabManager profile unlinking, save flush and retranslation", () => {
  it("clearProfileLink unlinks every matching tab, not just the active one", async () => {
    const tm = makeManager();
    tm.setTabStateResolver((id) => ({ linked: id !== null, dirty: false }));
    await tm.init();
    tm.setLinkedProfileId(tm.activeGrid(), "p1"); // tab 0 → p1
    await tm.newTab();
    tm.setLinkedProfileId(tm.activeGrid(), "p1"); // tab 1 → p1 (now active)

    tm.clearProfileLink("p1");

    expect(tm.activeLinkedProfileId()).toBeNull(); // background... and active
    tm.activate(0);
    expect(tm.activeLinkedProfileId()).toBeNull(); // ...both cleared
  });

  it("flushPersist writes immediately, and beforeunload flushes a pending save", async () => {
    vi.useFakeTimers();
    try {
      const persist = vi.fn();
      const tm = makeManager({ persist });
      await tm.init();

      tm.setLinkedProfileId(tm.activeGrid(), "p1"); // schedules a debounced save
      tm.flushPersist();
      expect(persist).toHaveBeenCalledTimes(1); // fired without waiting the debounce
      await vi.advanceTimersByTimeAsync(0); // that save settles

      tm.setLinkedProfileId(tm.activeGrid(), "p2");
      window.dispatchEvent(new Event("beforeunload"));
      expect(persist).toHaveBeenCalledTimes(2);

      // Nothing left pending after a flush.
      persist.mockClear();
      vi.advanceTimersByTime(1000);
      expect(persist).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("retranslate refreshes the strip chrome to the current locale", async () => {
    const tm = makeManager();
    await tm.init();
    const closeEn = tabButtons()[0]!.querySelector<HTMLElement>(".tab-close")!.title;

    setLocale("fr");
    try {
      tm.retranslate();
      const closeFr = tabButtons()[0]!.querySelector<HTMLElement>(".tab-close")!.title;
      expect(closeFr).not.toBe(closeEn);
      expect(closeFr).toBe("Fermer l'onglet");
    } finally {
      setLocale("en");
    }
  });
});

describe("TabManager profile groups", () => {
  async function linkedTabs(links: (string | null)[]): Promise<TabManager> {
    const tm = makeManager();
    await tm.init();
    for (let i = 1; i < links.length; i++) await tm.newTab();
    links.forEach((id, i) => tm.setLinkedProfileId(asGrid(gridInstances[i]), id));
    return tm;
  }

  it("openTabs returns the new grids in order and activates the first", async () => {
    const tm = makeManager();
    await tm.init();

    const grids = await tm.openTabs(["Web", "DB"], "p1");

    expect(grids).toEqual([asGrid(gridInstances[1]), asGrid(gridInstances[2])]);
    expect(tm.activeGrid()).toBe(grids[0]);
  });

  it("openTabs puts the new tabs where the replaced ones were and disposes those", async () => {
    const tm = await linkedTabs(["p1", null, "p1"]);
    const [a, free, b] = [gridInstances[0], gridInstances[1], gridInstances[2]];

    await tm.openTabs(["Web", "DB"], "lab", [asGrid(a), asGrid(b)]);

    expect(tabNames()).toEqual(["Web", "DB", "Tab 2"]);
    expect(a?.dispose).toHaveBeenCalled();
    expect(b?.dispose).toHaveBeenCalled();
    expect(free?.dispose).not.toHaveBeenCalled();
    expect(tm.activeGrid()).toBe(asGrid(gridInstances[3]));
    expect(tm.activeLinkedProfileId()).toBe("lab");
  });

  it("openTabs replacing the only tab never leaves a blank tab behind", async () => {
    const tm = makeManager();
    await tm.init();

    await tm.openTabs(["Web"], "p1", [tm.activeGrid()]);

    expect(tabNames()).toEqual(["Web"]);
  });

  it("openTabs appends when every replaced tab was closed meanwhile", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    const closed = asGrid(gridInstances[1]);
    await tm.closeTab(1);

    await tm.openTabs(["Web"], "p1", [closed]);

    expect(tabNames()).toEqual(["Tab 1", "Web"]);
  });

  /** Holds every new grid's `init()` until the returned release is called. */
  function holdGridInit(): () => void {
    let release: () => void = () => {};
    initGate.promise = new Promise((resolve) => (release = resolve));
    return () => {
      initGate.promise = null;
      release();
    };
  }

  it("openTabs leaves alone a replaced tab the user closed while it ran", async () => {
    const tm = await linkedTabs(["p1", null, "p1"]);
    tm.activate(0);
    const [a, free, c] = [gridInstances[0], gridInstances[1], gridInstances[2]];
    const release = holdGridInit();

    const opening = tm.openTabs(["Web"], "lab", [asGrid(a), asGrid(c)]);
    await tm.closeTab(2); // Ctrl+W on C while the new tab is still initializing
    release();
    await opening;

    expect(tabNames()).toEqual(["Web", "Tab 2"]);
    expect(tm.serialize().tabs.map((t) => t.name)).toEqual(["Web", "Tab 2"]);
    expect(c?.dispose).toHaveBeenCalledTimes(1);
    expect(free?.dispose).not.toHaveBeenCalled();
  });

  it("openTabs still opens every tab when the tab it was to replace closes while it ran", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    tm.activate(0);
    const release = holdGridInit();

    const opening = tm.openTabs(["Web", "DB"], "lab", [tm.activeGrid()]);
    await tm.closeTab(0);
    release();
    const grids = await opening;

    expect(tabNames()).toEqual(["Tab 2", "Web", "DB"]);
    expect(tm.serialize().tabs.map((t) => t.name)).toEqual(["Tab 2", "Web", "DB"]);
    expect(tm.activeGrid()).toBe(grids[0]);
  });

  it("activateGrid shows the tab owning a grid", async () => {
    const tm = await linkedTabs([null, null]);
    tm.activateGrid(asGrid(gridInstances[0]));
    expect(tm.activeGrid()).toBe(asGrid(gridInstances[0]));
  });

  it("linkedProfileIds lists each linked profile once", async () => {
    const tm = await linkedTabs(["p1", null, "p2", "p1"]);
    expect(tm.linkedProfileIds()).toEqual(["p1", "p2"]);
  });

  it("groupGrids lists a profile's tabs in strip order", async () => {
    const tm = await linkedTabs(["p1", "p2", "p1"]);
    expect(tm.groupGrids("p1")).toEqual([asGrid(gridInstances[0]), asGrid(gridInstances[2])]);
  });

  it("activeGroupGrids is the active tab's profile group, or the active tab alone when unlinked", async () => {
    const tm = await linkedTabs(["p1", null, "p1"]);
    tm.activate(2);
    expect(tm.activeGroupGrids()).toEqual([asGrid(gridInstances[0]), asGrid(gridInstances[2])]);
    tm.activate(1);
    expect(tm.activeGroupGrids()).toEqual([asGrid(gridInstances[1])]);
  });

  it("tabSnapshots gives each still-open tab's name + workspace in strip order", async () => {
    const tm = await linkedTabs([null, null]);
    const grids = [asGrid(gridInstances[1]), asGrid(gridInstances[0])];

    expect(tm.tabSnapshots(grids).map((t) => t.name)).toEqual(["Tab 1", "Tab 2"]);
    expect(tm.tabSnapshots(grids)[0]).toMatchObject({ panes: [null] });
    await tm.closeTab(0);
    expect(tm.tabSnapshots(grids).map((t) => t.name)).toEqual(["Tab 2"]);
  });

  it("a new tab joins the active tab's profile", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.openTabs(["Web"], "p1");

    await tm.newTab();

    expect(tm.activeLinkedProfileId()).toBe("p1");
    expect(tm.groupGrids("p1")).toHaveLength(2);
  });

  it("a new tab stays unlinked when its profile is deleted while it is being created", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.openTabs(["Web"], "p1");
    let release: () => void = () => {};
    initGate.promise = new Promise<void>((resolve) => (release = resolve));

    const opening = tm.newTab();
    tm.clearProfileLink("p1");
    release();
    await opening;

    expect(tm.linkedProfileIds()).toEqual([]);
  });

  it("linkedProfileIds includes a profile only a tab still being built links to", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.openTabs(["Web"], "p1");
    let release: () => void = () => {};
    initGate.promise = new Promise<void>((resolve) => (release = resolve));

    const duplicating = tm.duplicateTab(1);
    await tm.closeTab(1);
    expect(tm.linkedProfileIds()).toEqual(["p1"]);
    release();
    await duplicating;
  });

  it("a new tab opened from an unlinked tab stays unlinked", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    expect(tm.activeLinkedProfileId()).toBeNull();
  });

  it("renaming a tab or closing a background one reports a workspace change", async () => {
    const onChange = vi.fn();
    const tm = makeManager();
    tm.onWorkspaceChange(onChange);
    await tm.init();
    await tm.newTab();
    onChange.mockClear();

    tabButtons()[1]!.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    const input = document.querySelector<HTMLInputElement>(".tab-rename-input")!;
    input.value = "Logs";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    expect(onChange).toHaveBeenCalledTimes(1);

    await tm.closeTab(0);
    expect(onChange).toHaveBeenCalledTimes(2);
  });
});
