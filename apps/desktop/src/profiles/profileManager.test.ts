/**
 * @vitest-environment happy-dom
 *
 * Unit tests for `ProfileManager` — the sidebar/toolbar orchestration
 * over the profile IPC commands and the tabbed workspace. Drives the class
 * through its rendered DOM (mirroring `deviceManager.test.ts`), with `../ipc`
 * mocked and an in-memory fake of the tab set (`fakeTabs`), whose grids only
 * implement `snapshot()` / `applySnapshot()` / `liveSessionCount()`.
 *
 * A profile is a group of tabs: the open tabs linked to it, in strip order.
 * Covers loading that group.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
vi.mock("../ipc", async () => (await import("./profileManager.mocks.testing")).ipcMock);
vi.mock(
  "@tauri-apps/plugin-dialog",
  async () => (await import("./profileManager.mocks.testing")).dialogMock,
);

import {
  fakeTabs,
  snapshot,
  profileTab,
  profile,
  labProfile,
  strip,
  dirtyShown,
  flush,
  click,
  clickItem,
  newManager,
  wireStore,
  lastSaved,
} from "./profileManager.testing";
import { listProfiles, saveProfile } from "../ipc";

beforeEach(() => {
  document.body.innerHTML = `
    <div class="profile-list"></div>
  `;
  vi.mocked(listProfiles).mockReset();
  vi.mocked(saveProfile).mockReset();
});

describe("ProfileManager app-start", () => {
  it("loads the default profile on init in place of the blank tab, with no teardown confirm", async () => {
    const ws = fakeTabs();
    wireStore([profile(["dev-1", null])], "p1");

    await newManager(ws.workspace).init(null);
    await flush();

    expect(strip(ws.tabs)).toEqual(["Homelab:p1"]);
    expect(ws.tabs[0]!.applySnapshot).toHaveBeenCalledWith(snapshot(["dev-1", null]), {
      confirmTeardown: false,
    });
    expect(document.querySelector(".confirm-dialog")).toBeNull();
    expect(dirtyShown()).toBe(false);
  });

  it("opens every tab of a multi-tab default profile", async () => {
    const ws = fakeTabs();
    wireStore([labProfile()], "lab");

    await newManager(ws.workspace).init(null);
    await flush();

    expect(strip(ws.tabs)).toEqual(["Web:lab", "DB:lab"]);
    expect(ws.tabs[1]!.snap.panes).toEqual(["db-1", null]);
    expect(ws.active()).toBe(ws.tabs[0]);
    expect(dirtyShown()).toBe(false);
  });

  it("loads the last-used profile when there is no default", async () => {
    const ws = fakeTabs();
    wireStore([profile(["dev-1", null])], null);
    const onProfileChange = vi.fn();

    await newManager(ws.workspace, { onProfileChange }).init("p1");
    await flush();

    expect(strip(ws.tabs)).toEqual(["Homelab:p1"]);
    expect(onProfileChange).toHaveBeenLastCalledWith("p1");
    expect(dirtyShown()).toBe(false);
  });

  it("prefers the default profile over the last-used profile", async () => {
    const ws = fakeTabs();
    wireStore([labProfile(), profile(["dev-1", null])], "lab");

    await newManager(ws.workspace).init("p1"); // last-used points elsewhere, but default wins
    await flush();

    expect(strip(ws.tabs)).toEqual(["Web:lab", "DB:lab"]);
  });

  it("loads nothing when the last-used profile no longer exists", async () => {
    const ws = fakeTabs([{ name: "Tab 1" }]);
    wireStore([profile(["dev-1", null])], null);
    const onProfileChange = vi.fn();

    // Stale id: the profile was deleted in a previous session.
    await newManager(ws.workspace, { onProfileChange }).init("gone");
    await flush();

    expect(strip(ws.tabs)).toEqual(["Tab 1:-"]);
    // Nothing was loaded or saved: no settings write (another running instance
    // would reload everything). A stale id is harmless, never found again.
    expect(onProfileChange).not.toHaveBeenCalled();
    expect(dirtyShown()).toBe(false);
  });

  it("does not report a profile change on a tab switch or a restored start", async () => {
    const ws = fakeTabs([{ name: "Web", linked: "lab" }, { name: "Free" }]);
    wireStore([labProfile()], null);
    const onProfileChange = vi.fn();
    const manager = newManager(ws.workspace, { onProfileChange });
    await manager.init(null, { loadStart: false });

    ws.activate(1);
    manager.onActiveTabChanged();

    expect(onProfileChange).not.toHaveBeenCalled();
  });

  it("does not load anything when the tab set was restored", async () => {
    const ws = fakeTabs([{ name: "Tab 1" }]);
    wireStore([profile(["dev-1", null])], "p1");

    await newManager(ws.workspace).init(null, { loadStart: false });
    await flush();

    expect(strip(ws.tabs)).toEqual(["Tab 1:-"]);
  });
});

describe("ProfileManager load", () => {
  it("replaces the active tab's group, leaving the other tabs in place", async () => {
    const ws = fakeTabs([
      { name: "A", linked: "p1" },
      { name: "Free" },
      { name: "B", linked: "p1" },
    ]);
    wireStore([profile([null, null]), labProfile()], null);
    const mgr = newManager(ws.workspace);
    await mgr.init(null, { loadStart: false });

    clickItem("load", 1); // Lab
    await flush();
    // Two tabs close, so it asks first even with nothing live — and says so.
    expect(document.querySelector(".confirm-dialog")?.textContent).toContain("2 tabs will be closed.");
    click('.confirm-dialog [data-action="confirm"]');
    await flush();

    expect(strip(ws.tabs)).toEqual(["Web:lab", "DB:lab", "Free:-"]);
    expect(ws.active()).toBe(ws.tabs[0]);
  });

  it("does not ask before replacing a single idle tab", async () => {
    const ws = fakeTabs([{ name: "Free" }]);
    wireStore([labProfile()], null);
    await newManager(ws.workspace).init(null, { loadStart: false });

    clickItem("load");
    await flush();

    expect(document.querySelector(".confirm-dialog")).toBeNull();
    expect(strip(ws.tabs)).toEqual(["Web:lab", "DB:lab"]);
  });

  it("switches to a profile already open in other tabs instead of opening it again", async () => {
    const ws = fakeTabs([{ name: "Web", linked: "lab" }, { name: "Free" }]);
    wireStore([labProfile()], null);
    await newManager(ws.workspace).init(null, { loadStart: false });
    ws.activate(1);

    clickItem("load");
    await flush();

    expect(strip(ws.tabs)).toEqual(["Web:lab", "Free:-"]);
    expect(ws.active()).toBe(ws.tabs[0]);
  });

  it("reloads the active tab's own profile in place (revert)", async () => {
    const ws = fakeTabs();
    wireStore([labProfile()], "lab");
    await newManager(ws.workspace).init(null);
    await flush();
    ws.tabs[0]!.snap = snapshot(["edited", null]);

    clickItem("load");
    await flush();
    click('.confirm-dialog [data-action="confirm"]');
    await flush();

    expect(strip(ws.tabs)).toEqual(["Web:lab", "DB:lab"]);
    expect(ws.tabs[0]!.snap.panes).toEqual(["web-1", "web-2"]);
    expect(dirtyShown()).toBe(false);
  });

  it("frees the profile actions without waiting for the panes to connect", async () => {
    const ws = fakeTabs([{ name: "Free" }]);
    wireStore([labProfile()], null);
    await newManager(ws.workspace).init(null, { loadStart: false });
    ws.holdConnects();

    clickItem("load");
    await flush();
    click('[data-action="save"]');
    await flush();

    expect(strip(ws.tabs)).toEqual(["Web:lab", "DB:lab"]);
    expect(dirtyShown()).toBe(false);
    expect(vi.mocked(saveProfile)).toHaveBeenCalledTimes(1);
  });

  it("replaces only the active tab when it is not linked", async () => {
    const ws = fakeTabs([{ name: "Free" }, { name: "Other", linked: "p1" }]);
    wireStore([profile([null, null]), labProfile()], null);
    await newManager(ws.workspace).init(null, { loadStart: false });

    clickItem("load", 1);
    await flush();

    expect(strip(ws.tabs)).toEqual(["Web:lab", "DB:lab", "Other:p1"]);
  });

  it("asks first when the replaced tabs have live sessions, and a cancel changes nothing", async () => {
    const ws = fakeTabs([{ name: "A", linked: "p1", live: 1 }, { name: "B", linked: "p1", live: 2 }]);
    wireStore([profile([null, null]), labProfile()], null);
    await newManager(ws.workspace).init(null, { loadStart: false });

    clickItem("load", 1);
    await flush();
    expect(document.querySelectorAll(".confirm-dialog")).toHaveLength(1);
    click('.confirm-dialog [data-action="cancel"]');
    await flush();

    expect(strip(ws.tabs)).toEqual(["A:p1", "B:p1"]);
  });

  it("replaces the group it was clicked on, even if the user switched tabs during the confirm", async () => {
    const ws = fakeTabs([{ name: "A", live: 1 }, { name: "B" }]);
    wireStore([labProfile()], null);
    await newManager(ws.workspace).init(null, { loadStart: false });

    clickItem("load");
    await flush();
    ws.activate(1); // Ctrl+Tab while the teardown confirm is open
    click('.confirm-dialog [data-action="confirm"]');
    await flush();

    expect(strip(ws.tabs)).toEqual(["Web:lab", "DB:lab", "B:-"]);
  });

  it("Open-in-new-tabs switches to the profile's tabs when it is already open", async () => {
    const ws = fakeTabs([{ name: "Free" }, { name: "Web", linked: "lab" }]);
    wireStore([labProfile()], null);
    await newManager(ws.workspace).init(null, { loadStart: false });

    clickItem("open-tab");
    await flush();

    expect(strip(ws.tabs)).toEqual(["Free:-", "Web:lab"]);
    expect(ws.active()).toBe(ws.tabs[1]);
  });

  it("Open-in-new-tabs appends the profile's tabs, linked, leaving existing tabs", async () => {
    const ws = fakeTabs([{ name: "Tab 1" }]);
    const onSuccess = vi.fn();
    wireStore([labProfile()], null);
    await newManager(ws.workspace, { onSuccess }).init(null);

    clickItem("open-tab");
    await flush();

    expect(strip(ws.tabs)).toEqual(["Tab 1:-", "Web:lab", "DB:lab"]);
    expect(ws.tabs[1]!.applySnapshot).toHaveBeenCalledWith(snapshot(["web-1", "web-2"]), {
      confirmTeardown: false,
    });
    expect(ws.active()).toBe(ws.tabs[1]);
    expect(onSuccess).toHaveBeenCalled();
  });
});

describe("ProfileManager missing profiles", () => {
  it("unlinks tabs whose profile no longer exists, so they stop acting as a group", async () => {
    const ws = fakeTabs([{ name: "A", linked: "gone" }, { name: "B", linked: "gone" }]);
    wireStore([labProfile()], null);
    const onProfileChange = vi.fn();
    await newManager(ws.workspace, { onProfileChange }).init(null, { loadStart: false });

    expect(strip(ws.tabs)).toEqual(["A:-", "B:-"]);
    // Another instance deleted it; reacting with a settings write would ping
    // that instance back.
    expect(onProfileChange).not.toHaveBeenCalled();
  });

  it("keeps the links when the profile list fails to load", async () => {
    const ws = fakeTabs([{ name: "A", linked: "p1" }]);
    vi.mocked(listProfiles).mockRejectedValue(new Error("io"));
    await newManager(ws.workspace).init(null, { loadStart: false });

    expect(strip(ws.tabs)).toEqual(["A:p1"]);
  });
});

describe("ProfileManager v1 upgrade", () => {
  it("renames each converted profile's tab after its open tab and unlinks extra copies", async () => {
    const ws = fakeTabs([
      { name: "Tab 1", linked: "p1", panes: ["dev-1", null] },
      { name: "Tab 2", linked: "p1", panes: ["dev-1", null] },
    ]);
    wireStore([profile(["dev-1", null])], null, true);

    await newManager(ws.workspace).init(null, { loadStart: false });
    await flush();

    expect(lastSaved()?.tabs).toEqual([profileTab("Tab 1", ["dev-1", null])]);
    expect(strip(ws.tabs)).toEqual(["Tab 1:p1", "Tab 2:-"]);
    expect(dirtyShown()).toBe(false);
  });

  it("saves nothing when the open tab already has the profile's name", async () => {
    const ws = fakeTabs([{ name: "Homelab", linked: "p1" }]);
    wireStore([profile([null, null])], null, true);

    await newManager(ws.workspace).init(null, { loadStart: false });

    expect(vi.mocked(saveProfile)).not.toHaveBeenCalled();
  });

  it("does nothing on a launch that converted nothing", async () => {
    const ws = fakeTabs([{ name: "Tab 1", linked: "p1" }, { name: "Tab 2", linked: "p1" }]);
    wireStore([profile([null, null])], null);

    await newManager(ws.workspace).init(null, { loadStart: false });

    expect(vi.mocked(saveProfile)).not.toHaveBeenCalled();
    expect(strip(ws.tabs)).toEqual(["Tab 1:p1", "Tab 2:p1"]);
  });
});
