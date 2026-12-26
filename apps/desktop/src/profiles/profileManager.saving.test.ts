/**
 * @vitest-environment happy-dom
 *
 * `ProfileManager` saving: dirty state, per-tab state, Save / Save As, rename,
 * the busy guard and import/export. A Save after a device deletion persists
 * exactly the current (nulled) snapshot rather than resurrecting a device id.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
vi.mock("../ipc", async () => (await import("./profileManager.mocks.testing")).ipcMock);
vi.mock(
  "@tauri-apps/plugin-dialog",
  async () => (await import("./profileManager.mocks.testing")).dialogMock,
);

import { saveMock, openMock } from "./profileManager.mocks.testing";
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
  answerPrompt,
  newManager,
  wireStore,
  lastSaved,
} from "./profileManager.testing";
import type { ProfileManager } from "./profileManager";
import { listProfiles, saveProfile, exportProfiles, importProfiles } from "../ipc";
import type { Profile } from "../ipc";

beforeEach(() => {
  document.body.innerHTML = `
    <div class="profile-list"></div>
  `;
  vi.mocked(listProfiles).mockReset();
  vi.mocked(saveProfile).mockReset();
});

describe("ProfileManager dirty state + save", () => {
  it("shows the dot after an edit and clears it after Save persists the snapshot", async () => {
    const ws = fakeTabs();
    wireStore([profile(["dev-1", null])], "p1");
    const mgr = newManager(ws.workspace);
    await mgr.init(null);
    await flush();
    expect(dirtyShown()).toBe(false);

    // Simulate a workspace edit: the second pane now has a device.
    ws.tabs[0]!.snap = snapshot(["dev-1", "dev-2"]);
    mgr.refreshDirty();
    expect(dirtyShown()).toBe(true);

    click('[data-action="save"]');
    await flush();

    expect(vi.mocked(saveProfile)).toHaveBeenCalledTimes(1);
    expect(lastSaved()?.tabs).toEqual([profileTab("Homelab", ["dev-1", "dev-2"])]);
    expect(dirtyShown()).toBe(false);
  });

  it("Save after a device deletion persists the nulled pane, not the stale id", async () => {
    // The pane already dropped the deleted device from the snapshot (see
    // pane.ts dropDeletedDevice); the manager must persist that null, never
    // resurrect the id.
    const ws = fakeTabs();
    wireStore([profile(["dev-1", "dev-2"])], "p1");
    await newManager(ws.workspace).init(null);
    await flush();

    ws.tabs[0]!.snap = snapshot(["dev-1", null]);
    click('[data-action="save"]');
    await flush();

    expect(lastSaved()?.tabs[0]?.panes).toEqual([{ deviceId: "dev-1" }, { deviceId: null }]);
  });

  it("Save writes every tab linked to the profile, in strip order, and no other tab", async () => {
    const ws = fakeTabs([
      { name: "Web", linked: "lab", panes: ["web-1", "web-2"] },
      { name: "Free", panes: ["x", null] },
      { name: "Logs", linked: "lab", panes: ["log-1", null] },
      { name: "Home", linked: "p1" },
    ]);
    wireStore([labProfile(), profile([null, null])], null);
    await newManager(ws.workspace).init(null, { loadStart: false });

    click('[data-action="save"]');
    await flush();

    expect(lastSaved()).toEqual({
      ...labProfile(),
      tabs: [profileTab("Web", ["web-1", "web-2"]), profileTab("Logs", ["log-1", null])],
    });
  });

  it("is dirty when a tab of the group is closed or renamed", async () => {
    const ws = fakeTabs();
    wireStore([labProfile()], "lab");
    const mgr = newManager(ws.workspace);
    await mgr.init(null);
    await flush();
    expect(dirtyShown()).toBe(false);

    ws.tabs[1]!.name = "Database";
    mgr.refreshDirty();
    expect(dirtyShown()).toBe(true);

    ws.tabs[1]!.name = "DB";
    ws.tabs.splice(1, 1);
    mgr.refreshDirty();
    expect(dirtyShown()).toBe(true);
  });
});

describe("ProfileManager per-tab state", () => {
  it("resolveTabState reports linked + the group's dirty state", async () => {
    const ws = fakeTabs();
    wireStore([labProfile()], "lab");
    const mgr = newManager(ws.workspace);
    await mgr.init(null);
    await flush();

    expect(mgr.resolveTabState("lab")).toEqual({ linked: true, dirty: false });
    // Unknown id (deleted/dangling) → not linked.
    expect(mgr.resolveTabState("gone")).toEqual({ linked: false, dirty: false });
    expect(mgr.resolveTabState(null)).toEqual({ linked: false, dirty: false });
    // An edit in one tab makes the whole group dirty.
    ws.tabs[1]!.snap = snapshot(["db-2", null]);
    expect(mgr.resolveTabState("lab")).toEqual({ linked: true, dirty: true });
  });
});

describe("ProfileManager Save As", () => {
  it("saves and links the active group, even if the user switched tabs during the prompt", async () => {
    const ws = fakeTabs([{ name: "A", panes: ["dev-a", null] }, { name: "B", panes: ["dev-b", null] }]);
    wireStore([], null);
    await newManager(ws.workspace).init(null);

    click('[data-action="save-as"]');
    await flush();
    ws.activate(1);
    await answerPrompt("From A");

    expect(lastSaved()?.tabs).toEqual([profileTab("A", ["dev-a", null])]);
    expect(strip(ws.tabs)).toEqual(["A:new-id", "B:-"]);
  });

  it("saves nothing when every captured tab was closed during the prompt", async () => {
    const ws = fakeTabs([{ name: "A" }, { name: "B" }]);
    wireStore([], null);
    const onError = vi.fn();
    await newManager(ws.workspace, { onError }).init(null);

    click('[data-action="save-as"]');
    await flush();
    ws.tabs.splice(0, 1);
    await answerPrompt("Gone");

    expect(vi.mocked(saveProfile)).not.toHaveBeenCalled();
    expect(onError).not.toHaveBeenCalled();
  });

  it("from a linked tab, saves its whole group as the new profile and relinks it", async () => {
    const ws = fakeTabs([
      { name: "Web", linked: "lab" },
      { name: "Free" },
      { name: "DB", linked: "lab" },
    ]);
    wireStore([labProfile()], null);
    await newManager(ws.workspace).init(null, { loadStart: false });

    click('[data-action="save-as"]');
    await flush();
    await answerPrompt("Lab copy");

    expect(lastSaved()?.tabs.map((t) => t.name)).toEqual(["Web", "DB"]);
    expect(strip(ws.tabs)).toEqual(["Web:new-id", "Free:-", "DB:new-id"]);
  });
});

describe("ProfileManager rename", () => {
  it("renames the profile without linking the active tab to it", async () => {
    const ws = fakeTabs([{ name: "Free" }]);
    wireStore([labProfile()], null);
    await newManager(ws.workspace).init(null, { loadStart: false });

    clickItem("rename");
    await flush();
    await answerPrompt("Lab 2");

    expect(lastSaved()).toEqual({ ...labProfile(), name: "Lab 2" });
    expect(strip(ws.tabs)).toEqual(["Free:-"]);
  });
});

describe("ProfileManager busy guard", () => {
  it("does not open a profile's tabs twice on a rapid double click of Load", async () => {
    const ws = fakeTabs([{ name: "A", live: 1 }]);
    wireStore([labProfile()], null);
    await newManager(ws.workspace).init(null, { loadStart: false });

    clickItem("load");
    clickItem("load");
    await flush();
    expect(document.querySelectorAll(".confirm-dialog")).toHaveLength(1);
    click('.confirm-dialog [data-action="confirm"]');
    await flush();

    expect(strip(ws.tabs)).toEqual(["Web:lab", "DB:lab"]);
  });

  it("does not open two Save As prompts on a rapid double click", async () => {
    vi.mocked(listProfiles).mockResolvedValue({ defaultProfileId: null, profiles: [], migratedFromV1: false });

    await newManager(fakeTabs().workspace).init(null);
    await flush();

    const btn = document.querySelector<HTMLButtonElement>('[data-action="save-as"]');
    btn?.click();
    btn?.click();

    // Only one `prompt()` dialog reached the DOM — the second click was
    // swallowed by the busy guard before it could open another.
    expect(document.querySelectorAll(".prompt-dialog").length).toBe(1);

    // Clean up the still-open prompt so it doesn't leak into later tests.
    document
      .querySelector<HTMLButtonElement>('.prompt-dialog [data-action="cancel"]')
      ?.click();
    await flush();
  });

  it("does not persist twice when Save is double-clicked while a profile is loaded", async () => {
    vi.mocked(listProfiles).mockResolvedValue({
      defaultProfileId: "p1",
      profiles: [profile(["dev-1", null])],
      migratedFromV1: false,
    });
    let resolveSave: (p: Profile) => void = () => {};
    vi.mocked(saveProfile).mockImplementation(
      () =>
        new Promise<Profile>((resolve) => {
          resolveSave = resolve;
        }),
    );

    await newManager(fakeTabs().workspace).init(null);
    await flush();

    const btn = document.querySelector<HTMLButtonElement>('[data-action="save"]');
    btn?.click();
    btn?.click();
    await flush();

    // The first click's `saveProfile` call is still pending; the second
    // click must have been blocked by the guard, not queued a second call.
    expect(vi.mocked(saveProfile)).toHaveBeenCalledTimes(1);

    resolveSave(profile(["dev-1", null]));
    await flush();
  });
});

describe("ProfileManager import/export", () => {
  const JSON_FILTER = { name: "JSON", extensions: ["json"] };

  beforeEach(() => {
    saveMock.mockReset();
    openMock.mockReset();
    vi.mocked(exportProfiles).mockReset();
    vi.mocked(importProfiles).mockReset();
    vi.mocked(listProfiles).mockResolvedValue({
      defaultProfileId: null,
      profiles: [profile(["dev-1", null])],
      migratedFromV1: false,
    });
  });

  async function initManager(): Promise<ProfileManager> {
    const mgr = newManager(fakeTabs().workspace);
    await mgr.init(null);
    await flush();
    return mgr;
  }

  it("puts Export/Import in the header beside Save/Save As as icon buttons", async () => {
    await initManager();
    expect(document.querySelector(".section-actions")).toBeNull();
    const actions = document.querySelectorAll<HTMLButtonElement>(".profile-header-actions .btn");
    expect(actions).toHaveLength(4);
    expect(actions[0]!.classList.contains("profile-export-btn")).toBe(true);
    expect(actions[1]!.classList.contains("profile-import-btn")).toBe(true);
    for (const btn of actions) {
      expect(btn.classList.contains("btn-icon")).toBe(true);
      expect(btn.querySelector("svg")).not.toBeNull();
      expect(btn.textContent!.trim()).toBe("");
      expect(btn.title).not.toBe("");
      expect(btn.getAttribute("aria-label")).not.toBe("");
    }
  });

  it("Export click picks a save path then calls exportProfiles with it", async () => {
    saveMock.mockResolvedValue("C:/out/dasshboard-profiles.json");
    vi.mocked(exportProfiles).mockResolvedValue(1);
    await initManager();

    document
      .querySelector<HTMLButtonElement>(".profile-export-btn")
      ?.click();
    await flush();

    expect(saveMock).toHaveBeenCalledWith({
      defaultPath: "dasshboard-profiles.json",
      filters: [JSON_FILTER],
    });
    expect(vi.mocked(exportProfiles)).toHaveBeenCalledWith(
      "C:/out/dasshboard-profiles.json",
    );
  });

  it("a cancelled save dialog does not call exportProfiles", async () => {
    saveMock.mockResolvedValue(null);
    await initManager();

    document
      .querySelector<HTMLButtonElement>(".profile-export-btn")
      ?.click();
    await flush();

    expect(vi.mocked(exportProfiles)).not.toHaveBeenCalled();
  });

  it("Import click opens a file then calls importProfiles and reloads", async () => {
    openMock.mockResolvedValue("C:/in/dasshboard-profiles.json");
    vi.mocked(importProfiles).mockResolvedValue(2);
    await initManager();
    // One listProfiles from init(); the reload after import makes it two.
    expect(vi.mocked(listProfiles)).toHaveBeenCalledTimes(1);

    document
      .querySelector<HTMLButtonElement>(".profile-import-btn")
      ?.click();
    await flush();

    expect(openMock).toHaveBeenCalledWith({
      multiple: false,
      filters: [JSON_FILTER],
    });
    expect(vi.mocked(importProfiles)).toHaveBeenCalledWith(
      "C:/in/dasshboard-profiles.json",
    );
    expect(vi.mocked(listProfiles)).toHaveBeenCalledTimes(2);
  });

  it("a cancelled open dialog does not call importProfiles or reload", async () => {
    openMock.mockResolvedValue(null);
    await initManager();

    document
      .querySelector<HTMLButtonElement>(".profile-import-btn")
      ?.click();
    await flush();

    expect(vi.mocked(importProfiles)).not.toHaveBeenCalled();
    expect(vi.mocked(listProfiles)).toHaveBeenCalledTimes(1);
  });
});
