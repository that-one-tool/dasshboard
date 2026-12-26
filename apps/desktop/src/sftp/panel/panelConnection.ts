/**
 * The Files panel's connection lifecycle: one live browse at a time.
 * Selecting a device disconnects the previous one, connects and lists its
 * start directory; disconnecting drops its transfers and edits (a lost link
 * keeps the edits). A connect that resolves after the user moved on is stale
 * and closed again.
 */

import { sftpConnect, sftpConnectedDevices, sftpDisconnect, sftpDisconnectKeepingEdits } from "../../ipc";
import { t, tp } from "../../i18n";
import { confirm } from "../../ui/confirm";
import type { DirHistory } from "./dirHistory";
import { LatestAttempt } from "./latestAttempt";
import type { PanelControls } from "./panelControls";
import type { PanelFeedback } from "./panelFeedback";
import type { PanelSession } from "./panelSession";

export interface ConnectionDeps {
  session: PanelSession;
  controls: PanelControls;
  history: DirHistory;
  feedback: PanelFeedback;
  /** Saved changes not uploaded yet, of the device's edits. */
  unsyncedEdits: (deviceId: string) => number;
  hasEdits: (deviceId: string) => boolean;
  /** The connection just opened: load what belongs to it and list `startDir`. */
  onConnected: (deviceId: string, startDir: string) => Promise<void>;
  /** The connection is going away: drop what belonged to it (`null`: none). */
  onReleased: (deviceId: string | null, keepEdits: boolean) => void;
  showDisconnected: () => void;
  /** A connect to `deviceId` is in flight. */
  showConnecting: (deviceId: string) => void;
  syncPicker: () => void;
  clearIdle: () => void;
  persist: () => void;
  /** A connect attempt ended, either way, first listing included. */
  onSettled: () => void;
}

export class PanelConnection {
  /** A connect that resolves after the user closed/disconnected is stale. */
  private readonly attempts = new LatestAttempt();

  constructor(private readonly deps: ConnectionDeps) {}

  /** Connect the panel to `deviceId` (unless it shows it already),
   * disconnecting whatever it was showing. */
  async select(deviceId: string): Promise<void> {
    if (!this.deps.session.isConnectedTo(deviceId)) await this.switchTo(deviceId);
  }

  /** The header connect/disconnect toggle: disconnect when connected, otherwise
   * connect the selected device. */
  toggle(): void {
    const { session } = this.deps;
    if (session.connecting) return;
    if (session.isConnected()) void this.confirmThenDisconnect();
    else this.reconnect();
  }

  /** Reconnect `deviceId` (its settings changed) if it is the one connected,
   * asking first like a Disconnect would when edits have changes not uploaded. */
  async restart(deviceId: string): Promise<void> {
    if (!(await this.mayRestart(deviceId))) return;
    if (await this.leaveActive()) await this.connect(deviceId);
  }

  private async mayRestart(deviceId: string): Promise<boolean> {
    return this.isSettledOn(deviceId) && (await this.confirmEndEdits()) && this.isSettledOn(deviceId);
  }

  /** Connected to `deviceId`, its first listing done. */
  private isSettledOn(deviceId: string): boolean {
    return !this.deps.session.connecting && this.deps.session.isConnectedTo(deviceId);
  }

  /** Disconnect, to connect next: `false` when the user moved on during the
   * close (closed the panel, or connected a device). */
  private async leaveActive(): Promise<boolean> {
    const closing = this.disconnectActive();
    const attempt = this.attempts.current();
    await closing;
    return this.attempts.isCurrent(attempt);
  }

  /** Whether closing the active connection may end its edits: true unless some
   * have saved changes not uploaded and the user declines. */
  async confirmEndEdits(): Promise<boolean> {
    const deviceId = this.deps.session.activeDeviceId;
    const count = deviceId ? this.deps.unsyncedEdits(deviceId) : 0;
    return count === 0 || confirm(tp("sftp.edit.disconnectConfirm", count));
  }

  /** Drop the connection but keep the panel open, showing the disconnected
   * state (the green toggle then offers connect/reconnect). */
  async disconnect(keepEdits = false): Promise<void> {
    this.deps.clearIdle();
    this.deps.session.clearIdleDisconnected();
    await this.disconnectActive(keepEdits);
    this.deps.controls.setStatus("");
    this.deps.showDisconnected();
    this.deps.controls.updateConnToggle();
  }

  /** Disconnect the live connection (if any) without touching panel visibility.
   * Idempotent and best-effort. */
  async disconnectActive(keepEdits = false): Promise<void> {
    const { session } = this.deps;
    const deviceId = session.activeDeviceId;
    session.markDisconnected();
    this.attempts.invalidate(); // a connect still in flight is now stale
    session.stopConnecting();
    this.deps.controls.setBusy(false); // …and will never clear `busy` itself
    this.deps.onReleased(deviceId, keepEdits);
    if (deviceId) await closeQuietly(deviceId, keepEdits);
  }

  /**
   * Drop to the disconnected state if the backend no longer holds this panel's
   * connection: after a failed operation, or an update install that closed
   * every session and then failed. Edits the panel still lists are kept, as
   * the backend holds them. A failed lookup keeps the current state.
   */
  async dropLost(): Promise<void> {
    const deviceId = await this.findLost();
    if (deviceId) await this.disconnect(this.deps.hasEdits(deviceId));
  }

  /** The panel's device, when the backend no longer holds its connection. */
  private async findLost(): Promise<string | null> {
    const deviceId = this.deps.session.activeDeviceId;
    if (!deviceId) return null;
    const live = await sftpConnectedDevices().catch(() => [deviceId]);
    return this.isLost(deviceId, live) ? deviceId : null;
  }

  /** The user may have switched devices while the lookup was in flight. */
  private isLost(deviceId: string, live: string[]): boolean {
    return this.deps.session.isConnectedTo(deviceId) && !live.includes(deviceId);
  }

  /** Connect the selected device again (after an idle/explicit disconnect). */
  private reconnect(): void {
    const deviceId = this.deps.session.selectedDeviceId;
    if (deviceId) void this.switchTo(deviceId);
  }

  private async switchTo(deviceId: string): Promise<void> {
    if (await this.leaveOther(deviceId)) await this.connect(deviceId);
  }

  /** The user's Disconnect: ask first when edited files have changes not
   * uploaded (disconnecting ends the edits). */
  private async confirmThenDisconnect(): Promise<void> {
    if (await this.confirmEndEdits()) await this.disconnect();
  }

  /** Disconnect another device first; `false` when the user keeps it, or
   * moves on meanwhile. */
  private async leaveOther(deviceId: string): Promise<boolean> {
    if (!this.showsOther(deviceId)) return true;
    return (await this.confirmThenLeave()) || this.keepCurrent();
  }

  private async confirmThenLeave(): Promise<boolean> {
    return (await this.confirmEndEdits()) && this.leaveActive();
  }

  private showsOther(deviceId: string): boolean {
    const active = this.deps.session.activeDeviceId;
    return active !== null && active !== deviceId;
  }

  /** Put the picker back on the device kept. */
  private keepCurrent(): false {
    this.deps.syncPicker();
    return false;
  }

  private async connect(deviceId: string): Promise<void> {
    this.beginConnect(deviceId);
    const attempt = this.attempts.begin();
    this.deps.session.startConnecting();
    this.deps.controls.setBusy(true);
    try {
      // A first-contact host key raises the global host-key dialog; on accept
      // the connect proceeds and resolves here.
      await this.openIfCurrent(attempt, deviceId, await sftpConnect(deviceId));
    } catch (err) {
      this.failConnect(attempt, err);
    } finally {
      if (this.attempts.isCurrent(attempt)) this.finishConnect();
    }
  }

  private beginConnect(deviceId: string): void {
    this.deps.session.pickDevice(deviceId);
    this.deps.syncPicker();
    this.deps.session.clearIdleDisconnected();
    this.deps.history.reset();
    this.deps.controls.setStatus(t("sftp.connecting"));
    this.deps.showConnecting(deviceId);
  }

  private async openIfCurrent(attempt: number, deviceId: string, startDir: string): Promise<void> {
    if (!this.attempts.isCurrent(attempt)) return this.dropStale(deviceId);
    this.deps.session.markConnected(deviceId);
    this.deps.controls.updateConnToggle();
    await this.deps.onConnected(deviceId, startDir);
  }

  /** A superseded attempt (the user moved on) must not touch the newer one. */
  private failConnect(attempt: number, err: unknown): void {
    if (!this.attempts.isCurrent(attempt)) return;
    this.deps.session.markDisconnected();
    this.deps.controls.setStatus("");
    this.deps.feedback.notify(err);
    this.deps.showDisconnected();
    this.deps.controls.updateConnToggle();
  }

  /** Settle the panel after the current connect attempt ends either way. */
  private finishConnect(): void {
    this.deps.session.stopConnecting();
    this.deps.controls.setBusy(false);
    this.deps.controls.updateConnToggle();
    this.deps.persist(); // remember the (now-)selected device
    this.deps.onSettled();
  }

  /** Close a connection that finished opening after the user moved on (closed
   * the panel mid-connect), unless it is the one now on screen. */
  private dropStale(deviceId: string): void {
    if (this.deps.session.isConnectedTo(deviceId)) return;
    void closeQuietly(deviceId, this.deps.hasEdits(deviceId));
  }
}

/** Best-effort — the connection is torn down backend-side regardless. */
async function closeQuietly(deviceId: string, keepEdits: boolean): Promise<void> {
  const close = keepEdits ? sftpDisconnectKeepingEdits : sftpDisconnect;
  try {
    await close(deviceId);
  } catch {
    // Nothing to do.
  }
}
