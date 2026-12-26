/**
 * The single SSH terminal pane (SPEC §7, Phase 2). Device dropdown + Connect;
 * on connect it creates a real xterm.js terminal wired to the backend session:
 * keystrokes → `write_stdin`, the session's output (`read_output`, pulled by an
 * `OutputReader`) → `terminal.write`, and
 * a `ResizeObserver` → fit addon → `resize_pty`. Status overlays (connecting
 * spinner; error/disconnected + Retry) react to `session_status` events.
 *
 * This class renders and wires; the session, its reconnects and its input and
 * output streams are `connection/terminalConnection.ts`. Its other parts live
 * in `pane/` (markup, overlay, device dropdown, clipboard, status chip,
 * terminal view, terminal factory, output recording, output file).
 */

import type { Device, TerminalSettings } from "../ipc";
import type { DeviceCatalog, DeviceChange } from "../devices/deviceCatalog";
import { SettingsNotice } from "../ui/settingsNotice";
import { isTerminalReply } from "./terminalReplies";
import { DEFAULT_TERMINAL_SETTINGS } from "./terminalSettings";
import {
  TerminalConnection,
  type ConnectionHost,
  type ConnectionState,
  type ConnectionStatus,
  type Notice,
} from "./connection/terminalConnection";
import { ipcSessionsPort } from "./connection/sessionsPort";
import { isPasteShortcut } from "./paste";
import { TerminalSearchBar, isFindShortcut } from "./searchBar";
import { paneMarkup, relabelPane } from "./pane/paneTemplate";
import { PaneOverlay } from "./pane/paneOverlay";
import { DeviceSelect } from "./pane/deviceSelect";
import { PaneClipboard } from "./pane/paneClipboard";
import { PaneRecording } from "./pane/paneRecording";
import { StatusChip } from "./pane/statusChip";
import { TerminalView, type TerminalKey } from "./pane/terminalView";
import { saveOutputFile } from "./pane/outputFile";
import { mayTakeFocus } from "./pane/focusOnConnect";
import { requireEl } from "../ui/dom";
import { deviceEndpoint } from "../devices/deviceEndpoint";

// Re-exported so callers already importing them from this module keep working.
export { deviceEndpoint };
export { deviceOptionLabel } from "./pane/deviceSelect";

export interface TerminalPaneOptions {
  /** The window's device list: the dropdown shows it, and its changes reach
   * the pane (a deletion abandons the session, a settings edit offers a
   * reconnect). Read at each use, so a pane built mid-edit is never stale. */
  catalog: DeviceCatalog;
  onError?: (message: string) => void;
  /**
   * Fired when this pane's saved-state (its assigned device) changes — i.e. the
   * user picks a device or connects one. The grid uses it to recompute the
   * profile dirty-state dot (Phase 4). Not fired for programmatic
   * `assignDevice()` during a profile load (the grid suppresses churn there).
   */
  onChange?: () => void;
  /** Fired whenever the status chip changes, and on dispose (the side menu's
   * connected-device count). */
  onStatusChange?: () => void;
  /**
   * Supplies the current terminal appearance settings (font, theme). Read when a
   * terminal is created so panes opened after a settings change use the new
   * values; live changes go through `applyTerminalSettings` (Phase 5).
   */
  getTerminalSettings?: () => TerminalSettings;
  /**
   * Fired with each chunk of *locally-typed* input (a keystroke or a paste)
   * once this pane is connected. The grid uses it to fan the input out to the
   * other connected panes when broadcast mode is on. Only real user input
   * triggers it — bytes injected via `sendInput` (the fan-out itself) go
   * straight to the PTY and never re-enter here, so there is no echo loop.
   */
  onInput?: (data: string) => void;
  /** Absent: a pane on its own. */
  isFocusedPane?: () => boolean;
}

export class TerminalPane {
  private readonly root: HTMLElement;
  private readonly options: TerminalPaneOptions;

  private readonly overlay: PaneOverlay;
  private readonly deviceSelect: DeviceSelect;
  private readonly statusChip: StatusChip;
  private readonly searchBar: TerminalSearchBar;
  private readonly view: TerminalView;
  private readonly clipboard: PaneClipboard;
  private readonly recording: PaneRecording;
  private readonly connection: TerminalConnection;
  private readonly settingsNotice = new SettingsNotice((deviceId) => void this.connection.connect(deviceId));
  private readonly unsubscribeDevices: () => void;
  /** The overlay drawn last: redrawn only when the connection asks again. */
  private shownNotice: Notice;
  private shownStatus: ConnectionStatus = "idle";
  /** The pane's own keys inside the terminal, each with what it does. */
  private readonly terminalKeys: TerminalKey[] = [
    // Ctrl+Shift+V paste (SPEC §7).
    [isPasteShortcut, () => this.clipboard.pasteFromShortcut()],
    [isFindShortcut, () => this.searchBar.open()],
  ];

  private deviceId: string | null = null;

  constructor(root: HTMLElement, options: TerminalPaneOptions) {
    this.root = root;
    this.options = options;
    root.innerHTML = paneMarkup();
    this.overlay = new PaneOverlay(root);
    this.deviceSelect = new DeviceSelect(root, (deviceId) => this.pickDevice(deviceId));
    this.statusChip = new StatusChip(root);
    this.searchBar = this.makeSearchBar();
    this.view = this.makeTerminalView();
    this.clipboard = this.makeClipboard();
    this.recording = this.makeRecording();
    this.connection = new TerminalConnection(ipcSessionsPort, this.connectionHost());
    this.shownNotice = this.connection.state().notice;
    requireEl<HTMLElement>(root, ".pane-body").append(this.settingsNotice.element);
    this.renderStatus();
    this.wireButtons();
    this.renderDevices();
    this.unsubscribeDevices = options.catalog.subscribe((change) => this.onDevicesChanged(change));
  }

  async init(): Promise<void> {
    await this.connection.listen();
    await this.recording.listen();
  }

  private connectionHost(): ConnectionHost {
    return {
      deviceId: () => this.deviceId,
      autoReconnectEnabled: () => this.assignedDevice()?.autoReconnect ?? false,
      deviceName: () => this.assignedDeviceName(),
      recordTo: () => this.recording.recordTo(),
      openTerminal: () => this.view.open(),
      onAttempt: (deviceId) => this.claimDevice(deviceId),
      onError: (message) => this.options.onError?.(message),
      onChange: () => this.render(),
    };
  }

  /** The catalog only changes on a successful load: a failed one keeps its
   * list, so a transient IPC error never reads as "every device deleted". */
  private onDevicesChanged(change: DeviceChange): void {
    if (this.deviceId) this.applyToAssigned(this.deviceId, change);
    this.renderDevices();
  }

  private applyToAssigned(deviceId: string, { changedIds }: DeviceChange): void {
    if (this.assignedDevice() === undefined) return this.dropDeletedDevice();
    if (changedIds.includes(deviceId)) this.showSettingsChanged(deviceId);
  }

  private renderDevices(): void {
    this.deviceSelect.render(this.devices(), this.deviceId);
    this.updateControls();
  }

  /** Drop the stale reference so it can't be re-persisted into a profile on the
   * next Save (the backend already nulled it out of profiles.json, and
   * getDeviceId() feeds the profile snapshot). `onChange` lets the dirty-state
   * dot recompute. */
  private dropDeletedDevice(): void {
    this.deviceId = null;
    this.settingsNotice.hide();
    // Nothing to reconnect to; a session left open would make the idle pane lie.
    this.connection.abandon();
    this.options.onChange?.();
  }

  /** The settings apply on the next connect: offer one over a connected
   * session, or once a connecting one is connected. */
  private showSettingsChanged(deviceId: string): void {
    const { connected, live } = this.connection.state();
    if (connected) return this.settingsNotice.show(deviceId);
    if (live) this.settingsNotice.markPending(deviceId);
  }

  private devices(): Device[] {
    return this.options.catalog.list();
  }

  private assignedDevice(): Device | undefined {
    return this.deviceId ? this.options.catalog.get(this.deviceId) : undefined;
  }

  private makeSearchBar(): TerminalSearchBar {
    return new TerminalSearchBar(requireEl<HTMLElement>(this.root, ".pane-body"), {
      onClose: () => this.view.focus(),
      theme: () => this.currentSettings().theme,
    });
  }

  private makeTerminalView(): TerminalView {
    return new TerminalView(requireEl<HTMLElement>(this.root, ".pane-terminal"), {
      settings: () => this.currentSettings(),
      keys: this.terminalKeys,
      onData: (data) => this.onTypedData(data),
      // Never mirrored.
      onBinary: (data) => this.connection.sendBinary(data),
      onSize: (cols, rows) => this.connection.resize(cols, rows),
      onSearchAddon: (addon) => this.searchBar.attach(addon),
      onLinkError: (message) => this.options.onError?.(message),
    });
  }

  private makeClipboard(): PaneClipboard {
    return new PaneClipboard(requireEl<HTMLElement>(this.root, ".pane-terminal"), {
      selection: () => this.view.selection(),
      pasteSession: () => (this.view.isOpen() ? this.connection.inputSessionId() : null),
      paste: (text) => this.view.paste(text),
    });
  }

  private makeRecording(): PaneRecording {
    return new PaneRecording(this.root, {
      sessionId: () => this.connection.currentSessionId(),
      sessionIds: () => this.connection.sessionIds(),
      ownsSession: (sessionId) => this.connection.ownsSession(sessionId),
      deviceName: () => this.assignedDeviceName(),
      onError: (message) => this.options.onError?.(message),
    });
  }

  private wireButtons(): void {
    const actions: Array<[string, () => void]> = [
      [".pane-connect", () => void this.startSession()],
      [".pane-disconnect", () => void this.connection.disconnect()],
      [".pane-find", () => this.searchBar.open()],
      [".pane-save-output", () => void this.saveOutput()],
      [".overlay-retry", () => void this.startSession()],
      [".overlay-cancel", () => this.connection.cancel()],
    ];
    for (const [selector, action] of actions) {
      requireEl<HTMLButtonElement>(this.root, selector).addEventListener("click", () => action());
    }
  }

  private pickDevice(deviceId: string): void {
    this.deviceId = deviceId;
    this.showEndpoint();
    this.options.onChange?.();
  }

  /** The initial manual connect may use the dropdown's own choice (user
   * picked from the dropdown, no change event yet). */
  private startSession(): Promise<void> {
    return this.connection.connect(this.deviceId ?? this.deviceSelect.value());
  }

  /** Records the target device as this pane's assignment. */
  private claimDevice(deviceId: string): void {
    // A new attempt reads the device's current settings.
    this.settingsNotice.hide();
    const deviceChanged = this.deviceId !== deviceId;
    this.deviceId = deviceId;
    // Connecting a device to a previously-empty pane changes the saved-state.
    if (deviceChanged) this.options.onChange?.();
  }

  private render(): void {
    const state = this.connection.state();
    this.renderStatus();
    this.updateControls();
    this.view.watchLayout(state.open);
    this.renderSettingsNotice(state);
    this.renderNotice(state.notice);
    this.onStatusShown(state.status);
    this.options.onStatusChange?.();
  }

  private renderSettingsNotice({ connected, live }: ConnectionState): void {
    if (!live) return this.settingsNotice.hide();
    if (connected) this.settingsNotice.showPending();
  }

  private renderNotice(notice: Notice): void {
    if (notice === this.shownNotice) return;
    this.shownNotice = notice;
    this.overlay.showNotice(notice);
  }

  private onStatusShown(status: ConnectionStatus): void {
    const connectedNow = status === "connected" && this.shownStatus !== "connected";
    this.shownStatus = status;
    if (connectedNow) this.onConnected();
  }

  /** Pushes the size: the backend drops resizes sent while connecting (e.g.
   * the startup layout settling). */
  private onConnected(): void {
    if (mayTakeFocus(this.root, this.options.isFocusedPane)) this.view.focus();
    this.syncSize();
  }

  private updateControls(): void {
    const { open, locked } = this.connection.state();
    const connectBtn = requireEl<HTMLButtonElement>(this.root, ".pane-connect");
    connectBtn.hidden = open;
    connectBtn.disabled = this.devices().length === 0;
    requireEl<HTMLButtonElement>(this.root, ".pane-disconnect").hidden = !open;
    // The device can't change while a session is open or still opening.
    this.deviceSelect.setLocked(locked);
    // An ended session's terminal stays readable, so these outlive it.
    requireEl<HTMLButtonElement>(this.root, ".pane-find").disabled = !this.view.isOpen();
    requireEl<HTMLButtonElement>(this.root, ".pane-save-output").disabled = !this.view.isOpen();
    this.recording.updateControls();
    this.showEndpoint();
  }

  private renderStatus(): void {
    this.statusChip.render(this.connection.state());
  }

  private onTypedData(data: string): void {
    if (this.connection.send(data)) this.mirrorInput(data);
  }

  /** Lets the grid mirror what the user typed into other panes (broadcast
   * mode) — never the terminal's own query replies or mouse reports. */
  private mirrorInput(data: string): void {
    if (!isTerminalReply(data)) this.options.onInput?.(data);
  }

  private currentSettings(): TerminalSettings {
    return this.options.getTerminalSettings?.() ?? DEFAULT_TERMINAL_SETTINGS;
  }

  /** Writes the scrollback + screen, as they are now, to a file the user picks. */
  private async saveOutput(): Promise<void> {
    const text = this.view.text();
    if (text === null) return;
    await saveOutputFile({
      text,
      deviceName: this.assignedDeviceName(),
      onError: (message) => this.options.onError?.(message),
    });
  }

  private assignedDeviceName(): string {
    return this.assignedDevice()?.name ?? "";
  }

  /**
   * Re-render this pane's chrome in the current locale (Phase: i18n). Called on
   * a language change for every live pane: relabels the static buttons, rebuilds
   * the device dropdown (incl. the "no devices" placeholder), and re-renders
   * whatever overlay is currently displayed. The terminal itself is untouched.
   */
  retranslate(): void {
    relabelPane(this.root);
    this.searchBar.retranslate();
    this.deviceSelect.render(this.devices(), this.deviceId);
    this.renderStatus();
    this.recording.render();
    this.overlay.retranslate();
    this.settingsNotice.retranslate();
  }

  /** Moves keyboard focus into this pane's terminal (no-op if none yet). */
  focus(): void {
    this.view.focus();
  }

  /**
   * True when a backend session exists — or is being opened — for this pane.
   * Used by the grid-shrink flow to decide whether dropping this pane needs a
   * confirmation (SPEC §7).
   */
  hasLiveSession(): boolean {
    return this.connection.state().live;
  }

  /** Whether the status chip reads "connected" (what the side menu counts). */
  showsConnected(): boolean {
    return this.connection.state().status === "connected";
  }

  /**
   * True when this pane has a live, shell-ready session (connected, not merely
   * connecting). The grid uses it to decide which panes broadcast input reaches.
   */
  isConnected(): boolean {
    return this.connection.state().connected;
  }

  /**
   * Write input to this pane's live session — the receiving end of the grid's
   * broadcast fan-out. A no-op for an idle, connecting, or errored pane.
   * Deliberately does NOT go through `terminal.onData`, so a broadcast never
   * re-triggers `onInput` (no loop).
   */
  sendInput(data: string): void {
    this.connection.send(data);
  }

  /**
   * This pane's assigned device id (what a profile save records for this cell),
   * or `null` for an empty pane. Set when the user picks a device, connects, or
   * a profile load assigns one.
   */
  getDeviceId(): string | null {
    return this.deviceId === "" ? null : this.deviceId;
  }

  /** Sends to the session live now; a no-op once it ends, even if the pane
   * reconnects meanwhile (a confirmed command must not reach another host). */
  makeSessionSender(): (data: string) => void {
    return this.connection.senderForCurrentSession();
  }

  /** The assigned device's name, blank for an empty pane. */
  getDeviceName(): string {
    return this.assignedDevice()?.name ?? "";
  }

  /**
   * Programmatically assign (or clear, with `null`) this pane's device, e.g.
   * when applying a loaded profile. Reflects the choice in the dropdown but does
   * NOT connect and does NOT fire `onChange` (the grid emits a single change
   * after a whole profile load to avoid per-pane dirty-dot churn).
   */
  assignDevice(deviceId: string | null): void {
    this.deviceId = deviceId;
    this.deviceSelect.select(deviceId);
    this.showEndpoint();
  }

  /**
   * Connect this pane's currently-assigned device, if any (used by profile
   * auto-connect). A no-op for an empty pane. Failures surface in this pane's
   * own error overlay (via `startSession`), giving the load flow per-pane
   * failure isolation without the caller needing to catch anything.
   */
  async connectAssigned(): Promise<void> {
    if (this.getDeviceId()) await this.startSession();
  }

  /** Re-fits the terminal to its container WITHOUT notifying the backend PTY. */
  fit(): void {
    this.view.fit();
  }

  /**
   * Apply terminal appearance settings to this pane's live terminal (Phase 5).
   * A no-op if no terminal exists yet (a terminal created later reads the
   * current settings via `getTerminalSettings`). Re-fits and pushes the new size
   * to the PTY since a font change alters the cols/rows that fit.
   */
  applyTerminalSettings(settings: TerminalSettings): void {
    this.view.applySettings(settings);
  }

  /** Fits and, if connected, pushes the resulting size to the backend PTY. */
  syncSize(): void {
    this.view.syncSize();
  }

  /**
   * Toggles resize throttling. While throttled the internal `ResizeObserver`
   * still re-fits the terminal but skips `resize_pty`; the grid flips this on for
   * the duration of a splitter drag and calls `syncSize()` once on drag end.
   */
  setResizeThrottled(throttled: boolean): void {
    this.view.setResizeThrottled(throttled);
  }

  private showEndpoint(): void {
    this.deviceSelect.showEndpoint(this.assignedDevice());
  }

  /**
   * Full teardown: closes any live backend session (no reconnect after it) and
   * removes the terminal. Called on app shutdown/hot reload and when the grid
   * drops this pane on a shrink (SPEC §7). Safe to call twice.
   */
  dispose(): void {
    this.unsubscribeDevices();
    this.clipboard.dispose();
    this.recording.dispose();
    this.connection.dispose();
    this.view.close();
  }
}

