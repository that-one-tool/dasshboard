/**
 * @vitest-environment happy-dom
 *
 * DOM-lifecycle tests for `TerminalPane`: what the pane shows of a connection (overlay, status chip,
 * buttons) and the side-menu count.
 */

import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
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
import { connect, listDevices, readOutput } from "../ipc";
import type { OutputChunk } from "../ipc";
import { setLocale } from "../i18n";
import { catalog, loadCatalog, q, flush } from "./pane.testing";

describe("TerminalPane status chip", () => {
  beforeEach(() => {
    h.statusHandler = null;
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  afterEach(() => setLocale("en"));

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

  it("starts idle, labelled Idle", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    await new TerminalPane(root, { catalog: await loadCatalog() }).init();

    const chip = q<HTMLElement>(root, ".pane-status");
    expect(chip.classList.contains("pane-status-idle")).toBe(true);
    expect(q<HTMLElement>(chip, ".pane-status-label").textContent).toBe("Idle");
    // The tooltip keeps the state readable when a narrow pane hides the label.
    expect(chip.title).toBe("Idle");
  });

  it("follows the session into Connected, then Disconnected", async () => {
    const { root } = await connectedPane();
    const chip = q<HTMLElement>(root, ".pane-status");
    expect(chip.classList.contains("pane-status-connected")).toBe(true);
    expect(q<HTMLElement>(chip, ".pane-status-label").textContent).toBe("Connected");

    h.statusHandler?.({ sessionId: h.sessionId, status: "disconnected" });
    expect(chip.classList.contains("pane-status-disconnected")).toBe(true);
    expect(q<HTMLElement>(chip, ".pane-status-label").textContent).toBe("Disconnected");
  });

  it("uses icon buttons for connect/disconnect, labelled for hover and assistive tech", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();

    const connect = q<HTMLButtonElement>(root, ".pane-connect");
    expect(connect.classList.contains("btn-icon")).toBe(true);
    expect(connect.querySelector("svg")).toBeInstanceOf(SVGElement);
    expect(connect.textContent?.trim()).toBe("");
    expect(connect.getAttribute("aria-label")).toBe("Connect");
    expect(connect.title).toBe("Connect");
    const disconnect = q<HTMLButtonElement>(root, ".pane-disconnect");
    expect(disconnect.classList.contains("btn-icon")).toBe(true);
    expect(disconnect.getAttribute("aria-label")).toBe("Disconnect");
  });

  it("keeps the icons and relabels the connect/disconnect buttons on retranslate", async () => {
    const { root, pane } = await connectedPane();

    setLocale("fr");
    pane.retranslate();

    const disconnect = q<HTMLButtonElement>(root, ".pane-disconnect");
    expect(disconnect.querySelector("svg")).toBeInstanceOf(SVGElement);
    expect(disconnect.getAttribute("aria-label")).toBe("Déconnecter");
    expect(disconnect.title).toBe("Déconnecter");
    expect(q<HTMLButtonElement>(root, ".pane-connect").getAttribute("aria-label")).toBe("Connecter");
  });

  it("relabels in the new language on retranslate", async () => {
    const { root, pane } = await connectedPane();

    setLocale("fr");
    pane.retranslate();

    expect(q<HTMLElement>(root, ".pane-status-label").textContent).toBe("Connecté");
  });
});

describe("TerminalPane connection status (side-menu count)", () => {
  beforeEach(() => {
    h.statusHandler = null;
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  async function connectedPane(onStatusChange: () => void): Promise<TerminalPane> {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog(), onStatusChange });
    await pane.init();
    q<HTMLSelectElement>(root, ".pane-device-select").value = h.device.id;
    await (pane as unknown as { startSession(): Promise<void> }).startSession();
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    return pane;
  }

  it("reports connected once its status chip says so, and every status change", async () => {
    const onStatusChange = vi.fn();
    const pane = await connectedPane(onStatusChange);

    expect(pane.showsConnected()).toBe(true);
    expect(onStatusChange).toHaveBeenCalled();
    onStatusChange.mockClear();
    h.statusHandler?.({ sessionId: h.sessionId, status: "exited" });

    expect(pane.showsConnected()).toBe(false);
    expect(onStatusChange).toHaveBeenCalled();
  });

  it("reports a status change when disposed, no longer connected", async () => {
    const onStatusChange = vi.fn();
    const pane = await connectedPane(onStatusChange);
    onStatusChange.mockClear();

    pane.dispose();

    expect(pane.showsConnected()).toBe(false);
    expect(onStatusChange).toHaveBeenCalledOnce();
  });
});

// The connection rules (races, reconnect budget) are tested DOM-free in
// `connection/terminalConnection.test.ts`; these check what the pane shows and wires.
describe("TerminalPane connection: overlay, chip and buttons", () => {
  const start = (pane: TerminalPane) =>
    (pane as unknown as { startSession(): Promise<void> }).startSession();
  const terminalOf = (pane: TerminalPane) =>
    (pane as unknown as { view: { terminal: { write(data: unknown): void } | null } }).view.terminal;

  beforeEach(() => {
    vi.useFakeTimers();
    h.statusHandler = null;
    vi.mocked(listDevices).mockResolvedValue([{ ...h.device, autoReconnect: true }]);
    vi.mocked(connect).mockClear();
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { readText: vi.fn(async () => ""), writeText: vi.fn(async () => {}) },
    });
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  async function connectThenDrop(pane: TerminalPane): Promise<void> {
    await pane.init();
    pane.assignDevice(h.device.id);
    await start(pane);
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    // Unexpected drop (no user disconnect): should trigger a reconnect schedule.
    h.statusHandler?.({ sessionId: h.sessionId, status: "disconnected" });
  }

  it("schedules a backoff reconnect on an unexpected drop and retries when it fires", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await connectThenDrop(pane);

    const detail = q<HTMLElement>(root, ".overlay-detail");
    const cancel = q<HTMLButtonElement>(root, ".overlay-cancel");
    expect(detail.textContent).toContain("Attempt 1 of 5");
    expect(cancel.hidden).toBe(false);

    vi.mocked(connect).mockClear();
    await vi.advanceTimersByTimeAsync(2000); // first backoff delay
    await flush();
    expect(vi.mocked(connect)).toHaveBeenCalledTimes(1); // reconnect attempt fired
  });

  it("reports a failed connect and shows its error", async () => {
    vi.mocked(listDevices).mockResolvedValue([h.device]); // no auto-reconnect
    const onError = vi.fn();
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog(), onError });
    await pane.init();
    pane.assignDevice(h.device.id);
    vi.mocked(connect).mockRejectedValueOnce({ code: "SshConnect", message: "refused" });

    await start(pane);

    expect(onError).toHaveBeenCalledWith("refused");
    expect(q<HTMLElement>(root, ".overlay-detail").textContent).toBe("refused");
    expect(q<HTMLElement>(root, ".pane-status-label").textContent).toBe("Error");
  });

  it("Cancel leaves the status chip on disconnected, not connecting", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await connectThenDrop(pane);

    q<HTMLButtonElement>(root, ".overlay-cancel").dispatchEvent(
      new MouseEvent("click", { bubbles: true }),
    );

    expect(q<HTMLElement>(root, ".pane-status").classList.contains("pane-status-disconnected")).toBe(true);
  });

  it("does not reconnect a shell that exited on its own (exit / logout)", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    pane.assignDevice(h.device.id);
    await start(pane);
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    h.statusHandler?.({ sessionId: h.sessionId, status: "exited" });

    expect(q<HTMLElement>(root, ".overlay-title").textContent).toBe("Session ended");
    expect(q<HTMLElement>(root, ".pane-status-label").textContent).toBe("Ended");
    expect(pane.hasLiveSession()).toBe(false);
    vi.mocked(connect).mockClear();
    await vi.advanceTimersByTimeAsync(10000);
    expect(vi.mocked(connect)).not.toHaveBeenCalled();
  });

  it("does not reconnect a user-initiated disconnect", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    pane.assignDevice(h.device.id);
    await start(pane);
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });

    // User clicks Disconnect → the following drop is expected, not reconnected.
    q<HTMLButtonElement>(root, ".pane-disconnect").dispatchEvent(
      new MouseEvent("click", { bubbles: true }),
    );
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "disconnected" });

    const detail = q<HTMLElement>(root, ".overlay-detail");
    expect(detail.textContent ?? "").not.toContain("Attempt");
    vi.mocked(connect).mockClear();
    await vi.advanceTimersByTimeAsync(10000);
    expect(vi.mocked(connect)).not.toHaveBeenCalled();
  });

  it("deleting the assigned device while reconnecting cancels it (no connect to another device)", async () => {
    // Two auto-reconnect devices exist; the pane is reconnecting toward dev-1.
    vi.mocked(listDevices).mockResolvedValue([
      { ...h.device, autoReconnect: true },
      { ...h.device, id: "dev-2", name: "Other", autoReconnect: true },
    ]);
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await connectThenDrop(pane); // reconnecting toward dev-1
    expect(q<HTMLElement>(root, ".overlay-detail").textContent).toContain("Attempt 1");

    // dev-1 deleted → only dev-2 remains; the device-delete flow refreshes panes.
    vi.mocked(listDevices).mockResolvedValue([
      { ...h.device, id: "dev-2", name: "Other", autoReconnect: true },
    ]);
    await catalog.refresh();
    expect(pane.getDeviceId()).toBeNull();

    vi.mocked(connect).mockClear();
    await vi.advanceTimersByTimeAsync(10000);
    // Must NOT connect to dev-2 (or anything) — nothing left to reconnect to.
    expect(vi.mocked(connect)).not.toHaveBeenCalled();
  });

  it("a manual Connect during the reconnect wait replaces the pending attempt", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await connectThenDrop(pane); // reconnect scheduled

    vi.mocked(connect).mockClear();
    q<HTMLButtonElement>(root, ".pane-connect").dispatchEvent(
      new MouseEvent("click", { bubbles: true }),
    );
    await flush();
    await vi.advanceTimersByTimeAsync(10000);
    await flush();

    // Only the manual connect — the backoff timer must not start a second one.
    expect(vi.mocked(connect)).toHaveBeenCalledTimes(1);
  });

  it("shows the session's output in its terminal", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    pane.assignDevice(h.device.id);
    const replies: Array<(c: OutputChunk) => void> = [];
    vi.mocked(readOutput).mockImplementation(
      () => new Promise<OutputChunk>((resolve) => replies.push(resolve)),
    );

    await start(pane);
    await flush();
    const writeSpy = vi.spyOn(terminalOf(pane)!, "write");
    replies[0]?.({ start: 0, bytes: new TextEncoder().encode("$ "), end: false });
    await flush();

    expect(vi.mocked(readOutput).mock.calls[0]?.[1]).toBe(0);
    expect(writeSpy).toHaveBeenCalledWith(new TextEncoder().encode("$ "), expect.any(Function));
  });

  it("honors a failure that arrives before connect() returns", async () => {
    vi.mocked(listDevices).mockResolvedValue([h.device]); // no auto-reconnect
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    pane.assignDevice(h.device.id);
    vi.mocked(connect).mockImplementationOnce(async (sessionId: string) => {
      h.statusHandler?.({ sessionId, status: "error", message: "COM3 not found" });
      return sessionId;
    });

    await start(pane);
    await flush();

    expect(q<HTMLElement>(root, ".overlay-detail").textContent).toBe("COM3 not found");
    expect(pane.hasLiveSession()).toBe(false);
  });

  /** Ids s1, s2, s3… for successive connects, so each session is distinct. */
  function distinctSessionIds(): void {
    let n = 0;
    vi.mocked(crypto.randomUUID).mockImplementation(
      () => `s${++n}` as ReturnType<typeof crypto.randomUUID>,
    );
  }

  async function dropThenReconnectAttempt(pane: TerminalPane): Promise<void> {
    await pane.init();
    pane.assignDevice(h.device.id);
    await start(pane); // s1
    await flush();
    h.statusHandler?.({ sessionId: "s1", status: "connected" });
    h.statusHandler?.({ sessionId: "s1", status: "disconnected" }); // drop → schedule
    await vi.advanceTimersByTimeAsync(2000); // attempt s2: opened, still handshaking
    await flush();
  }

  it("Retry after Cancel runs only the new session", async () => {
    distinctSessionIds();
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await dropThenReconnectAttempt(pane);
    q<HTMLButtonElement>(root, ".overlay-cancel").dispatchEvent(
      new MouseEvent("click", { bubbles: true }),
    );
    await flush();

    q<HTMLButtonElement>(root, ".overlay-retry").dispatchEvent(
      new MouseEvent("click", { bubbles: true }),
    );
    await flush(); // s3
    // The old attempt's late error must not unseat the new session.
    h.statusHandler?.({ sessionId: "s2", status: "error", message: "late" });
    h.statusHandler?.({ sessionId: "s3", status: "connected" });

    expect(pane.isConnected()).toBe(true);
    vi.mocked(connect).mockClear();
    await vi.advanceTimersByTimeAsync(10000);
    expect(vi.mocked(connect)).not.toHaveBeenCalled(); // no stray reconnect
  });

});
