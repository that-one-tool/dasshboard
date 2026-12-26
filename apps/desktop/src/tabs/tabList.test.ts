import { describe, it, expect } from "vitest";
import { TabList, type Tab } from "./tabList";

function makeTab(name: string, linkedProfileId: string | null = null): Tab {
  return { name, linkedProfileId, grid: {}, panel: {}, button: {} } as unknown as Tab;
}

/** A list of one tab per name, showing the one at `active`. */
function makeList(names: string[], active = 0): { list: TabList; tabs: Tab[] } {
  const list = new TabList();
  const tabs = names.map((name) => makeTab(name));
  tabs.forEach((tab, index) => list.insert(tab, index));
  list.select(active);
  return { list, tabs };
}

describe("TabList.select", () => {
  it("shows a tab in range and refuses one outside it", () => {
    const { list, tabs } = makeList(["a", "b"]);

    expect(list.select(1)).toBe(true);
    expect(list.select(2)).toBe(false);
    expect(list.select(-1)).toBe(false);

    expect(list.activeIndex()).toBe(1);
    expect(list.active()).toBe(tabs[1]);
  });
});

describe("TabList.remove", () => {
  it("keeps the active tab shown when a background tab goes", () => {
    const { list, tabs } = makeList(["a", "b", "c"], 2);

    expect(list.remove(tabs[0]!)).toBe(1);
    expect(list.all()).toEqual([tabs[1], tabs[2]]);
  });

  it("shows the tab that shifted into the removed active tab's slot", () => {
    const { list, tabs } = makeList(["a", "b", "c"], 1);

    expect(list.remove(tabs[1]!)).toBe(1);
  });

  it("shows the new last tab when the active last tab goes", () => {
    const { list, tabs } = makeList(["a", "b", "c"], 2);

    expect(list.remove(tabs[2]!)).toBe(1);
  });

  it("has nothing to show once the only tab goes", () => {
    const { list, tabs } = makeList(["a"]);

    expect(list.remove(tabs[0]!)).toBe(-1);
  });
});

describe("TabList slots", () => {
  it("puts a copy right after its source, or at the end once it has closed", () => {
    const { list, tabs } = makeList(["a", "b", "c"]);

    expect(list.slotAfter(tabs[0]!)).toBe(1);
    list.remove(tabs[0]!);

    expect(list.slotAfter(tabs[0]!)).toBe(2);
  });

  it("opens a batch after its last tab, else at the replaced tab, else at the end", () => {
    const { list, tabs } = makeList(["a", "b", "c"]);
    const [first, second] = tabs.map((tab) => tab.grid);

    expect(list.openSlot([first!], [second!])).toBe(1);
    expect(list.openSlot([], [second!])).toBe(1);
    expect(list.openSlot([], [])).toBe(3);
  });
});

describe("TabList profile links", () => {
  it("finds the tabs owning grids and linked to a profile, in strip order", () => {
    const { list, tabs } = makeList(["a", "b"]);
    tabs[1]!.linkedProfileId = "p1";

    expect(list.ownerOf(tabs[1]!.grid)).toBe(tabs[1]);
    expect(list.owning([tabs[1]!.grid, tabs[0]!.grid])).toEqual(tabs);
    expect(list.linkedTo("p1")).toEqual([tabs[1]]);
  });

  it("counts a tab still opening, and drops the link unlinked meanwhile", async () => {
    const { list } = makeList([]);
    let linkedWhileOpening: string[] = [];
    let changed = true;

    const link = await list.linkWhile("p1", async () => {
      linkedWhileOpening = list.linkedProfileIds();
      changed = list.unlink("p1");
    });

    expect(linkedWhileOpening).toEqual(["p1"]);
    expect(changed).toBe(false);
    expect(link).toBeNull();
  });

  it("forgets a tab whose build failed", async () => {
    const { list } = makeList([]);

    await expect(list.linkWhile("p1", () => Promise.reject(new Error("no grid")))).rejects.toThrow("no grid");

    expect(list.linkedProfileIds()).toEqual([]);
  });

  it("unlinks every open tab of a profile", () => {
    const { list, tabs } = makeList(["a", "b"]);
    for (const tab of tabs) tab.linkedProfileId = "p1";

    expect(list.unlink("p1")).toBe(true);

    expect(list.linkedProfileIds()).toEqual([]);
  });
});
