/**
 * @vitest-environment happy-dom
 *
 * DOM-lifecycle tests for `TerminalPane`: broadcast input, terminal keys, links, copy-on-select and
 * input that stops getting through.
 */

import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { h, openUrlMock } from "./pane.mocks.testing";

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
import { listDevices, logToBackend, warnThrottled, writeStdin } from "../ipc";
import { loadCatalog, readText, q, flush } from "./pane.testing";

describe("TerminalPane broadcast input", () => {
  const start = (pane: TerminalPane) =>
    (pane as unknown as { startSession(): Promise<void> }).startSession();

  beforeEach(() => {
    h.statusHandler = null;
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    vi.mocked(writeStdin).mockClear();
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  it("sendInput writes to the PTY only once connected", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    pane.assignDevice(h.device.id);

    // Not connected yet: sendInput is a no-op and the pane reports not-connected.
    expect(pane.isConnected()).toBe(false);
    pane.sendInput("nope");
    expect(vi.mocked(writeStdin)).not.toHaveBeenCalled();

    await start(pane);
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });

    expect(pane.isConnected()).toBe(true);
    pane.sendInput("ls\r");
    await flush();
    expect(vi.mocked(writeStdin)).toHaveBeenCalledWith(h.sessionId, "ls\r");
  });

  // Each write is its own IPC call, which the backend may run concurrently:
  // the next one only goes once the one before it is done.
  it("sends input in order, one write at a time", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    pane.assignDevice(h.device.id);
    await start(pane);
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    let finishFirst = (): void => {};
    vi.mocked(writeStdin).mockImplementationOnce(
      () => new Promise<void>((resolve) => (finishFirst = resolve)),
    );

    pane.sendInput("a");
    pane.sendInput("b");
    await flush();
    expect(vi.mocked(writeStdin).mock.calls.map((c) => c[1])).toEqual(["a"]);

    finishFirst();
    await flush();
    expect(vi.mocked(writeStdin).mock.calls.map((c) => c[1])).toEqual(["a", "b"]);
  });

  it("fires onInput for locally-typed input while connected", async () => {
    const onInput = vi.fn();
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog(), onInput });
    await pane.init();
    pane.assignDevice(h.device.id);
    await start(pane);
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });

    // Drive the terminal's onData as a real keystroke would.
    const terminal = (
      pane as unknown as { view: { terminal: { input(data: string): void } | null } }
    ).view.terminal;
    terminal?.input("a");
    await flush();

    expect(onInput).toHaveBeenCalledWith("a");
  });

  it("does not broadcast the terminal's own replies (e.g. a device-attributes answer)", async () => {
    const onInput = vi.fn();
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog(), onInput });
    await pane.init();
    pane.assignDevice(h.device.id);
    await start(pane);
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    vi.mocked(writeStdin).mockClear();

    const terminal = (
      pane as unknown as { view: { terminal: { input(data: string): void } | null } }
    ).view.terminal;
    terminal?.input("\x1b[?62;22c");
    await flush();

    // Still answered to this pane's own program, just not mirrored.
    expect(vi.mocked(writeStdin)).toHaveBeenCalledWith(h.sessionId, "\x1b[?62;22c");
    expect(onInput).not.toHaveBeenCalled();
  });

  it("sendInput does NOT re-fire onInput (no broadcast echo loop)", async () => {
    // The core safety guarantee: a broadcast injected via sendInput writes to
    // the PTY but must not re-enter onInput, or two panes broadcasting to each
    // other would loop forever.
    const onInput = vi.fn();
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog(), onInput });
    await pane.init();
    pane.assignDevice(h.device.id);
    await start(pane);
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });

    pane.sendInput("broadcast-payload");
    await flush();

    expect(vi.mocked(writeStdin)).toHaveBeenCalledWith(
      h.sessionId,
      "broadcast-payload",
    );
    expect(onInput).not.toHaveBeenCalled();
  });
});

describe("TerminalPane terminal keys, links and copy-on-select", () => {
  const writeText = vi.fn(async () => {});

  beforeEach(() => {
    h.statusHandler = null;
    writeText.mockClear();
    openUrlMock.mockClear();
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { readText, writeText },
    });
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  type Internals = {
    view: { terminal: import("@xterm/xterm").Terminal };
    startSession(): Promise<void>;
  };

  async function connectedPane(): Promise<{ root: HTMLElement; pane: TerminalPane; terminal: Internals["view"]["terminal"] }> {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    q<HTMLSelectElement>(root, ".pane-device-select").value = h.device.id;
    await (pane as unknown as Internals).startSession();
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    const terminal = (pane as unknown as Internals).view.terminal;
    await new Promise<void>((resolve) => terminal.write("hello world", resolve));
    return { root, pane, terminal };
  }

  const nextTask = () => new Promise((resolve) => setTimeout(resolve, 0));

  it("opens the find bar on Ctrl+Shift+F typed in the terminal", async () => {
    const { root } = await connectedPane();
    const key = new KeyboardEvent("keydown", {
      code: "KeyF",
      key: "F",
      ctrlKey: true,
      shiftKey: true,
      bubbles: true,
      cancelable: true,
    });
    q<HTMLElement>(root, ".xterm-helper-textarea").dispatchEvent(key);
    expect(q<HTMLElement>(root, ".pane-search").hidden).toBe(false);
  });

  it("opens OSC 8 links through the same Ctrl+click rule", async () => {
    const { terminal } = await connectedPane();
    const handler = terminal.options.linkHandler;
    const range = { start: { x: 1, y: 1 }, end: { x: 5, y: 1 } };
    handler?.activate(new MouseEvent("click"), "https://example.com", range);
    handler?.activate(new MouseEvent("click", { ctrlKey: true }), "https://example.com", range);
    expect(openUrlMock).toHaveBeenCalledTimes(1);
    expect(openUrlMock).toHaveBeenCalledWith("https://example.com");
  });

  it("copies a mouse selection once the button is released", async () => {
    const { root, terminal } = await connectedPane();
    q<HTMLElement>(root, ".pane-terminal").dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    terminal.select(0, 0, 5);
    document.dispatchEvent(new MouseEvent("mouseup", { bubbles: true }));
    await nextTask();
    expect(writeText).toHaveBeenCalledWith("hello");
  });

  it("never copies a selection the search makes", async () => {
    const { root, terminal } = await connectedPane();
    q<HTMLButtonElement>(root, ".pane-find").click();
    const input = q<HTMLInputElement>(root, ".pane-search-input");
    input.value = "world";
    input.dispatchEvent(new Event("input"));
    terminal.select(6, 0, 5); // what the search addon does for a match
    document.dispatchEvent(new MouseEvent("mouseup", { bubbles: true }));
    await nextTask();
    expect(writeText).not.toHaveBeenCalled();
  });

  it("stops listening for mouse releases once disposed", async () => {
    const { root, pane, terminal } = await connectedPane();
    q<HTMLElement>(root, ".pane-terminal").dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    terminal.select(0, 0, 5);
    pane.dispose();
    document.dispatchEvent(new MouseEvent("mouseup", { bubbles: true }));
    await nextTask();
    expect(writeText).not.toHaveBeenCalled();
  });
});

describe("TerminalPane input that stops getting through", () => {
  beforeEach(() => {
    h.statusHandler = null;
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    vi.mocked(writeStdin).mockReset().mockResolvedValue(undefined);
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  afterEach(() => vi.useRealTimers());

  async function connectedPane(): Promise<{ chip: HTMLElement; pane: TerminalPane }> {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    pane.assignDevice(h.device.id);
    await (pane as unknown as { startSession(): Promise<void> }).startSession();
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    return { chip: q<HTMLElement>(root, ".pane-status"), pane };
  }

  const sent = (): unknown[] => vi.mocked(writeStdin).mock.calls.map((call) => call[1]);
  const label = (chip: HTMLElement): string | null => q<HTMLElement>(chip, ".pane-status-label").textContent;

  it("shows Not responding while a send hangs, then delivers the keys typed meanwhile, in order", async () => {
    const { chip, pane } = await connectedPane();
    vi.useFakeTimers();
    let finish = (): void => {};
    vi.mocked(writeStdin).mockImplementationOnce(() => new Promise<void>((resolve) => (finish = resolve)));

    pane.sendInput("a");
    await vi.advanceTimersByTimeAsync(10_000);
    expect(chip.classList.contains("pane-status-not-responding")).toBe(true);
    expect(label(chip)).toBe("Not responding");
    expect(chip.title).not.toMatch(/[Rr]econnect/);
    pane.sendInput("b");

    finish();
    await vi.advanceTimersByTimeAsync(0);
    pane.sendInput("c");
    await vi.advanceTimersByTimeAsync(0);
    expect(sent()).toEqual(["a", "b", "c"]);
    expect(label(chip)).toBe("Connected");
  });

  it("asks to reconnect after a send failed, and sends no later key", async () => {
    const { chip, pane } = await connectedPane();
    vi.mocked(writeStdin).mockRejectedValueOnce(new Error("ipc failed"));

    pane.sendInput("a");
    await flush();
    pane.sendInput("b");
    await flush();

    expect(sent()).toEqual(["a"]);
    expect(chip.classList.contains("pane-status-input-lost")).toBe(true);
    expect(label(chip)).toBe("Not responding: reconnect");
    expect(chip.title).toMatch(/[Rr]econnect/);
  });

  it("asks to reconnect when a send stays unanswered for 30 s", async () => {
    const { chip, pane } = await connectedPane();
    vi.useFakeTimers();
    vi.mocked(writeStdin).mockImplementationOnce(() => new Promise<void>(() => {}));

    pane.sendInput("a");
    pane.sendInput("b");
    await vi.advanceTimersByTimeAsync(30_000);
    pane.sendInput("c");
    await vi.advanceTimersByTimeAsync(0);

    expect(sent()).toEqual(["a"]);
    expect(label(chip)).toBe("Not responding: reconnect");
  });

  it("puts an input stall in the diagnostic log, named by device", async () => {
    const { pane } = await connectedPane();
    vi.useFakeTimers();
    vi.mocked(writeStdin).mockImplementationOnce(() => new Promise<void>(() => {}));

    pane.sendInput("a");
    await vi.advanceTimersByTimeAsync(10_000);

    expect(warnThrottled).toHaveBeenCalledWith(
      "input stall NAS",
      expect.stringMatching(/^shell NAS: input not responding/),
    );
  });

  it("puts lost input in the diagnostic log, named by device", async () => {
    const { pane } = await connectedPane();
    vi.mocked(writeStdin).mockRejectedValueOnce(new Error("ipc failed"));

    pane.sendInput("a");
    await flush();

    expect(logToBackend).toHaveBeenCalledWith("warn", "shell NAS: input stopped: reconnect");
  });

  it("shows the session's own status once it ends", async () => {
    const { chip, pane } = await connectedPane();
    vi.mocked(writeStdin).mockRejectedValueOnce(new Error("ipc failed"));
    pane.sendInput("a");
    await flush();

    h.statusHandler?.({ sessionId: h.sessionId, status: "disconnected" });

    expect(label(chip)).toBe("Disconnected");
  });

  it("starts a new session with input getting through", async () => {
    const { chip, pane } = await connectedPane();
    vi.mocked(writeStdin).mockImplementationOnce(() => new Promise<void>(() => {}));
    vi.useFakeTimers();
    pane.sendInput("a");
    await vi.advanceTimersByTimeAsync(30_000);
    vi.useRealTimers();
    expect(label(chip)).toBe("Not responding: reconnect");

    await (pane as unknown as { startSession(): Promise<void> }).startSession();
    await flush();
    expect(label(chip)).not.toMatch(/Not responding/);
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    pane.sendInput("b");
    await flush();

    expect(sent()).toEqual(["a", "b"]);
    expect(label(chip)).toBe("Connected");
  });

});
