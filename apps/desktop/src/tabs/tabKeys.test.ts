/**
 * @vitest-environment happy-dom
 */
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { TabKeys, type TabKeyTarget } from "./tabKeys";

let keys: TabKeys | null = null;

function attachKeys(overrides: Partial<TabKeyTarget> = {}): TabKeyTarget {
  const target: TabKeyTarget = {
    isReady: () => true,
    count: () => 2,
    activeIndex: () => 0,
    newTab: vi.fn(),
    closeTab: vi.fn(),
    duplicateTab: vi.fn(),
    activate: vi.fn(),
    ...overrides,
  };
  keys = new TabKeys(target);
  keys.attach();
  return target;
}

function press(init: KeyboardEventInit): KeyboardEvent {
  const event = new KeyboardEvent("keydown", { cancelable: true, ...init });
  window.dispatchEvent(event);
  return event;
}

const NEW_TAB = { key: "T", ctrlKey: true, shiftKey: true };

beforeEach(() => {
  document.body.innerHTML = "";
});

afterEach(() => keys?.detach());

describe("TabKeys", () => {
  it("swallows a shortcut without running it before the tabs are ready", () => {
    const target = attachKeys({ isReady: () => false });

    expect(press(NEW_TAB).defaultPrevented).toBe(true);
    expect(target.newTab).not.toHaveBeenCalled();
  });

  it("leaves a jump to a missing tab alone", () => {
    const target = attachKeys();

    expect(press({ code: "Digit5", key: "5", ctrlKey: true }).defaultPrevented).toBe(false);
    expect(target.activate).not.toHaveBeenCalled();
  });

  it("leaves the key alone while a dialog is open", () => {
    const target = attachKeys();
    document.body.innerHTML = `<div class="dialog"></div>`;

    expect(press(NEW_TAB).defaultPrevented).toBe(false);
    expect(target.newTab).not.toHaveBeenCalled();
  });

  it("does nothing once detached", () => {
    const target = attachKeys();
    keys?.detach();

    expect(press(NEW_TAB).defaultPrevented).toBe(false);
    expect(target.newTab).not.toHaveBeenCalled();
  });
});
