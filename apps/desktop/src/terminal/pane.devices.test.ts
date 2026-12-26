/**
 * @vitest-environment happy-dom
 *
 * DOM-lifecycle tests for `TerminalPane`: the pane's device: labels, the list from the catalog, the picker and its name.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import { h } from "./pane.mocks.testing";

vi.mock("../ipc", async () => (await import("./pane.mocks.testing")).ipcMock);
vi.mock("../ui/confirm", async () => (await import("./pane.mocks.testing")).confirmModuleMock);
vi.mock("../ui/fileDialog", async () => (await import("./pane.mocks.testing")).fileDialogMock);
vi.mock("../ui/toast", async () => (await import("./pane.mocks.testing")).toastMock);
vi.mock("@tauri-apps/plugin-opener", async () => (await import("./pane.mocks.testing")).openerMock);

// The pane picks its session id up front; pin it so status events can target it.
beforeEach(() => {
  vi.spyOn(crypto, "randomUUID").mockReturnValue(
    h.sessionId as ReturnType<typeof crypto.randomUUID>,
  );
});

// Imported after the mock is registered so the module graph uses it.
import { TerminalPane, deviceEndpoint, deviceOptionLabel } from "./pane";
import { connect, disconnect, listDevices, writeStdin } from "../ipc";
import type { Device } from "../ipc";
import { setLocale } from "../i18n";
import { catalog, loadCatalog, q, flush } from "./pane.testing";

describe("device dropdown label + tooltip", () => {
  const ssh: Device = {
    id: "s1",
    name: "NAS",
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
  };

  const serial: Device = {
    id: "s2",
    name: "Arduino",
    kind: "serial",
    portName: "COM3",
    baudRate: 115200,
    dataBits: 8,
    parity: "none",
    stopBits: 1,
    flowControl: "none",
    autoReconnect: false,
    tags: [],
    connectSnippet: null,
  };

  it("shows host:port for an SSH device", () => {
    expect(deviceEndpoint(ssh)).toBe("10.0.0.1:22");
    expect(deviceOptionLabel(ssh)).toBe("NAS (10.0.0.1:22)");
  });

  it("shows portName @ baudRate for a serial device (never host:port)", () => {
    expect(deviceEndpoint(serial)).toBe("COM3 @ 115200");
    expect(deviceOptionLabel(serial)).toBe("Arduino (COM3 @ 115200)");
  });
});

describe("TerminalPane device list from the catalog", () => {
  beforeEach(() => {
    h.statusHandler = null;
    vi.mocked(listDevices).mockClear();
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    vi.mocked(disconnect).mockClear();
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  function optionIds(root: HTMLElement): string[] {
    return [...root.querySelectorAll<HTMLOptionElement>(".pane-device-select option")].map((o) => o.value);
  }

  function notice(root: HTMLElement): HTMLElement {
    return q<HTMLElement>(root, ".pane-body .settings-notice");
  }

  async function connectedPane(): Promise<{ root: HTMLElement; pane: TerminalPane }> {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    q<HTMLSelectElement>(root, ".pane-device-select").value = h.device.id;
    await (pane as unknown as { startSession(): Promise<void> }).startSession();
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    return { root, pane };
  }

  async function editDevice(edit: Partial<Device>): Promise<void> {
    vi.mocked(listDevices).mockResolvedValue([{ ...h.device, ...edit } as Device]);
    await catalog.refresh();
  }

  it("shows the catalog's devices without fetching them itself", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();

    expect(optionIds(root)).toContain(h.device.id);
    expect(listDevices).toHaveBeenCalledTimes(1);
  });

  it("adds a device the catalog gains to its dropdown", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();

    vi.mocked(listDevices).mockResolvedValue([h.device, { ...h.device, id: "dev-2", name: "Other" }]);
    await catalog.refresh();

    expect(optionIds(root)).toContain("dev-2");
  });

  it("stops following the catalog once disposed", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    pane.dispose();

    vi.mocked(listDevices).mockResolvedValue([h.device, { ...h.device, id: "dev-2", name: "Other" }]);
    await catalog.refresh();

    expect(optionIds(root)).not.toContain("dev-2");
  });

  it("keeps its session and offers Reconnect when its device's connection settings change", async () => {
    const { root, pane } = await connectedPane();
    expect(notice(root).hidden).toBe(true);

    await editDevice({ host: "10.0.0.9" });

    expect(notice(root).hidden).toBe(false);
    expect(notice(root).textContent).toContain("Settings changed — reconnect to apply");
    expect(disconnect).not.toHaveBeenCalled();
    expect(pane.isConnected()).toBe(true);
  });

  it("shows nothing for a rename", async () => {
    const { root } = await connectedPane();

    await editDevice({ name: "Renamed" });

    expect(notice(root).hidden).toBe(true);
  });

  it("shows nothing while no session is open", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    pane.assignDevice(h.device.id);

    await editDevice({ host: "10.0.0.9" });

    expect(notice(root).hidden).toBe(true);
  });

  /** A pane whose connect waits until the returned function is called. */
  async function connectingPane(): Promise<{ root: HTMLElement; finishConnect: () => void }> {
    let finishConnect = (): void => {};
    vi.mocked(connect).mockImplementationOnce(
      () => new Promise<string>((resolve) => (finishConnect = () => resolve(h.sessionId))),
    );
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    q<HTMLSelectElement>(root, ".pane-device-select").value = h.device.id;
    void (pane as unknown as { startSession(): Promise<void> }).startSession();
    await flush();
    return { root, finishConnect: () => finishConnect() };
  }

  it("holds a settings edit made while connecting until the session opens", async () => {
    const { root, finishConnect } = await connectingPane();

    await editDevice({ host: "10.0.0.9" });
    expect(notice(root).hidden).toBe(true);

    finishConnect();
    await flush();
    expect(notice(root).hidden).toBe(true);

    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    expect(notice(root).hidden).toBe(false);
  });

  // `connect()` only starts the session: the SSH handshake comes after it.
  it("holds a settings edit made during the handshake until the session is connected", async () => {
    const { root, finishConnect } = await connectingPane();
    finishConnect();
    await flush();

    await editDevice({ host: "10.0.0.9" });
    expect(notice(root).hidden).toBe(true);

    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    expect(notice(root).hidden).toBe(false);
  });

  it("drops a settings edit made while connecting when the connect fails", async () => {
    let failConnect = (): void => {};
    vi.mocked(connect).mockImplementationOnce(
      () => new Promise<string>((_resolve, reject) => (failConnect = () => reject(new Error("refused")))),
    );
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    q<HTMLSelectElement>(root, ".pane-device-select").value = h.device.id;
    const attempt = (pane as unknown as { startSession(): Promise<void> }).startSession();
    await flush();
    await editDevice({ host: "10.0.0.9" });

    failConnect();
    await attempt;
    await (pane as unknown as { startSession(): Promise<void> }).startSession();
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });

    expect(notice(root).hidden).toBe(true);
  });

  it("drops a held edit, and the opening session, when the device is then deleted", async () => {
    const { root, finishConnect } = await connectingPane();
    await editDevice({ host: "10.0.0.9" });
    vi.mocked(listDevices).mockResolvedValue([{ ...h.device, id: "dev-2", name: "Other" }]);
    await catalog.refresh();

    finishConnect();
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });

    expect(disconnect).toHaveBeenCalledWith(h.sessionId);
    expect(notice(root).hidden).toBe(true);
  });

  it("drops the shown notice when the device is then deleted", async () => {
    const { root } = await connectedPane();
    await editDevice({ host: "10.0.0.9" });
    vi.mocked(listDevices).mockResolvedValue([]);
    await catalog.refresh();

    expect(notice(root).hidden).toBe(true);
  });

  it("Reconnect only ever connects the device the notice is about", async () => {
    const { root, pane } = await connectedPane();
    await editDevice({ host: "10.0.0.9" });
    pane.assignDevice("dev-2");
    vi.mocked(connect).mockClear();

    q<HTMLButtonElement>(notice(root), "button").click();
    await flush();

    expect(vi.mocked(connect).mock.calls.map((call) => call[1])).toEqual([h.device.id]);
  });

  it("offers Reconnect when the jump host's connection settings change", async () => {
    const jump = { ...h.device, id: "jump", name: "Jump" };
    vi.mocked(listDevices).mockResolvedValue([jump, { ...h.device, proxyJump: "jump" }]);
    const { root } = await connectedPane();

    vi.mocked(listDevices).mockResolvedValue([{ ...jump, port: 2222 }, { ...h.device, proxyJump: "jump" }]);
    await catalog.refresh();

    expect(notice(root).hidden).toBe(false);
  });

  it("Reconnect opens a new session and clears the notice", async () => {
    const { root } = await connectedPane();
    await editDevice({ host: "10.0.0.9" });
    vi.mocked(connect).mockClear();

    q<HTMLButtonElement>(notice(root), "button").click();
    await flush();

    expect(connect).toHaveBeenCalled();
    expect(notice(root).hidden).toBe(true);
  });

  it("a Disconnect clears the notice", async () => {
    const { root } = await connectedPane();
    await editDevice({ host: "10.0.0.9" });

    q<HTMLButtonElement>(root, ".pane-disconnect").click();
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "disconnected" });

    expect(notice(root).hidden).toBe(true);
  });

  it("relabels the notice in a new language", async () => {
    const { root, pane } = await connectedPane();
    await editDevice({ host: "10.0.0.9" });

    setLocale("fr");
    pane.retranslate();
    setLocale("en");

    expect(q<HTMLButtonElement>(notice(root), "button").textContent).toBe("Reconnecter");
  });
});

describe("TerminalPane device picker and device reloads", () => {
  const start = (pane: TerminalPane) =>
    (pane as unknown as { startSession(): Promise<void> }).startSession();

  beforeEach(() => {
    h.statusHandler = null;
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    vi.mocked(connect).mockClear();
    vi.mocked(disconnect).mockClear();
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  it("locks the device picker while a connect is in flight, and unlocks it when that fails", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    const select = q<HTMLSelectElement>(root, ".pane-device-select");
    select.value = h.device.id;
    let failConnect: (error: unknown) => void = () => {};
    vi.mocked(connect).mockImplementationOnce(
      () => new Promise<string>((_resolve, reject) => (failConnect = reject)),
    );

    const connecting = start(pane);
    await flush();
    expect(select.disabled).toBe(true);

    failConnect({ code: "connection", message: "refused" });
    await connecting;
    await flush();
    expect(select.disabled).toBe(false);
  });

  it("keeps its device and live session when reloading the device list fails", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    q<HTMLSelectElement>(root, ".pane-device-select").value = h.device.id;
    await start(pane);
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });

    vi.mocked(listDevices).mockRejectedValueOnce({ code: "ipc", message: "busy" });
    await catalog.refresh();

    expect(vi.mocked(disconnect)).not.toHaveBeenCalled();
    expect(pane.getDeviceId()).toBe(h.device.id);
    expect(pane.isConnected()).toBe(true);
  });
});

describe("TerminalPane device name", () => {
  beforeEach(() => {
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  it("sends through a session sender only while that same session is live", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    q<HTMLSelectElement>(root, ".pane-device-select").value = h.device.id;
    await (pane as unknown as { startSession(): Promise<void> }).startSession();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    const send = pane.makeSessionSender();
    vi.mocked(writeStdin).mockClear();

    send("ls\r");
    await flush();
    expect(writeStdin).toHaveBeenCalledWith(h.sessionId, "ls\r");

    h.statusHandler?.({ sessionId: h.sessionId, status: "disconnected" });
    vi.mocked(writeStdin).mockClear();
    send("ls\r");
    await flush();
    expect(writeStdin).not.toHaveBeenCalled();

    vi.mocked(crypto.randomUUID).mockReturnValueOnce("sess-2" as ReturnType<typeof crypto.randomUUID>);
    await (pane as unknown as { startSession(): Promise<void> }).startSession();
    h.statusHandler?.({ sessionId: "sess-2", status: "connected" });
    send("ls\r");
    await flush();
    expect(writeStdin).not.toHaveBeenCalled();
  });

  it("names its assigned device, and is blank when it has none", async () => {
    const pane = new TerminalPane(q<HTMLElement>(document, "#pane-root"), { catalog: await loadCatalog() });
    await pane.init();
    expect(pane.getDeviceName()).toBe("");
    pane.assignDevice(h.device.id);
    expect(pane.getDeviceName()).toBe(h.device.name);
  });
});
