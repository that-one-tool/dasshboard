/**
 * @vitest-environment happy-dom
 *
 * `TabManager` tab strip: keyboard shortcuts, renaming by double-click and the
 * profile badge and dirty dot.
 */

import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
vi.mock("../grid", async () => ({
  Grid: (await import("./tabManager.mocks.testing")).FakeGridClass,
}));
vi.mock("../ui/confirm", async () => ({
  confirm: (await import("./tabManager.mocks.testing")).confirmMock,
}));

import { gridInstances, initGate, confirmMock } from "./tabManager.mocks.testing";
import { makeManager, asGrid, tabNames, tabButtons } from "./tabManager.testing";
import type { WorkspaceState } from "../ipc";

beforeEach(() => {
  document.body.innerHTML = "";
  gridInstances.length = 0;
  initGate.promise = null;
  confirmMock.mockClear();
  confirmMock.mockResolvedValue(true);
});

describe("TabManager keyboard shortcuts", () => {
  const MAC_UA = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15";

  function press(init: KeyboardEventInit): KeyboardEvent {
    const event = new KeyboardEvent("keydown", { cancelable: true, ...init });
    window.dispatchEvent(event);
    return event;
  }

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("opens a tab on Ctrl+Shift+T", async () => {
    const tm = makeManager();
    await tm.init();
    press({ key: "T", shiftKey: true, ctrlKey: true });
    await vi.waitFor(() => expect(tabButtons()).toHaveLength(2));
    tm.dispose();
  });

  it("opens a tab on Cmd+Shift+T on macOS", async () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(MAC_UA);
    const tm = makeManager();
    await tm.init();
    press({ key: "T", shiftKey: true, metaKey: true });
    await vi.waitFor(() => expect(tabButtons()).toHaveLength(2));
    tm.dispose();
  });

  it("jumps to a tab on Ctrl+digit, to the last on Ctrl+9, and ignores a missing tab", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    await tm.newTab();
    tm.activate(0);

    press({ key: "2", code: "Digit2", ctrlKey: true });
    expect(tm.activeGrid()).toBe(gridInstances[1]);
    press({ key: "9", code: "Digit9", ctrlKey: true });
    expect(tm.activeGrid()).toBe(gridInstances[2]);
    tm.activate(0);
    press({ key: "5", code: "Digit5", ctrlKey: true });
    expect(tm.activeGrid()).toBe(gridInstances[0]);
    tm.dispose();
  });

  it("leaves Ctrl+digit to the terminal when there is no such tab (Ctrl+5 = ^])", async () => {
    const tm = makeManager();
    await tm.init();
    expect(press({ key: "5", code: "Digit5", ctrlKey: true }).defaultPrevented).toBe(false);
    expect(press({ key: "1", code: "Digit1", ctrlKey: true }).defaultPrevented).toBe(true);
    tm.dispose();
  });

  function addDialog(className: string): void {
    const dialog = document.createElement("div");
    dialog.className = className;
    dialog.setAttribute("aria-modal", "true");
    document.body.appendChild(dialog);
  }

  it("still runs tab shortcuts while a dialog sits hidden in the DOM (host-key dialog)", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    addDialog("dialog dialog-hidden");

    press({ key: "1", code: "Digit1", ctrlKey: true });

    expect(tm.activeGrid()).toBe(gridInstances[0]);
    tm.dispose();
  });

  it("ignores tab shortcuts while a dialog is open", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    addDialog("dialog confirm-dialog");

    const event = press({ key: "1", code: "Digit1", ctrlKey: true });
    press({ key: "D", shiftKey: true, ctrlKey: true });

    expect(event.defaultPrevented).toBe(false);
    expect(tm.activeGrid()).toBe(gridInstances[1]);
    await Promise.resolve();
    expect(tabButtons()).toHaveLength(2);
    tm.dispose();
  });

  it("swallows tab shortcuts while restoring saved tabs, without running them", async () => {
    let release: () => void = () => {};
    initGate.promise = new Promise<void>((resolve) => (release = resolve));
    const tm = makeManager();
    const state = {
      tabs: [{ name: "A", grid: { rows: 1, cols: 1, rowSizes: [1], colSizes: [1] }, panes: [{ deviceId: null }], linkedProfileId: null }],
      activeIndex: 0,
    } as WorkspaceState;
    const init = tm.init(state);

    const event = press({ key: "T", shiftKey: true, ctrlKey: true });
    release();
    await init;

    expect(event.defaultPrevented).toBe(true);
    expect(tabNames()).toEqual(["A"]);
    tm.dispose();
  });

  it("duplicates the active tab on Ctrl+Shift+D", async () => {
    const tm = makeManager();
    await tm.init();
    press({ key: "D", shiftKey: true, ctrlKey: true });
    await vi.waitFor(() => expect(tabNames()).toEqual(["Tab 1", "Tab 1 (copy)"]));
    tm.dispose();
  });

  it("closes the active tab on Cmd+W on macOS", async () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(MAC_UA);
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    press({ key: "w", metaKey: true });
    await vi.waitFor(() => expect(tabButtons()).toHaveLength(1));
    tm.dispose();
  });
});

describe("TabManager rename (double-click)", () => {
  function startEditing(button: HTMLElement): HTMLInputElement {
    button.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    const input = button.querySelector<HTMLInputElement>(".tab-rename-input");
    if (!input) throw new Error("rename input did not appear");
    return input;
  }

  it("commits a new name on Enter", async () => {
    const tm = makeManager();
    await tm.init();
    const button = tabButtons()[0]!;

    const input = startEditing(button);
    input.value = "web servers";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));

    expect(button.querySelector(".tab-rename-input")).toBeNull();
    expect(button.querySelector(".tab-name")?.textContent).toBe("web servers");
  });

  it("cancels on Escape, keeping the old name", async () => {
    const tm = makeManager();
    await tm.init();
    const button = tabButtons()[0]!;
    const original = button.querySelector(".tab-name")?.textContent;

    const input = startEditing(button);
    input.value = "discarded";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));

    expect(button.querySelector(".tab-rename-input")).toBeNull();
    expect(button.querySelector(".tab-name")?.textContent).toBe(original);
  });

  it("ignores an empty/whitespace name", async () => {
    const tm = makeManager();
    await tm.init();
    const button = tabButtons()[0]!;
    const original = button.querySelector(".tab-name")?.textContent;

    const input = startEditing(button);
    input.value = "   ";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));

    expect(button.querySelector(".tab-name")?.textContent).toBe(original);
  });
});

describe("TabManager profile strip", () => {
  function badge(button: HTMLElement): HTMLElement {
    return button.querySelector<HTMLElement>(".tab-badge")!;
  }
  function dirtyDot(button: HTMLElement): HTMLElement {
    return button.querySelector<HTMLElement>(".tab-dirty-dot")!;
  }

  it("hides badge + dot for an unlinked tab", async () => {
    const tm = makeManager();
    tm.setTabStateResolver(() => ({ linked: false, dirty: false }));
    await tm.init();
    const btn = tabButtons()[0]!;
    expect(badge(btn).hidden).toBe(true);
    expect(dirtyDot(btn).hidden).toBe(true);
  });

  it("openTabs creates named, linked tabs and shows badge + dot per resolveTabState", async () => {
    const tm = makeManager();
    tm.setTabStateResolver((id) => ({ linked: id !== null, dirty: id !== null }));
    await tm.init();
    await tm.openTabs(["Web", "DB"], "p1");

    expect(tabNames()).toEqual(["Tab 1", "Web", "DB"]);
    for (const btn of tabButtons().slice(1)) {
      expect(badge(btn).hidden).toBe(false);
      expect(dirtyDot(btn).hidden).toBe(false);
    }
    expect(tm.activeLinkedProfileId()).toBe("p1");
  });

  it("setLinkedProfileId links the tab owning a grid, not the active one", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab(); // tab 1 active
    const background = asGrid(gridInstances[0]);

    tm.setLinkedProfileId(background, "p1");

    expect(tm.groupGrids("p1")).toEqual([background]);
    expect(tm.activeLinkedProfileId()).toBeNull();
  });

  it("setLinkedProfileId is a no-op for a closed tab's grid", async () => {
    const tm = makeManager();
    await tm.init();
    await tm.newTab();
    const closed = asGrid(gridInstances[1]);
    await tm.closeTab(1);

    tm.setLinkedProfileId(closed, "p1");
    expect(tm.activeLinkedProfileId()).toBeNull();
  });

  it("setLinkedProfileId on the active grid links the active tab and refreshes its badge", async () => {
    const tm = makeManager();
    tm.setTabStateResolver((id) => ({ linked: id !== null, dirty: false }));
    await tm.init();
    expect(badge(tabButtons()[0]!).hidden).toBe(true);

    tm.setLinkedProfileId(tm.activeGrid(), "p1");

    expect(tm.activeLinkedProfileId()).toBe("p1");
    expect(badge(tabButtons()[0]!).hidden).toBe(false);
  });

  it("fires onActiveTabChange when the active tab changes", async () => {
    const onActiveTabChange = vi.fn();
    const tm = makeManager();
    tm.onActiveTabChange(onActiveTabChange);
    await tm.init();
    onActiveTabChange.mockClear();

    await tm.newTab(); // activates the new tab
    tm.activate(0); // switch back

    expect(onActiveTabChange).toHaveBeenCalledTimes(2);
  });
});
