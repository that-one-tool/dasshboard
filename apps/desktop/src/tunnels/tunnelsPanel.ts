/**
 * The Tunnels sidebar card (SPEC tunnels §6): a section under Devices listing
 * every SSH device that has port forwards with a Start all / Stop all control,
 * a live status icon, and per-forward rows (status dot, name over
 * `local → remote`, copy-endpoint, and the forward's own Start/Stop). It is
 * intentionally separate from the terminal grid — a tunnel has no terminal and
 * is long-lived — so `grid.ts` / `pane.ts` are untouched.
 *
 * `tunnelSupervisor` runs the tunnels; the panel redraws the cards
 * (`tunnelCardView`) whenever it reports a change, and passes the cards' clicks
 * back to it. Latency is the panel's own: it keeps each device's last value and
 * updates its card in place, as a redraw every few seconds would lose keyboard
 * focus and clicks in progress.
 */

import type { AppError, TunnelLatencyEvent } from "../ipc";
import { t } from "../i18n";
import { TunnelSupervisor } from "./tunnelSupervisor";
import { ipcTunnelsPort, type TunnelsPort } from "./tunnelsPort";
import type { TunnelRunState } from "./tunnelForwards";
import type { DeviceCatalog } from "../devices/deviceCatalog";
import {
  renderTunnelCards,
  showCardLatency,
  makeTunnelCardShell,
  type TunnelCardActions,
  type TunnelCardSource,
} from "./tunnelCardView";

export interface TunnelsPanelOptions {
  /** The window's device list; device edits reach the tunnels through it. */
  catalog: DeviceCatalog;
  onError?: (error: AppError) => void;
  onSuccess?: (message: string) => void;
  /** The remembered run state to restore on launch. */
  initialState?: TunnelRunState;
  /** Fired when the user starts/stops a tunnel, so the caller schedules a save. */
  onPersist?: () => void;
  /** Fired on every re-render (any tunnel change): the side menu recounts the
   * running forwards. */
  onForwardsChange?: () => void;
}

export class TunnelsPanel {
  private readonly supervisor: TunnelSupervisor;
  private readonly container: HTMLElement | null;
  private body: HTMLElement | null = null;
  private readonly actions: TunnelCardActions = {
    startAll: (device) => this.supervisor.startDevice(device),
    stopAll: (deviceId) => this.supervisor.stopDevice(deviceId),
    startForward: (deviceId, forwardId) => this.supervisor.startForward(deviceId, forwardId),
    stopForward: (deviceId, forwardId) => this.supervisor.stopForward(deviceId, forwardId),
    copy: (text) => void this.copyEndpoint(text),
  };
  private readonly cardSource: TunnelCardSource = {
    findActiveState: (deviceId) => this.supervisor.activeState(deviceId),
    findLatency: (deviceId) => this.findLatency(deviceId),
  };
  /** deviceId → the last latency reported for one of its tunnels. */
  private readonly latencies = new Map<string, TunnelLatencyEvent>();
  private unlistenLatency: (() => void) | null = null;
  private disposed = false;

  constructor(
    private readonly options: TunnelsPanelOptions,
    private readonly port: TunnelsPort = ipcTunnelsPort,
  ) {
    // The sidebar card container (mirrors how the device/profile managers bind
    // to their `.device-list` / `.profile-list` sections).
    this.container = document.querySelector<HTMLElement>(".tunnel-list");
    const { catalog, onError, initialState, onPersist } = options;
    this.supervisor = new TunnelSupervisor(port, catalog, { onError, initialState, onPersist });
    this.supervisor.onChanged(() => this.render());
  }

  async init(): Promise<void> {
    this.buildCard();
    this.subscribeLatency();
    await this.supervisor.init();
  }

  /** The remembered run state to persist (see `TunnelSupervisor.layoutState`). */
  layoutState(): TunnelRunState | undefined {
    return this.supervisor.layoutState();
  }

  /** How many forwards are listening right now (the side menu's chip). */
  listeningForwardCount(): number {
    return this.supervisor.listeningForwardCount();
  }

  /** Rebuild the card shell + rows in the current locale (language change). */
  retranslate(): void {
    this.buildCard();
    this.render();
  }

  /** Stop listening — used by tests; the app keeps the panel for its lifetime. */
  dispose(): void {
    this.disposed = true;
    this.unlistenLatency?.();
    this.unlistenLatency = null;
    this.supervisor.dispose();
  }

  private subscribeLatency(): void {
    this.port
      .onTunnelLatency((event) => this.applyLatency(event))
      .then((unlisten) => this.keepLatencySubscription(unlisten))
      .catch((err: unknown) => this.options.onError?.(err as AppError));
  }

  /** A subscription that lands after `dispose` is dropped at once. */
  private keepLatencySubscription(unlisten: () => void): void {
    if (this.disposed) unlisten();
    else this.unlistenLatency = unlisten;
  }

  private applyLatency(event: TunnelLatencyEvent): void {
    const device = this.supervisor
      .tunnelableDevices()
      .find(({ id }) => this.supervisor.activeState(id)?.tunnelId === event.tunnelId);
    if (!device) return;
    this.latencies.set(device.id, event);
    if (this.body) showCardLatency(this.body, device.id, this.findLatency(device.id));
  }

  /** The kept value, only while the tunnel it was measured on is listening. */
  private findLatency(deviceId: string): number | null {
    const kept = this.latencies.get(deviceId);
    return kept && kept.tunnelId === this.findListeningTunnelId(deviceId) ? kept.latencyMs : null;
  }

  private findListeningTunnelId(deviceId: string): string | undefined {
    const state = this.supervisor.activeState(deviceId);
    return state?.status === "listening" ? state.tunnelId : undefined;
  }

  private async copyEndpoint(text: string): Promise<void> {
    try {
      await navigator.clipboard.writeText(text);
      this.options.onSuccess?.(t("tunnels.copied"));
    } catch {
      // Clipboard blocked/unavailable — silent; the text is still on screen.
    }
  }

  /** Render the sidebar card shell (header + list body) into `.tunnel-list`. */
  private buildCard(): void {
    if (!this.container) return;
    this.container.innerHTML = makeTunnelCardShell();
    this.body = this.container.querySelector<HTMLElement>(".tunnel-list-items");
  }

  private render(): void {
    this.options.onForwardsChange?.();
    if (!this.body) return;
    renderTunnelCards(this.body, this.supervisor.tunnelableDevices(), this.cardSource, this.actions);
  }
}

/** Constructs and initializes the Tunnels panel. */
export function initTunnelsPanel(options: TunnelsPanelOptions): TunnelsPanel {
  const panel = new TunnelsPanel(options);
  void panel.init();
  return panel;
}
