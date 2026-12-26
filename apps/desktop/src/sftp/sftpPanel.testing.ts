/** Helpers and fixtures shared by the `sftpPanel*.test.ts` files. */
import { SftpPanel, type SftpPanelOptions } from "./sftpPanel";
import { DeviceCatalog } from "../devices/deviceCatalog";
import { ipcDevicesPort } from "../devices/devicesPort";
import type { Device } from "../ipc";

export function sshDevice(id: string, name: string): Device {
  return {
    id,
    name,
    kind: "ssh",
    host: "10.0.0.1",
    port: 22,
    username: "admin",
    auth: { method: "password" },
    forwards: [],
    tunnelAutoStart: false,
    proxyJump: null,
    forwardAgent: false,
    x11Forwarding: "off",
    autoReconnect: false,
    tags: [],
    connectSnippet: null,
  } as Device;
}

export async function flush(): Promise<void> {
  // Enough to drain the transfer queue draining several items back-to-back
  // (each item completes, then the worker starts the next on a microtask).
  for (let i = 0; i < 15; i++) await Promise.resolve();
}

export function q<T extends HTMLElement>(sel: string): T {
  const el = document.querySelector<T>(sel);
  if (!el) throw new Error(`missing ${sel}`);
  return el;
}

/** The panel + splitter live in index.html; recreate that shell for the test. */
export function mountShell(): void {
  document.body.innerHTML = `
    <button id="sftp-btn" aria-pressed="false"></button>
    <div class="workspace-row">
      <div id="pane-root" class="pane-root"></div>
      <div class="sftp-splitter" hidden></div>
      <aside class="sftp-panel" hidden></aside>
    </div>`;
}

/** The panel under test, so `browse()` can drive its picker. */
export let activePanel: SftpPanel;
/** The device list the panel under test reads (over the mocked `listDevices`). */
export let catalog: DeviceCatalog;

export async function setup(options: Omit<SftpPanelOptions, "catalog"> = {}): Promise<SftpPanel> {
  mountShell();
  catalog = new DeviceCatalog(ipcDevicesPort);
  await catalog.refresh();
  const panel = new SftpPanel({ ...options, catalog });
  await panel.init();
  await flush();
  activePanel = panel;
  return panel;
}

/** Open the panel and connect device "a" via the picker (common precondition). */
export async function browse(): Promise<void> {
  activePanel.open();
  const select = q<HTMLSelectElement>(".sftp-device-select");
  select.value = "a";
  select.dispatchEvent(new Event("change", { bubbles: true }));
  await flush();
}

export function checks(): HTMLInputElement[] {
  return [...document.querySelectorAll<HTMLInputElement>(".sftp-entry-check")];
}
