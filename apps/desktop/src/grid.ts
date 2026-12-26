/**
 * The multi-pane grid: an N×M CSS Grid of independent
 * `TerminalPane`s, a toolbar preset picker, draggable splitters, pane focus, and
 * the grid-shrink teardown flow. This module is thin DOM glue — every layout
 * decision (preset → model, splitter clamping/normalization, row-major pane
 * remapping, confirm copy) lives in the pure, unit-tested `gridModel.ts`.
 */

import { TerminalPane } from "./terminal/pane";
import {
  paneCount,
  presetIdFor,
  presetToModel,
  remapPanes,
  type GridModel,
  type PaneRemap,
  type PresetId,
} from "./gridModel";
import { shouldConfirmTeardown, type WorkspaceSnapshot } from "./profiles/workspace";
import { requireEl } from "./ui/dom";
import { PaneFocus } from "./grid/paneFocus";
import { t } from "./i18n";
import type { TerminalSettings } from "./ipc";
import type { DeviceCatalog } from "./devices/deviceCatalog";
import { layoutGrid } from "./grid/gridSplitters";
import { SplitterDragger } from "./grid/splitterDragger";
import { createLiveCells, destroyCell, type Cell } from "./grid/gridCells";
import { copySnapshot, modelOf, snapshotOf } from "./grid/gridSnapshot";
import {
  markActivePreset,
  renderGridToolbar,
  setPresetButtonsDisabled,
  showBroadcastButton,
} from "./grid/gridToolbar";
import { confirmSessionTeardown } from "./ui/sessionTeardown";

export interface GridOptions {
  /** The window's device list, handed to each pane. */
  catalog: DeviceCatalog;
  onError?: (message: string) => void;
  /**
   * Fired after any change to the saved-state of the workspace (grid shape,
   * splitter sizes, or a pane's assigned device). The profile manager uses it
   * to recompute the dirty-state dot. Suppressed during a profile
   * load, which emits exactly one change at the end.
   */
  onChange?: () => void;
  /** Supplies current terminal appearance settings to each pane. */
  getTerminalSettings?: () => TerminalSettings;
  /** A pane's status changed (or a pane went away): the side menu recounts
   * the connected devices. */
  onConnectionChange?: () => void;
}

export class Grid {
  private root: HTMLElement;
  private options: GridOptions;
  private model: GridModel;
  private cells: Cell[] = [];
  private readonly focusRing = new PaneFocus<Cell>(() => this.cells);
  // Re-entrancy guard: at most one grid-shape transition may be in flight. A
  // transition has async windows (awaiting `createCell()` / the confirm dialog)
  // during which the toolbar would otherwise stay clickable — see `setPreset`.
  private transitioning = false;
  // While a profile load is applying, per-pane changes are suppressed so the
  // dirty dot doesn't flicker; `applySnapshot` emits a single change at the end.
  private loading = false;
  // What a load is building, until its panes exist: the grid's snapshot
  // meanwhile, so a Save right after Load saves what was loaded.
  private loadingSnapshot: WorkspaceSnapshot | null = null;
  // Set by `dispose()` (its tab closed). Cell creation awaits, so a build in
  // flight must stop there rather than add (and connect) panes nobody can close.
  private disposed = false;
  // Broadcast mode: when on, input typed into any connected pane is mirrored to
  // every *other* connected pane, so one command runs across all of them. A
  // pure view state (not part of the saved workspace), toggled from the toolbar.
  private broadcast = false;

  private toolbar: HTMLElement | null = null;
  private container: HTMLElement | null = null;

  private readonly splitterDragger = new SplitterDragger({
    container: () => this.container,
    model: () => this.model,
    panes: () => this.cells.map((cell) => cell.pane),
    applyModel: (model) => {
      this.model = model;
      this.applyLayout();
    },
    onEnd: () => this.emitChange(),
  });

  constructor(root: HTMLElement, options: GridOptions) {
    this.root = root;
    this.options = options;
    this.model = presetToModel("1x1");
  }

  async init(): Promise<void> {
    this.root.classList.add("grid-root");
    this.root.innerHTML = `
      <div class="grid-toolbar" role="toolbar" aria-label="${t("grid.toolbar.aria")}"></div>
      <div class="grid-container"></div>
    `;
    this.toolbar = requireEl<HTMLElement>(this.root, ".grid-toolbar");
    this.container = requireEl<HTMLElement>(this.root, ".grid-container");
    this.renderToolbar();

    const cells = await this.createCells(paneCount(this.model));
    if (!cells) return;
    this.cells = cells;
    this.container.append(...this.cells.map((c) => c.wrapper));
    this.applyLayout();
    this.focusRing.set(0, false);
  }

  /** Re-render the toolbar and every pane's chrome in the current locale
   * (language change). Live terminals and layout are untouched. */
  retranslate(): void {
    this.toolbar?.setAttribute("aria-label", t("grid.toolbar.aria"));
    this.renderToolbar();
    for (const cell of this.cells) cell.pane.retranslate();
  }

  /* -------------------------------------------------------------------------
   * Toolbar / presets
   * ---------------------------------------------------------------------- */

  private renderToolbar(): void {
    const toolbar = this.toolbar;
    if (!toolbar) return;
    renderGridToolbar(toolbar, {
      onPreset: (id) => void this.setPreset(id),
      onBroadcast: () => this.toggleBroadcast(),
    });
    this.updateBroadcastUI();
    this.updateToolbarActive();
  }

  private updateToolbarActive(): void {
    if (this.toolbar) markActivePreset(this.toolbar, presetIdFor(this.model));
  }

  /* -------------------------------------------------------------------------
   * Broadcast mode
   * ---------------------------------------------------------------------- */

  /** Flip broadcast mode on/off and refresh its toolbar + grid indicator. */
  private toggleBroadcast(): void {
    this.broadcast = !this.broadcast;
    this.updateBroadcastUI();
  }

  /** Reflect the current broadcast state in the toggle button and the grid
   * container's indicator class (a highlight on the panes while it is on). */
  private updateBroadcastUI(): void {
    if (this.toolbar) showBroadcastButton(this.toolbar, this.broadcast);
    this.container?.classList.toggle("grid-broadcasting", this.broadcast);
  }

  /** A load swaps every pane to (potentially) different hosts, so silently
   * keeping broadcast on would fan the next keystroke out to hosts the user
   * didn't choose to broadcast to. */
  private stopBroadcast(): void {
    if (!this.broadcast) return;
    this.broadcast = false;
    this.updateBroadcastUI();
  }

  /**
   * Fan one pane's locally-typed input out to the other connected panes when
   * broadcast mode is on. The source pane already wrote the input to its own
   * PTY (in its `onData` handler), so it is excluded here; disconnected panes
   * are skipped by `sendInput`'s own guard.
   */
  private onPaneInput(source: TerminalPane, data: string): void {
    if (!this.broadcast) return;
    // Skip the source (it already wrote its own input) and any pane that isn't
    // connected — `sendInput` self-guards too, but checking here keeps the
    // intent explicit and testable.
    const targets = this.cells.filter((cell) => cell.pane !== source && cell.pane.isConnected());
    for (const cell of targets) cell.pane.sendInput(data);
  }

  /** Where a library command goes: every connected pane while broadcasting,
   * else the focused pane when it is connected. */
  commandTargets(): TerminalPane[] {
    const cells = this.broadcast ? this.cells : this.focusRing.focusedCells();
    return cells.map((cell) => cell.pane).filter((pane) => pane.isConnected());
  }

  /**
   * Switches to a preset. On a shrink, panes beyond the new count are dropped in
   * row-major order; if any carries a live session the user must confirm first.
   * Kept panes (and their live sessions) are preserved in place.
   */
  private async setPreset(id: PresetId): Promise<void> {
    const container = this.beginTransition();
    if (!container) return;
    try {
      const next = presetToModel(id);
      const remap = remapPanes(this.cells.length, paneCount(next));
      if (!(await this.confirmDropIfLive(remap.dropped))) return;

      await this.rebuildCellsForPreset(container, next, remap);
      this.emitChange();
    } finally {
      this.endTransition();
    }
  }

  /**
   * Marks a layout transition as in flight and returns the container to operate
   * on, or `null` if one can't start right now — either there's no container
   * yet, or a transition is already running. Claiming exclusivity here, before
   * any `await`, is what stops overlapping `setPreset`/`applySnapshot` calls from
   * interleaving mutations of `this.cells`/`this.model`: without it, whichever
   * call finished last would overwrite `this.cells` and orphan cells the other
   * appended to the DOM — their ResizeObserver / `session_status` listener /
   * xterm Terminal / live SSH session then unreachable by `dispose()`.
   */
  private beginTransition(): HTMLElement | null {
    if (!this.container || this.transitioning) return null;
    this.transitioning = true;
    this.setPresetButtonsDisabled(true);
    return this.container;
  }

  /** Releases the transition claim taken by {@link beginTransition}. */
  private endTransition(): void {
    this.transitioning = false;
    this.setPresetButtonsDisabled(false);
  }

  /** Confirms tearing down any live sessions among the cells a shrink would drop. */
  private async confirmDropIfLive(dropped: number[]): Promise<boolean> {
    const liveCount = dropped.filter(
      (i) => this.cells[i]?.pane.hasLiveSession() ?? false,
    ).length;
    if (liveCount === 0) return true;
    return confirmSessionTeardown(liveCount);
  }

  /**
   * Tears down the panes a preset switch drops, creates the panes it adds, and
   * re-renders the layout/focus around the resulting cell list.
   */
  private async rebuildCellsForPreset(
    container: HTMLElement,
    next: GridModel,
    remap: PaneRemap,
  ): Promise<void> {
    this.disposeCells(remap.dropped);
    const kept = this.cells.slice(0, paneCount(next));
    const added = await this.createCells(remap.added.length);
    if (!added) return;
    this.cells = [...kept, ...added];
    this.model = next;

    // Re-order DOM to match the new row-major cell list (appendChild moves the
    // kept nodes; new nodes are inserted at the end).
    for (const cell of this.cells) container.appendChild(cell.wrapper);

    this.applyLayout();
    this.updateToolbarActive();
    this.focusRing.keep(false);
  }

  /** Tears down the cells at `indices` (disposes listeners/observers and
   * closes any backend session — see TerminalPane.dispose). */
  private disposeCells(indices: number[]): void {
    for (const i of indices) {
      const cell = this.cells[i];
      if (cell) destroyCell(cell);
    }
  }

  /** Notifies the profile manager that the workspace saved-state may have changed. */
  private emitChange(): void {
    if (!this.loading) this.options.onChange?.();
  }

  /* -------------------------------------------------------------------------
   * Profiles
   * ---------------------------------------------------------------------- */

  /** A comparable snapshot of the live workspace (grid + row-major device ids). */
  snapshot(): WorkspaceSnapshot {
    if (this.loadingSnapshot) return copySnapshot(this.loadingSnapshot);
    return snapshotOf(this.model, this.cells.map((c) => c.pane.getDeviceId()));
  }

  /** False while a load is still building its panes: {@link snapshot} would
   * then give the new layout with its devices missing. */
  isSnapshotComplete(): boolean {
    return this.cells.length === paneCount(this.model);
  }

  /** The devices of the panes whose status reads "connected". */
  connectedDeviceIds(): string[] {
    return this.cells
      .filter((cell) => cell.pane.showsConnected())
      .map((cell) => cell.pane.getDeviceId())
      .filter((id): id is string => id !== null);
  }

  /** Number of panes currently holding a live session. */
  liveSessionCount(): number {
    return this.cells.filter((c) => c.pane.hasLiveSession()).length;
  }

  /** Apply terminal appearance settings live to every pane's terminal. */
  applyTerminalSettings(settings: TerminalSettings): void {
    for (const cell of this.cells) cell.pane.applyTerminalSettings(settings);
  }

  /**
   * Re-fit every pane to its container and push the resulting size to any live
   * PTY. A hidden grid (`display:none`) can't be measured by
   * xterm's FitAddon, so its terminals are laid out at zero size while
   * backgrounded; `TabManager` calls this right after unhiding the tab so the
   * now-visible terminals size correctly. Mirrors the fit→syncSize sequence the
   * splitter drag runs on drag-end.
   */
  refit(): void {
    this.fitPanes();
    for (const cell of this.cells) cell.pane.syncSize();
  }

  /** Focus this grid's currently-focused pane (used when its tab is shown). */
  focus(): void {
    this.focusRing.keep(true);
  }

  /**
   * Rebuild the grid from a workspace snapshot (grid shape + row-major device
   * ids): one tab of a profile being loaded, or a tab's saved
   * workspace restored on launch. See {@link applyWorkspace}.
   */
  async applySnapshot(
    snapshot: WorkspaceSnapshot,
    opts: { confirmTeardown?: boolean } = {},
  ): Promise<boolean> {
    return this.applyWorkspace(snapshot, opts);
  }

  /**
   * Body of {@link applySnapshot}: if any session
   * is live, confirm the teardown first (unless `confirmTeardown` is false, e.g.
   * an app-start restore); then rebuild the grid to the snapshot's shape and
   * auto-connect every assigned pane in parallel. Per-pane connect failures
   * surface in that pane's own error overlay and never block the others. Returns
   * `false` if the user cancelled.
   */
  private async applyWorkspace(
    snapshot: WorkspaceSnapshot,
    opts: { confirmTeardown?: boolean },
  ): Promise<boolean> {
    const container = this.beginTransition();
    if (!container) return false;
    try {
      if (!(await this.confirmProfileTeardown(opts.confirmTeardown))) {
        return false;
      }
      await this.loadWorkspaceCells(container, snapshot);
    } finally {
      this.endTransition();
    }
    this.emitChange();
    return true;
  }

  /** Confirms tearing down any live sessions before loading over them, unless
   * `confirmTeardown` is false. */
  private async confirmProfileTeardown(confirmTeardown: boolean | undefined): Promise<boolean> {
    if (confirmTeardown === false || !shouldConfirmTeardown(this.liveSessionCount())) {
      return true;
    }
    return confirmSessionTeardown(this.liveSessionCount());
  }

  /**
   * Tears the current grid down completely, rebuilds it to the snapshot's shape,
   * then assigns and auto-connects its panes.
   */
  private async loadWorkspaceCells(
    container: HTMLElement,
    snapshot: WorkspaceSnapshot,
  ): Promise<void> {
    this.loading = true;
    this.loadingSnapshot = copySnapshot(snapshot);
    try {
      await this.rebuildFromSnapshot(container, snapshot);
    } finally {
      this.loading = false;
      this.loadingSnapshot = null;
    }
  }

  private async rebuildFromSnapshot(container: HTMLElement, snapshot: WorkspaceSnapshot): Promise<void> {
    this.teardownAllCells();
    this.stopBroadcast();
    this.model = modelOf(snapshot);
    const cells = await this.createCells(paneCount(this.model));
    if (!cells) return;
    this.mountLoadedCells(container, cells);
    const connects = this.assignSnapshotDevices(snapshot);
    // The layout and devices already match the snapshot: report it now rather
    // than after every connect settles (host-key prompts, timeouts), so a
    // just-loaded profile tab doesn't read as unsaved meanwhile.
    this.options.onChange?.();
    await Promise.allSettled(connects);
  }

  private mountLoadedCells(container: HTMLElement, cells: Cell[]): void {
    this.cells = cells;
    this.loadingSnapshot = null;
    container.append(...this.cells.map((c) => c.wrapper));
    this.applyLayout();
    this.updateToolbarActive();
    this.focusRing.set(0, false);
  }

  /** Disposes every current pane (closing any live session) and clears the grid. */
  private teardownAllCells(): void {
    this.cells.forEach(destroyCell);
    this.cells = [];
  }

  /** Assigns each cell's device from the snapshot and starts connecting the
   * assigned ones in parallel; returns those connects. */
  private assignSnapshotDevices(snapshot: WorkspaceSnapshot): Promise<void>[] {
    const connects: Promise<void>[] = [];
    this.cells.forEach((cell, i) => {
      const deviceId = snapshot.panes[i] ?? null;
      cell.pane.assignDevice(deviceId);
      if (deviceId) connects.push(cell.pane.connectAssigned());
    });
    return connects;
  }

  /** Enables/disables the preset buttons for the duration of a transition. */
  private setPresetButtonsDisabled(disabled: boolean): void {
    if (this.toolbar) setPresetButtonsDisabled(this.toolbar, disabled);
  }

  /* -------------------------------------------------------------------------
   * Cells
   * ---------------------------------------------------------------------- */

  /** Builds and starts `count` cells; `null` when the grid is disposed meanwhile. */
  private createCells(count: number): Promise<Cell[] | null> {
    return createLiveCells(count, () => this.buildCell(), () => this.disposed);
  }

  private buildCell(): Cell {
    const wrapper = document.createElement("div");
    wrapper.className = "grid-cell";
    const pane: TerminalPane = new TerminalPane(wrapper, {
      catalog: this.options.catalog,
      onError: this.options.onError,
      onChange: () => this.emitChange(),
      onStatusChange: () => this.options.onConnectionChange?.(),
      getTerminalSettings: this.options.getTerminalSettings,
      // Referencing `pane` here is safe: the callback only ever runs after this
      // `const` has been initialised (once a live terminal emits input).
      onInput: (data) => this.onPaneInput(pane, data),
      isFocusedPane: () => this.focusRing.isFocused(wrapper),
    });
    this.focusRing.watch(wrapper);
    return { wrapper, pane };
  }

  /* -------------------------------------------------------------------------
   * Layout (CSS grid tracks + splitters)
   * ---------------------------------------------------------------------- */

  /** Lays the grid out to the current model (see `layoutGrid`). */
  private applyLayout(): void {
    if (!this.container) return;
    layoutGrid(this.container, this.model, (e, axis, boundary) =>
      this.splitterDragger.start(e, axis, boundary),
    );
  }

  private fitPanes(): void {
    for (const cell of this.cells) cell.pane.fit();
  }

  /**
   * Full teardown when its tab closes: disposes every pane (which closes any
   * live backend session) and removes the grid-level drag listeners. A pane
   * build still in flight stops at its next await (see `createLiveCells`).
   *
   * NOTE: app-close clean disconnect is handled on the *backend* — a
   * Tauri `CloseRequested` handler calls `SessionManager::disconnect_all()`
   * before the window is destroyed (see `src-tauri/src/lib.rs`), which is robust
   * even if the webview is already tearing down.
   */
  dispose(): void {
    this.disposed = true;
    this.splitterDragger.dispose();
    this.teardownAllCells();
  }
}
