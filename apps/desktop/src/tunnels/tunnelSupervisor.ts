/**
 * The DOM-free state machine behind the Tunnels card: it starts and stops
 * devices' tunnels and their forwards, follows `tunnel_status` events and
 * device edits, and tells its listeners after each change ("changed").
 *
 * A device's forwards share one SSH connection (one backend tunnel): starting a
 * forward on a stopped device opens it, starting one on a running device binds
 * it on that connection, and stopping its last forward closes it. Editing a
 * running device's connection settings restarts its tunnel; editing a running
 * forward re-binds just that forward.
 *
 * Launch restores what the user last did: the forwards they left running are
 * started again, the rest stay stopped. A device with no such remembered
 * choice follows its `tunnelAutoStart` flag (all forwards, or none).
 *
 * A tunnel that drops on its own is reopened, with the forwards the user still
 * wants, when its device opted into auto-reconnect — the terminal panes'
 * policy (`tunnelReconnect.ts`). While it waits it shows as connecting, and a
 * Stop cancels it.
 *
 * The rules live in `tunnelForwards`; the bookkeeping in `tunnelRegistry` /
 * `tunnelRunMemory`; the queued backend calls, behind `TunnelsPort`, in
 * `tunnelCalls`; opening a tunnel in `tunnelLauncher`; what a new device list
 * does in `deviceEdits`. The devices come from the window's `DeviceCatalog`.
 * It keeps its own last list to diff each new one: an edit's restart/re-bind
 * needs the device before and after.
 */

import type { AppError, Device, ErrorCode, ForwardStatus, SshDevice, TunnelInfo, TunnelStatus, TunnelStatusEvent } from "../ipc";
import { t } from "../i18n";
import { TunnelReconnects } from "./tunnelReconnect";
import {
  forwardIdsToRun,
  listeningForwardCount,
  runChoiceOf,
  runningInOrder,
  tunnelableDevices,
  type DeviceTunnelState,
  type TunnelRunState,
} from "./tunnelForwards";
import { TunnelRegistry } from "./tunnelRegistry";
import { TunnelRunMemory } from "./tunnelRunMemory";
import { TunnelCalls, type TunnelContext } from "./tunnelCalls";
import { TunnelLauncher } from "./tunnelLauncher";
import { DeviceEdits } from "./deviceEdits";
import type { TunnelsPort } from "./tunnelsPort";
import type { DeviceCatalog } from "../devices/deviceCatalog";

export interface TunnelSupervisorOptions {
  onError?: (error: AppError) => void;
  /** The remembered run state to restore on launch. */
  initialState?: TunnelRunState;
  /** Fired when the user starts/stops a tunnel, so the caller schedules a save. */
  onPersist?: () => void;
}

export class TunnelSupervisor {
  private devices: Device[] = [];
  private readonly registry = new TunnelRegistry();
  private readonly memory: TunnelRunMemory;
  private readonly calls: TunnelCalls;
  private readonly launcher: TunnelLauncher;
  private readonly edits: DeviceEdits;
  private readonly reconnects = new TunnelReconnects((deviceId) => this.notifyAfter(() => this.reconnect(deviceId)));
  private readonly listeners = new Set<() => void>();
  private unlisten: (() => void) | null = null;
  private unsubscribeDevices: (() => void) | null = null;
  private disposed = false;

  constructor(
    private readonly port: TunnelsPort,
    private readonly catalog: DeviceCatalog,
    private readonly options: TunnelSupervisorOptions = {},
  ) {
    this.memory = new TunnelRunMemory(options.initialState, () => this.options.onPersist?.());
    const context = this.createContext();
    this.calls = new TunnelCalls(context);
    this.launcher = new TunnelLauncher(context, this.calls, this.memory, {
      cancel: (deviceId) => this.cancelReconnect(deviceId),
      wait: (deviceId, tunnelId, code) => this.waitToReconnect(deviceId, tunnelId, code),
    });
    this.edits = new DeviceEdits(context, this.calls, (deviceId) => this.stopRunning(deviceId));
  }

  private createContext(): TunnelContext {
    return {
      port: this.port,
      registry: this.registry,
      findDevice: (deviceId) => this.tunnelable(deviceId),
      rememberRunning: (deviceId, running) => this.rememberRunning(deviceId, running),
      notifyAfter: (action) => this.notifyAfter(action),
      reportError: (err) => this.reportError(err),
    };
  }

  /** `listener` runs after every change of a device list or tunnel state:
   * once per public call, status event, or backend call completed. */
  onChanged(listener: () => void): void {
    this.listeners.add(listener);
  }

  async init(): Promise<void> {
    this.adoptLaunchDevices();
    this.unsubscribeDevices = this.catalog.subscribe(({ devices }) => this.setDevices(devices));
    await this.adoptRunningTunnels();
    this.subscribe();
    this.emitChanged();
    await this.autoStartFlagged();
  }

  /** Stop listening and cancel pending reconnects. */
  dispose(): void {
    this.disposed = true;
    this.unlisten?.();
    this.unlisten = null;
    this.unsubscribeDevices?.();
    this.unsubscribeDevices = null;
    this.reconnects.dispose();
  }

  /* ----- queries ---------------------------------------------------------- */

  /** The devices the card shows: SSH devices with forwards. */
  tunnelableDevices(): SshDevice[] {
    return tunnelableDevices(this.devices);
  }

  /** The device's running tunnel, unless it is stopping. */
  activeState(deviceId: string): DeviceTunnelState | undefined {
    return this.registry.findActiveState(deviceId);
  }

  /** The remembered run state to persist, limited to devices that still have
   * forwards; `undefined` when there is nothing to remember. */
  layoutState(): TunnelRunState | undefined {
    return this.memory.stateFor(this.tunnelableDevices());
  }

  /** How many forwards are listening right now, on the devices the card
   * shows: a deleted device's tunnel can linger until the backend confirms its
   * stop, or for good if the stop failed. */
  listeningForwardCount(): number {
    const shown = this.tunnelableDevices().map((device) => this.registry.findState(device.id));
    return listeningForwardCount(shown.filter((state) => state !== undefined));
  }

  /* ----- launch ----------------------------------------------------------- */

  /** A failed load is not "no devices": it leaves the remembered state
   * unpruned until the catalog loads. */
  private adoptLaunchDevices(): void {
    if (!this.catalog.hasLoaded()) return;
    this.devices = this.catalog.list();
    this.memory.markLoaded();
  }

  /** Start the forwards that should run at launch (see `forwardIdsToRun`).
   * Sequential so a burst of failures surfaces as individual toasts rather
   * than all at once. */
  private async autoStartFlagged(): Promise<void> {
    for (const device of this.tunnelableDevices()) await this.autoStart(device);
  }

  /** Unless the device's tunnel is already running (adopted at launch). */
  private async autoStart(device: SshDevice): Promise<void> {
    const ids = forwardIdsToRun(device, this.memory.choiceFor(device.id));
    if (ids.length > 0 && !this.registry.findState(device.id)) {
      await this.notifyAfter(() => this.launcher.start(device.id, ids, "auto"));
    }
  }

  /** Reflect tunnels already running (e.g. after a UI reload), including ones
   * still connecting, which report the forwards they will bind. A failed
   * listing is non-fatal: launch just starts with nothing marked running. */
  private async adoptRunningTunnels(): Promise<void> {
    const running = await this.port.listTunnels().catch((): TunnelInfo[] => []);
    for (const tunnel of running) this.adoptTunnel(tunnel);
  }

  private adoptTunnel({ tunnelId, deviceId, forwardIds, forwards }: TunnelInfo): void {
    this.registry.track(deviceId, {
      tunnelId,
      status: forwards.length > 0 ? "listening" : "connecting",
      requested: new Set(forwardIds),
      forwards,
    });
  }

  private subscribe(): void {
    this.port
      .onTunnelStatus((event) => this.onStatus(event))
      .then((unlisten) => this.keepSubscription(unlisten))
      .catch((err: unknown) => this.reportError(err));
  }

  /** A subscription that lands after `dispose` is dropped at once. */
  private keepSubscription(unlisten: () => void): void {
    if (this.disposed) unlisten();
    else this.unlisten = unlisten;
  }

  /* ----- device list ------------------------------------------------------ */

  /** Apply a new device list: stop what lost its device or forward, restart
   * or re-bind what was edited. */
  setDevices(devices: Device[]): void {
    this.notifyAfter(() => this.applyDevices(devices));
  }

  private applyDevices(devices: Device[]): void {
    const previous = this.devices;
    this.devices = devices;
    this.memory.markLoaded();
    this.edits.apply(previous);
  }

  private tunnelable(deviceId: string): SshDevice | undefined {
    return this.tunnelableDevices().find((device) => device.id === deviceId);
  }

  /* ----- status events ---------------------------------------------------- */

  private onStatus(event: TunnelStatusEvent): void {
    const deviceId = this.registry.findDevice(event.tunnelId);
    if (deviceId) this.notifyAfter(() => this.applyStatus(deviceId, event));
  }

  private applyStatus(deviceId: string, event: TunnelStatusEvent): void {
    if (isEnded(event.status)) this.onEnded(deviceId, event);
    else this.applyLive(deviceId, event);
  }

  /** A tunnel ended: start its replacement if it was stopped to restart, else
   * wait to reopen it if it dropped on its own, else forget it (reporting an
   * error). */
  private onEnded(deviceId: string, event: TunnelStatusEvent): void {
    const restartWith = this.takeRestart(deviceId, event.tunnelId);
    if (restartWith.length > 0) {
      this.endTunnel(deviceId, event);
      void this.launcher.start(deviceId, restartWith, "auto");
      return;
    }
    if (!this.waitToReconnect(deviceId, event.tunnelId, event.code)) this.endTunnel(deviceId, event);
  }

  private endTunnel(deviceId: string, event: TunnelStatusEvent): void {
    this.registry.forget(deviceId, event.tunnelId);
    if (event.status === "error") this.reportTunnelError(event);
  }

  private reportTunnelError(event: TunnelStatusEvent): void {
    this.options.onError?.({
      code: "TunnelBind",
      message: event.message ?? t("tunnels.error.generic"),
    });
  }

  /** The forwards a restarting tunnel's replacement should carry — what the
   * user still wants, among the forwards the device still has. */
  private takeRestart(deviceId: string, tunnelId: string): string[] {
    if (!this.registry.clearRestarting(tunnelId)) return [];
    return this.wantedForwards(deviceId, this.registry.findCurrentState(deviceId, tunnelId)?.requested);
  }

  /** Record a `connecting` / `listening` status on the device's tunnel. */
  private applyLive(deviceId: string, event: TunnelStatusEvent): void {
    const state = this.findLiveState(deviceId, event.tunnelId);
    if (!state) return;
    state.status = event.status;
    if (event.status === "listening") this.applyListening(deviceId, state, event.forwards);
  }

  /** The tunnel's state, unless it was replaced or is being restarted (which
   * keeps showing connecting). */
  private findLiveState(deviceId: string, tunnelId: string): DeviceTunnelState | undefined {
    if (this.registry.isRestarting(tunnelId)) return undefined;
    return this.registry.findCurrentState(deviceId, tunnelId);
  }

  /** The tunnel is up: its next drop gets a full reconnect budget. */
  private applyListening(deviceId: string, state: DeviceTunnelState, forwards: ForwardStatus[]): void {
    state.forwards = forwards;
    this.reconnects.reset(deviceId);
  }

  /* ----- auto-reconnect --------------------------------------------------- */

  /** Keep a tunnel that dropped while still wanted, showing it as connecting
   * until it is reopened; `false` when it should stay down. */
  private waitToReconnect(deviceId: string, tunnelId: string, code?: ErrorCode): boolean {
    const device = this.droppedWhileWanted(deviceId, tunnelId);
    if (!device || !this.reconnects.schedule(deviceId, device.autoReconnect, code)) return false;
    const state = this.registry.findState(deviceId)!;
    state.status = "connecting";
    state.forwards = [];
    this.registry.markWaiting(tunnelId);
    return true;
  }

  /** The device, if `tunnelId` is its current tunnel and still carries forwards
   * the user wants (a Stop clears them first). */
  private droppedWhileWanted(deviceId: string, tunnelId: string): SshDevice | undefined {
    const state = this.registry.findCurrentState(deviceId, tunnelId);
    if (!state || state.requested.size === 0) return undefined;
    return this.tunnelable(deviceId);
  }

  /** Reopen a dropped tunnel with the forwards the user still wants; none left
   * (all stopped meanwhile, or the device deleted) leaves it stopped. */
  private reconnect(deviceId: string): void {
    const state = this.registry.findState(deviceId);
    if (!state || !this.registry.clearWaiting(state.tunnelId)) return;
    this.registry.forget(deviceId, state.tunnelId);
    this.reopen(deviceId, state.requested);
  }

  private reopen(deviceId: string, requested: Set<string>): void {
    const ids = this.wantedForwards(deviceId, requested);
    if (ids.length > 0) void this.launcher.start(deviceId, ids, "reconnect");
    else this.reconnects.reset(deviceId);
  }

  /** The device's forwards among `requested`, in its order (none once it is
   * deleted or lost its forwards). */
  private wantedForwards(deviceId: string, requested: Set<string> | undefined): string[] {
    const device = this.tunnelable(deviceId);
    return device && requested ? runningInOrder(device, requested) : [];
  }

  /** The user took over: drop a pending reconnect and the tunnel shown
   * waiting for it. */
  private cancelReconnect(deviceId: string): void {
    this.reconnects.reset(deviceId);
    const state = this.registry.findState(deviceId);
    if (state && this.registry.clearWaiting(state.tunnelId)) this.registry.forget(deviceId, state.tunnelId);
  }

  /* ----- user actions ----------------------------------------------------- */

  /** Start all of the device's forwards on a new tunnel. */
  startDevice(device: SshDevice): void {
    const forwardIds = device.forwards.map((forward) => forward.id);
    this.notifyAfter(() => void this.launcher.start(device.id, forwardIds, "manual"));
  }

  /** Stop the device's tunnel with every forward. */
  stopDevice(deviceId: string): void {
    this.notifyAfter(() => this.stopRunning(deviceId));
  }

  /** Start one forward: on the device's running tunnel, else on a new one. */
  startForward(deviceId: string, forwardId: string): void {
    this.notifyAfter(() => this.startOneForward(deviceId, forwardId));
  }

  /** Stop one forward; the last one stops the whole tunnel. */
  stopForward(deviceId: string, forwardId: string): void {
    this.notifyAfter(() => this.stopOneForward(deviceId, forwardId));
  }

  private stopRunning(deviceId: string): void {
    const state = this.registry.findActiveState(deviceId);
    if (!state) return;
    const previous = [...state.requested];
    state.requested.clear();
    this.rememberRunning(deviceId, state.requested);
    this.cancelReconnect(deviceId);
    void this.calls.stopTunnel(deviceId, state.tunnelId, previous);
  }

  private startOneForward(deviceId: string, forwardId: string): void {
    const state = this.registry.findActiveState(deviceId);
    if (!state) {
      void this.launcher.start(deviceId, [forwardId], "manual");
      return;
    }
    state.requested.add(forwardId);
    this.rememberRunning(deviceId, state.requested);
    this.calls.bindForward(deviceId, state, forwardId);
  }

  private stopOneForward(deviceId: string, forwardId: string): void {
    const state = this.registry.findActiveState(deviceId);
    if (!state) return;
    state.requested.delete(forwardId);
    this.rememberRunning(deviceId, state.requested);
    if (!this.registry.isDeferred(state.tunnelId)) void this.calls.stopForward(deviceId, state, forwardId);
  }

  /** Remember `running` as the device's forwards to keep running. */
  private rememberRunning(deviceId: string, running: Set<string>): void {
    const device = this.tunnelable(deviceId);
    if (device) this.memory.remember(deviceId, runChoiceOf(device, running));
  }

  /* ----- plumbing --------------------------------------------------------- */

  private reportError(err: unknown): void {
    this.options.onError?.(err as AppError);
  }

  /** Run a public call, status event or backend completion, then tell the
   * listeners once — the single place changes are announced. */
  private notifyAfter<Result>(action: () => Result): Result {
    const result = action();
    this.emitChanged();
    return result;
  }

  private emitChanged(): void {
    for (const listener of this.listeners) listener();
  }
}

function isEnded(status: TunnelStatus): boolean {
  return status === "disconnected" || status === "error";
}
