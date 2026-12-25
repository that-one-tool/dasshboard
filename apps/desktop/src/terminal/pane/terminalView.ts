/**
 * A pane's xterm.js terminal, from open to teardown: its input and keys, the
 * session output written into it, and fitting it to the layout.
 */

import type { Terminal } from "@xterm/xterm";
import type { FitAddon } from "@xterm/addon-fit";
import type { SearchAddon } from "@xterm/addon-search";
import { openUrl } from "@tauri-apps/plugin-opener";
import type { TerminalSettings } from "../../ipc";
import type { SessionTerminal } from "../connection/terminalConnection";
import { linkHandlers } from "../links";
import { bufferText } from "../scrollbackText";
import { applyTerminalOptions, makeTerminal } from "./terminalFactory";

/** One of the pane's own keys: its matcher and what it does. */
export type TerminalKey = [matches: (e: KeyboardEvent) => boolean, run: () => void];

export interface TerminalViewHost {
  settings(): TerminalSettings;
  keys: readonly TerminalKey[];
  onData(data: string): void;
  onBinary(data: string): void;
  onSize(cols: number, rows: number): void;
  /** The find bar's addon; null once the terminal is gone. */
  onSearchAddon(addon: SearchAddon | null): void;
  onLinkError(message: string): void;
}

export class TerminalView {
  private terminal: Terminal | null = null;
  private fitAddon: FitAddon | null = null;
  private resizeObserver: ResizeObserver | null = null;
  // While a splitter drag is in progress the grid throttles PTY resizes: the
  // terminal still re-fits visually on every layout change, but `resize_pty` is
  // deferred to drag end (see grid.ts) to avoid spamming the backend.
  private resizeThrottled = false;

  constructor(
    private readonly el: HTMLElement,
    private readonly host: TerminalViewHost,
  ) {}

  /** Builds a fresh xterm.js terminal for a new connection attempt (no stale
   * scrollback from a prior session). */
  open(): SessionTerminal {
    this.close();
    const links = linkHandlers(this.el, openUrl, (message) => this.host.onLinkError(message));
    const { terminal, fitAddon, searchAddon } = makeTerminal(this.el, this.host.settings(), links);
    this.wireTerminalInput(terminal);
    this.terminal = terminal;
    this.fitAddon = fitAddon;
    this.host.onSearchAddon(searchAddon);
    return this.sessionTerminal(terminal);
  }

  isOpen(): boolean {
    return this.terminal !== null;
  }

  focus(): void {
    this.terminal?.focus();
  }

  selection(): string | undefined {
    return this.terminal?.getSelection();
  }

  paste(text: string): void {
    this.terminal?.paste(text);
  }

  /** The scrollback + screen as plain text; null when there is no terminal. */
  text(): string | null {
    return this.terminal ? bufferText(this.terminal.buffer.normal) : null;
  }

  /** Watches the layout while a session is open. */
  watchLayout(open: boolean): void {
    if (!open) this.stopResizeObserver();
    else if (!this.resizeObserver) this.observeResize();
  }

  fit(): void {
    this.fitAddon?.fit();
  }

  /** Fits and reports the resulting size. */
  syncSize(): void {
    this.fit();
    this.pushSize();
  }

  /** Re-fits and reports the new size, since a font change alters the cols/rows
   * that fit. */
  applySettings(settings: TerminalSettings): void {
    if (!this.terminal) return;
    applyTerminalOptions(this.terminal, settings);
    this.syncSize();
  }

  setResizeThrottled(throttled: boolean): void {
    this.resizeThrottled = throttled;
  }

  /** Safe to call twice. */
  close(): void {
    this.stopResizeObserver();
    this.host.onSearchAddon(null);
    this.terminal?.dispose();
    this.terminal = null;
    this.fitAddon = null;
  }

  private sessionTerminal(terminal: Terminal): SessionTerminal {
    return {
      get cols() {
        return terminal.cols;
      },
      get rows() {
        return terminal.rows;
      },
      write: (bytes) => this.writeOutput(terminal, bytes),
    };
  }

  private wireTerminalInput(terminal: Terminal): void {
    terminal.onData((data) => this.host.onData(data));
    // Mouse reports that aren't UTF-8 (the legacy encoding).
    terminal.onBinary((data) => this.host.onBinary(data));
    terminal.attachCustomKeyEventHandler((e) => this.onTerminalKey(e));
  }

  /** Resolves once xterm has processed `bytes` — only into the terminal the
   * session was opened with, never a later one. */
  private writeOutput(terminal: Terminal, bytes: Uint8Array): Promise<void> {
    if (this.terminal !== terminal) return Promise.resolve();
    return new Promise((resolve) => terminal.write(bytes, resolve));
  }

  /** Runs one of the pane's own keys; `false` keeps it from xterm. */
  private onTerminalKey(e: KeyboardEvent): boolean {
    if (e.type !== "keydown") return true;
    const key = this.host.keys.find(([matches]) => matches(e));
    if (key === undefined) return true;
    // Returning false only stops xterm; WebView2 would still run the key's
    // native action (Ctrl+Shift+V = a second, native paste).
    e.preventDefault();
    key[1]();
    return false;
  }

  private observeResize(): void {
    this.resizeObserver = new ResizeObserver(() => this.onResize());
    this.resizeObserver.observe(this.el);
  }

  private onResize(): void {
    this.fit();
    if (!this.resizeThrottled) this.pushSize();
  }

  private pushSize(): void {
    if (this.terminal) this.host.onSize(this.terminal.cols, this.terminal.rows);
  }

  private stopResizeObserver(): void {
    this.resizeObserver?.disconnect();
    this.resizeObserver = null;
  }
}
