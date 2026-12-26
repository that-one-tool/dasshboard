/** What a new device list does to the running tunnels: stops what lost its
 * device or forward, restarts or re-binds what was edited. */

import type { Device, SshDevice } from "../ipc";
import { t } from "../i18n";
import type { TunnelCalls, TunnelContext } from "./tunnelCalls";
import {
  isForwardEdited,
  isJumpHostLost,
  isTunnelConnectionChanged,
  tunnelableDevices,
  type DeviceTunnelState,
} from "./tunnelForwards";

export class DeviceEdits {
  constructor(
    private readonly context: TunnelContext,
    private readonly calls: TunnelCalls,
    private readonly stopRunning: (deviceId: string) => void,
  ) {}

  /** Apply the list the context now reads, against the `previous` one. */
  apply(previous: Device[]): void {
    this.stopOrphans();
    this.releaseDeletedForwards();
    this.applyEdits(previous);
  }

  /** Stop every running tunnel whose device was deleted or no longer has
   * forwards — its row is gone, so nothing else could ever stop it. */
  private stopOrphans(): void {
    for (const [deviceId, state] of this.context.registry.entries()) {
      if (!this.context.findDevice(deviceId)) void this.calls.stopTunnel(deviceId, state.tunnelId);
    }
  }

  /** Release running forwards deleted from their (still tunnelable) device —
   * their rows are gone, so nothing else could ever stop them. */
  private releaseDeletedForwards(): void {
    for (const [deviceId, state] of this.context.registry.entries()) {
      const device = this.context.findDevice(deviceId);
      if (device) this.releaseMissing(device, state);
    }
  }

  private releaseMissing(device: SshDevice, state: DeviceTunnelState): void {
    const existing = new Set(device.forwards.map((forward) => forward.id));
    const missing = [...state.requested].filter((id) => !existing.has(id));
    for (const id of missing) {
      state.requested.delete(id);
      if (!this.context.registry.isDeferred(state.tunnelId)) void this.calls.stopForward(device.id, state, id);
    }
  }

  /** Restart tunnels whose device's connection settings were edited, and
   * re-bind running forwards that were edited. */
  private applyEdits(previous: Device[]): void {
    for (const [deviceId, state] of this.context.registry.entries()) this.applyEditTo(previous, deviceId, state);
  }

  private applyEditTo(previous: Device[], deviceId: string, state: DeviceTunnelState): void {
    const before = tunnelableDevices(previous).find((device) => device.id === deviceId);
    const after = this.context.findDevice(deviceId);
    if (before && after) this.applyEdit(before, after, state);
  }

  private applyEdit(before: SshDevice, after: SshDevice, state: DeviceTunnelState): void {
    if (state.requested.size === 0) return;
    if (isJumpHostLost(before, after)) {
      this.stopForLostJumpHost(after);
      return;
    }
    this.applyConnectionEdit(before, after, state);
  }

  private applyConnectionEdit(before: SshDevice, after: SshDevice, state: DeviceTunnelState): void {
    if (isTunnelConnectionChanged(before, after)) {
      this.restart(after.id, state);
      return;
    }
    this.rebindEdited(before, after, state);
  }

  private rebindEdited(before: SshDevice, after: SshDevice, state: DeviceTunnelState): void {
    for (const id of state.requested) {
      if (isForwardEdited(before, after, id)) this.calls.bindForward(after.id, state, id);
    }
  }

  /** Restarting would now reach the target directly, so stop the tunnel
   * instead and say why. */
  private stopForLostJumpHost(device: SshDevice): void {
    this.stopRunning(device.id);
    this.context.reportError({
      code: "Validation",
      message: t("tunnels.error.jumpRemoved", { name: device.name }),
    });
  }

  /** Stop the tunnel now; the supervisor starts its replacement once it is gone. A
   * dropped tunnel waiting to reconnect needs nothing: it reopens with the new
   * settings. */
  private restart(deviceId: string, state: DeviceTunnelState): void {
    if (this.context.registry.isWaiting(state.tunnelId)) return;
    this.context.registry.markRestarting(state.tunnelId);
    state.status = "connecting";
    state.forwards = [];
    void this.calls.stopTunnel(deviceId, state.tunnelId);
  }
}
