/** Saving the tab set to `workspace_state.json`, debounced. */

import type { WorkspaceState, WorkspaceTabState } from "../ipc";
import { DebouncedWrite } from "./debouncedWrite";
import type { Tab, TabList } from "./tabList";

/** What other parts of the window store in `workspace_state.json`. */
export type WorkspaceExtras = Omit<WorkspaceState, "tabs" | "activeIndex">;

/** How long to coalesce workspace changes before writing `workspace_state.json`. */
const PERSIST_DEBOUNCE_MS = 500;

export class WorkspaceSaver {
  private readonly contributors: (() => WorkspaceExtras)[] = [];
  private readonly writer = new DebouncedWrite(() => this.options.persist?.(this.serialize()), PERSIST_DEBOUNCE_MS);

  constructor(
    private readonly list: TabList,
    private readonly options: { persist?: (state: WorkspaceState) => Promise<void> | void },
    private readonly isReady: () => boolean,
  ) {}

  /** On a shared key the later contributor wins; it never replaces the tabs. */
  addContributor(contribute: () => WorkspaceExtras): void {
    this.contributors.push(contribute);
  }

  /** Flush any debounced save before the window tears down, so a fast quit
   * doesn't drop the last ≤500 ms of workspace changes. */
  attach(): void {
    window.addEventListener("beforeunload", this.onBeforeUnload);
  }

  detach(): void {
    window.removeEventListener("beforeunload", this.onBeforeUnload);
  }

  /** Snapshots every tab into the persisted `WorkspaceState` shape. */
  serialize(): WorkspaceState {
    return {
      ...this.collectExtras(),
      tabs: this.list.all().map(tabState),
      activeIndex: Math.max(0, this.list.activeIndex()),
    };
  }

  private collectExtras(): WorkspaceExtras {
    const extras: WorkspaceExtras = {};
    for (const contribute of this.contributors) Object.assign(extras, contribute());
    return extras;
  }

  /**
   * Debounced save of the whole tab set. No-op until ready (so restore and the
   * initial blank tab don't write), and only when a `persist` callback is wired.
   */
  schedule(): void {
    if (this.isReady() && this.options.persist) this.writer.schedule();
  }

  /** Writes any pending debounced save immediately (called on app quit). */
  flush(): void {
    this.writer.flush();
  }

  private onBeforeUnload = (): void => this.flush();
}

function tabState(tab: Tab): WorkspaceTabState {
  const snap = tab.grid.snapshot();
  return {
    name: tab.name,
    grid: snap.grid,
    panes: snap.panes.map((deviceId) => ({ deviceId })),
    linkedProfileId: tab.linkedProfileId,
  };
}
