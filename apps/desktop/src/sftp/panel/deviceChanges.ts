/** What a change of the device list means for the Files panel's connection. */

import type { Device } from "../../ipc";
import type { DeviceChange } from "../../devices/deviceCatalog";
import type { SettingsNotice } from "../../ui/settingsNotice";
import type { PanelSession } from "./panelSession";

export interface DeviceChangesDeps {
  session: PanelSession;
  notice: SettingsNotice;
  isListed(deviceId: string): boolean;
  setDevices(devices: Device[]): void;
  disconnect(): Promise<void>;
  endUnlistedEdits(): Promise<void>;
}

export class DeviceChanges {
  constructor(private readonly deps: DeviceChangesDeps) {}

  async apply(change: DeviceChange): Promise<void> {
    this.deps.setDevices(change.devices);
    if (this.isActiveGone()) await this.deps.disconnect();
    else this.offerReconnect(change);
    await this.deps.endUnlistedEdits();
  }

  /** A connect has settled: show an edit made while it was in flight. */
  settle(): void {
    if (this.deps.session.isConnected()) this.deps.notice.showPending();
  }

  private isActiveGone(): boolean {
    const deviceId = this.deps.session.activeDeviceId;
    return deviceId !== null && !this.deps.isListed(deviceId);
  }

  private offerReconnect({ changedIds }: DeviceChange): void {
    const deviceId = this.liveDeviceId();
    if (deviceId && changedIds.includes(deviceId)) this.showSettingsChanged(deviceId);
  }

  /** The device connected, or being connected to. */
  private liveDeviceId(): string | null {
    return this.deps.session.activeDeviceId ?? this.deps.session.connectingDeviceId;
  }

  /** The settings apply on the next connect: offer one, once the current one
   * has settled (Reconnect is blocked until then, like the connect toggle). */
  private showSettingsChanged(deviceId: string): void {
    if (this.deps.session.connecting) this.deps.notice.markPending(deviceId);
    else this.deps.notice.show(deviceId);
  }
}
