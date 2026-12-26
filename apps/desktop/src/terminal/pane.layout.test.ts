/**
 * @vitest-environment happy-dom
 *
 * DOM-lifecycle tests for `TerminalPane`: terminal settings, PTY size, layout resizes, wide characters and
 * cleanup of deleted devices.
 */

import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import type { TerminalSettings } from "../ipc";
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
import { TerminalPane } from "./pane";
import { connect, disconnect, listDevices, resizePty } from "../ipc";
import { catalog, loadCatalog, q, flush } from "./pane.testing";

describe("TerminalPane terminal settings", () => {
  const start = (pane: TerminalPane) =>
    (pane as unknown as { startSession(): Promise<void> }).startSession();
  const terminalOf = (pane: TerminalPane) =>
    (
      pane as unknown as {
        view: { terminal: { options: { fontSize?: number; scrollback?: number } } | null };
      }
    ).view.terminal;

  beforeEach(() => {
    h.statusHandler = null;
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  it("a terminal created after a settings change uses the current settings", async () => {
    let current: TerminalSettings = {
      fontSize: 14,
      fontFamily: "A",
      theme: "dark",
      scrollback: 1000,
    };
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog(), getTerminalSettings: () => current });
    await pane.init();
    pane.assignDevice(h.device.id);

    // Settings change BEFORE this pane opens its terminal.
    current = { fontSize: 22, fontFamily: "B", theme: "light", scrollback: 7000 };
    await start(pane);
    await flush();

    expect(terminalOf(pane)?.options.fontSize).toBe(22);
    expect(terminalOf(pane)?.options.scrollback).toBe(7000);
  });

  it("applyTerminalSettings updates a live terminal", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog(),
      getTerminalSettings: () => ({
        fontSize: 14,
        fontFamily: "A",
        theme: "dark",
        scrollback: 1000,
      }),
    });
    await pane.init();
    pane.assignDevice(h.device.id);
    await start(pane);
    await flush();
    expect(terminalOf(pane)?.options.fontSize).toBe(14);

    pane.applyTerminalSettings({
      fontSize: 30,
      fontFamily: "B",
      theme: "light",
      scrollback: 3000,
    });
    expect(terminalOf(pane)?.options.fontSize).toBe(30);
    expect(terminalOf(pane)?.options.scrollback).toBe(3000);
  });
});

describe("TerminalPane PTY size on connect", () => {
  type Internals = {
    startSession(): Promise<void>;
    view: { terminal: { resize(cols: number, rows: number): void }; fitAddon: { fit(): void } };
  };
  const internals = (pane: TerminalPane) => pane as unknown as Internals;

  beforeEach(() => {
    h.statusHandler = null;
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    vi.mocked(resizePty).mockClear();
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  /** Opens a session, then makes the next fit land on a new size — as when the
   * layout settles while the pane is still connecting. */
  async function paneResizedWhileConnecting(): Promise<TerminalPane> {
    const pane = new TerminalPane(q<HTMLElement>(document, "#pane-root"), { catalog: await loadCatalog() });
    await pane.init();
    pane.assignDevice(h.device.id);
    await internals(pane).startSession();
    await flush();
    const inner = internals(pane);
    inner.view.fitAddon.fit = () => inner.view.terminal.resize(132, 43);
    vi.mocked(resizePty).mockClear();
    return pane;
  }

  it("pushes the fitted size to the PTY once connected", async () => {
    await paneResizedWhileConnecting();

    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });

    expect(resizePty).toHaveBeenCalledWith(h.sessionId, 132, 43);
  });

  it("pushes the size when connected arrives before connect() returns", async () => {
    const pane = new TerminalPane(q<HTMLElement>(document, "#pane-root"), { catalog: await loadCatalog() });
    await pane.init();
    pane.assignDevice(h.device.id);
    vi.mocked(connect).mockImplementationOnce(async () => {
      h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
      return h.sessionId;
    });

    await internals(pane).startSession();

    expect(resizePty).toHaveBeenCalledWith(h.sessionId, expect.any(Number), expect.any(Number));
  });
});

describe("TerminalPane layout resizes", () => {
  let onResize: (() => void) | null;

  beforeEach(() => {
    onResize = null;
    h.statusHandler = null;
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    document.body.innerHTML = '<div id="pane-root"></div>';
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(callback: () => void) {
          onResize = callback;
        }
        observe(): void {}
        disconnect(): void {}
      },
    );
  });
  afterEach(() => vi.unstubAllGlobals());

  async function connectedPane(): Promise<TerminalPane> {
    const pane = new TerminalPane(q<HTMLElement>(document, "#pane-root"), { catalog: await loadCatalog() });
    await pane.init();
    pane.assignDevice(h.device.id);
    await (pane as unknown as { startSession(): Promise<void> }).startSession();
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    vi.mocked(resizePty).mockClear();
    expect(onResize).not.toBeNull();
    return pane;
  }

  it("pushes a layout change to the PTY", async () => {
    await connectedPane();
    onResize?.();
    expect(resizePty).toHaveBeenCalledWith(h.sessionId, expect.any(Number), expect.any(Number));
  });

  it("holds the PTY size back while throttled", async () => {
    const pane = await connectedPane();
    pane.setResizeThrottled(true);
    onResize?.();
    expect(resizePty).not.toHaveBeenCalled();
  });

  it("stops pushing once the session ended", async () => {
    await connectedPane();
    const callback = onResize;
    h.statusHandler?.({ sessionId: h.sessionId, status: "disconnected" });
    callback?.();
    expect(resizePty).not.toHaveBeenCalled();
  });
});

describe("TerminalPane wide-character support", () => {
  const start = (pane: TerminalPane) =>
    (pane as unknown as { startSession(): Promise<void> }).startSession();
  const terminalOf = (pane: TerminalPane) =>
    (pane as unknown as { view: { terminal: { unicode: { activeVersion: string } } | null } })
      .view.terminal;

  beforeEach(() => {
    h.statusHandler = null;
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  // A session terminal must activate the Unicode 11 width table so CJK, emoji,
  // and combining marks measure at the correct cell width (default is the
  // Unicode 6 table). `activeVersion` can only be set to "11" once the
  // Unicode11Addon has registered that version, so this asserts both that the
  // addon is loaded and that it is activated. FAILS (default version) if the
  // addon isn't loaded/activated in createSessionTerminal().
  it("activates the Unicode 11 width table on a new session terminal", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    pane.assignDevice(h.device.id);

    await start(pane);
    await flush();

    expect(terminalOf(pane)?.unicode.activeVersion).toBe("11");
  });
});

describe("TerminalPane referential cleanup", () => {
  beforeEach(() => {
    vi.mocked(listDevices).mockClear();
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  // A deleted device's id must not survive
  // in the pane's saved-state, else the next Save re-persists a dangling
  // reference the backend just cleaned up. FAILS if a catalog change doesn't
  // clear `deviceId` when the assigned device leaves the list.
  it("drops a deleted device's id when the catalog loses it, so it can't be re-saved", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    pane.assignDevice(h.device.id);
    expect(pane.getDeviceId()).toBe(h.device.id);

    // The device is deleted → the next device list no longer contains it.
    vi.mocked(listDevices).mockResolvedValueOnce([]);
    await catalog.refresh();

    expect(pane.getDeviceId()).toBeNull();
  });

  it("drops an assigned id the device list never had", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    pane.assignDevice("never-saved");

    await catalog.refresh();

    expect(pane.getDeviceId()).toBeNull();
  });

  // Deleting the device behind an *actively connected* pane used to
  // only call hideOverlay() (forcing an idle dot) while leaving `connected`/
  // `sessionId` set — the pane then lied about being idle while a real backend
  // SSH session was still open. FAILS if the live session isn't force-torn-down
  // (hasLiveSession() stays true, or `disconnect` is never called) when its
  // device disappears mid-session.
  it("force-disconnects a live session when its device is deleted, and reflects idle honestly", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    q<HTMLSelectElement>(root, ".pane-device-select").value = h.device.id;

    await (
      pane as unknown as { startSession(): Promise<void> }
    ).startSession();
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    expect(pane.hasLiveSession()).toBe(true);

    vi.mocked(disconnect).mockClear();
    vi.mocked(listDevices).mockResolvedValueOnce([]);
    await catalog.refresh();

    expect(pane.getDeviceId()).toBeNull();
    expect(pane.hasLiveSession()).toBe(false);
    expect(vi.mocked(disconnect)).toHaveBeenCalledWith(h.sessionId);

    const chip = q<HTMLElement>(root, ".pane-status");
    expect(chip.className).toContain("pane-status-idle");
    const overlay = q<HTMLElement>(root, ".pane-overlay");
    expect(overlay.classList.contains("dialog-hidden")).toBe(true);
  });
});
