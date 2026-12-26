/** The supervisor's backend calls, queued per device: each applies to the
 * tunnel it was made for, and a failed one undoes its optimistic change. */

import type { SshDevice } from "../ipc";
import { DeviceCallQueue } from "./deviceCallQueue";
import type { DeviceTunnelState } from "./tunnelForwards";
import type { TunnelRegistry } from "./tunnelRegistry";
import type { TunnelsPort } from "./tunnelsPort";

/** What the supervisor's parts share. */
export interface TunnelContext {
  readonly port: TunnelsPort;
  readonly registry: TunnelRegistry;
  findDevice(deviceId: string): SshDevice | undefined;
  rememberRunning(deviceId: string, running: Set<string>): void;
  notifyAfter<Result>(action: () => Result): Result;
  reportError(err: unknown): void;
}

export class TunnelCalls {
  private readonly queue = new DeviceCallQueue();

  constructor(private readonly context: TunnelContext) {}

  /** Stop a tunnel. Should the request fail, the forwards in `restore` are
   * shown running again — the tunnel still is. */
  stopTunnel(deviceId: string, tunnelId: string, restore: Iterable<string> = []): Promise<void> {
    return this.enqueueCall(
      deviceId,
      () => this.context.port.stopTunnel(tunnelId),
      () => this.restoreRequested(deviceId, tunnelId, restore),
    );
  }

  /** Queue a backend call; should it fail, `undo` its optimistic change and
   * report why. */
  private enqueueCall(deviceId: string, call: () => Promise<void>, undo: () => void): Promise<void> {
    return this.queue.enqueue(deviceId, () =>
      call().catch((err: unknown) => this.context.notifyAfter(() => this.undoFailed(undo, err))),
    );
  }

  private undoFailed(undo: () => void, err: unknown): void {
    undo();
    this.context.reportError(err);
  }

  /** Mark forwards running again after a stop request failed. */
  private restoreRequested(deviceId: string, tunnelId: string, ids: Iterable<string>): void {
    const state = this.context.registry.findCurrentState(deviceId, tunnelId);
    if (!state) return;
    for (const id of ids) state.requested.add(id);
    this.context.rememberRunning(deviceId, state.requested);
  }

  startForward(deviceId: string, tunnelId: string, forwardId: string): Promise<void> {
    return this.enqueueCall(
      deviceId,
      () => this.context.port.startTunnelForward(tunnelId, forwardId),
      () => this.dropRequested(deviceId, tunnelId, forwardId),
    );
  }

  /** Un-ask a forward the backend refused to bind (it shows stopped again). */
  private dropRequested(deviceId: string, tunnelId: string, forwardId: string): void {
    const state = this.context.registry.findCurrentState(deviceId, tunnelId);
    if (!state) return;
    state.requested.delete(forwardId);
    this.context.rememberRunning(deviceId, state.requested);
  }

  stopForward(deviceId: string, state: DeviceTunnelState, forwardId: string): Promise<void> {
    if (state.requested.size === 0) {
      return this.stopTunnel(deviceId, state.tunnelId, [forwardId]);
    }
    return this.enqueueCall(
      deviceId,
      () => this.context.port.stopTunnelForward(state.tunnelId, forwardId),
      () => this.restoreRequested(deviceId, state.tunnelId, [forwardId]),
    );
  }

  /** (Re-)bind a forward on a running tunnel — unless its changes wait. */
  bindForward(deviceId: string, state: DeviceTunnelState, forwardId: string): void {
    // A stale "bound" from an earlier binding must not paint it green early.
    state.forwards = state.forwards.filter((forward) => forward.forwardId !== forwardId);
    if (!this.context.registry.isDeferred(state.tunnelId)) {
      void this.startForward(deviceId, state.tunnelId, forwardId);
    }
  }
}
