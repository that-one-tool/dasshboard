// Fake tab set, fixtures and DOM helpers shared by the `profileManager*.test.ts` parts.

import { vi } from "vitest";
import type { Grid } from "../grid";
import { listProfiles, saveProfile, type Profile, type ProfileTab } from "../ipc";
import { ProfileManager, type ProfileWorkspace } from "./profileManager";
import type { WorkspaceSnapshot } from "./workspace";

export interface FakeTab {
  grid: Grid;
  name: string;
  linked: string | null;
  snap: WorkspaceSnapshot;
  live: number;
  applySnapshot: ReturnType<typeof vi.fn>;
}

type TabSpec = { name?: string; linked?: string | null; panes?: (string | null)[]; live?: number };

type FakeTabs = {
  workspace: ProfileWorkspace;
  tabs: FakeTab[];
  active: () => FakeTab;
  activate: (index: number) => void;
  /** Makes every later `applySnapshot` hang on its connects (it applies the
   * layout, then never resolves), as with a pending host-key prompt. */
  holdConnects: () => void;
};

function tabLabels(spec: TabSpec) {
  return { name: spec.name ?? "Tab", linked: spec.linked ?? null };
}

function tabContents(spec: TabSpec) {
  return { snap: snapshot(spec.panes ?? [null, null]), live: spec.live ?? 0 };
}

/** An ordered tab list with an active tab, behind the `ProfileWorkspace` interface. */
class FakeTabSet {
  readonly tabs: FakeTab[];
  active: FakeTab;
  connects: Promise<void> = Promise.resolve();

  constructor(specs: TabSpec[]) {
    this.tabs = specs.map((spec) => this.makeTab(spec));
    this.active = this.tabs[0]!;
  }

  makeTab(spec: TabSpec): FakeTab {
    const tab = { ...tabLabels(spec), ...tabContents(spec) } as FakeTab;
    tab.applySnapshot = vi.fn(async (applied: WorkspaceSnapshot) => {
      tab.snap = applied;
      await this.connects;
      return true;
    });
    tab.grid = {
      snapshot: () => tab.snap,
      applySnapshot: tab.applySnapshot,
      liveSessionCount: () => tab.live,
    } as unknown as Grid;
    return tab;
  }

  groupOf(id: string): FakeTab[] {
    return this.tabs.filter((tab) => tab.linked === id);
  }

  lookups() {
    return {
      activeLinkedProfileId: () => this.active.linked,
      activeGroupGrids: () =>
        (this.active.linked === null ? [this.active] : this.groupOf(this.active.linked)).map(
          (tab) => tab.grid,
        ),
      groupGrids: (id: string) => this.groupOf(id).map((tab) => tab.grid),
      linkedProfileIds: () => [
        ...new Set(this.tabs.flatMap((tab) => (tab.linked === null ? [] : [tab.linked]))),
      ],
    } satisfies Partial<ProfileWorkspace>;
  }

  changes() {
    return {
      activateGrid: (grid: Grid) => {
        this.active = this.tabs.find((tab) => tab.grid === grid) ?? this.active;
      },
      tabSnapshots: (grids: Grid[]) =>
        this.tabs
          .filter((tab) => grids.includes(tab.grid))
          .map((tab) => ({ name: tab.name, ...tab.snap })),
      linkProfile: (grid: Grid, id: string) => {
        const linkedTab = this.tabs.find((tab) => tab.grid === grid);
        if (linkedTab) linkedTab.linked = id;
      },
      refreshTabStrip: () => {},
      clearProfileLink: (id: string) => {
        for (const tab of this.groupOf(id)) tab.linked = null;
      },
    } satisfies Partial<ProfileWorkspace>;
  }

  /** Inserts the new tabs where the first replaced one was, then removes the replaced ones. */
  async openTabs(names: string[], linkedProfileId: string | null, replacing: readonly Grid[] = []) {
    const created = names.map((name) =>
      this.makeTab({ name, linked: linkedProfileId, panes: [null] }),
    );
    const at = this.tabs.findIndex((tab) => replacing.includes(tab.grid));
    this.tabs.splice(at >= 0 ? at : this.tabs.length, 0, ...created);
    this.removeTabs(replacing);
    this.active = created[0]!;
    return created.map((tab) => tab.grid);
  }

  removeTabs(grids: readonly Grid[]): void {
    for (let index = this.tabs.length - 1; index >= 0; index--) {
      if (grids.includes(this.tabs[index]!.grid)) this.tabs.splice(index, 1);
    }
  }
}

/**
 * An in-memory stand-in for `TabManager`: an ordered tab list with an active
 * tab, each tab owning a fake grid whose `applySnapshot` replaces its snapshot
 * (so a load leaves the tab matching the profile, as the real grid would).
 */
export function fakeTabs(specs: TabSpec[] = [{}]): FakeTabs {
  const set = new FakeTabSet(specs);
  const workspace: ProfileWorkspace = {
    ...set.lookups(),
    ...set.changes(),
    openTabs: (names, linkedProfileId, replacing) =>
      set.openTabs(names, linkedProfileId, replacing),
  };
  return {
    workspace,
    tabs: set.tabs,
    active: () => set.active,
    activate: (index) => {
      set.active = set.tabs[index]!;
    },
    holdConnects: () => {
      set.connects = new Promise(() => {});
    },
  };
}

export function grid1x2(): WorkspaceSnapshot["grid"] {
  return { rows: 1, cols: 2, rowSizes: [1], colSizes: [0.5, 0.5] };
}

export function snapshot(panes: (string | null)[]): WorkspaceSnapshot {
  return { grid: grid1x2(), panes };
}

export function profileTab(name: string, panes: (string | null)[]): ProfileTab {
  return { name, grid: grid1x2(), panes: panes.map((deviceId) => ({ deviceId })) };
}

/** A one-tab profile "Homelab" (id "p1") whose tab is also named "Homelab". */
export function profile(panes: (string | null)[]): Profile {
  return { id: "p1", name: "Homelab", tabs: [profileTab("Homelab", panes)] };
}

/** A two-tab profile "Lab" (id "lab"): tabs "Web" and "DB". */
export function labProfile(): Profile {
  return {
    id: "lab",
    name: "Lab",
    tabs: [profileTab("Web", ["web-1", "web-2"]), profileTab("DB", ["db-1", null])],
  };
}

/** The tabs' names and links, in strip order. */
export function strip(tabs: FakeTab[]): string[] {
  return tabs.map((t) => `${t.name}:${t.linked ?? "-"}`);
}

/** The loaded profile's status dot shows unsaved changes via the `.dirty`
 * class; absent when no profile is loaded (→ not dirty). */
export function dirtyShown(): boolean {
  const d = document.querySelector<HTMLElement>(
    ".profile-item-loaded .profile-status-dot",
  );
  return d !== null && d.classList.contains("dirty");
}

export async function flush(): Promise<void> {
  for (let i = 0; i < 5; i++) await Promise.resolve();
}

export function click(selector: string, index = 0): void {
  document.querySelectorAll<HTMLButtonElement>(selector)[index]?.click();
}

/** Clicks the button of the profile item at `index` (sidebar order). */
export function clickItem(action: string, index = 0): void {
  click(`.profile-item [data-action="${action}"]`, index);
}

export async function answerPrompt(value: string): Promise<void> {
  const input = document.querySelector<HTMLInputElement>(".prompt-dialog .prompt-input");
  if (input) input.value = value;
  click('.prompt-dialog [data-action="ok"]');
  await flush();
}

export function newManager(workspace: ProfileWorkspace, extra: Partial<ConstructorParameters<typeof ProfileManager>[0]> = {}): ProfileManager {
  return new ProfileManager({ workspace, onError: vi.fn(), onSuccess: vi.fn(), ...extra });
}

/**
 * Wire the two profile commands to a shared mutable backing store so that a
 * Save is visible to the following `reload()` (as the real backend would be).
 */
export function wireStore(initial: Profile[], defaultId: string | null, migratedFromV1 = false): void {
  let backing = initial.map((p) => structuredClone(p));
  let migrated = migratedFromV1;
  vi.mocked(listProfiles).mockImplementation(async () => ({
    defaultProfileId: defaultId,
    profiles: backing.map((p) => structuredClone(p)),
    migratedFromV1: migrated,
  }));
  vi.mocked(saveProfile).mockImplementation(async (p: Profile) => {
    migrated = false; // the backend clears the flag on its next write
    const saved = { ...structuredClone(p), id: p.id || "new-id" };
    const i = backing.findIndex((x) => x.id === saved.id);
    if (i >= 0) backing[i] = saved;
    else backing = [...backing, saved];
    return saved;
  });
}

export function lastSaved(): Profile | undefined {
  return vi.mocked(saveProfile).mock.calls.at(-1)?.[0];
}
