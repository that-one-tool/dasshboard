// Mock objects shared by the `tabManager*.test.ts` parts.

import { vi, type Mock } from "vitest";

export interface FakeGrid {
  root: HTMLElement;
  options: { onChange?: () => void; onConnectionChange?: () => void };
  live: number;
  init: Mock;
  refit: Mock;
  focus: Mock;
  dispose: Mock;
  retranslate: Mock;
  applyTerminalSettings: Mock;
  liveSessionCount: Mock;
  snapshot: Mock;
  applySnapshot: Mock;
  isSnapshotComplete: Mock;
  connectedDeviceIds: Mock;
}

export const gridInstances: FakeGrid[] = [];
/** While `promise` is set, every new grid's `init()` waits on it — to act on
 * the tab set while a tab is still being created. */
export const initGate: { promise: Promise<void> | null } = { promise: null };
export class FakeGridClass {
  root: HTMLElement;
  live = 0;
  init = vi.fn(async () => {
    await initGate.promise;
  });
  refit = vi.fn();
  focus = vi.fn();
  dispose = vi.fn();
  retranslate = vi.fn();
  applyTerminalSettings = vi.fn();
  liveSessionCount = vi.fn(function (this: FakeGrid) {
    return this.live;
  });
  snapshot = vi.fn(() => ({
    grid: { rows: 1, cols: 1, rowSizes: [1], colSizes: [1] },
    panes: [null],
  }));
  applySnapshot = vi.fn(async () => true);
  isSnapshotComplete = vi.fn(() => true);
  connectedDeviceIds = vi.fn((): string[] => []);
  constructor(
    root: HTMLElement,
    public options: { onChange?: () => void; onConnectionChange?: () => void },
  ) {
    this.root = root;
    gridInstances.push(this as unknown as FakeGrid);
  }
}

// The close-with-live-sessions confirm; default to "confirmed".
export const confirmMock = vi.fn(async () => true);
