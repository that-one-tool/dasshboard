/**
 * @vitest-environment happy-dom
 *
 * DOM-level tests for the device import/export and SSH config import buttons.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import {
  invokeMock,
  saveMock,
  openMock,
  homeDirMock,
  joinMock,
} from "./deviceManager.mocks.testing";
import { deviceA, deviceB, q, setup, setupManager } from "./deviceManager.testing";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
  save: (...args: unknown[]) => saveMock(...args),
  open: (...args: unknown[]) => openMock(...args),
}));

vi.mock("@tauri-apps/api/path", () => ({
  homeDir: (...args: unknown[]) => homeDirMock(...args),
  join: (...args: unknown[]) => joinMock(...args),
}));

/**
 * Import/export wiring (JSON transfer): the Devices section's Export/Import
 * buttons drive the native file pickers (`save`/`open`, mocked) and then the
 * `export_devices`/`import_devices` commands with the chosen path. A cancelled
 * picker must be a silent no-op, and a successful import must reload the list.
 */
describe("device import/export", () => {
  const flush = (): Promise<void> => new Promise((r) => setTimeout(r, 0));

  beforeEach(() => {
    invokeMock.mockReset();
    saveMock.mockReset();
    openMock.mockReset();
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === "list_devices") return [deviceA, deviceB];
      if (cmd === "export_devices") return 2;
      if (cmd === "preview_devices_import") return [];
      if (cmd === "import_devices") return 5;
      return undefined;
    });
  });

  function callsTo(command: string): unknown[][] {
    return invokeMock.mock.calls.filter((c) => c[0] === command);
  }

  it("Export click picks a save path then calls export_devices with it", async () => {
    saveMock.mockResolvedValue("C:/out/dasshboard-devices.json");
    const container = await setup();

    q<HTMLButtonElement>(container, ".device-export-btn").click();
    await flush();

    expect(saveMock).toHaveBeenCalledWith({
      defaultPath: "dasshboard-devices.json",
      filters: [{ name: "JSON", extensions: ["json"] }],
    });
    expect(invokeMock).toHaveBeenCalledWith("export_devices", {
      path: "C:/out/dasshboard-devices.json",
    });
  });

  it("a cancelled save dialog does not call export_devices", async () => {
    saveMock.mockResolvedValue(null);
    const container = await setup();

    q<HTMLButtonElement>(container, ".device-export-btn").click();
    await flush();

    expect(saveMock).toHaveBeenCalledTimes(1);
    expect(callsTo("export_devices").length).toBe(0);
  });

  it("an export refreshes no device list", async () => {
    saveMock.mockResolvedValue("C:/out/dasshboard-devices.json");
    const onSuccess = vi.fn();
    const { container } = await setupManager({ onSuccess });

    q<HTMLButtonElement>(container, ".device-export-btn").click();
    await flush();

    expect(onSuccess).toHaveBeenCalled();
    expect(callsTo("list_devices").length).toBe(1);
  });

  it("Import click opens a file then calls import_devices and reloads the list", async () => {
    openMock.mockResolvedValue("C:/in/dasshboard-devices.json");
    const container = await setup();
    // One list_devices from init(); the reload after import makes it two.
    expect(callsTo("list_devices").length).toBe(1);

    q<HTMLButtonElement>(container, ".device-import-btn").click();
    await flush();

    expect(openMock).toHaveBeenCalledWith({
      multiple: false,
      filters: [{ name: "JSON", extensions: ["json"] }],
    });
    expect(invokeMock).toHaveBeenCalledWith("preview_devices_import", {
      path: "C:/in/dasshboard-devices.json",
    });
    expect(invokeMock).toHaveBeenCalledWith("import_devices", {
      path: "C:/in/dasshboard-devices.json",
      confirmedRisks: [],
    });
    expect(document.querySelector(".confirm-dialog")).toBeNull();
    expect(callsTo("list_devices").length).toBe(2);
  });

  const risky = [{ name: "Build box", risks: ["agentForwarding"] }];

  function previewReturns(risks: unknown): void {
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === "list_devices") return [deviceA];
      if (cmd === "preview_devices_import") return risks;
      if (cmd === "import_devices") return 1;
      return undefined;
    });
  }

  it("lists the risky settings and imports once they are confirmed", async () => {
    previewReturns(risky);
    openMock.mockResolvedValue("C:/in/devices.json");
    const container = await setup();

    q<HTMLButtonElement>(container, ".device-import-btn").click();
    await flush();
    const dialog = q<HTMLElement>(document, ".confirm-dialog");
    expect(dialog.textContent).toContain("Build box");
    expect(callsTo("import_devices").length).toBe(0);

    q<HTMLButtonElement>(dialog, '[data-action="confirm"]').click();
    await flush();

    expect(invokeMock).toHaveBeenCalledWith("import_devices", {
      path: "C:/in/devices.json",
      confirmedRisks: risky,
    });
  });

  it("imports nothing when the risky settings are not confirmed", async () => {
    previewReturns(risky);
    openMock.mockResolvedValue("C:/in/devices.json");
    const container = await setup();

    q<HTMLButtonElement>(container, ".device-import-btn").click();
    await flush();
    q<HTMLButtonElement>(document, '.confirm-dialog [data-action="cancel"]').click();
    await flush();

    expect(callsTo("import_devices").length).toBe(0);
  });

  it("a cancelled open dialog does not call import_devices or reload", async () => {
    openMock.mockResolvedValue(null);
    const container = await setup();

    q<HTMLButtonElement>(container, ".device-import-btn").click();
    await flush();

    expect(callsTo("import_devices").length).toBe(0);
    expect(callsTo("list_devices").length).toBe(1); // only the initial load
  });
});

/**
 * SSH-config import wiring: the "Import SSH config" button opens a file picker
 * seeded at `~/.ssh/config` (built from `homeDir()` + `join()`), then calls the
 * `import_ssh_config` command and reloads the list. A cancelled picker is a
 * silent no-op.
 */
describe("SSH config import", () => {
  const flush = (): Promise<void> => new Promise((r) => setTimeout(r, 0));

  beforeEach(() => {
    invokeMock.mockReset();
    openMock.mockReset();
    homeDirMock.mockReset();
    joinMock.mockReset();
    homeDirMock.mockResolvedValue("/home/j");
    joinMock.mockResolvedValue("/home/j/.ssh/config");
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === "list_devices") return [deviceA, deviceB];
      if (cmd === "import_ssh_config") return { imported: 3, skipped: 1 };
      return undefined;
    });
  });

  function callsTo(command: string): unknown[][] {
    return invokeMock.mock.calls.filter((c) => c[0] === command);
  }

  it("opens the picker seeded at ~/.ssh/config then imports and reloads", async () => {
    openMock.mockResolvedValue("/home/j/.ssh/config");
    const container = await setup();
    expect(callsTo("list_devices").length).toBe(1); // initial load

    q<HTMLButtonElement>(container, ".device-import-ssh-btn").click();
    await flush();

    expect(joinMock).toHaveBeenCalledWith("/home/j", ".ssh", "config");
    expect(openMock).toHaveBeenCalledWith({
      multiple: false,
      defaultPath: "/home/j/.ssh/config",
    });
    expect(invokeMock).toHaveBeenCalledWith("import_ssh_config", {
      path: "/home/j/.ssh/config",
    });
    expect(callsTo("list_devices").length).toBe(2); // reloaded after import
  });

  it("a cancelled picker does not call import_ssh_config or reload", async () => {
    openMock.mockResolvedValue(null);
    const container = await setup();

    q<HTMLButtonElement>(container, ".device-import-ssh-btn").click();
    await flush();

    expect(callsTo("import_ssh_config").length).toBe(0);
    expect(callsTo("list_devices").length).toBe(1); // only the initial load
  });
});
