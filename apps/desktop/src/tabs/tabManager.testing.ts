// Helpers shared by the `tabManager*.test.ts` parts.

import { vi } from "vitest";
import { TabManager, type TabManagerOptions } from "./tabManager";
import type { Grid } from "../grid";
import { DeviceCatalog } from "../devices/deviceCatalog";
import { FakeDevicesPort } from "../devices/fakeDevicesPort.testing";
import type { FakeGrid } from "./tabManager.mocks.testing";

export function makeManager(extra: Partial<Omit<TabManagerOptions, "grid">> = {}): TabManager {
  const root = document.createElement("div");
  document.body.appendChild(root);
  return new TabManager(root, {
    grid: { catalog: new DeviceCatalog(new FakeDevicesPort()), onError: vi.fn(), getTerminalSettings: vi.fn() },
    ...extra,
  });
}

/** A fake grid, typed as the real `Grid` the manager's methods take. */
export function asGrid(fake: FakeGrid | undefined): Grid {
  return fake as unknown as Grid;
}

export function tabNames(): (string | null | undefined)[] {
  return tabButtons().map((b) => b.querySelector(".tab-name")?.textContent);
}

export function tabButtons(): HTMLElement[] {
  return Array.from(document.querySelectorAll<HTMLElement>(".tab"));
}

export function panels(): HTMLElement[] {
  return Array.from(document.querySelectorAll<HTMLElement>(".tab-panel"));
}
