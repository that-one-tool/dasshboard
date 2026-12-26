/** Helpers shared by the `TerminalPane` test files. */

import { vi } from "vitest";
import { DeviceCatalog } from "../devices/deviceCatalog";
import { ipcDevicesPort } from "../devices/devicesPort";

/** The device list of the pane built last (over the mocked `listDevices`). */
export let catalog: DeviceCatalog;

/** A catalog loaded from the mocked `listDevices` as it is now. */
export async function loadCatalog(): Promise<DeviceCatalog> {
  catalog = new DeviceCatalog(ipcDevicesPort);
  await catalog.refresh();
  return catalog;
}

export const readText = vi.fn(async () => "PASTED");

export function q<T extends Element>(root: ParentNode, selector: string): T {
  const el = root.querySelector<T>(selector);
  if (!el) throw new Error(`test: element not found: ${selector}`);
  return el;
}

/** Let queued microtasks (the awaited connect + paste chains) settle. */
export async function flush(): Promise<void> {
  for (let i = 0; i < 5; i++) await Promise.resolve();
}
