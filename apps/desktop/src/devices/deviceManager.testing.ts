/** Fixtures and set-up shared by the device manager test parts. */

import type { SshDevice } from "../ipc";
import { DeviceManagerImpl } from "./deviceManager";
import { DeviceCatalog } from "./deviceCatalog";
import { ipcDevicesPort } from "./devicesPort";

export const deviceA: SshDevice = {
  id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
  name: "Alpha",
  kind: "ssh",
  host: "10.0.0.1",
  port: 22,
  username: "alpha",
  auth: { method: "password" },
  forwards: [],
  tunnelAutoStart: false,
  proxyJump: null,
  forwardAgent: false,
  x11Forwarding: "off",
  autoReconnect: false,
  tags: [],
  connectSnippet: null,
};

export const deviceB: SshDevice = {
  id: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
  name: "Bravo",
  kind: "ssh",
  host: "10.0.0.2",
  port: 22,
  username: "bravo",
  auth: { method: "key", keyPath: "C:/keys/id_ed25519" },
  forwards: [],
  tunnelAutoStart: false,
  proxyJump: null,
  forwardAgent: false,
  x11Forwarding: "off",
  autoReconnect: true,
  tags: [],
  connectSnippet: null,
};

export function q<T extends Element>(root: ParentNode, selector: string): T {
  const el = root.querySelector<T>(selector);
  if (!el) throw new Error(`test: element not found: ${selector}`);
  return el;
}

export async function setup(): Promise<HTMLElement> {
  return (await setupManager()).container;
}

export async function setupManager(
  options: Omit<ConstructorParameters<typeof DeviceManagerImpl>[1], "catalog"> = {},
): Promise<{ container: HTMLElement; manager: DeviceManagerImpl; catalog: DeviceCatalog }> {
  document.body.innerHTML = '<div class="device-list"></div>';
  const container = q<HTMLElement>(document, ".device-list");
  const catalog = new DeviceCatalog(ipcDevicesPort);
  await catalog.refresh();
  const manager = new DeviceManagerImpl(container, { ...options, catalog });
  manager.init();
  return { container, manager, catalog };
}
