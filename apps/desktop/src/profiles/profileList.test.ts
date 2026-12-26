/**
 * @vitest-environment happy-dom
 */

import { describe, it, expect, vi } from "vitest";
import type { Profile } from "../ipc";
import { renderProfileList, showProfileDirty, type ProfileListView } from "./profileList";

const home: Profile = { id: "home", name: "Homelab", tabs: [] };
const lab: Profile = { id: "lab", name: "Lab", tabs: [] };

function fakeActions() {
  return {
    onSave: vi.fn(),
    onSaveAs: vi.fn(),
    onExport: vi.fn(),
    onImport: vi.fn(),
    onLoad: vi.fn(),
    onOpenInTab: vi.fn(),
    onRename: vi.fn(),
    onDelete: vi.fn(),
    onToggleDefault: vi.fn(),
  };
}

function render(view: Partial<ProfileListView> = {}) {
  const list = document.createElement("div");
  const actions = fakeActions();
  const full = { profiles: [home, lab], defaultId: null, loadedId: null, ...view };
  renderProfileList(list, full, actions);
  return { list, actions };
}

function clickAll(list: HTMLElement, selector: string): void {
  list.querySelectorAll<HTMLButtonElement>(selector).forEach((button) => button.click());
}

describe("renderProfileList", () => {
  it.each([
    [".profile-export-btn", "onExport"],
    [".profile-import-btn", "onImport"],
    ['[data-action="save"]', "onSave"],
    ['[data-action="save-as"]', "onSaveAs"],
  ] as const)("runs the header action of %s", (selector, action) => {
    const { list, actions } = render();
    clickAll(list, selector);
    expect(actions[action]).toHaveBeenCalledOnce();
  });

  it.each([
    ["load", "onLoad"],
    ["open-tab", "onOpenInTab"],
    ["rename", "onRename"],
    ["delete", "onDelete"],
  ] as const)("gives the %s button's action its own profile", (button, action) => {
    const { list, actions } = render();
    list.querySelectorAll<HTMLButtonElement>(`[data-action="${button}"]`)[1]?.click();
    expect(actions[action].mock.calls).toEqual([[lab]]);
  });

  it("toggles the default with the profile and its current state", () => {
    const { list, actions } = render({ defaultId: "lab" });
    clickAll(list, '[data-action="default"]');
    expect(actions.onToggleDefault.mock.calls).toEqual([
      [home, false],
      [lab, true],
    ]);
  });

  it("says so when there is no profile", () => {
    const { list } = render({ profiles: [] });
    expect(list.querySelector(".sidebar-empty")?.textContent).toBe(
      "No saved profiles yet — Save As to create one.",
    );
    expect(list.querySelector(".profile-item")).toBeNull();
  });

  it("marks the loaded and the default profile", () => {
    const { list } = render({ loadedId: "home", defaultId: "lab" });
    const items = [...list.querySelectorAll(".profile-item")];
    const loaded = items.map((item) => item.classList.contains("profile-item-loaded"));
    const dotHidden = items.map((item) => item.querySelector<HTMLElement>(".profile-status-dot")?.hidden);
    const pressed = items.map((item) => item.querySelector('[data-action="default"]')?.getAttribute("aria-pressed"));
    expect(loaded).toEqual([true, false]);
    expect(dotHidden).toEqual([false, true]);
    expect(pressed).toEqual(["false", "true"]);
  });

  it("shows a name holding HTML as text", () => {
    const { list } = render({ profiles: [{ ...home, name: "<img src=x>" }] });
    expect(list.querySelector(".profile-item-name")?.textContent).toBe("<img src=x>");
    expect(list.querySelector("img")).toBeNull();
  });
});

describe("showProfileDirty", () => {
  const dot = (list: HTMLElement) => list.querySelector<HTMLElement>(".profile-status-dot");

  it("flags the loaded profile's dot, and clears it again", () => {
    const { list } = render({ loadedId: "home" });
    showProfileDirty(list, true);
    expect(dot(list)?.classList.contains("dirty")).toBe(true);
    expect(dot(list)?.title).toBe("Unsaved changes");
    showProfileDirty(list, false);
    expect(dot(list)?.classList.contains("dirty")).toBe(false);
    expect(dot(list)?.title).toBe("Current profile");
  });

  it("does nothing when no profile is loaded", () => {
    const { list } = render();
    const before = list.innerHTML;
    showProfileDirty(list, true);
    expect(list.innerHTML).toBe(before);
  });
});
