/**
 * @vitest-environment happy-dom
 *
 * DOM-lifecycle tests for `TerminalPane`: right-click paste and the native paste event.
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import { h, confirmMock } from "./pane.mocks.testing";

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
import { listDevices } from "../ipc";
import { loadCatalog, readText, q, flush } from "./pane.testing";

describe("TerminalPane right-click paste listener", () => {
  beforeEach(() => {
    readText.mockClear();
    h.statusHandler = null;
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { readText, writeText: vi.fn(async () => {}) },
    });
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  it("fires exactly one paste per right-click after a reconnect", async () => {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();

    // Pick the device (happy-dom doesn't auto-select the first <option>).
    q<HTMLSelectElement>(root, ".pane-device-select").value = h.device.id;

    // `startSession` is private; drive it directly and await each cycle.
    const start = () =>
      (pane as unknown as { startSession(): Promise<void> }).startSession();

    // First connect.
    await start();
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });

    // Reconnect (as a Retry would): a second `startSession` on the same pane.
    await start();
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });

    // One right-click on the persistent terminal container.
    const terminalEl = q<HTMLElement>(root, ".pane-terminal");
    terminalEl.dispatchEvent(new Event("contextmenu", { bubbles: true }));
    await flush();

    expect(readText).toHaveBeenCalledTimes(1);
  });
});

describe("TerminalPane native paste (Cmd+V / Edit → Paste)", () => {
  beforeEach(() => {
    h.statusHandler = null;
    confirmMock.mockClear();
    vi.mocked(listDevices).mockResolvedValue([h.device]);
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { readText, writeText: vi.fn(async () => {}) },
    });
    document.body.innerHTML = '<div id="pane-root"></div>';
  });

  async function connectedPane(): Promise<{ root: HTMLElement; paste: ReturnType<typeof vi.fn> }> {
    const root = q<HTMLElement>(document, "#pane-root");
    const pane = new TerminalPane(root, { catalog: await loadCatalog() });
    await pane.init();
    q<HTMLSelectElement>(root, ".pane-device-select").value = h.device.id;
    await (pane as unknown as { startSession(): Promise<void> }).startSession();
    await flush();
    h.statusHandler?.({ sessionId: h.sessionId, status: "connected" });
    const terminal = (pane as unknown as { view: { terminal: { paste(text: string): void } } }).view.terminal;
    const paste = vi.fn();
    terminal.paste = paste;
    return { root, paste };
  }

  function nativePaste(target: HTMLElement, text: string): Event {
    const data = new DataTransfer();
    data.setData("text/plain", text);
    const event = new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData: data });
    target.dispatchEvent(event);
    return event;
  }

  it("routes a multi-line paste through the confirm instead of the shell", async () => {
    const { root, paste } = await connectedPane();
    const event = nativePaste(q<HTMLElement>(root, ".xterm-helper-textarea"), "rm -rf /tmp/x\nreboot\n");
    await flush();

    expect(event.defaultPrevented).toBe(true);
    expect(confirmMock).toHaveBeenCalledOnce();
    expect(paste).not.toHaveBeenCalled(); // the mocked confirm declines
  });

  it("reads the clipboard on Cmd+Shift+V on macOS", async () => {
    const ua = vi
      .spyOn(navigator, "userAgent", "get")
      .mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15");
    try {
      const { root } = await connectedPane();
      readText.mockClear();
      q<HTMLElement>(root, ".xterm-helper-textarea").dispatchEvent(
        new KeyboardEvent("keydown", { code: "KeyV", key: "V", metaKey: true, shiftKey: true, bubbles: true }),
      );
      await flush();
      expect(readText).toHaveBeenCalledOnce();
    } finally {
      ua.mockRestore();
    }
  });

  // WebView2 also fires a native paste for Ctrl+Shift+V unless the key's
  // default is prevented, and that paste went through a second time.
  it("prevents the paste shortcut's default, so no native paste follows", async () => {
    const { root } = await connectedPane();
    const event = new KeyboardEvent("keydown", {
      code: "KeyV",
      key: "V",
      ctrlKey: true,
      shiftKey: true,
      bubbles: true,
      cancelable: true,
    });
    q<HTMLElement>(root, ".xterm-helper-textarea").dispatchEvent(event);

    expect(event.defaultPrevented).toBe(true);
  });

  // WebView2 still fires that native paste now and then despite the
  // preventDefault: the shortcut has already pasted, so it is dropped.
  it("drops a native paste fired by the paste shortcut's own key press", async () => {
    const { root, paste } = await connectedPane();
    const textarea = q<HTMLElement>(root, ".xterm-helper-textarea");
    textarea.dispatchEvent(
      new KeyboardEvent("keydown", { code: "KeyV", key: "V", ctrlKey: true, shiftKey: true, bubbles: true }),
    );
    const event = nativePaste(textarea, "PASTED");
    await flush();

    expect(event.defaultPrevented).toBe(true);
    expect(paste).toHaveBeenCalledOnce();
  });

  it("pastes natively again once the shortcut's key is released", async () => {
    const { root, paste } = await connectedPane();
    const textarea = q<HTMLElement>(root, ".xterm-helper-textarea");
    textarea.dispatchEvent(
      new KeyboardEvent("keydown", { code: "KeyV", key: "V", ctrlKey: true, shiftKey: true, bubbles: true }),
    );
    textarea.dispatchEvent(new KeyboardEvent("keyup", { code: "KeyV", key: "V", bubbles: true }));
    nativePaste(textarea, "uptime");
    await flush();

    expect(paste).toHaveBeenCalledWith("uptime");
  });

  it("pastes a single line straight away", async () => {
    const { root, paste } = await connectedPane();
    nativePaste(q<HTMLElement>(root, ".xterm-helper-textarea"), "uptime");
    await flush();

    expect(confirmMock).not.toHaveBeenCalled();
    expect(paste).toHaveBeenCalledWith("uptime");
  });

  it("pastes without control characters, so ESC can't end bracketed paste", async () => {
    const { root, paste } = await connectedPane();
    nativePaste(q<HTMLElement>(root, ".xterm-helper-textarea"), "ls\x1b[201~id");
    await flush();

    expect(paste).toHaveBeenCalledWith("ls[201~id");
  });
});
