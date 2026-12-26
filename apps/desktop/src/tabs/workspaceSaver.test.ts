/**
 * @vitest-environment happy-dom
 */
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { TabList, type Tab } from "./tabList";
import { WorkspaceSaver, type WorkspaceExtras } from "./workspaceSaver";

const GRID = { rows: 1, cols: 1, rowSizes: [1], colSizes: [1] };

function makeList(): TabList {
  const list = new TabList();
  const grid = { snapshot: () => ({ grid: GRID, panes: ["dev-a"] }) };
  list.insert({ name: "Web", linkedProfileId: "p1", grid } as unknown as Tab, 0);
  return list;
}

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("WorkspaceSaver", () => {
  it("saves nothing before the tabs are ready", () => {
    const persist = vi.fn();
    let ready = false;
    const saver = new WorkspaceSaver(makeList(), { persist }, () => ready);

    saver.schedule();
    vi.runAllTimers();
    expect(persist).not.toHaveBeenCalled();

    ready = true;
    saver.schedule();
    vi.runAllTimers();
    expect(persist).toHaveBeenCalledOnce();
  });

  it("never lets a contributor replace the tabs", () => {
    const saver = new WorkspaceSaver(makeList(), {}, () => true);
    saver.addContributor(() => ({ tabs: [], activeIndex: 7 }) as WorkspaceExtras);

    expect(saver.serialize()).toEqual({
      tabs: [{ name: "Web", grid: GRID, panes: [{ deviceId: "dev-a" }], linkedProfileId: "p1" }],
      activeIndex: 0,
    });
  });

  it("flushes a pending save before the window unloads", () => {
    const persist = vi.fn();
    const saver = new WorkspaceSaver(makeList(), { persist }, () => true);
    saver.attach();
    saver.schedule();

    window.dispatchEvent(new Event("beforeunload"));

    expect(persist).toHaveBeenCalledOnce();
    saver.detach();
  });
});
