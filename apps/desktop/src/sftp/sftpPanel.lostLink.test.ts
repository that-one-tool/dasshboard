/**
 * @vitest-environment happy-dom
 *
 * The Files panel when its connection is lost or released: open edits survive a
 * lost link and upload on the next connection, and a language change skipped
 * while connected is applied on release.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import type { Device } from "../ipc";

const h = vi.hoisted(() => ({
  devices: [] as Device[],
  editChanged: null as ((editId: string) => void) | null,
}));

vi.mock("../ipc", () => ({
  listDevices: vi.fn(async () => h.devices),
  sftpConnect: vi.fn(async () => "/home/j"),
  sftpDisconnect: vi.fn(async () => {}),
  sftpDisconnectKeepingEdits: vi.fn(async () => {}),
  sftpConnectedDevices: vi.fn(async () => ["a"]),
  sftpList: vi.fn(async () => [{ name: "readme.txt", kind: "file", size: 42 }]),
  sftpBookmarks: vi.fn(async () => []),
  sftpCancelTransfer: vi.fn(async () => {}),
  onSftpProgress: vi.fn(async () => () => {}),
  sftpEditOpen: vi.fn(async (deviceId: string, remotePath: string) => ({
    editId: "e1",
    deviceId,
    remotePath,
    name: "readme.txt",
  })),
  sftpEditLaunch: vi.fn(async () => {}),
  sftpEditCheck: vi.fn(async () => "clean"),
  sftpEditUpload: vi.fn(async () => "uploaded"),
  sftpEditDiscard: vi.fn(async () => {}),
  sftpEditClose: vi.fn(async () => {}),
  sftpEditIds: vi.fn(async () => []),
  sftpEditableSize: vi.fn(async () => 42),
  onSftpEditChanged: vi.fn(async (handler: (editId: string) => void) => {
    h.editChanged = handler;
    return () => {};
  }),
}));

vi.mock("../ui/confirm", () => ({
  confirm: vi.fn(async () => true),
  chooseEditConflict: vi.fn(async () => null),
}));

import { SftpPanel, type SftpPanelOptions } from "./sftpPanel";
import { DeviceCatalog } from "../devices/deviceCatalog";
import { ipcDevicesPort } from "../devices/devicesPort";
import {
  sftpConnect,
  sftpConnectedDevices,
  sftpDisconnect,
  sftpDisconnectKeepingEdits,
  sftpEditCheck,
  sftpEditClose,
  sftpEditIds,
  sftpEditUpload,
  sftpList,
} from "../ipc";
import { chooseEditConflict, confirm } from "../ui/confirm";
import { setLocale, t } from "../i18n";

const device = (id: string): Device =>
  ({ id, name: id.toUpperCase(), kind: "ssh", host: "h", port: 22, username: "u", forwards: [], tags: [] }) as unknown as Device;

async function flush(): Promise<void> {
  for (let i = 0; i < 30; i++) await Promise.resolve();
}

function q<T extends HTMLElement>(selector: string): T {
  const element = document.querySelector<T>(selector);
  if (!element) throw new Error(`missing ${selector}`);
  return element;
}

let panel: SftpPanel;
let catalog: DeviceCatalog;

async function setup(options: Omit<SftpPanelOptions, "catalog"> = {}): Promise<void> {
  document.body.innerHTML = `<button id="sftp-btn"></button>
    <div class="workspace-row"><div class="sftp-splitter" hidden></div>
    <aside class="sftp-panel" hidden></aside></div>`;
  catalog = new DeviceCatalog(ipcDevicesPort);
  await catalog.refresh();
  panel = new SftpPanel({ ...options, catalog });
  await panel.init();
  await flush();
}

async function browse(deviceId = "a"): Promise<void> {
  panel.openWith(deviceId);
  await flush();
}

async function click(selector: string): Promise<void> {
  q<HTMLButtonElement>(selector).click();
  await flush();
}

const clickEdit = (): Promise<void> => click(`.sftp-entry [aria-label="${t("sftp.entry.edit")}"]`);

async function save(): Promise<void> {
  h.editChanged?.("e1");
  await flush();
}

/** A save finds the link down. */
async function loseLink(): Promise<void> {
  vi.mocked(sftpEditCheck).mockRejectedValueOnce({ code: "Sftp", message: "down" });
  vi.mocked(sftpConnectedDevices).mockResolvedValueOnce([]);
  await save();
}

async function editThenLoseLink(): Promise<void> {
  await setup();
  await browse();
  await clickEdit();
  await loseLink();
}

const editStatus = (): string | undefined => document.querySelector(".sftp-edit-status")?.textContent ?? undefined;
const isDisconnected = (): boolean => q(".sftp-conn-toggle").classList.contains("is-disconnected");

beforeEach(() => {
  h.devices = [device("a"), device("b")];
  vi.clearAllMocks();
});
afterEach(() => panel.dispose());

describe("a lost connection", () => {
  it("keeps the open edits, listed as not uploaded", async () => {
    await editThenLoseLink();

    expect(sftpDisconnect).not.toHaveBeenCalled();
    expect(sftpDisconnectKeepingEdits).toHaveBeenCalledExactlyOnceWith("a");
    expect(editStatus()).toBe(t("sftp.edit.status.pending"));
    expect(isDisconnected()).toBe(true);
    expect(document.querySelector(".sftp-disconnected")).not.toBeNull();
  });

  it("closes the connection as before when there is no edit", async () => {
    await setup();
    await browse();
    vi.mocked(sftpList).mockRejectedValueOnce({ code: "Sftp", message: "down" });
    vi.mocked(sftpConnectedDevices).mockResolvedValueOnce([]);

    await click('[data-action="refresh"]');

    expect(sftpDisconnect).toHaveBeenCalledExactlyOnceWith("a");
    expect(sftpDisconnectKeepingEdits).not.toHaveBeenCalled();
  });

  it("uploads the waiting save once reconnected to that device", async () => {
    await editThenLoseLink();
    vi.mocked(sftpEditCheck).mockClear();

    await click(".sftp-conn-toggle");

    expect(sftpEditCheck).toHaveBeenCalledExactlyOnceWith("e1");
    expect(sftpEditUpload).toHaveBeenCalledExactlyOnceWith("e1", false);
    expect(editStatus()).toBe(t("sftp.edit.status.synced"));
  });

  it("asks about a conflict found on reconnect", async () => {
    await editThenLoseLink();
    vi.mocked(sftpEditCheck).mockResolvedValueOnce("conflict");

    await click(".sftp-conn-toggle");

    expect(chooseEditConflict).toHaveBeenCalledWith("readme.txt");
    expect(sftpEditUpload).not.toHaveBeenCalled();
  });

  it("uploads nothing on another device, and keeps the row", async () => {
    await editThenLoseLink();

    await browse("b");

    expect(sftpEditUpload).not.toHaveBeenCalled();
    expect(sftpEditClose).not.toHaveBeenCalled();
    expect(editStatus()).toBe(t("sftp.edit.status.pending"));
  });

  it("keeps the edits when a cancelled reconnect lands late", async () => {
    await editThenLoseLink();
    let land!: (dir: string) => void;
    vi.mocked(sftpConnect).mockReturnValueOnce(new Promise((resolve) => (land = resolve)));
    await browse();
    await click('[data-action="hide"]');
    vi.mocked(sftpDisconnectKeepingEdits).mockClear();

    land("/home/j");
    await flush();

    expect(sftpDisconnectKeepingEdits).toHaveBeenCalledExactlyOnceWith("a");
    expect(sftpDisconnect).not.toHaveBeenCalled();
    expect(editStatus()).toBe(t("sftp.edit.status.pending"));
  });

  it("ends the kept edits when their device is deleted", async () => {
    await editThenLoseLink();

    h.devices = [device("b")];
    await catalog.refresh();
    await flush();

    expect(sftpEditClose).toHaveBeenCalledExactlyOnceWith("e1");
    expect(q(".sftp-edits").hidden).toBe(true);
  });

  it("resyncConnection still ends the edits", async () => {
    await setup();
    await browse();
    await clickEdit();
    vi.mocked(sftpConnectedDevices).mockResolvedValueOnce([]);

    await panel.resyncConnection();

    expect(sftpDisconnect).toHaveBeenCalledWith("a");
    expect(q(".sftp-edits").hidden).toBe(true);
  });

  it.each([["no device"], ["another device"]])(
    "a failed install forgets the kept edits, with %s connected",
    async (connected) => {
      await editThenLoseLink();
      if (connected === "another device") await browse("b");

      await panel.resyncConnection();

      expect(q(".sftp-edits").hidden).toBe(true);
    },
  );

  it.each([
    ["the backend still holds it", () => vi.mocked(sftpEditIds).mockResolvedValueOnce(["e1"])],
    ["the backend can't say", () => vi.mocked(sftpEditIds).mockRejectedValueOnce(new Error("busy"))],
  ])("a failed install keeps an edit when %s", async (_case, answer) => {
    await editThenLoseLink();
    answer();

    await panel.resyncConnection();

    expect(q(".sftp-edits").hidden).toBe(false);
    expect(sftpEditClose).not.toHaveBeenCalled();
  });

  it("the user's Disconnect still asks, then ends the edits", async () => {
    await editThenLoseLink();
    vi.mocked(sftpEditCheck).mockRejectedValueOnce({ code: "Sftp", message: "still down" });
    await click(".sftp-conn-toggle"); // reconnect: the upload fails again

    await click(".sftp-conn-toggle");

    expect(confirm).toHaveBeenCalled();
    expect(sftpDisconnect).toHaveBeenCalledWith("a");
    expect(q(".sftp-edits").hidden).toBe(true);
  });
});

describe("a language changed while connected", () => {
  afterEach(() => setLocale("en"));

  async function connectedThenFrench(options: Omit<SftpPanelOptions, "catalog"> = {}): Promise<HTMLElement> {
    await setup(options);
    await browse();
    const before = q(".sftp-filter");
    setLocale("fr");
    panel.retranslate();
    expect(q(".sftp-filter")).toBe(before);
    return before;
  }

  /** New markup, in French, showing `notice`; a second release leaves it be. */
  function expectRebuilt(before: HTMLElement, notice: string): void {
    expect(q(".sftp-filter")).not.toBe(before);
    expect(q<HTMLInputElement>(".sftp-filter").placeholder).toBe(t("sftp.filter.placeholder"));
    expect(q(".sftp-entries").textContent).toContain(notice);
    expect(q<HTMLSelectElement>(".sftp-device-select").options.length).toBe(3);
  }

  it("is applied on Disconnect, once", async () => {
    const before = await connectedThenFrench();

    await click(".sftp-conn-toggle");
    expectRebuilt(before, t("sftp.notConnected"));

    const rebuilt = q(".sftp-filter");
    await click(".sftp-conn-toggle");
    await click(".sftp-conn-toggle");
    expect(q(".sftp-filter")).toBe(rebuilt);
  });

  it("is applied on an idle disconnect", async () => {
    vi.useFakeTimers();
    try {
      const before = await connectedThenFrench({ getIdleDisconnectMins: () => 5 });
      await click('[data-action="collapse"]');

      vi.advanceTimersByTime(5 * 60_000);
      await flush();

      expectRebuilt(before, t("sftp.idleDisconnected"));
      expect(q(".sftp-status").textContent).toBe(t("sftp.idleDisconnected"));
    } finally {
      vi.useRealTimers();
    }
  });

  it("is applied on a lost link", async () => {
    const before = await connectedThenFrench();
    vi.mocked(sftpList).mockRejectedValueOnce({ code: "Sftp", message: "down" });
    vi.mocked(sftpConnectedDevices).mockResolvedValueOnce([]);

    await click('[data-action="refresh"]');

    expectRebuilt(before, t("sftp.notConnected"));
  });

  it("is applied on a device switch", async () => {
    const before = await connectedThenFrench();
    vi.mocked(sftpConnect).mockReturnValueOnce(new Promise(() => {}));

    await browse("b");

    expectRebuilt(before, t("sftp.connectingTo", { name: "B" }));
    expect(q(".sftp-status").textContent).toBe(t("sftp.connecting"));
    expect(q<HTMLSelectElement>(".sftp-device-select").value).toBe("b");
  });

  it("is applied on closing the panel", async () => {
    const before = await connectedThenFrench();

    await click('[data-action="hide"]');
    expect(q(".sftp-panel").hidden).toBe(true);
    panel.open();

    expectRebuilt(before, t("sftp.notConnected"));
  });

  it("keeps what the filter box holds", async () => {
    await setup();
    await browse();
    q<HTMLInputElement>(".sftp-filter").value = "read";
    panel.retranslate();

    await click(".sftp-conn-toggle");

    expect(q<HTMLInputElement>(".sftp-filter").value).toBe("read");
  });
});
