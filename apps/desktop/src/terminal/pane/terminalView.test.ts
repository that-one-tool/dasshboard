/**
 * @vitest-environment happy-dom
 */

import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { FitAddon } from "@xterm/addon-fit";
import { DEFAULT_TERMINAL_SETTINGS } from "../terminalSettings";
import { TerminalView, type TerminalViewHost } from "./terminalView";

vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(async () => {}) }));

describe("TerminalView", () => {
  let el: HTMLElement;
  let view: TerminalView;
  let resize: () => void;
  let observing: boolean;
  const runKey = vi.fn();
  const host = {
    settings: () => DEFAULT_TERMINAL_SETTINGS,
    keys: [[(e: KeyboardEvent) => e.key === "F2", runKey]],
    onData: vi.fn(),
    onBinary: vi.fn(),
    onSize: vi.fn(),
    onSearchAddon: vi.fn(),
    onLinkError: vi.fn(),
  } satisfies TerminalViewHost;

  const bytes = (text: string): Uint8Array => new TextEncoder().encode(text);

  /** Presses a key in the open terminal. */
  function press(type: string, key: string, keyCode: number): KeyboardEvent {
    const event = new KeyboardEvent(type, { key, code: key, keyCode, bubbles: true, cancelable: true });
    el.querySelector(".xterm-helper-textarea")!.dispatchEvent(event);
    return event;
  }

  beforeEach(() => {
    vi.clearAllMocks();
    observing = false;
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(callback: () => void) {
          resize = () => {
            if (observing) callback();
          };
        }
        observe(): void {
          observing = true;
        }
        disconnect(): void {
          observing = false;
        }
      },
    );
    document.body.innerHTML = '<div class="pane-terminal"></div>';
    el = document.querySelector<HTMLElement>(".pane-terminal")!;
    view = new TerminalView(el, host);
  });
  afterEach(() => {
    view.close();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("opens a terminal and hands out its search addon", () => {
    const session = view.open();
    expect(view.isOpen()).toBe(true);
    expect(session.cols).toBeGreaterThan(0);
    expect(session.rows).toBeGreaterThan(0);
    expect(host.onSearchAddon).toHaveBeenLastCalledWith(expect.objectContaining({ findNext: expect.any(Function) }));
  });

  it("replaces the previous terminal on the next open", () => {
    view.open();
    const firstAddon = host.onSearchAddon.mock.lastCall![0];
    host.onSearchAddon.mockClear();
    view.open();
    expect(el.querySelectorAll(".xterm")).toHaveLength(1);
    const addons = host.onSearchAddon.mock.calls.map(([addon]) => addon);
    expect(addons).toHaveLength(2);
    expect(addons[0]).toBeNull();
    expect(addons[1]).not.toBeNull();
    expect(addons[1]).not.toBe(firstAddon);
  });

  it("writes a session's output only into the terminal it was opened with", async () => {
    const first = view.open();
    await first.write(bytes("old"));
    expect(view.text()).toBe("old\n");
    const second = view.open();
    await first.write(bytes("late"));
    expect(view.text()).toBe("");
    await second.write(bytes("new"));
    expect(view.text()).toBe("new\n");
  });

  it("passes typed input on", () => {
    view.open();
    view.paste("ls");
    expect(host.onData).toHaveBeenCalledWith("ls");
  });

  it("runs the pane's own key instead of xterm's", () => {
    view.open();
    const event = press("keydown", "F2", 113);
    expect(runKey).toHaveBeenCalledOnce();
    expect(event.defaultPrevented).toBe(true);
    expect(host.onData).not.toHaveBeenCalled();
  });

  it("lets other keys reach the terminal", () => {
    view.open();
    press("keydown", "Enter", 13);
    expect(host.onData).toHaveBeenCalledWith("\r");
    expect(runKey).not.toHaveBeenCalled();
  });

  it("does not run its key on release", () => {
    view.open();
    press("keyup", "F2", 113);
    expect(runKey).not.toHaveBeenCalled();
  });

  it("fits and reports the size on a layout change while watching", () => {
    const fit = vi.spyOn(FitAddon.prototype, "fit");
    const session = view.open();
    view.watchLayout(true);
    fit.mockClear();
    resize();
    expect(fit).toHaveBeenCalledOnce();
    expect(host.onSize).toHaveBeenCalledWith(session.cols, session.rows);
  });

  it("stops watching the layout but keeps the terminal", () => {
    view.open();
    view.watchLayout(true);
    view.watchLayout(false);
    resize();
    expect(host.onSize).not.toHaveBeenCalled();
    expect(view.isOpen()).toBe(true);
  });

  it("fits but reports no size while throttled", () => {
    const fit = vi.spyOn(FitAddon.prototype, "fit");
    view.open();
    view.watchLayout(true);
    view.setResizeThrottled(true);
    fit.mockClear();
    resize();
    expect(fit).toHaveBeenCalledOnce();
    expect(host.onSize).not.toHaveBeenCalled();
  });

  it("reports the size on syncSize even while throttled", () => {
    const session = view.open();
    view.setResizeThrottled(true);
    view.syncSize();
    expect(host.onSize).toHaveBeenCalledWith(session.cols, session.rows);
  });

  it("applies settings and reports the size", () => {
    const session = view.open();
    view.applySettings({ ...DEFAULT_TERMINAL_SETTINGS, fontSize: 30 });
    expect(host.onSize).toHaveBeenCalledWith(session.cols, session.rows);
  });

  it("closes the terminal, and closing again is harmless", () => {
    view.open();
    view.watchLayout(true);
    view.close();
    view.close();
    expect(view.isOpen()).toBe(false);
    expect(el.querySelector(".xterm")).toBeNull();
    expect(host.onSearchAddon).toHaveBeenLastCalledWith(null);
    expect(observing).toBe(false);
  });

  it("does nothing before a terminal is open", () => {
    view.focus();
    view.paste("ls");
    view.fit();
    view.syncSize();
    view.applySettings(DEFAULT_TERMINAL_SETTINGS);
    expect(view.selection()).toBeUndefined();
    expect(view.text()).toBeNull();
    expect(view.isOpen()).toBe(false);
    expect(host.onData).not.toHaveBeenCalled();
    expect(host.onSize).not.toHaveBeenCalled();
  });
});
