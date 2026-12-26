/**
 * @vitest-environment happy-dom
 */

import { describe, it, expect, vi, beforeEach } from "vitest";
import { DeviceChanges, type DeviceChangesDeps } from "./deviceChanges";
import { PanelSession } from "./panelSession";
import { SettingsNotice } from "../../ui/settingsNotice";
import type { DeviceChange } from "../../devices/deviceCatalog";

describe("DeviceChanges", () => {
  let calls: string[];
  let listed: Set<string>;
  let deps: DeviceChangesDeps;
  let changes: DeviceChanges;

  beforeEach(() => {
    calls = [];
    listed = new Set(["a", "b"]);
    deps = {
      session: new PanelSession(),
      notice: new SettingsNotice(() => {}),
      isListed: (deviceId) => listed.has(deviceId),
      setDevices: () => void calls.push("devices"),
      disconnect: vi.fn(async () => void calls.push("disconnect")),
      endUnlistedEdits: async () => void calls.push("end edits"),
    };
    changes = new DeviceChanges(deps);
  });

  const edited = (...changedIds: string[]): DeviceChange => ({ devices: [], changedIds });

  function connectTo(deviceId: string): void {
    deps.session.pickDevice(deviceId);
    deps.session.markConnected(deviceId);
  }

  it("disconnects when the active device is deleted", async () => {
    connectTo("a");
    listed.delete("a");
    await changes.apply(edited());
    expect(calls).toEqual(["devices", "disconnect", "end edits"]);
  });

  it("offers a reconnect when the connected device is edited", async () => {
    connectTo("a");
    await changes.apply(edited("a"));
    expect(deps.notice.isShown()).toBe(true);
    expect(calls).toEqual(["devices", "end edits"]);
  });

  it("offers it once connected when the device is edited while connecting", async () => {
    deps.session.pickDevice("a");
    deps.session.startConnecting();
    await changes.apply(edited("a"));
    changes.settle();
    expect(deps.notice.isShown()).toBe(false);

    deps.session.stopConnecting();
    deps.session.markConnected("a");
    changes.settle();
    expect(deps.notice.isShown()).toBe(true);
  });

  it("offers nothing when another device is edited", async () => {
    connectTo("a");
    await changes.apply(edited("b"));
    changes.settle();
    expect(deps.notice.isShown()).toBe(false);
  });

  it("rejects when the disconnect fails", async () => {
    connectTo("a");
    listed.delete("a");
    vi.mocked(deps.disconnect).mockRejectedValueOnce(new Error("stuck"));
    await expect(changes.apply(edited())).rejects.toThrow("stuck");
  });
});
