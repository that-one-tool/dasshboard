/** Opens a device's tunnel and, once the backend answers, applies what
 * changed meanwhile or deals with its refusal. */

import type { ErrorCode } from "../ipc";
import { errorCodeOf } from "../terminal/reconnect";
import type { TunnelCalls, TunnelContext } from "./tunnelCalls";
import type { DeviceTunnelState } from "./tunnelForwards";
import type { TunnelRunMemory } from "./tunnelRunMemory";

/** Who asked for a tunnel start: launch or a restart, a user click
 * (remembered once accepted), or an auto-reconnect. */
export type StartMode = "auto" | "manual" | "reconnect";

/** What a start needs of auto-reconnect. */
export interface LaunchReconnects {
  cancel(deviceId: string): void;
  wait(deviceId: string, tunnelId: string, code?: ErrorCode): boolean;
}

export class TunnelLauncher {
  constructor(
    private readonly context: TunnelContext,
    private readonly calls: TunnelCalls,
    private readonly memory: TunnelRunMemory,
    private readonly reconnects: LaunchReconnects,
  ) {}

  /**
   * Open a device's tunnel carrying `forwardIds`. A start the backend rejects
   * outright is a configuration problem (not a flaky network), so it is
   * remembered as stopped rather than retried — and failing — on every launch;
   * only an automatic reconnect retries one that may pass (e.g. a keychain not
   * unlocked yet).
   */
  async start(deviceId: string, forwardIds: string[], mode: StartMode): Promise<void> {
    if (mode === "manual") this.reconnects.cancel(deviceId);
    const tunnelId = this.context.port.newTunnelId();
    this.trackStarting(deviceId, tunnelId, forwardIds);
    try {
      await this.context.port.startTunnel(deviceId, tunnelId, forwardIds);
    } catch (err) {
      this.context.notifyAfter(() => this.onStartRejected(deviceId, tunnelId, err, mode === "reconnect"));
      return;
    }
    this.context.notifyAfter(() => this.afterStarted(deviceId, tunnelId, forwardIds, mode === "manual"));
  }

  /** Optimistically mark connecting so the row reflects the click immediately. */
  private trackStarting(deviceId: string, tunnelId: string, forwardIds: string[]): void {
    this.context.registry.track(deviceId, {
      tunnelId,
      status: "connecting",
      requested: new Set(forwardIds),
      forwards: [],
    });
    this.context.registry.markStarting(tunnelId);
  }

  /** The backend refused the tunnel: retry a reconnect that may yet pass,
   * else give up and say why. */
  private onStartRejected(deviceId: string, tunnelId: string, err: unknown, reconnecting: boolean): void {
    this.context.registry.clearStarting(tunnelId);
    if (reconnecting && this.reconnects.wait(deviceId, tunnelId, errorCodeOf(err))) return;
    this.dropRejectedStart(deviceId, tunnelId, reconnecting);
    this.context.reportError(err);
  }

  private dropRejectedStart(deviceId: string, tunnelId: string, reconnecting: boolean): void {
    const current = this.context.registry.findCurrentState(deviceId, tunnelId);
    this.context.registry.forget(deviceId, tunnelId);
    // A replaced start or reconnect: no Stop.
    if (current && !reconnecting) this.memory.remember(deviceId, false);
  }

  /** The backend has the tunnel now. If the row has moved on (stopped and
   * started again, or the tunnel already ended), make sure it is gone — it
   * would hold ports nothing shows. Otherwise remember a manual start and apply
   * the changes made meanwhile. */
  private afterStarted(deviceId: string, tunnelId: string, startedWith: string[], manual: boolean): void {
    this.context.registry.clearStarting(tunnelId);
    const state = this.context.registry.findCurrentState(deviceId, tunnelId);
    if (!state) {
      void this.calls.stopTunnel(deviceId, tunnelId);
      return;
    }
    if (manual) this.context.rememberRunning(deviceId, state.requested);
    this.reconcile(deviceId, state, startedWith);
  }

  private reconcile(deviceId: string, state: DeviceTunnelState, startedWith: string[]): void {
    if (this.shouldEnd(deviceId, state)) {
      void this.calls.stopTunnel(deviceId, state.tunnelId);
      return;
    }
    this.sendMissingStarts(deviceId, state, startedWith);
    this.sendUnwantedStops(deviceId, state, startedWith);
  }

  /** Stopped while starting, device deleted, or due for a restart. */
  private shouldEnd(deviceId: string, state: DeviceTunnelState): boolean {
    return state.requested.size === 0 || !this.context.findDevice(deviceId) || this.context.registry.isRestarting(state.tunnelId);
  }

  private sendMissingStarts(deviceId: string, state: DeviceTunnelState, startedWith: string[]): void {
    const missing = [...state.requested].filter((id) => !startedWith.includes(id));
    for (const id of missing) void this.calls.startForward(deviceId, state.tunnelId, id);
  }

  private sendUnwantedStops(deviceId: string, state: DeviceTunnelState, startedWith: string[]): void {
    const unwanted = startedWith.filter((id) => !state.requested.has(id));
    for (const id of unwanted) void this.calls.stopForward(deviceId, state, id);
  }
}
