/**
 * The tab strip and the stack of per-tab workspaces.
 *
 * A "tab" is one full workspace: an independent {@link Grid} (its shape,
 * splitter sizes, pane assignments and live SSH sessions). All tabs stay
 * instantiated at once — only the active tab's panel is visible; the rest are
 * `display:none` (`.tab-hidden`) so their background SSH sessions keep running
 * and buffering. Because a hidden panel has zero size, xterm's FitAddon can't
 * measure it, so {@link Grid.refit} runs on every activation once the panel is
 * shown again.
 *
 * Each tab tracks the profile it is linked to (`linkedProfileId`); the tabs
 * linked to one profile, in strip order, are that profile's open tabs (its
 * "group"). The strip renders a per-tab profile-link badge and dirty dot,
 * computed by the resolver set with `setTabStateResolver` (`ProfileManager`). `main.ts` targets `activeGrid()` and fans refresh/retranslate
 * calls across `forEachGrid`.
 */

import { Grid, type GridOptions } from "../grid";
import { confirmSessionTeardown } from "../ui/sessionTeardown";
import { t } from "../i18n";
import type { WorkspaceState } from "../ipc";
import type { TabSnapshot } from "../profiles/workspace";
import { TabElements } from "./tabElements";
import { TabKeys, type TabKeyTarget } from "./tabKeys";
import { TabList, type Tab } from "./tabList";
import { startRename } from "./tabRename";
import { createTabButton, showTabState, type TabProfileState } from "./tabStrip";
import { WorkspaceSaver, type WorkspaceExtras } from "./workspaceSaver";

export type { TabProfileState } from "./tabStrip";
export type { WorkspaceExtras } from "./workspaceSaver";

export interface TabManagerOptions {
  /** Shared per-grid options, passed to every tab's `Grid`; its change and
   * connection events reach the listeners registered on the manager. */
  grid: Omit<GridOptions, "onChange" | "onConnectionChange">;
  /** Persists the serialized workspace (debounced by the manager; the next
   * save waits for the returned promise). */
  persist?: (state: WorkspaceState) => Promise<void> | void;
  /**
   * The app-action buttons (reload / trusted-hosts / settings / help), mounted
   * into the right side of the tab-strip row so the app has no separate header.
   * Unhidden once mounted.
   */
  headerActions?: HTMLElement | null;
}

export class TabManager {
  private options: TabManagerOptions;
  private readonly list = new TabList();
  private readonly elements: TabElements;
  private readonly keys: TabKeys;
  private readonly saver: WorkspaceSaver;
  /** Tabs whose close is waiting on the live-session confirm (a repeated close
   * request for the same tab is ignored meanwhile). */
  private readonly closing = new Set<Tab>();
  /** Monotonic counter so fresh blank tabs get stable default names. */
  private nextTabNumber = 1;
  /**
   * Guards persistence during `init`/restore: no save is scheduled until the
   * initial build finishes, so restoring N tabs doesn't rewrite the file N times
   * (and the very first save is a real change, not the restore echo).
   */
  private ready = false;

  private readonly workspaceListeners: (() => void)[] = [];
  private readonly activeTabListeners: (() => void)[] = [];
  private readonly connectionListeners: (() => void)[] = [];
  private resolveTabState = (_linkedProfileId: string | null): TabProfileState => ({
    linked: false,
    dirty: false,
  });

  constructor(root: HTMLElement, options: TabManagerOptions) {
    this.options = options;
    this.elements = new TabElements(root);
    this.keys = new TabKeys(this.keyTarget());
    this.saver = new WorkspaceSaver(this.list, options, () => this.ready);
  }

  private keyTarget(): TabKeyTarget {
    return {
      isReady: () => this.ready,
      count: () => this.list.all().length,
      activeIndex: () => this.list.activeIndex(),
      newTab: () => void this.newTab(),
      closeTab: (index) => void this.closeTab(index),
      duplicateTab: (index) => void this.duplicateTab(index),
      activate: (index) => this.activate(index),
    };
  }

  /** A workspace edit in any tab (dirty state may have changed). */
  onWorkspaceChange(listener: () => void): void {
    this.workspaceListeners.push(listener);
  }

  onActiveTabChange(listener: () => void): void {
    this.activeTabListeners.push(listener);
  }

  /** A pane in any tab connected or disconnected. */
  onConnectionChange(listener: () => void): void {
    this.connectionListeners.push(listener);
  }

  /** Adds state saved alongside the tabs (they share `workspace_state.json`);
   * read at each save, which the contributor triggers with {@link scheduleSave}.
   * On a shared key the later contributor wins; it never replaces the tabs. */
  addStateContributor(contribute: () => WorkspaceExtras): void {
    this.saver.addContributor(contribute);
  }

  /** How a tab relates to its linked profile, for the strip badge + dirty dot. */
  setTabStateResolver(resolve: (linkedProfileId: string | null) => TabProfileState): void {
    this.resolveTabState = resolve;
  }

  /**
   * Builds the strip + stack, then either restores the saved tabs (when
   * `state` has any) or opens a single blank 1x1 tab (cold start / the
   * `lastProfileId` migration path, where `ProfileManager` loads the start
   * profile into that blank tab afterwards).
   */
  async init(state?: WorkspaceState): Promise<void> {
    this.elements.build(this.options.headerActions, () => void this.newTab());
    this.keys.attach();
    this.saver.attach();
    await this.openInitialTabs(state);
    this.ready = true;
  }

  private async openInitialTabs(state: WorkspaceState | undefined): Promise<void> {
    if (state && state.tabs.length > 0) await this.restore(state);
    else await this.newTab();
  }

  /**
   * Re-render the strip's localized chrome in the current locale (language
   * change). Tab *names* are user data and left untouched; only the aria/title
   * strings on the strip, the new-tab button, and each tab's close button +
   * profile-link badge are refreshed. Live grids are re-translated separately.
   */
  retranslate(): void {
    this.elements.retranslate(this.list.all());
  }

  /**
   * Rebuilds every saved tab (name + link + grid snapshot, auto-connecting its
   * panes) and activates the saved active index. Runs while `ready` is false so
   * no intermediate save fires.
   */
  private async restore(state: WorkspaceState): Promise<void> {
    for (const ts of state.tabs) {
      const grid = await this.createTab(ts.name, ts.linkedProfileId);
      await grid.applySnapshot(
        { grid: ts.grid, panes: ts.panes.map((p) => p.deviceId) },
        { confirmTeardown: false },
      );
    }
    // Keep default names ahead of any "Tab N" that were restored, so a later new
    // tab doesn't collide with a restored default name.
    this.nextTabNumber = this.list.all().length + 1;
    const active = Math.min(Math.max(state.activeIndex, 0), this.list.all().length - 1);
    this.activate(active);
  }

  /* -------------------------------------------------------------------------
   * Tab lifecycle
   * ---------------------------------------------------------------------- */

  /** Opens a new blank 1x1 tab (the chosen new-tab default) and activates it.
   * It joins the active tab's profile, if any (that's how a profile gains a
   * tab). */
  async newTab(): Promise<void> {
    await this.createTab(
      t("tabs.untitled", { index: String(this.nextTabNumber++) }),
      this.activeLinkedProfileId(),
    );
  }

  /**
   * Opens a copy of tab `index` right after it: the same layout and devices,
   * connected afresh, in the source's profile. Named "<name> (copy)". Skipped
   * while the source is still building a loaded layout's panes.
   */
  async duplicateTab(index: number): Promise<void> {
    const source = this.list.all()[index];
    if (!source?.grid.isSnapshotComplete()) return;
    const snapshot = source.grid.snapshot();
    const grid = await this.createTab(
      t("tabs.copyName", { name: source.name }),
      source.linkedProfileId,
      () => this.list.slotAfter(source),
    );
    await grid.applySnapshot(snapshot, { confirmTeardown: false });
  }

  /**
   * Opens blank tabs named `names`, linked to a profile, so the caller
   * (`ProfileManager`) can apply the profile's tabs into the returned grids. They
   * take the place of the still-open tabs owning `replacing`, which are closed
   * without a confirm (the caller asked); with none, they are appended. The
   * first new tab ends up active.
   */
  async openTabs(
    names: string[],
    linkedProfileId: string,
    replacing: readonly Grid[] = [],
  ): Promise<Grid[]> {
    const grids: Grid[] = [];
    for (const name of names) {
      grids.push(await this.createTab(name, linkedProfileId, () => this.list.openSlot(grids, replacing)));
    }
    // New tabs first, so replacing every tab never empties the strip.
    await this.removeTabsOwning(replacing);
    this.activateFirst(grids);
    return grids;
  }

  private activateFirst(grids: Grid[]): void {
    if (grids[0]) this.activateGrid(grids[0]);
  }

  /** Closes, without a confirm, the tabs owning `grids` that are still open
   * (any can have been closed while the caller awaited). */
  private async removeTabsOwning(grids: readonly Grid[]): Promise<void> {
    for (const tab of this.list.owning(grids)) {
      await this.removeIfOpen(tab);
    }
  }

  private async removeIfOpen(tab: Tab): Promise<void> {
    if (this.list.all().includes(tab)) await this.removeTab(tab);
  }

  /**
   * Builds a tab (panel + grid + strip button), inserts it at `slot()` (the end
   * by default), and activates it. The slot is resolved once the grid has
   * initialized, since tabs can open or close while it does.
   */
  private async createTab(
    name: string,
    linkedProfileId: string | null,
    slot: () => number = () => this.list.all().length,
  ): Promise<Grid> {
    const { panel, host } = this.elements.addPanel();
    const grid = this.createGrid(host);
    const profileId = await this.list.linkWhile(linkedProfileId, () => grid.init());
    const tab: Tab = { grid, panel, button: this.createTabButton(name), name, linkedProfileId: profileId };
    this.insertTab(tab, slot());
    return grid;
  }

  /** Wraps the shared grid onChange so a workspace edit in ANY tab both bubbles
   * to the app (dirty dot) and schedules a persist of the whole tab set. */
  private createGrid(host: HTMLElement): Grid {
    return new Grid(host, {
      ...this.options.grid,
      onChange: () => this.notifyWorkspaceChange(),
      onConnectionChange: () => notifyAll(this.connectionListeners),
    });
  }

  private insertTab(tab: Tab, index: number): void {
    this.elements.place(tab, this.list.all()[index]);
    this.list.insert(tab, index);
    this.refreshStrip();
    this.activate(index);
    this.saver.schedule();
  }

  /**
   * Closes a tab (disposing its grid, which closes any live session). If it
   * carries live sessions the user confirms first, reusing the grid-shrink
   * teardown copy. The final tab is never left empty — closing it opens a fresh
   * blank tab in its place.
   */
  async closeTab(index: number): Promise<void> {
    const tab = this.closableTab(index);
    if (!tab) return;
    // The tab set may have changed during the confirm: act on this tab, by
    // identity, wherever it now sits.
    if (await this.confirmCloseOnce(tab)) await this.removeIfOpen(tab);
  }

  /** Tab `index`, unless absent or already waiting on its close confirm. */
  private closableTab(index: number): Tab | undefined {
    const tab = this.list.all()[index];
    return tab && !this.closing.has(tab) ? tab : undefined;
  }

  private async confirmCloseOnce(tab: Tab): Promise<boolean> {
    this.closing.add(tab);
    try {
      return await this.confirmClose(tab);
    } finally {
      this.closing.delete(tab);
    }
  }

  /** Asks before closing a tab that has live sessions. */
  private async confirmClose(tab: Tab): Promise<boolean> {
    const live = tab.grid.liveSessionCount();
    if (live === 0) return true;
    return confirmSessionTeardown(live);
  }

  private async removeTab(tab: Tab): Promise<void> {
    this.elements.destroy(tab);
    const next = this.list.remove(tab);
    if (next < 0) {
      await this.newTab();
      return;
    }
    this.activate(next);
    this.refreshStrip();
    // A closed tab leaves its profile's group (→ dirty).
    this.notifyWorkspaceChange();
  }

  /**
   * Shows tab `index` and hides the rest, then re-fits the now-visible grid (a
   * hidden panel can't be measured) and focuses its pane. Notifies
   * `onActiveTabChange` so the profile bar re-renders for the new active tab.
   */
  activate(index: number): void {
    if (!this.list.select(index)) return;
    this.elements.showActive(this.list.all(), this.list.activeIndex());
    this.showActiveGrid();
  }

  /** Re-fits the now-visible active grid (a hidden panel can't be measured),
   * focuses its pane, tells the active-tab listeners and schedules a save. */
  private showActiveGrid(): void {
    const tab = this.list.active();
    if (!tab) return;
    tab.grid.refit();
    tab.grid.focus();
    notifyAll(this.activeTabListeners);
    this.saver.schedule();
  }

  /** Shows the tab owning `grid` (a no-op once that tab is closed). */
  activateGrid(grid: Grid): void {
    this.activate(this.list.all().findIndex((tab) => tab.grid === grid));
  }

  /* -------------------------------------------------------------------------
   * Accessors for main.ts (active-grid targeting + fan-out)
   * ---------------------------------------------------------------------- */

  /** The grid of the active tab (what profile/settings actions target). */
  activeGrid(): Grid {
    const grid = this.list.active()?.grid;
    if (!grid) throw new Error("TabManager: no active grid");
    return grid;
  }

  /** Re-fits the active tab's grid after the space around it changed (side
   * menu resized or collapsed). A no-op while the first tab is being built. */
  refitActive(): void {
    this.list.active()?.grid.refit();
  }

  /** The active tab's linked-profile id (or null) — read by `ProfileManager`. */
  activeLinkedProfileId(): string | null {
    return this.list.active()?.linkedProfileId ?? null;
  }

  /** How many distinct devices are connected in some pane of some tab. */
  connectedDeviceCount(): number {
    return new Set(this.list.all().flatMap((tab) => tab.grid.connectedDeviceIds())).size;
  }

  /** Every profile id some tab links to, once each — tabs still being built
   * included, so a profile missing on disk is unlinked from them too. */
  linkedProfileIds(): string[] {
    return this.list.linkedProfileIds();
  }

  /** The grids of the tabs linked to `profileId`, in strip order. */
  groupGrids(profileId: string): Grid[] {
    return this.list.linkedTo(profileId).map((tab) => tab.grid);
  }

  /** The active tab's group: its profile's tabs, or the active tab alone when
   * it is unlinked. */
  activeGroupGrids(): Grid[] {
    const id = this.activeLinkedProfileId();
    return id === null ? [this.activeGrid()] : this.groupGrids(id);
  }

  /** Name + workspace snapshot of each still-open tab owning one of `grids`,
   * in strip order. */
  tabSnapshots(grids: readonly Grid[]): TabSnapshot[] {
    return this.list
      .owning(grids)
      .map((tab) => ({ name: tab.name, ...tab.grid.snapshot() }));
  }

  /** Links the tab owning `grid` (a no-op once that tab is closed) and
   * refreshes the strip badge/dot. */
  setLinkedProfileId(grid: Grid, id: string | null): void {
    const tab = this.list.ownerOf(grid);
    if (!tab) return;
    tab.linkedProfileId = id;
    this.refreshStrip();
    this.saver.schedule();
  }

  /**
   * Unlinks EVERY tab pointing at `profileId` (used when that profile is
   * deleted, so no tab — active or background — keeps a dangling id that would
   * otherwise be persisted), including tabs still being built. Refreshes the
   * strip + schedules a save only if something actually changed.
   */
  clearProfileLink(profileId: string): void {
    if (!this.list.unlink(profileId)) return;
    this.refreshStrip();
    this.saver.schedule();
  }

  /* -------------------------------------------------------------------------
   * Persistence
   * ---------------------------------------------------------------------- */

  /** Snapshots every tab into the persisted `WorkspaceState` shape. */
  serialize(): WorkspaceState {
    return this.saver.serialize();
  }

  /** A tab-level edit (rename, close) that, like a grid edit, can change a
   * profile's dirty state: notify the app and schedule a save. */
  private notifyWorkspaceChange(): void {
    notifyAll(this.workspaceListeners);
    this.saver.schedule();
  }

  /** Schedule a debounced workspace save from an external contributor (the SFTP
   * panel, when its state changes). A no-op before `init` finishes. */
  scheduleSave(): void {
    this.saver.schedule();
  }

  /** Writes any pending debounced save immediately (called on app quit). */
  flushPersist(): void {
    this.saver.flush();
  }

  /** Run `fn` against every tab's grid (device/settings/locale/reload fan-out). */
  forEachGrid(fn: (grid: Grid) => void): void {
    for (const tab of this.list.all()) fn(tab.grid);
  }

  /* -------------------------------------------------------------------------
   * Strip rendering
   * ---------------------------------------------------------------------- */

  private createTabButton(name: string): HTMLElement {
    return createTabButton(name, {
      onActivate: (button) => this.withButtonIndex(button, (index) => this.activate(index)),
      onClose: (button) => this.withButtonIndex(button, (index) => void this.closeTab(index)),
      onRename: (button) => this.withButtonIndex(button, (index) => this.startRename(index)),
    });
  }

  private withButtonIndex(button: HTMLElement, action: (index: number) => void): void {
    const index = this.list.all().findIndex((tab) => tab.button === button);
    if (index >= 0) action(index);
  }

  private startRename(index: number): void {
    const tab = this.list.all()[index];
    if (!tab) return;
    startRename(tab.button, tab.name, (next) => this.renameTab(tab, next));
  }

  private renameTab(tab: Tab, name: string): void {
    tab.name = name;
    this.notifyWorkspaceChange();
  }

  /**
   * Reflects per-tab profile state onto the strip: the profile-link badge and
   * the unsaved-changes dot (both hidden until a resolver is set).
   */
  refreshStrip(): void {
    for (const tab of this.list.all()) showTabState(tab.button, this.resolveTabState(tab.linkedProfileId));
  }

  dispose(): void {
    this.keys.detach();
    this.saver.detach();
    this.flushPersist();
    for (const tab of this.list.all()) this.elements.destroy(tab);
    this.list.clear();
  }
}

function notifyAll(listeners: readonly (() => void)[]): void {
  for (const listener of listeners) listener();
}
