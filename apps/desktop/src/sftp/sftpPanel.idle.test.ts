/**
 * @vitest-environment happy-dom
 *
 * The Files panel's idle timer against running transfers: a collapsed panel is
 * only disconnected once nothing is queued or running.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import type { Device } from "../ipc";

const h = vi.hoisted(() => ({
  finish: null as (() => void) | null,
  fail: null as ((error: unknown) => void) | null,
}));

vi.mock("../ipc", () => ({
  listDevices: vi.fn(async () => [{ id: "a", name: "A", kind: "ssh" } as unknown as Device]),
  sftpConnect: vi.fn(async () => "/home/j"),
  sftpDisconnect: vi.fn(async () => {}),
  sftpConnectedDevices: vi.fn(async () => ["a"]),
  sftpList: vi.fn(async () => [{ name: "readme.txt", kind: "file", size: 42 }]),
  sftpBookmarks: vi.fn(async () => []),
  sftpCancelTransfer: vi.fn(async () => h.fail?.({ code: "Cancelled", message: "cancelled" })),
  sftpDownload: vi.fn(
    () =>
      new Promise<void>((resolve, reject) => {
        h.finish = resolve;
        h.fail = reject;
      }),
  ),
  onSftpProgress: vi.fn(async () => () => {}),
  onSftpEditChanged: vi.fn(async () => () => {}),
}));

vi.mock("../ui/fileDialog", () => ({ pickDownloadSavePath: vi.fn(async () => "/tmp/readme.txt") }));

import { SftpPanel } from "./sftpPanel";
import { DeviceCatalog } from "../devices/deviceCatalog";
import { ipcDevicesPort } from "../devices/devicesPort";
import { sftpDisconnect } from "../ipc";

const MINUTE = 60_000;

async function flush(): Promise<void> {
  for (let i = 0; i < 30; i++) await Promise.resolve();
}

async function click(selector: string): Promise<void> {
  const element = document.querySelector<HTMLButtonElement>(selector);
  if (!element) throw new Error(`missing ${selector}`);
  element.click();
  await flush();
}

async function elapse(ms: number): Promise<void> {
  vi.advanceTimersByTime(ms);
  await flush();
}

let panel: SftpPanel;

/** A connected panel with a download running. */
async function downloading(): Promise<void> {
  document.body.innerHTML = `<button id="sftp-btn"></button><aside class="sftp-panel" hidden></aside>`;
  const catalog = new DeviceCatalog(ipcDevicesPort);
  await catalog.refresh();
  panel = new SftpPanel({ catalog, getIdleDisconnectMins: () => 5 });
  await panel.init();
  panel.openWith("a");
  await flush();
  await click(".sftp-entry.is-file .sftp-entry-name");
}

const endings: [string, () => Promise<void>][] = [
  ["is done", async () => h.finish?.()],
  ["fails", async () => h.fail?.({ code: "Sftp", message: "boom" })],
  ["is cancelled", () => click('[data-action="tx-cancel"]')],
];

describe("an idle panel with a transfer", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.clearAllMocks();
  });
  afterEach(() => {
    panel.dispose();
    vi.useRealTimers();
  });

  it.each(endings)("stays connected until it %s, then counts down", async (_name, end) => {
    await downloading();
    await click('[data-action="collapse"]');
    await elapse(60 * MINUTE);
    expect(sftpDisconnect).not.toHaveBeenCalled();

    await end();
    await flush();
    await elapse(5 * MINUTE - 1000);
    expect(sftpDisconnect).not.toHaveBeenCalled();
    await elapse(1000);

    expect(sftpDisconnect).toHaveBeenCalledWith("a");
  });

  it("arms nothing while expanded", async () => {
    await downloading();
    h.finish?.();
    await elapse(60 * MINUTE);

    expect(sftpDisconnect).not.toHaveBeenCalled();
  });
});
